use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

enum AudioCommand {
    Start,
    Stop(Sender<Result<PathBuf, String>>),
    /// Attach (`Some`) or detach (`None`) the ambient listener. While
    /// attached the stream keeps running between recordings.
    SetTap(Option<Sender<AudioChunk>>),
    /// Attach or detach the meeting recorder, which (like the ambient tap)
    /// keeps the stream running while attached.
    SetPrompterTap(Option<Sender<AudioChunk>>),
    SetMeetingTap(Option<Sender<AudioChunk>>),
    /// Enable or disable live Mic Check metering in Settings: keeps the warm
    /// stream playing without setting `buffering`, so nothing is recorded.
    SetMicCheck(bool),
    /// The selected device changed: open it now (paused, unless something
    /// is listening) so its status is known immediately, not at the next
    /// recording.
    Refresh,
    /// Mid-recording, move to another mic and keep recording into the same
    /// clip: `Some` names the mic, `None` picks the best replacement for the
    /// current one. Replies with the mic now recording, or `None` if
    /// nothing changed.
    SwitchNow(Option<String>, Sender<Option<String>>),
}

/// Handle stored in Tauri state. The `cpal::Stream` itself is not `Send`/`Sync`
/// on every platform, so it lives on a dedicated thread and is driven by
/// commands sent over this channel instead.
pub struct AudioHandle {
    tx: Sender<AudioCommand>,
    /// `None` means "use the system default input device". Shared with the
    /// audio thread so a device picked in Settings takes effect on the next
    /// recording without needing a dedicated command/round-trip.
    selected_device: Arc<Mutex<Option<String>>>,
    /// Most recent input RMS (linear, 0.0-1.0), bit-packed since
    /// there's no stable `AtomicF32`. Updated on every audio callback,
    /// polled by `recording.rs`'s level-meter thread at a much lower,
    /// UI-appropriate rate — decoupled from the callback's own cadence
    /// rather than emitting an event per callback, which would be far more
    /// often than any redraw needs.
    level: Arc<AtomicU32>,
    /// Most recent 3-band spectral energy (`[low, mid, high]` mapped via
    /// `meter_level` and packed as three `u16` values into a `u64`).
    bands: Arc<AtomicU64>,
    status: Arc<Mutex<Option<DeviceStatus>>>,
    /// The push-to-talk buffer and its format, shared so the live
    /// transcriber can read what's been recorded so far (`recorded_since`).
    samples: Arc<Mutex<Vec<f32>>>,
    format: Arc<AtomicU64>,
    /// Bumped by each `start`, so a reader from an earlier recording can
    /// tell the buffer now holds a different one.
    generation: AtomicU64,
    /// Dictation paused with Esc: the stream keeps running but nothing is
    /// recorded and the level reads as silence. Cleared by `start`/`stop`.
    paused: Arc<AtomicBool>,
}

/// Which microphone recording will actually use, as surfaced to the widget.
/// `Fallback` is the case that used to be silent: the picked mic wasn't
/// available, so capture quietly switched to the system default.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeviceStatus {
    Preferred { using: String },
    Fallback { wanted: String, using: String },
    SystemDefault { using: String },
    Unavailable { wanted: Option<String> },
}

impl AudioHandle {
    /// `initial_device` is passed in rather than set afterwards so the
    /// warm stream built here is for the right device; setting it after
    /// spawn raced the thread and could force a rebuild (with retry
    /// sleeps) onto the first hotkey press.
    pub fn spawn(
        initial_device: Option<String>,
        on_status: impl Fn(&DeviceStatus) + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<AudioCommand>();
        let selected_device: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(initial_device));
        let selected_device_thread = selected_device.clone();
        let level: Arc<AtomicU32> = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let level_thread = level.clone();
        let bands: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
        let bands_thread = bands.clone();
        let status: Arc<Mutex<Option<DeviceStatus>>> = Arc::new(Mutex::new(None));
        let status_thread = status.clone();
        let samples: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
        let format = Arc::new(AtomicU64::new(0));
        let (samples_thread, format_thread) = (samples.clone(), format.clone());
        let paused = Arc::new(AtomicBool::new(false));
        let paused_thread = paused.clone();

        std::thread::spawn(move || {
            let sinks = Sinks {
                samples: samples_thread,
                format: format_thread,
                buffering: Arc::new(AtomicBool::new(false)),
                paused: paused_thread,
                mic_check: Arc::new(AtomicBool::new(false)),
                tap: Arc::new(Mutex::new(None)),
                prompter: Arc::new(Mutex::new(None)),
                meeting: Arc::new(Mutex::new(None)),
                level: level_thread.clone(),
                bands: bands_thread.clone(),
                conform: Arc::new(Mutex::new(None)),
            };
            let publish = |stream: &Option<WarmStream>, wanted: &Option<String>| {
                let next = device_status(
                    stream.as_ref().map(WarmStream::facts).as_ref(),
                    wanted.as_deref(),
                );
                let mut last = status_thread.lock().unwrap();
                if last.as_ref() != Some(&next) {
                    crate::applog!("audio: device status -> {next:?}");
                    on_status(&next);
                    *last = Some(next);
                }
            };

            // The stream is built once and kept around *paused* between
            // recordings rather than torn down after every `Stop` — device
            // enumeration + format negotiation (the expensive part) happens
            // ahead of time instead of on the hotkey's critical path, so
            // speech in the first moments after the hotkey isn't lost
            // waiting for the driver to spin up. It's only rebuilt when
            // `rebuild_reason` says it's no longer the right stream.

            // Makes sure `current` is the right stream and playing.
            let ensure_playing = |current: &mut Option<WarmStream>| {
                let device_name = selected_device_thread.lock().unwrap().clone();
                let facts = current.as_ref().map(WarmStream::facts);
                if let Some(reason) = rebuild_reason(
                    facts.as_ref(),
                    device_name.as_deref(),
                    |name| list_device_names().iter().any(|d| d == name),
                    default_device_name,
                ) {
                    crate::applog!("audio: rebuilding stream ({reason})");
                    *current = build_warm_stream(&sinks, device_name.clone());
                }

                if current
                    .as_ref()
                    .and_then(|cs| cs.stream.play().ok())
                    .is_none()
                {
                    crate::applog!("audio: resuming warm stream failed, rebuilding fresh");
                    *current = build_warm_stream(&sinks, device_name.clone());
                    match current.as_ref().map(|cs| cs.stream.play()) {
                        Some(Ok(())) => crate::applog!("audio: stream playing (rebuilt)"),
                        Some(Err(err)) => {
                            crate::applog!("audio: stream.play() failed after rebuild: {err}")
                        }
                        None => crate::applog!("audio: failed to start capture"),
                    }
                }
                publish(current, &device_name);
            };

            let pause_if_unused = |current: &Option<WarmStream>| {
                if sinks.buffering.load(Ordering::SeqCst)
                    || sinks.tapped()
                    || sinks.mic_check.load(Ordering::SeqCst)
                {
                    return;
                }
                if let Some(cs) = current {
                    if let Err(err) = cs.stream.pause() {
                        crate::applog!("audio: stream.pause() failed: {err}");
                    }
                }
                // Otherwise the widget's level meter would hold whatever
                // the last in-flight callback reported.
                level_thread.store(0.0f32.to_bits(), Ordering::Relaxed);
                bands_thread.store(0, Ordering::Relaxed);
            };

            // cpal starts a stream as soon as it's built, so pause right away:
            // otherwise the mic is live (and the macOS mic indicator lit)
            // from launch, with nobody listening.
            let initial = selected_device_thread.lock().unwrap().clone();
            let mut current = build_warm_stream(&sinks, initial.clone());
            pause_if_unused(&current);
            publish(&current, &initial);

            for command in rx {
                match command {
                    AudioCommand::Start => {
                        *sinks.conform.lock().unwrap() = None;
                        sinks.samples.lock().unwrap().clear();
                        ensure_playing(&mut current);
                        sinks.buffering.store(true, Ordering::SeqCst);
                        crate::applog!("audio: recording");
                    }
                    AudioCommand::Stop(reply) => {
                        sinks.buffering.store(false, Ordering::SeqCst);
                        pause_if_unused(&current);
                        let captured = std::mem::take(&mut *sinks.samples.lock().unwrap());
                        crate::applog!("audio: stopped, captured {} samples", captured.len());
                        // The clip's own format: after a mid-recording switch
                        // the stream's differs, but the new mic's audio was
                        // converted to this one.
                        let (rate, channels) = unpack_format(sinks.format.load(Ordering::Relaxed));
                        *sinks.conform.lock().unwrap() = None;
                        let result = match &current {
                            Some(_) if !captured.is_empty() && rate != 0 => {
                                write_wav(&captured, rate, channels)
                            }
                            Some(cs) if !captured.is_empty() => {
                                write_wav(&captured, cs.sample_rate, cs.channels)
                            }
                            _ => Err("no audio captured".to_string()),
                        };
                        let _ = reply.send(result);
                    }
                    AudioCommand::Refresh => {
                        // Mid-recording, swapping streams would splice two
                        // devices (maybe at different sample rates) into one
                        // clip; the next Start picks the new device up.
                        if sinks.buffering.load(Ordering::SeqCst) {
                            continue;
                        }
                        if sinks.tapped() || sinks.mic_check.load(Ordering::SeqCst) {
                            ensure_playing(&mut current);
                        } else {
                            let device_name = selected_device_thread.lock().unwrap().clone();
                            let facts = current.as_ref().map(WarmStream::facts);
                            if let Some(reason) = rebuild_reason(
                                facts.as_ref(),
                                device_name.as_deref(),
                                |name| list_device_names().iter().any(|d| d == name),
                                default_device_name,
                            ) {
                                crate::applog!("audio: rebuilding stream ({reason})");
                                current = build_warm_stream(&sinks, device_name.clone());
                            }
                            pause_if_unused(&current);
                            publish(&current, &device_name);
                        }
                    }
                    AudioCommand::SwitchNow(to, reply) => {
                        let switched = switch_now(&sinks, &mut current, to, |stream| {
                            let wanted = selected_device_thread.lock().unwrap().clone();
                            stream.requested_device = wanted;
                        });
                        let wanted = selected_device_thread.lock().unwrap().clone();
                        publish(&current, &wanted);
                        let _ = reply.send(switched);
                    }
                    AudioCommand::SetTap(tap) => {
                        let attach = tap.is_some();
                        *sinks.tap.lock().unwrap() = tap;
                        if attach {
                            ensure_playing(&mut current);
                            crate::applog!("audio: ambient tap attached");
                        } else {
                            pause_if_unused(&current);
                            crate::applog!("audio: ambient tap detached");
                        }
                    }
                    AudioCommand::SetPrompterTap(tap) => {
                        let attach = tap.is_some();
                        *sinks.prompter.lock().unwrap() = tap;
                        if attach {
                            ensure_playing(&mut current);
                            crate::applog!("audio: prompter attached");
                        } else {
                            pause_if_unused(&current);
                            crate::applog!("audio: prompter detached");
                        }
                    }
                    AudioCommand::SetMeetingTap(tap) => {
                        let attach = tap.is_some();
                        *sinks.meeting.lock().unwrap() = tap;
                        if attach {
                            ensure_playing(&mut current);
                            crate::applog!("audio: meeting recorder attached");
                        } else {
                            pause_if_unused(&current);
                            crate::applog!("audio: meeting recorder detached");
                        }
                    }
                    AudioCommand::SetMicCheck(active) => {
                        sinks.mic_check.store(active, Ordering::SeqCst);
                        if active {
                            ensure_playing(&mut current);
                            crate::applog!("audio: mic check started");
                        } else {
                            pause_if_unused(&current);
                            crate::applog!("audio: mic check stopped");
                        }
                    }
                }
            }
        });

        Self {
            tx,
            selected_device,
            level,
            bands,
            status,
            samples,
            format,
            generation: AtomicU64::new(0),
            paused,
        }
    }

    /// Pause or resume the push-to-talk recording (see `paused`).
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn start(&self) {
        self.paused.store(false, Ordering::SeqCst);
        // Cleared here as well as on the audio thread, so nothing from the
        // last recording is readable under the new generation. Callbacks
        // don't append until the thread handles `Start`.
        {
            let mut samples = self.samples.lock().unwrap();
            samples.clear();
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
        let _ = self.tx.send(AudioCommand::Start);
    }

    /// Which recording the buffer holds; see `recorded_since`.
    /// How much audio the current recording holds, in seconds.
    pub fn recorded_seconds(&self) -> f32 {
        let samples = self.samples.lock().unwrap().len();
        let (rate, channels) = unpack_format(self.format.load(Ordering::Relaxed));
        if rate == 0 || channels == 0 {
            return 0.0;
        }
        samples as f32 / (rate as f32 * channels as f32)
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Route every captured chunk to `tap` (ambient listening) until called
    /// again with `None`.
    pub fn set_tap(&self, tap: Option<Sender<AudioChunk>>) {
        let _ = self.tx.send(AudioCommand::SetTap(tap));
    }

    /// Route every captured chunk to the prompter until called again with
    /// `None`.
    pub fn set_prompter_tap(&self, tap: Option<Sender<AudioChunk>>) {
        let _ = self.tx.send(AudioCommand::SetPrompterTap(tap));
    }

    /// Route every captured chunk to the meeting recorder until called
    /// again with `None`.
    pub fn set_meeting_tap(&self, tap: Option<Sender<AudioChunk>>) {
        let _ = self.tx.send(AudioCommand::SetMeetingTap(tap));
    }

    pub fn stop(&self) -> Result<PathBuf, String> {
        self.paused.store(false, Ordering::SeqCst);
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(AudioCommand::Stop(reply_tx))
            .map_err(|_| "audio thread unavailable".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "audio thread did not respond".to_string())?
    }

    /// Everything captured since `offset` (counted in raw interleaved
    /// samples) in the current push-to-talk recording, with the stream's
    /// channel count and sample rate. Empty (and rate 0) before the first
    /// audio callback. An `offset` past the end means the buffer was
    /// restarted, so it reads from the beginning. Returns nothing once a
    /// newer recording than `generation` has started.
    pub fn recorded_since(&self, offset: usize, generation: u64) -> (Vec<f32>, u16, u32) {
        // Format is read under the lock: a callback stores it before it
        // appends, so any samples seen here come with their own format.
        let samples = self.samples.lock().unwrap();
        if self.generation.load(Ordering::SeqCst) != generation {
            return (Vec::new(), 0, 0);
        }
        let (rate, channels) = unpack_format(self.format.load(Ordering::Relaxed));
        let from = if offset > samples.len() { 0 } else { offset };
        (samples[from..].to_vec(), channels, rate)
    }

    /// Mid-recording, move to `to` (or, with `None`, the best replacement
    /// for the current mic) without losing what's been recorded. Returns
    /// the mic now recording, or `None` if nothing changed: not recording,
    /// a meeting or ambient listening is using the stream, or there's no
    /// other mic to try.
    pub fn switch_now(&self, to: Option<String>) -> Option<String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx.send(AudioCommand::SwitchNow(to, reply_tx)).ok()?;
        reply_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .ok()
            .flatten()
    }

    /// `None` resets to the system default input device.
    pub fn set_device(&self, name: Option<String>) {
        *self.selected_device.lock().unwrap() = name;
        let _ = self.tx.send(AudioCommand::Refresh);
    }

    /// The explicitly selected device, if any (does not resolve the default).
    pub fn selected_device(&self) -> Option<String> {
        self.selected_device.lock().unwrap().clone()
    }

    /// Last published device status (`None` before the first stream build).
    pub fn device_status(&self) -> Option<DeviceStatus> {
        self.status.lock().unwrap().clone()
    }

    /// Most recent input RMS (linear sample amplitude) — 0.0 at rest (not
    /// recording, or no callback has landed yet). Polled by `recording.rs`'s
    /// level-meter thread, which turns it into a meter height with
    /// `meter_level`; not itself pushed anywhere, so reading it costs
    /// nothing when nobody's watching.
    pub fn current_level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Most recent 3-band spectral levels (`[low, mid, high]` in `0.0..=1.0`,
    /// already mapped via `meter_level`). Zeroed when idle or paused.
    pub fn current_bands(&self) -> [f32; 3] {
        unpack_bands(self.bands.load(Ordering::Relaxed))
    }

    /// Enable or disable live Mic Check metering in Settings. Keeps the warm
    /// stream playing while active without buffering any recorded audio.
    pub fn set_mic_check(&self, active: bool) {
        let _ = self.tx.send(AudioCommand::SetMicCheck(active));
    }
}

fn pack_format(sample_rate: u32, channels: u16) -> u64 {
    (sample_rate as u64) << 16 | channels as u64
}

fn unpack_format(packed: u64) -> (u32, u16) {
    ((packed >> 16) as u32, (packed & 0xffff) as u16)
}

fn pack_bands(bands: [f32; 3]) -> u64 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * u16::MAX as f32).round() as u64;
    q(bands[0]) | (q(bands[1]) << 16) | (q(bands[2]) << 32)
}

fn unpack_bands(packed: u64) -> [f32; 3] {
    let inv = 1.0 / u16::MAX as f32;
    [
        (packed & 0xffff) as f32 * inv,
        ((packed >> 16) & 0xffff) as f32 * inv,
        ((packed >> 32) & 0xffff) as f32 * inv,
    ]
}

/// One callback's worth of captured audio, for the ambient listener and
/// the meeting recorder.
pub struct AudioChunk {
    /// Interleaved, `channels` per frame, at `sample_rate`.
    pub samples: Vec<f32>,
    pub channels: u16,
    pub sample_rate: u32,
}

/// Where each audio callback's samples go. Cloned into every stream built,
/// so a rebuilt stream (device change) keeps feeding the same consumers.
#[derive(Clone)]
struct Sinks {
    /// The push-to-talk recording buffer.
    samples: Arc<Mutex<Vec<f32>>>,
    /// Only while true do callbacks append to `samples` — the stream also
    /// runs for ambient listening, and idle audio mustn't accumulate there.
    buffering: Arc<AtomicBool>,
    /// While true, push-to-talk audio is dropped (dictation paused).
    paused: Arc<AtomicBool>,
    /// While true, live Mic Check keeps the warm stream playing without
    /// buffering recorded audio.
    mic_check: Arc<AtomicBool>,
    /// Sample rate and channel count of the latest callback, packed by
    /// `pack_format`.
    format: Arc<AtomicU64>,
    /// The ambient listener, if it's running.
    tap: Arc<Mutex<Option<Sender<AudioChunk>>>>,
    /// The prompter, while it's listening.
    prompter: Arc<Mutex<Option<Sender<AudioChunk>>>>,
    /// The meeting recorder, while a meeting is being recorded.
    meeting: Arc<Mutex<Option<Sender<AudioChunk>>>>,
    level: Arc<AtomicU32>,
    bands: Arc<AtomicU64>,
    /// Set when the mic changed mid-recording: converts the new mic's audio
    /// to the format the recording started in.
    conform: Arc<Mutex<Option<Conformer>>>,
}

impl Sinks {
    fn deliver(&self, data: &[f32], channels: u16, sample_rate: u32) {
        let is_buffering = self.buffering.load(Ordering::Relaxed);
        // Paused dictation: record nothing and read as silence. The meeting
        // (if any) hears the user again, since nothing is being dictated.
        let paused = is_buffering && self.paused.load(Ordering::Relaxed);
        let (level, bands) = if paused {
            (0.0, [0.0; 3])
        } else {
            (rms(data), analyze_bands(data, channels, sample_rate))
        };
        self.level.store(level.to_bits(), Ordering::Relaxed);
        self.bands.store(pack_bands(bands), Ordering::Relaxed);
        let dictating = is_buffering && !paused;
        if dictating {
            let mut conform = self.conform.lock().unwrap();
            match conform.as_mut() {
                Some(conformer) => {
                    let converted = conformer.push(data, channels, sample_rate);
                    self.samples.lock().unwrap().extend_from_slice(&converted);
                }
                None => {
                    self.format
                        .store(pack_format(sample_rate, channels), Ordering::Relaxed);
                    self.samples.lock().unwrap().extend_from_slice(data);
                }
            }
        }
        if let Some(tap) = self.tap.lock().unwrap().as_ref() {
            let _ = tap.send(AudioChunk {
                samples: data.to_vec(),
                channels,
                sample_rate,
            });
        }
        if let Some(prompter) = self.prompter.lock().unwrap().as_ref() {
            let _ = prompter.send(AudioChunk {
                samples: data.to_vec(),
                channels,
                sample_rate,
            });
        }
        if let Some(meeting_tap) = self.meeting.lock().unwrap().as_ref() {
            // While push-to-talk dictation owns the mic, feed zeroed frames of
            // the exact same length to the meeting tap so the meeting recording
            // stays sample-aligned with system audio without transcribing the
            // user's private dictation into the meeting notes.
            let samples = if dictating {
                vec![0.0; data.len()]
            } else {
                data.to_vec()
            };
            let _ = meeting_tap.send(AudioChunk {
                samples,
                channels,
                sample_rate,
            });
        }
    }

    /// Whether something besides push-to-talk needs the stream running.
    fn tapped(&self) -> bool {
        self.tap.lock().unwrap().is_some()
            || self.prompter.lock().unwrap().is_some()
            || self.meeting.lock().unwrap().is_some()
    }
}

/// A built (but not necessarily playing) input stream, kept alive between
/// recordings so `Start` only has to call `play()` instead of paying the
/// full device-open cost from cold.
struct WarmStream {
    stream: cpal::Stream,
    /// What the caller asked for (`None` = system default).
    requested_device: Option<String>,
    /// What actually opened.
    resolved_name: String,
    /// The requested device was unavailable and this is the system default
    /// standing in for it.
    fallback: bool,
    /// A mic that sent nothing and was switched away from mid-recording:
    /// the system default isn't switched back to while it's still this one.
    avoid: Option<String>,
    /// Set by the stream's error callback (e.g. the device was unplugged
    /// while idle). A dead stream can still report `play()` as Ok and then
    /// deliver nothing, so it has to be rebuilt rather than resumed.
    invalid: Arc<AtomicBool>,
    sample_rate: u32,
    channels: u16,
}

/// The parts of a `WarmStream` the rebuild decision needs, split out so the
/// decision is testable without real audio hardware.
#[derive(Clone, Debug)]
struct StreamFacts {
    requested: Option<String>,
    resolved: String,
    fallback: bool,
    avoid: Option<String>,
    invalid: bool,
}

impl WarmStream {
    fn facts(&self) -> StreamFacts {
        StreamFacts {
            requested: self.requested_device.clone(),
            resolved: self.resolved_name.clone(),
            fallback: self.fallback,
            avoid: self.avoid.clone(),
            invalid: self.invalid.load(Ordering::SeqCst),
        }
    }
}

/// Why the warm stream can't be reused for a recording of `requested`, or
/// `None` if it can. The probes are only called when relevant, since device
/// enumeration isn't free.
fn rebuild_reason(
    facts: Option<&StreamFacts>,
    requested: Option<&str>,
    preferred_present: impl FnOnce(&str) -> bool,
    default_now: impl FnOnce() -> Option<String>,
) -> Option<&'static str> {
    let Some(facts) = facts else {
        return Some("no stream yet");
    };
    if facts.invalid {
        return Some("stream reported an error");
    }
    if facts.requested.as_deref() != requested {
        return Some("selected device changed");
    }
    match requested {
        Some(name) if facts.fallback && preferred_present(name) => Some("preferred device is back"),
        None => {
            let now = default_now();
            let changed = now.as_deref() != Some(facts.resolved.as_str());
            (changed && now != facts.avoid).then_some("system default device changed")
        }
        _ => None,
    }
}

fn device_status(stream: Option<&StreamFacts>, wanted: Option<&str>) -> DeviceStatus {
    match (stream, wanted) {
        (None, wanted) => DeviceStatus::Unavailable {
            wanted: wanted.map(str::to_string),
        },
        // A fallback that landed on the wanted device anyway (it wasn't
        // enumerated yet at launch, but is the system default) isn't a
        // fallback from the user's point of view.
        (Some(s), Some(wanted)) if s.fallback && s.resolved != wanted => DeviceStatus::Fallback {
            wanted: wanted.to_string(),
            using: s.resolved.clone(),
        },
        (Some(s), Some(_)) => DeviceStatus::Preferred {
            using: s.resolved.clone(),
        },
        (Some(s), None) => DeviceStatus::SystemDefault {
            using: s.resolved.clone(),
        },
    }
}

/// Builds a stream for `device_name` (logging the resolved device/rate/
/// channels), leaving it paused/not-yet-playing. `None` on failure — the
/// caller treats capture as unavailable.
fn build_warm_stream(sinks: &Sinks, device_name: Option<String>) -> Option<WarmStream> {
    match open_with_retry_and_fallback(sinks, device_name.as_deref()) {
        Ok(opened) => {
            crate::applog!(
                "audio: opened device '{}' at {}Hz, {}ch{}",
                opened.resolved_name,
                opened.sample_rate,
                opened.channels,
                if opened.fallback { " (fallback)" } else { "" }
            );
            Some(WarmStream {
                stream: opened.stream,
                requested_device: device_name,
                resolved_name: opened.resolved_name,
                fallback: opened.fallback,
                avoid: None,
                invalid: opened.invalid,
                sample_rate: opened.sample_rate,
                channels: opened.channels,
            })
        }
        Err(err) => {
            crate::applog!("audio: failed to open device: {err}");
            None
        }
    }
}

/// Input RMS quieter than this is treated as "nothing coming through":
/// about -84 dBFS, below the self-noise of any working mic in a quiet
/// room. A muted or disconnected device delivers exact zeros, and a device
/// that never starts delivering stays at 0.
const DEAD_LEVEL: f32 = 6e-5;
const DEAD_FOR: std::time::Duration = std::time::Duration::from_secs(2);

/// Watches the live input level during one recording and says when to
/// raise (`Some(true)`) or clear (`Some(false)`) the "no sound from your
/// mic" warning.
#[derive(Default)]
pub struct SilenceWatch {
    quiet_since: Option<std::time::Instant>,
    warned: bool,
}

impl SilenceWatch {
    pub fn observe(&mut self, rms: f32, now: std::time::Instant) -> Option<bool> {
        if rms >= DEAD_LEVEL {
            self.quiet_since = None;
            return std::mem::take(&mut self.warned).then_some(false);
        }
        let since = *self.quiet_since.get_or_insert(now);
        if !self.warned && now.duration_since(since) >= DEAD_FOR {
            self.warned = true;
            return Some(true);
        }
        None
    }
}

/// A finished recording with essentially no signal (RMS ≈ the same -84
/// dBFS floor): the mic delivered nothing, as opposed to you not speaking.
pub fn is_dead_air(samples: &[f32]) -> bool {
    if samples.is_empty() {
        return true;
    }
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    rms < 6e-5
}

/// Names of all available input devices, for the settings picker.
pub fn list_device_names() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices()
        .map(|devices| devices.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

/// The name of whichever device cpal would pick with no explicit selection.
pub fn default_device_name() -> Option<String> {
    cpal::default_host()
        .default_input_device()
        .and_then(|d| d.name().ok())
}

struct OpenedStream {
    stream: cpal::Stream,
    sample_rate: u32,
    channels: u16,
    resolved_name: String,
    fallback: bool,
    invalid: Arc<AtomicBool>,
}

/// Continuity/Bluetooth input devices (e.g. "iPhone Microphone") can report
/// a stale handle right after being selected — the underlying CoreAudio
/// object gets renegotiated and a snapshot `Device` from a moment earlier
/// no longer resolves. Retrying with a fresh enumeration usually recovers
/// within a second. A device that isn't enumerated at all (unplugged,
/// headset off) skips the retries, since sleeping won't bring it back and
/// they'd only delay recording. Either way, fall back to the system default
/// rather than silently capturing nothing.
fn open_with_retry_and_fallback(
    sinks: &Sinks,
    device_name: Option<&str>,
) -> Result<OpenedStream, String> {
    const RETRIES: u32 = 3;
    let mut last_err = String::new();

    let present = device_name.is_none_or(|name| list_device_names().iter().any(|d| d == name));
    let attempts = if present { RETRIES } else { 0 };
    if !present {
        last_err = format!(
            "input device '{}' is not connected",
            device_name.unwrap_or_default()
        );
    }

    for attempt in 0..attempts {
        if attempt > 0 {
            let delay = std::time::Duration::from_millis(300 * attempt as u64);
            crate::applog!(
                "audio: retrying '{}' in {delay:?} (attempt {})",
                device_name.unwrap_or("<default>"),
                attempt + 1
            );
            std::thread::sleep(delay);
        }
        match build_input_stream(sinks, device_name) {
            Ok(opened) => return Ok(opened),
            Err(err) => {
                crate::applog!(
                    "audio: attempt {} to open '{}' failed: {err}",
                    attempt + 1,
                    device_name.unwrap_or("<default>")
                );
                last_err = err;
            }
        }
    }

    if let Some(name) = device_name {
        // Not Bluetooth headphones if the Mac has its own mic: see
        // `input_devices`.
        let instead = crate::input_devices::fallback_for_missing(
            &crate::input_devices::inputs(),
            default_device_name().as_deref(),
        );
        crate::applog!(
            "audio: '{name}' unavailable ({last_err}), falling back to {}",
            instead.as_deref().unwrap_or("system default")
        );
        let opened = match instead {
            Some(builtin) => build_input_stream(sinks, Some(&builtin)).or_else(|err| {
                crate::applog!("audio: '{builtin}' failed too ({err}), using system default");
                build_input_stream(sinks, None)
            }),
            None => build_input_stream(sinks, None),
        };
        return opened.map(|opened| OpenedStream {
            fallback: true,
            ..opened
        });
    }

    Err(last_err)
}

/// Replaces the playing stream with one on another mic, mid-recording. The
/// old stream is dropped first so two mics never write into the clip at
/// once, and the new mic's audio is converted to the clip's format. Only
/// for push-to-talk: a meeting or ambient listener would see the format
/// change under it.
fn switch_now(
    sinks: &Sinks,
    current: &mut Option<WarmStream>,
    to: Option<String>,
    set_requested: impl FnOnce(&mut WarmStream),
) -> Option<String> {
    if !sinks.buffering.load(Ordering::SeqCst) || sinks.tapped() {
        return None;
    }
    let dead = current.as_ref().map(|cs| cs.resolved_name.clone());
    let picked = to.is_some();
    let target = to.or_else(|| {
        crate::input_devices::alternative_to(
            &crate::input_devices::inputs(),
            dead.as_deref().unwrap_or_default(),
        )
    })?;
    if Some(&target) == dead.as_ref() {
        return None;
    }
    let (rate, channels) = unpack_format(sinks.format.load(Ordering::Relaxed));
    if rate != 0 {
        *sinks.conform.lock().unwrap() = Some(Conformer::new(rate, channels));
    }
    let previous = current.take();
    let requested = previous.as_ref().and_then(|cs| cs.requested_device.clone());
    drop(previous);
    match build_input_stream(sinks, Some(&target)) {
        Ok(opened) => {
            if let Err(err) = opened.stream.play() {
                crate::applog!("audio: switching to '{target}' failed to play: {err}");
            }
            crate::applog!(
                "audio: switched mid-recording from {} to '{target}' at {}Hz",
                dead.as_deref().unwrap_or("nothing"),
                opened.sample_rate
            );
            let mut stream = WarmStream {
                stream: opened.stream,
                requested_device: requested,
                resolved_name: opened.resolved_name,
                fallback: !picked,
                avoid: if picked { None } else { dead },
                invalid: opened.invalid,
                sample_rate: opened.sample_rate,
                channels: opened.channels,
            };
            set_requested(&mut stream);
            // An explicit pick of a mic is that mic, not a stand-in.
            if picked {
                stream.fallback = stream.requested_device.as_deref() != Some(&target);
            }
            *current = Some(stream);
            Some(target)
        }
        Err(err) => {
            crate::applog!("audio: couldn't switch to '{target}': {err}");
            *sinks.conform.lock().unwrap() = None;
            None
        }
    }
}

/// Turns audio from a mic picked mid-recording into the format the
/// recording started in (its sample rate and channel count), so one clip
/// never mixes two. Linear interpolation, which is plenty for speech headed
/// to a 16 kHz model.
struct Conformer {
    rate: u32,
    channels: u16,
    /// Where the next output sample falls, in input samples from the start
    /// of the next chunk (-1.0 is `previous`).
    position: f64,
    previous: f32,
}

impl Conformer {
    fn new(rate: u32, channels: u16) -> Self {
        Self {
            rate,
            channels: channels.max(1),
            position: 0.0,
            previous: 0.0,
        }
    }

    fn push(&mut self, data: &[f32], channels: u16, sample_rate: u32) -> Vec<f32> {
        let mono = crate::stt::downmix(data, channels);
        if mono.is_empty() || sample_rate == 0 {
            return Vec::new();
        }
        let step = sample_rate as f64 / self.rate as f64;
        let at = |i: isize| {
            if i < 0 {
                self.previous
            } else {
                mono[i as usize]
            }
        };
        let last = (mono.len() - 1) as f64;
        let mut out = Vec::new();
        while self.position <= last {
            let base = self.position.floor();
            let frac = (self.position - base) as f32;
            let a = at(base as isize);
            let b = if frac > 0.0 { at(base as isize + 1) } else { a };
            let sample = a + (b - a) * frac;
            out.extend(std::iter::repeat_n(sample, self.channels as usize));
            self.position += step;
        }
        self.position -= mono.len() as f64;
        self.previous = mono[mono.len() - 1];
        out
    }
}

/// Root-mean-square amplitude of a chunk (linear, 0.0-1.0).
fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples
        .iter()
        .map(|&s| if s.is_finite() { s * s } else { 0.0 })
        .sum();
    let res = (sum_sq / samples.len() as f32).sqrt();
    if res.is_finite() {
        res
    } else {
        0.0
    }
}

/// The meter shows -60 dBFS (below a quiet room) as empty and -3 dBFS
/// (shouting into the mic) as full.
const METER_FLOOR_DB: f32 = -60.0;
const METER_CEILING_DB: f32 = -3.0;

/// An RMS level as the widget meter's 0.0-1.0 height. Linear in decibels,
/// which is how loudness is heard: normal speech (about -35 to -20 dBFS)
/// sits around the middle with room to show louder and quieter words. The
/// old linear-gain-then-square-root curve hit the top at -24 dBFS, so
/// ordinary speech pinned every bar.
pub fn meter_level(rms: f32) -> f32 {
    if !rms.is_finite() || rms <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * rms.log10();
    if !db.is_finite() {
        return 0.0;
    }
    ((db - METER_FLOOR_DB) / (METER_CEILING_DB - METER_FLOOR_DB)).clamp(0.0, 1.0)
}

/// Lightweight, allocation-free 3-band energy estimator splitting interleaved
/// `data` (`channels` per frame at `sample_rate`) into `[low (<300Hz),
/// mid (300-2400Hz), high (>2400Hz)]` via first-order IIR low-pass filters
/// (`alpha = dt / (rc + dt)`), returning per-band RMS mapped through `meter_level`.
pub fn analyze_bands(data: &[f32], channels: u16, sample_rate: u32) -> [f32; 3] {
    let ch = channels.max(1) as usize;
    let frames = data.len() / ch;
    if frames == 0 || sample_rate == 0 {
        return [0.0; 3];
    }
    let dt = 1.0 / sample_rate as f32;
    let rc_low = 1.0 / (2.0 * std::f32::consts::PI * 300.0);
    let rc_high = 1.0 / (2.0 * std::f32::consts::PI * 2400.0);
    let alpha_low = dt / (rc_low + dt);
    let alpha_high = dt / (rc_high + dt);
    let inv_ch = 1.0 / ch as f32;

    let mut lp_low = 0.0f32;
    let mut lp_high = 0.0f32;
    let mut sum_low = 0.0f32;
    let mut sum_mid = 0.0f32;
    let mut sum_high = 0.0f32;

    for frame in data.chunks_exact(ch) {
        let mut x = 0.0f32;
        for &s in frame {
            if s.is_finite() {
                x += s;
            }
        }
        x *= inv_ch;
        lp_low += alpha_low * (x - lp_low);
        lp_high += alpha_high * (x - lp_high);
        let low = lp_low;
        let mid = lp_high - lp_low;
        let high = x - lp_high;
        sum_low += low * low;
        sum_mid += mid * mid;
        sum_high += high * high;
    }

    let n = frames as f32;
    [
        meter_level((sum_low / n).sqrt()),
        meter_level((sum_mid / n).sqrt()),
        meter_level((sum_high / n).sqrt()),
    ]
}

fn build_input_stream(sinks: &Sinks, device_name: Option<&str>) -> Result<OpenedStream, String> {
    let host = cpal::default_host();
    let device = match device_name {
        Some(name) => host
            .input_devices()
            .map_err(|e| e.to_string())?
            .find(|d| d.name().map(|n| n == name).unwrap_or(false))
            .ok_or_else(|| format!("input device '{name}' not found"))?,
        None => host
            .default_input_device()
            .ok_or_else(|| "no input device available".to_string())?,
    };
    let resolved_name = device.name().unwrap_or_else(|_| "<unknown>".to_string());
    let config = device.default_input_config().map_err(|e| e.to_string())?;

    let sample_rate = config.sample_rate().0;
    let channels = config.channels();
    let sample_format = config.sample_format();
    let stream_config: StreamConfig = config.into();

    let invalid = Arc::new(AtomicBool::new(false));
    let invalid_cb = invalid.clone();
    let err_fn = move |err| {
        crate::applog!("audio stream error: {err}");
        invalid_cb.store(true, Ordering::SeqCst);
    };

    // Logs once per stream, on whichever thread's callback happens to
    // deliver the first buffer — used to measure the gap between
    // stream.play() and real audio actually flowing (Continuity/Bluetooth
    // devices can have multi-second connection latency here).
    let first_callback = Arc::new(AtomicBool::new(false));
    let note_first = move |frames: usize| {
        if !first_callback.swap(true, Ordering::SeqCst) {
            crate::applog!("audio: first callback received, {frames} frames");
        }
    };

    let sinks = sinks.clone();
    let stream = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            &stream_config,
            move |data: &[f32], _| {
                note_first(data.len());
                sinks.deliver(data, channels, sample_rate);
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            &stream_config,
            move |data: &[i16], _| {
                note_first(data.len());
                let converted: Vec<f32> =
                    data.iter().map(|s| *s as f32 / i16::MAX as f32).collect();
                sinks.deliver(&converted, channels, sample_rate);
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            &stream_config,
            move |data: &[u16], _| {
                note_first(data.len());
                let converted: Vec<f32> = data
                    .iter()
                    .map(|s| (*s as f32 / u16::MAX as f32) * 2.0 - 1.0)
                    .collect();
                sinks.deliver(&converted, channels, sample_rate);
            },
            err_fn,
            None,
        ),
        other => return Err(format!("unsupported sample format: {other:?}")),
    }
    .map_err(|e| e.to_string())?;

    Ok(OpenedStream {
        stream,
        sample_rate,
        channels,
        resolved_name,
        fallback: false,
        invalid,
    })
}

static WAV_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

fn write_wav(samples: &[f32], sample_rate: u32, channels: u16) -> Result<PathBuf, String> {
    write_wav_in(&std::env::temp_dir(), samples, sample_rate, channels)
}

fn write_wav_in(
    preferred_dir: &std::path::Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
) -> Result<PathBuf, String> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis();
    let seq = WAV_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let filename = format!("mouthpiece-{timestamp}-{}-{seq}.wav", std::process::id());

    let spec = hound::WavSpec {
        channels,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    // Long-lived menu-bar sessions (or dev runs launched from ephemeral shells)
    // can outlive their inherited `TMPDIR`. Recreate it if possible, otherwise
    // fall back to `/tmp` rather than failing every dictation with ENOENT.
    let mut candidate_dirs = Vec::with_capacity(2);
    if preferred_dir.is_dir() || std::fs::create_dir_all(preferred_dir).is_ok() {
        candidate_dirs.push(preferred_dir.to_path_buf());
    }
    #[cfg(unix)]
    {
        let fallback = PathBuf::from("/tmp");
        if !candidate_dirs.iter().any(|d| d == &fallback) && fallback.is_dir() {
            candidate_dirs.push(fallback);
        }
    }
    if candidate_dirs.is_empty() {
        candidate_dirs.push(preferred_dir.to_path_buf());
    }

    let mut last_err = None;
    let mut opened = None;
    for dir in candidate_dirs {
        let path = dir.join(&filename);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(file) => match hound::WavWriter::new(std::io::BufWriter::new(file), spec) {
                Ok(writer) => {
                    opened = Some((path, writer));
                    break;
                }
                Err(err) => {
                    let err_msg = err.to_string();
                    crate::applog!(
                        "audio: could not initialize wav {}: {err_msg}",
                        path.display()
                    );
                    let _ = std::fs::remove_file(&path);
                    last_err = Some(err_msg);
                }
            },
            Err(err) => {
                let err_msg = err.to_string();
                crate::applog!("audio: could not create {}: {err_msg}", path.display());
                last_err = Some(err_msg);
            }
        }
    }
    let (path, mut writer) = opened.ok_or_else(|| {
        last_err.unwrap_or_else(|| "could not create temporary wav file".to_string())
    })?;

    let write_res = (|| -> Result<(), String> {
        for &sample in samples {
            let safe = if sample.is_finite() { sample } else { 0.0 };
            let clamped = (safe.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            writer.write_sample(clamped).map_err(|e| e.to_string())?;
        }
        writer.finalize().map_err(|e| e.to_string())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&path);
        return Err(err);
    }

    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_zero() {
        assert_eq!(rms(&[0.0; 100]), 0.0);
        assert_eq!(meter_level(rms(&[0.0; 100])), 0.0);
    }

    #[test]
    fn empty_slice_is_zero() {
        assert_eq!(rms(&[]), 0.0);
    }

    #[test]
    fn a_quiet_room_reads_as_an_empty_meter() {
        // Mic self-noise in a quiet room is about -65 dBFS.
        assert_eq!(meter_level(rms(&[0.0006; 100])), 0.0);
    }

    #[test]
    fn normal_speech_sits_mid_meter_with_room_above() {
        // -30 dBFS and -20 dBFS: an ordinary and a fairly loud voice.
        let normal = meter_level(0.0316);
        let loud = meter_level(0.1);
        assert!(normal > 0.4 && normal < 0.6, "normal speech at {normal}");
        assert!(loud > normal + 0.1 && loud < 0.8, "loud speech at {loud}");
    }

    #[test]
    fn shouting_fills_the_meter() {
        assert_eq!(meter_level(rms(&[0.9; 100])), 1.0);
    }

    fn facts(requested: Option<&str>, resolved: &str, fallback: bool) -> StreamFacts {
        StreamFacts {
            requested: requested.map(str::to_string),
            resolved: resolved.to_string(),
            fallback,
            avoid: None,
            invalid: false,
        }
    }

    fn never_called_present(_: &str) -> bool {
        panic!("device enumeration should not run for this case")
    }

    fn never_called_default() -> Option<String> {
        panic!("default-device lookup should not run for this case")
    }

    #[test]
    fn no_stream_needs_a_build() {
        assert!(rebuild_reason(None, None, never_called_present, never_called_default).is_some());
    }

    #[test]
    fn healthy_preferred_stream_is_reused_without_probing() {
        let f = facts(Some("AIRHUG 28"), "AIRHUG 28", false);
        assert_eq!(
            rebuild_reason(
                Some(&f),
                Some("AIRHUG 28"),
                never_called_present,
                never_called_default
            ),
            None
        );
    }

    #[test]
    fn an_errored_stream_is_rebuilt() {
        let mut f = facts(Some("AIRHUG 28"), "AIRHUG 28", false);
        f.invalid = true;
        assert!(rebuild_reason(
            Some(&f),
            Some("AIRHUG 28"),
            never_called_present,
            never_called_default
        )
        .is_some());
    }

    #[test]
    fn picking_a_different_device_rebuilds() {
        let f = facts(None, "MacBook Pro Microphone", false);
        assert!(rebuild_reason(
            Some(&f),
            Some("AIRHUG 28"),
            never_called_present,
            never_called_default
        )
        .is_some());
    }

    #[test]
    fn fallback_recovers_once_the_preferred_device_returns() {
        let f = facts(Some("AIRHUG 28"), "MacBook Pro Microphone", true);
        assert!(
            rebuild_reason(Some(&f), Some("AIRHUG 28"), |_| true, never_called_default).is_some()
        );
        assert_eq!(
            rebuild_reason(Some(&f), Some("AIRHUG 28"), |_| false, never_called_default),
            None
        );
    }

    #[test]
    fn system_default_change_rebuilds_only_when_no_device_is_picked() {
        let f = facts(None, "MacBook Pro Microphone", false);
        assert!(
            rebuild_reason(Some(&f), None, never_called_present, || Some(
                "AirPods".to_string()
            ))
            .is_some()
        );
        assert_eq!(
            rebuild_reason(Some(&f), None, never_called_present, || Some(
                "MacBook Pro Microphone".to_string()
            )),
            None
        );
    }

    #[test]
    fn a_mic_switched_away_from_isnt_switched_back_to() {
        let f = StreamFacts {
            avoid: Some("AirPods".to_string()),
            ..facts(None, "MacBook Pro Microphone", true)
        };
        assert_eq!(
            rebuild_reason(Some(&f), None, never_called_present, || Some(
                "AirPods".to_string()
            )),
            None,
            "AirPods are still the default but sent nothing"
        );
        assert!(
            rebuild_reason(Some(&f), None, never_called_present, || Some(
                "AIRHUG 28".to_string()
            ))
            .is_some(),
            "a new default is tried"
        );
    }

    #[test]
    fn conformer_passes_the_same_format_through() {
        let mut c = Conformer::new(48_000, 1);
        let input: Vec<f32> = (0..480).map(|i| i as f32 / 480.0).collect();
        let out = c.push(&input, 1, 48_000);
        assert_eq!(out, input);
    }

    #[test]
    fn conformer_resamples_across_chunks_without_drift() {
        // 48 kHz stereo from the new mic into a clip that started at
        // 24 kHz mono: half as many samples, one channel.
        let mut c = Conformer::new(24_000, 1);
        let mut total = 0;
        for _ in 0..100 {
            let chunk = vec![0.5f32; 960];
            let out = c.push(&chunk, 2, 48_000);
            assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-6));
            total += out.len();
        }
        // 100 chunks x 480 frames at 48 kHz = 1 s = 24000 samples.
        assert!((total as i64 - 24_000).abs() <= 1, "got {total}");
    }

    #[test]
    fn conformer_upsamples_and_duplicates_channels() {
        let mut c = Conformer::new(48_000, 2);
        let out = c.push(&[0.0, 1.0], 1, 24_000);
        // Positions 0, 0.5, 1 (the last one only once the next chunk is
        // known isn't needed: 1.0 is exactly the last sample).
        assert_eq!(out, vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0]);
    }

    #[test]
    fn status_distinguishes_fallback_from_preferred_and_default() {
        assert_eq!(
            device_status(
                Some(&facts(Some("AIRHUG 28"), "MacBook Pro Microphone", true)),
                Some("AIRHUG 28")
            ),
            DeviceStatus::Fallback {
                wanted: "AIRHUG 28".into(),
                using: "MacBook Pro Microphone".into()
            }
        );
        assert_eq!(
            device_status(
                Some(&facts(Some("AIRHUG 28"), "AIRHUG 28", false)),
                Some("AIRHUG 28")
            ),
            DeviceStatus::Preferred {
                using: "AIRHUG 28".into()
            }
        );
        assert_eq!(
            device_status(
                Some(&facts(Some("AIRHUG 28"), "AIRHUG 28", true)),
                Some("AIRHUG 28")
            ),
            DeviceStatus::Preferred {
                using: "AIRHUG 28".into()
            }
        );
        assert_eq!(
            device_status(Some(&facts(None, "MacBook Pro Microphone", false)), None),
            DeviceStatus::SystemDefault {
                using: "MacBook Pro Microphone".into()
            }
        );
        assert_eq!(
            device_status(None, Some("AIRHUG 28")),
            DeviceStatus::Unavailable {
                wanted: Some("AIRHUG 28".into())
            }
        );
    }
    #[test]
    fn silence_watch_warns_after_two_quiet_seconds_and_clears_on_sound() {
        let t0 = std::time::Instant::now();
        let mut w = SilenceWatch::default();
        assert_eq!(w.observe(0.0, t0), None);
        assert_eq!(
            w.observe(0.0, t0 + std::time::Duration::from_millis(1900)),
            None
        );
        assert_eq!(
            w.observe(0.00001, t0 + std::time::Duration::from_secs(2)),
            Some(true)
        );
        assert_eq!(
            w.observe(0.0, t0 + std::time::Duration::from_secs(3)),
            None,
            "warns only once"
        );
        assert_eq!(
            w.observe(0.01, t0 + std::time::Duration::from_secs(4)),
            Some(false)
        );
        assert_eq!(
            w.observe(0.01, t0 + std::time::Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn silence_watch_ignores_a_normal_quiet_room() {
        let t0 = std::time::Instant::now();
        let mut w = SilenceWatch::default();
        // A real mic's self-noise in a quiet room is about -65 dBFS.
        let room = rms(&[0.0006; 512]);
        for i in 0..100 {
            assert_eq!(
                w.observe(room, t0 + std::time::Duration::from_millis(i * 50)),
                None
            );
        }
    }

    #[test]
    fn dead_air_is_digital_silence_not_a_quiet_room() {
        assert!(is_dead_air(&[0.0; 16000]));
        assert!(is_dead_air(&[]));
        assert!(
            !is_dead_air(&[0.0006; 16000]),
            "quiet room noise is not dead air"
        );
        assert!(!is_dead_air(&[0.1; 16000]));
    }

    #[test]
    fn paused_dictation_records_nothing_and_the_meeting_hears_it() {
        let (meeting_tx, meeting_rx) = mpsc::channel();
        let sinks = Sinks {
            samples: Arc::new(Mutex::new(Vec::new())),
            buffering: Arc::new(AtomicBool::new(true)),
            paused: Arc::new(AtomicBool::new(false)),
            mic_check: Arc::new(AtomicBool::new(false)),
            format: Arc::new(AtomicU64::new(0)),
            tap: Arc::new(Mutex::new(None)),
            prompter: Arc::new(Mutex::new(None)),
            meeting: Arc::new(Mutex::new(Some(meeting_tx))),
            level: Arc::new(AtomicU32::new(0)),
            bands: Arc::new(AtomicU64::new(0)),
            conform: Arc::new(Mutex::new(None)),
        };
        sinks.deliver(&[0.5, -0.5], 1, 16_000);
        assert_eq!(meeting_rx.recv().unwrap().samples, vec![0.0, 0.0]);
        sinks.paused.store(true, Ordering::SeqCst);
        sinks.deliver(&[0.9, -0.9], 1, 16_000);
        assert_eq!(*sinks.samples.lock().unwrap(), vec![0.5, -0.5]);
        assert_eq!(f32::from_bits(sinks.level.load(Ordering::Relaxed)), 0.0);
        assert_eq!(unpack_bands(sinks.bands.load(Ordering::Relaxed)), [0.0; 3]);
        // Paused, so the meeting gets the real audio again.
        assert_eq!(meeting_rx.recv().unwrap().samples, vec![0.9, -0.9]);
        sinks.paused.store(false, Ordering::SeqCst);
        sinks.deliver(&[0.3], 1, 16_000);
        assert_eq!(*sinks.samples.lock().unwrap(), vec![0.5, -0.5, 0.3]);
        assert_eq!(meeting_rx.recv().unwrap().samples, vec![0.0]);
    }

    #[test]
    fn meeting_tap_is_zeroed_while_push_to_talk_dictation_buffers() {
        let (meeting_tx, meeting_rx) = mpsc::channel();
        let sinks = Sinks {
            samples: Arc::new(Mutex::new(Vec::new())),
            buffering: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
            mic_check: Arc::new(AtomicBool::new(false)),
            format: Arc::new(AtomicU64::new(0)),
            tap: Arc::new(Mutex::new(None)),
            prompter: Arc::new(Mutex::new(None)),
            meeting: Arc::new(Mutex::new(Some(meeting_tx))),
            level: Arc::new(AtomicU32::new(0)),
            bands: Arc::new(AtomicU64::new(0)),
            conform: Arc::new(Mutex::new(None)),
        };

        // Normal meeting audio when dictation is idle.
        sinks.deliver(&[0.4, -0.4], 1, 16_000);
        let first = meeting_rx.recv().unwrap();
        assert_eq!(first.samples, vec![0.4, -0.4]);
        assert!(sinks.samples.lock().unwrap().is_empty());

        // Start push-to-talk dictation during the meeting: dictation buffer gets
        // the real audio while the meeting tap gets zeroed samples of the same length.
        sinks.buffering.store(true, Ordering::SeqCst);
        sinks.deliver(&[0.8, -0.8, 0.5], 1, 16_000);
        let during_ptt = meeting_rx.recv().unwrap();
        assert_eq!(during_ptt.samples, vec![0.0, 0.0, 0.0]);
        assert_eq!(*sinks.samples.lock().unwrap(), vec![0.8, -0.8, 0.5]);

        // Stop push-to-talk dictation: meeting tap immediately resumes real audio.
        sinks.buffering.store(false, Ordering::SeqCst);
        sinks.deliver(&[0.25, -0.25], 1, 16_000);
        let after_ptt = meeting_rx.recv().unwrap();
        assert_eq!(after_ptt.samples, vec![0.25, -0.25]);
    }

    #[test]
    fn pack_and_unpack_bands_round_trips_and_clamps() {
        let samples = [0.0, 0.5, 1.0];
        let restored = unpack_bands(pack_bands(samples));
        for (expected, actual) in samples.iter().zip(restored.iter()) {
            assert!(
                (expected - actual).abs() < 1e-4,
                "expected {expected}, got {actual}"
            );
        }

        let varied = [0.123, 0.456, 0.789];
        let restored = unpack_bands(pack_bands(varied));
        for (expected, actual) in varied.iter().zip(restored.iter()) {
            assert!(
                (expected - actual).abs() < 1e-4,
                "expected {expected}, got {actual}"
            );
        }

        let clamped = unpack_bands(pack_bands([-0.5, 0.25, 1.8]));
        assert_eq!(clamped[0], 0.0);
        assert!((clamped[1] - 0.25).abs() < 1e-4);
        assert_eq!(clamped[2], 1.0);
    }

    #[test]
    fn analyze_bands_distinguishes_low_and_high_frequency_sines() {
        let sample_rate = 48_000u32;
        let len = 4_800usize; // 100ms
        let sine = |freq: f32| -> Vec<f32> {
            (0..len)
                .map(|i| {
                    let t = i as f32 / sample_rate as f32;
                    0.5 * (2.0 * std::f32::consts::PI * freq * t).sin()
                })
                .collect()
        };

        assert_eq!(analyze_bands(&[], 1, sample_rate), [0.0; 3]);
        assert_eq!(analyze_bands(&[0.0; 512], 1, sample_rate), [0.0; 3]);
        assert_eq!(analyze_bands(&[0.5; 512], 1, 0), [0.0; 3]);

        let low_bands = analyze_bands(&sine(120.0), 1, sample_rate);
        assert!(
            low_bands[0] > low_bands[1] && low_bands[0] > low_bands[2],
            "120Hz sine should dominate low band: {low_bands:?}"
        );

        let high_bands = analyze_bands(&sine(5_000.0), 1, sample_rate);
        assert!(
            high_bands[2] > high_bands[1] && high_bands[2] > high_bands[0],
            "5000Hz sine should dominate high band: {high_bands:?}"
        );

        // Interleaved 2-ch USB interface with XLR mic on Ch1 and silence on Ch2:
        // must downmix frames to mono so a 120Hz bass tone doesn't leak into high band.
        let mono_low = sine(120.0);
        let mut stereo_ch1_only = Vec::with_capacity(mono_low.len() * 2);
        for s in mono_low {
            stereo_ch1_only.push(s);
            stereo_ch1_only.push(0.0);
        }
        let stereo_bands = analyze_bands(&stereo_ch1_only, 2, sample_rate);
        assert!(
            stereo_bands[0] > stereo_bands[1] && stereo_bands[0] > stereo_bands[2],
            "stereo Ch1-only 120Hz sine should still dominate low band: {stereo_bands:?}"
        );

        // Non-finite samples must not poison RMS, meter_level, or band filters.
        assert_eq!(rms(&[f32::NAN, f32::INFINITY, 0.0]), 0.0);
        assert_eq!(meter_level(f32::NAN), 0.0);
        assert_eq!(meter_level(f32::INFINITY), 0.0);
        let nan_bands = analyze_bands(&[f32::NAN; 128], 1, sample_rate);
        assert_eq!(nan_bands, [0.0; 3]);
    }

    #[test]
    fn write_wav_recovers_from_missing_or_invalid_dir() {
        // Point preferred_dir at a path nested under a regular file so
        // `create_dir_all` fails — on unix `write_wav_in` must fall back to `/tmp`.
        let blocker = std::env::temp_dir().join(format!(
            "mouthpiece-wav-test-blocker-{}",
            std::process::id()
        ));
        std::fs::write(&blocker, b"not a dir").unwrap();
        let invalid_dir = blocker.join("missing-subdir");

        let wav1 = write_wav_in(&invalid_dir, &[0.0, 0.25, -0.25], 16_000, 1)
            .expect("should fall back to /tmp when preferred_dir cannot be created");
        let wav2 = write_wav_in(&invalid_dir, &[0.0, 0.25, -0.25], 16_000, 1)
            .expect("concurrent / same-ms wav writes must get unique filenames");
        assert!(wav1.exists(), "wav1 should exist at {}", wav1.display());
        assert!(wav2.exists(), "wav2 should exist at {}", wav2.display());
        assert_ne!(wav1, wav2, "back-to-back WAV files must not collide");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&wav1).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "temp WAV should be owner-only (0600)");
        }

        let _ = std::fs::remove_file(&wav1);
        let _ = std::fs::remove_file(&wav2);
        let _ = std::fs::remove_file(&blocker);
    }
}
