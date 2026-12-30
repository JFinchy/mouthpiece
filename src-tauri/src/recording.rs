use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

use crate::app_detect::AppInfo;
use crate::audio::AudioHandle;
use crate::capture::{CaptureController, Request, Transition, Trigger};
use crate::modes;
use crate::pipeline;
use crate::stop_guard::{run_guarded, AppEffects, Rescue};
use crate::stt::WhisperEngine;

pub struct RecordingState {
    pub audio: AudioHandle,
    pub whisper: WhisperEngine,
    /// Owns "what is the mic being used for" — dictation, enrollment, or
    /// nothing. See `capture.rs`.
    pub capture: CaptureController,
    /// Held across a state transition *and* its audio start/stop command,
    /// so two threads requesting at once can't reach the audio thread in
    /// the opposite order of their transitions (a Stop landing before the
    /// Start it was meant to end would leave the stream running).
    pub capture_op: Mutex<()>,
    /// Whatever app was frontmost when the current/last recording started —
    /// used to pick a formatting mode, and doubles as "last app you were
    /// in" for the Settings quick-add UI (capturing frontmost app right
    /// before Settings opens doesn't work: opening Settings requires
    /// clicking a button in the widget, so the widget is always already
    /// frontmost by that point).
    pub active_app: Mutex<Option<AppInfo>>,
    /// One-shot override for the *next* dictation's mode, set from the
    /// widget's quick-actions flyout (see WidgetView.tsx) as a mode name —
    /// resolved via `modes::settings_for_name` at consume time, so the
    /// override carries the whole mode's settings (behavior, stt_model,
    /// llm_refinement), not just a raw behavior. Takes priority over
    /// whatever `modes::resolve_settings` would otherwise pick for the
    /// frontmost app, and is consumed (cleared) the moment a dictation uses
    /// it, so it never silently applies to a second one.
    pub mode_override: Mutex<Option<String>>,
    /// "Paste as-is" for the current dictation (widget click or the skip
    /// shortcut): skip LLM refinement, or stop it if it's running. Reset
    /// when a new dictation starts.
    pub skip_refine: std::sync::atomic::AtomicBool,
    /// What the last real paste looked like, for "scratch that" (see
    /// `undo.rs`). Length and app only, never the text.
    pub last_paste: Mutex<Option<crate::undo::LastPaste>>,
    /// Background chunk transcription for the recording in progress (see
    /// `live.rs`); taken by the stop that ends it.
    pub live: Mutex<Option<crate::live::LiveSession>>,
}

pub fn toggle_recording(app: &AppHandle, trigger: Trigger) {
    request_dictation(app, Request::ToggleDictation(trigger));
}

/// The one entry point for starting/stopping dictation from any trigger.
pub fn request_dictation(app: &AppHandle, request: Request) {
    request_dictation_started(app, request);
}

/// Like `request_dictation`, and says whether this request is the one that
/// started a dictation (not one the user started a moment earlier).
pub fn request_dictation_started(app: &AppHandle, request: Request) -> bool {
    request_dictation_session(app, request).is_some()
}

/// The session of the dictation this request started, if it started one.
pub fn request_dictation_session(app: &AppHandle, request: Request) -> Option<u64> {
    let state = app.state::<RecordingState>();
    let _op = state.capture_op.lock().unwrap();
    let transition = state.capture.request(request);
    let started = match transition {
        Transition::StartedDictation { session } => Some(session),
        _ => None,
    };
    match transition {
        Transition::StartedDictation { session } => start_dictation(app, &state, session),
        Transition::StoppedDictation { .. } => stop_dictation(app, &state),
        Transition::DiscardedDictation { .. } => discard_dictation(app, &state),
        Transition::StartedEnrollment { .. }
        | Transition::StoppedEnrollment { .. }
        | Transition::StartedMeeting { .. }
        | Transition::StoppedMeeting { .. } => {}
        // Push-to-talk works during a meeting, so a rejection here is only a
        // stale stop/discard (e.g. a key-up after Esc already discarded):
        // nothing to tell the user.
        Transition::Rejected(_) => {}
    }
    started
}

/// How long the mic keeps listening after you stop. People release the key
/// (or press it again) as the last word is still leaving their mouth; its
/// final syllable used to be cut off. Before the stop sound, which would
/// otherwise be recorded.
const STOP_GRACE: std::time::Duration = std::time::Duration::from_millis(200);

fn stop_dictation(app: &AppHandle, state: &RecordingState) {
    let stopped_at = std::time::Instant::now();
    std::thread::sleep(STOP_GRACE);
    // Esc only means something while recording; give it back now.
    crate::discard::release_escape(app);
    crate::refresh_tray_indicator(app);
    let live = state.live.lock().unwrap().take();
    // Taken even if stopping fails, so it can't leak into the next recording.
    let reply = app
        .state::<crate::agents::AgentState>()
        .take_pending_reply();
    let capture = app.state::<crate::cli_server::CliState>().take_pending();
    let stopped = state.audio.stop();
    // A dictation for an agent isn't compared; the other apps still stop.
    let for_agent = reply.is_some() || capture.is_some();
    crate::compare::on_stop(app, stopped.as_ref().ok().map(|p| p.as_path()), for_agent);
    match stopped {
        Ok(path) => {
            // Before `recording-stopped`, so the widget's progress bar starts
            // out the right shape: no LLM half when the mode never uses one.
            let may_refine = resolve_mode(app, false, reply.as_ref())
                .settings
                .may_use_llm();
            let _ = app.emit("refine-expected", may_refine);
            let _ = app.emit("recording-stopped", path.to_string_lossy().to_string());
            crate::sounds::play(app, crate::sounds::Cue::Stop);
            let app = app.clone();
            std::thread::spawn(move || {
                crate::discard::set_processing(&app, true);
                let audio_secs = crate::stt::wav_duration_ms(&path).map(|ms| ms / 1000);
                crate::applog!(
                    "stop: recording {}s, live chunking {}",
                    audio_secs.map_or_else(|| "?".to_string(), |s| s.to_string()),
                    if live.is_some() { "on" } else { "off" }
                );
                let rescue = Rescue::default();
                run_guarded(&AppEffects(&app), &rescue, audio_secs, || {
                    transcribe_and_paste(&app, &path, stopped_at, live, reply, capture, &rescue);
                });
                crate::compare::release(&app);
                crate::discard::set_processing(&app, false);
                // Raw voice recordings shouldn't accumulate in /tmp; history
                // keeps the transcript, not the audio.
                if let Err(err) = std::fs::remove_file(&path) {
                    crate::applog!("recording: could not delete {}: {err}", path.display());
                }
            });
        }
        Err(err) => {
            crate::applog!("recording: stop failed: {err}");
            let _ = app.emit("recording-error", err);
        }
    }
}

/// Delete (Esc on a paused recording, or the widget's Delete): stop
/// without transcribing and throw the audio away (see `discard.rs`).
fn discard_dictation(app: &AppHandle, state: &RecordingState) {
    crate::refresh_tray_indicator(app);
    // Dropping the live session stops its background transcription.
    drop(state.live.lock().unwrap().take());
    // Taken so a pending agent reply can't leak into the next recording.
    let _ = app
        .state::<crate::agents::AgentState>()
        .take_pending_reply();
    // Dropped: a `mouthpiece listen` caller hears there's no answer.
    drop(app.state::<crate::cli_server::CliState>().take_pending());
    crate::discard::release_escape(app);
    crate::compare::on_stop(app, None, true);
    match state.audio.stop() {
        Ok(path) => {
            crate::applog!("recording: deleted");
            crate::sounds::play(app, crate::sounds::Cue::Stop);
            let empty = app
                .state::<crate::discard::DiscardState>()
                .take_closing_empty();
            let why = if empty { "empty" } else { "recording" };
            let _ = app.emit("dictation-discarded", why);
            if let Err(err) = std::fs::remove_file(&path) {
                crate::applog!("recording: could not delete {}: {err}", path.display());
            }
        }
        Err(err) => {
            let _ = app.emit("recording-error", err);
        }
    }
}

/// Payload of `mic-switched`: a mic sent nothing mid-recording and another
/// took over.
#[derive(Clone, serde::Serialize)]
struct MicSwitched {
    from: String,
    to: String,
}

/// 3-band spectral energy (`[low, mid, high]` in `0.0..=1.0`), emitted on
/// `"audio-bands"` alongside `"audio-level"` for spectral waveform renderers.
#[derive(Clone, Copy, serde::Serialize)]
pub struct AudioBands {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

impl AudioBands {
    pub const ZERO: Self = Self {
        low: 0.0,
        mid: 0.0,
        high: 0.0,
    };

    pub fn from_array([low, mid, high]: [f32; 3]) -> Self {
        Self { low, mid, high }
    }
}

pub(crate) fn current_mic_name(state: &RecordingState) -> String {
    use crate::audio::DeviceStatus::*;
    match state.audio.device_status() {
        Some(Preferred { using } | Fallback { using, .. } | SystemDefault { using }) => using,
        Some(Unavailable { .. }) | None => "your microphone".to_string(),
    }
}

fn start_dictation(app: &AppHandle, state: &RecordingState, session: u64) {
    state
        .skip_refine
        .store(false, std::sync::atomic::Ordering::Relaxed);
    crate::discard::grab_escape(app);
    crate::refresh_tray_indicator(app);
    state.audio.start();

    let cfg = crate::config::load(app);
    crate::compare::on_start(app, &cfg);
    *state.live.lock().unwrap() = cfg
        .live_transcribe_enabled
        .then(|| crate::live::LiveSession::start(app));
    for model in crate::llm::models_in_use(&cfg) {
        crate::llm::prewarm(&model);
    }

    // Live level meter: polls the audio thread's current RMS level (see
    // `audio::AudioHandle::current_level`) at 20fps rather than per audio
    // callback, which fires far more often than any redraw needs. Bound to
    // this session id, so it exits when *this* recording ends even if a
    // new one has already started.
    let level_app = app.clone();
    std::thread::spawn(move || {
        let state = level_app.state::<RecordingState>();
        let mut silence = crate::audio::SilenceWatch::default();
        let mut switched = false;
        while state.capture.is_session_active(session) {
            if state.audio.is_paused() {
                // Paused on purpose: silence here isn't a mic problem.
                let _ = level_app.emit("audio-level", 0.0f32);
                let _ = level_app.emit("audio-bands", AudioBands::ZERO);
                silence = crate::audio::SilenceWatch::default();
                std::thread::sleep(std::time::Duration::from_millis(50));
                continue;
            }
            let level = state.audio.current_level();
            let _ = level_app.emit("audio-level", crate::audio::meter_level(level));
            let _ = level_app.emit(
                "audio-bands",
                AudioBands::from_array(state.audio.current_bands()),
            );
            match silence.observe(level, std::time::Instant::now()) {
                Some(true) => {
                    let mic = current_mic_name(&state);
                    let access = crate::mic_permission::status();
                    crate::applog!(
                        "audio: no signal from {mic} for 2s while recording (mic access {access:?})"
                    );
                    // A mic you didn't pick (a stand-in for a missing one,
                    // or whatever macOS defaults to) that sends nothing at
                    // all is swapped for another once per recording. What
                    // it recorded is silence, so nothing is lost.
                    let picked = matches!(
                        state.audio.device_status(),
                        Some(crate::audio::DeviceStatus::Preferred { .. })
                    );
                    let can_switch = !switched
                        && !picked
                        && access == crate::mic_permission::MicAccess::Authorized;
                    if let Some(now_on) = can_switch.then(|| state.audio.switch_now(None)).flatten()
                    {
                        switched = true;
                        silence = crate::audio::SilenceWatch::default();
                        let _ = level_app.emit(
                            "mic-switched",
                            MicSwitched {
                                from: mic,
                                to: now_on,
                            },
                        );
                        continue;
                    }
                    let message = crate::mic_permission::silence_explanation(access)
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            format!("No sound from {mic}. Is it muted? Switch mics to keep going.")
                        });
                    let _ = level_app.emit("mic-silent", message);
                }
                Some(false) => {
                    crate::applog!("audio: signal resumed");
                    let _ = level_app.emit("mic-silent-cleared", ());
                }
                None => {}
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });

    // Capture which app the user was in *before* showing our own widget —
    // otherwise NSWorkspace reports Mouthpiece itself as frontmost. Both
    // steps run in one main-thread closure (NSWorkspace requires the main
    // thread) so the ordering is guaranteed.
    let main_thread_app = app.clone();
    let _ = app.run_on_main_thread(move || {
        let info = crate::app_detect::frontmost_app_info();
        crate::applog!(
            "modes: frontmost app at recording start = {:?}",
            info.as_ref().map(|i| (&i.bundle_id, &i.name))
        );
        let state = main_thread_app.state::<RecordingState>();
        // Names from the project open in a frontmost terminal or editor are
        // looked up in the background so they're ready for the transcript.
        crate::project::begin(
            &main_thread_app,
            info.as_ref().map(|i| i.bundle_id.clone()),
            crate::app_detect::frontmost_pid(),
        );
        *state.active_app.lock().unwrap() = info;

        crate::widget::show(&main_thread_app);
    });

    let _ = app.emit("dictation-started", ());
    let _ = app.emit("recording-started", ());
    crate::sounds::play(app, crate::sounds::Cue::Start);
}

/// The mode a dictation resolves to, and the speech model it implies.
pub(crate) struct ResolvedMode {
    pub cfg: crate::config::AppConfig,
    pub settings: modes::ResolvedSettings,
    pub app_name: Option<String>,
    /// The mode's `stt_model` override (id + path), if it has one that's
    /// installed.
    pub model: Option<(String, std::path::PathBuf)>,
}

/// Mode (and its stt_model override, if any) has to be resolved *before*
/// transcribing — which model to transcribe with depends on it. Casing-
/// command detection still happens after, on the resulting text, since
/// that's orthogonal to which model produced it. `consume_override` takes
/// the one-shot next-dictation override; chunks transcribed mid-recording
/// only peek at it, so the dictation's final resolution still sees it.
/// A reply to a waiting coding agent is formatted for talking to the
/// agent, not for the app that was in front when recording started, and
/// is credited to the agent's app.
pub(crate) fn resolve_mode(
    app: &AppHandle,
    consume_override: bool,
    reply: Option<&crate::agents::WaitingAgent>,
) -> ResolvedMode {
    let state = app.state::<RecordingState>();
    let active_app = state.active_app.lock().unwrap().clone();
    let (bundle_id, app_name) = match &reply {
        Some(agent) => (None, agent.app_name.clone()),
        None => (
            active_app.as_ref().map(|info| info.bundle_id.clone()),
            active_app.map(|info| info.name),
        ),
    };

    let mut cfg = crate::config::load(app);
    if reply.is_some() {
        // "Send it" / "press enter" ends a reply with Enter without the user
        // having turned the global voice command on.
        cfg.press_enter_enabled = true;
    }
    let mut settings = modes::resolve_settings(bundle_id.as_deref(), &cfg.modes);
    let override_name = if consume_override {
        state.mode_override.lock().unwrap().take()
    } else {
        state.mode_override.lock().unwrap().clone()
    };
    if let Some(override_name) = override_name {
        match modes::settings_for_name(&override_name, &cfg.modes) {
            Some(override_settings) => {
                if consume_override {
                    crate::applog!(
                        "modes: next-dictation override {override_name:?} applied over resolved {:?}",
                        settings.mode
                    );
                }
                settings = override_settings;
            }
            None => {
                if consume_override {
                    crate::applog!(
                        "modes: next-dictation override {override_name:?} no longer exists, ignoring"
                    );
                }
            }
        }
    }
    let model = settings
        .stt_model
        .as_ref()
        .and_then(|id| crate::models::resolve_model_path(app, id).map(|path| (id.clone(), path)));
    if consume_override {
        crate::applog!(
            "modes: bundle_id={bundle_id:?} modes={} resolved_mode={:?} stt_model_override={:?} (resolved={})",
            cfg.modes.len(),
            settings.mode,
            settings.stt_model,
            model.is_some(),
        );
    }
    ResolvedMode {
        cfg,
        settings,
        app_name,
        model,
    }
}

fn transcribe_and_paste(
    app: &AppHandle,
    wav_path: &std::path::Path,
    stopped_at: std::time::Instant,
    live: Option<crate::live::LiveSession>,
    reply: Option<crate::agents::WaitingAgent>,
    capture: Option<crate::cli_server::Capture>,
    rescue: &Rescue,
) {
    let state = app.state::<RecordingState>();

    let ResolvedMode {
        cfg,
        settings,
        app_name,
        model: model_override,
        ..
    } = resolve_mode(app, true, reply.as_ref());

    // Read once, up front, from the wav header (not the decoded/resampled
    // samples above) — feeds the words-per-minute stat in Insights.
    let duration_ms = crate::stt::wav_duration_ms(wav_path);

    let stt_started = std::time::Instant::now();
    let samples = crate::stt::load_samples_16k_mono(wav_path);
    let transcribed = match samples {
        Ok(samples) if crate::audio::is_dead_air(&samples) => {
            let mic = current_mic_name(&state);
            let access = crate::mic_permission::status();
            crate::applog!(
                "audio: recording from {mic} was silent (no signal at all, mic access {access:?}), \
                 skipping transcription"
            );
            let message = crate::mic_permission::silence_explanation(access)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    format!(
                        "{mic} sent no audio. Switch mics, or check it isn't muted in \
                         System Settings > Sound."
                    )
                });
            if access == crate::mic_permission::MicAccess::Authorized {
                let _ = app.emit("mic-dead", ());
            }
            let _ = app.emit("transcript-error", message);
            crate::sounds::play(app, crate::sounds::Cue::Error);
            return;
        }
        Ok(samples) => {
            let outcome = live.and_then(|session| session.finish(samples.clone()));
            let plan = crate::live::plan_stop(samples.len(), outcome.as_ref());
            crate::applog!(
                "stop: {:.1}s of audio, {} live chunks, tail={}, plan={}",
                samples.len() as f32 / crate::stt::WHISPER_SAMPLE_RATE as f32,
                outcome.as_ref().map_or(0, |o| o.texts.len()),
                outcome.as_ref().is_some_and(|o| o.tail.is_some()),
                match &plan {
                    crate::live::StopPlan::Chunked => "chunked".to_string(),
                    crate::live::StopPlan::WholeBuffer(why) => format!("whole buffer ({why})"),
                }
            );
            match plan {
                crate::live::StopPlan::Chunked => {
                    let outcome = outcome.expect("a chunked plan has an outcome");
                    transcribe_tail(app, &state, outcome, model_override.clone(), stopped_at)
                        .or_else(|reason| {
                            crate::applog!("live: {reason}, transcribing the whole recording");
                            transcribe_whole(app, &state, samples, model_override)
                        })
                }
                crate::live::StopPlan::WholeBuffer(reason) => {
                    if outcome.is_some() {
                        crate::applog!("live: transcribing the whole recording ({reason})");
                    }
                    transcribe_whole(app, &state, samples, model_override)
                }
            }
        }
        Err(err) => {
            crate::applog!("stop: could not read the recording: {err}");
            Err(err)
        }
    };

    let stt_ms = Some(stt_started.elapsed().as_millis() as u64);

    match transcribed {
        Ok(text) if !text.is_empty() => {
            // Raw model output, logged before any pipeline pass touches it
            // (punctuation/backtrack/trigger-stripping/mode/LLM all mutate
            // `text` below) — the only place to see what Whisper actually
            // heard, needed to tell a real STT mis-transcription apart from
            // a bug in one of those passes when a voice command misfires.
            crate::applog!("whisper: raw transcript={}", crate::logging::said(&text));
            crate::compare::note_raw(app, &text);
            // Recoverable from here on, whatever happens to the rest.
            rescue.record_raw(&crate::stop_guard::AppEffects(app), &text);

            let text = crate::stt::strip_non_speech(&text);
            if text.is_empty() {
                crate::applog!(
                    "whisper: transcript was only non-speech annotations, nothing to paste"
                );
                // Nothing to rescue: it was never speech.
                let _ = app.emit("transcript-error", "no speech detected".to_string());
                crate::sounds::play(app, crate::sounds::Cue::Error);
                return;
            }

            // "To esc pause, rerun the tests" goes to that agent, from a
            // plain dictation or a reply meant for another agent.
            let addressed = if cfg.agent_addressing_enabled && capture.is_none() {
                app.state::<crate::agents::AgentState>().address(&text)
            } else {
                None
            };
            let (text, reply, readdressed) = match addressed {
                Some((agent, rest)) => {
                    crate::applog!(
                        "agents: dictation addressed to {} ({})",
                        agent.folder,
                        agent.agent
                    );
                    let mode = resolve_mode(app, false, Some(&agent));
                    (rest, Some(agent), Some(mode))
                }
                None => (text, reply, None),
            };
            let (cfg, settings, app_name) = match readdressed {
                Some(mode) => (mode.cfg, mode.settings, mode.app_name),
                None => (cfg, settings, app_name),
            };
            let text = if reply.is_some() {
                crate::agents::normalize_reply(&text)
            } else {
                text
            };
            let agent_app = reply.is_some()
                || capture.is_some()
                || state
                    .active_app
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|info| crate::project::is_terminal_or_editor(&info.bundle_id));
            process_transcript(
                app,
                text,
                TranscriptContext {
                    cfg: &cfg,
                    settings: &settings,
                    app_name,
                    duration_ms,
                    paste_guard: None,
                    stopped_at: Some(stopped_at),
                    stt_ms,
                    project: crate::project::current(),
                    reply_target: reply,
                    capture,
                    agent_app,
                    rescue: Some(rescue),
                },
            );
            crate::applog!(
                "stop: done, {}ms after stop",
                stopped_at.elapsed().as_millis()
            );
        }
        Ok(_) => {
            crate::applog!("stop: speech-to-text returned an empty transcript");
            let _ = app.emit("transcript-error", "no speech detected".to_string());
            crate::sounds::play(app, crate::sounds::Cue::Error);
        }
        Err(err) => {
            crate::applog!("stop: speech-to-text failed: {err}");
            let _ = app.emit("transcript-error", err);
            crate::sounds::play(app, crate::sounds::Cue::Error);
        }
    }
}

/// The original path: Isolated Voice, then Whisper over the whole recording,
/// with progress for the full length.
fn transcribe_whole(
    app: &AppHandle,
    state: &RecordingState,
    samples: Vec<f32>,
    model_override: Option<(String, std::path::PathBuf)>,
) -> Result<String, String> {
    let samples = crate::isolate::apply(app, samples);
    let progress_app = app.clone();
    let result =
        state
            .whisper
            .transcribe_samples_with_progress(&samples, model_override, &move |percent| {
                let _ = progress_app.emit("transcribe-progress", percent);
            });
    if result.is_ok() {
        let _ = app.emit("transcribe-progress", 100u8);
    }
    result
}

/// Finishes a dictation whose earlier chunks were transcribed while it was
/// being spoken: only the speech after the last cut is left, and progress
/// covers just that. `Err` carries why the caller should fall back to the
/// whole recording.
fn transcribe_tail(
    app: &AppHandle,
    state: &RecordingState,
    outcome: crate::live::LiveOutcome,
    model_override: Option<(String, std::path::PathBuf)>,
    stopped_at: std::time::Instant,
) -> Result<String, String> {
    let tail_started = std::time::Instant::now();
    let chunks = outcome.texts.len();
    let mut parts = outcome.texts.clone();
    if let Some(tail) = outcome.tail.as_ref() {
        let tail_s = tail.len() as f32 / crate::stt::WHISPER_SAMPLE_RATE as f32;
        let tail = crate::isolate::apply(app, tail.clone());
        let progress_app = app.clone();
        let text = state
            .whisper
            .transcribe_samples_in_context(
                &tail,
                model_override,
                &crate::live::join_texts(&parts),
                &move |percent| {
                    let _ = progress_app.emit("transcribe-progress", percent);
                },
            )
            .map_err(|err| format!("tail of {tail_s:.1}s failed ({err})"))?;
        parts.push(crate::stt::strip_non_speech(&text));
    }
    let joined = crate::live::join_texts(&parts);
    if joined.is_empty() {
        return Err("chunks and tail were empty".to_string());
    }
    let _ = app.emit("transcribe-progress", 100u8);
    crate::applog!(
        "live: chunks={chunks} tail={} audio={:.1}s transcribed={:.1}s skipped_silence={:.1}s drain_ms={} tail_ms={} stop_to_text_ms={}",
        outcome.tail.is_some(),
        outcome.total_samples as f32 / crate::stt::WHISPER_SAMPLE_RATE as f32,
        outcome.kept_samples as f32 / crate::stt::WHISPER_SAMPLE_RATE as f32,
        outcome.skipped_seconds(),
        outcome.drain_ms,
        tail_started.elapsed().as_millis(),
        stopped_at.elapsed().as_millis(),
    );
    Ok(joined)
}

/// Everything a transcript needs besides its text to be formatted and
/// delivered — shared by push-to-talk dictation and ambient listening.
pub(crate) struct TranscriptContext<'a> {
    pub cfg: &'a crate::config::AppConfig,
    pub settings: &'a modes::ResolvedSettings,
    pub app_name: Option<String>,
    pub duration_ms: Option<u64>,
    /// Bundle id that must still be frontmost at delivery time for the text
    /// to be pasted (ambient only); `None` pastes unconditionally.
    pub paste_guard: Option<String>,
    /// When the user stopped recording, for end-to-end latency. `None` for
    /// ambient dictation, which has no explicit stop.
    pub stopped_at: Option<std::time::Instant>,
    /// How long Whisper (plus voice isolation) took.
    pub stt_ms: Option<u64>,
    /// Names from the project being dictated into, if one was found.
    pub project: Option<std::sync::Arc<crate::project::Project>>,
    /// A waiting coding agent this dictation is a reply to: delivered by
    /// hopping to its window instead of pasting where focus is.
    pub reply_target: Option<crate::agents::WaitingAgent>,
    /// A `mouthpiece listen` caller (an agent asking a question) waiting for
    /// this text: sent there instead of pasted.
    pub capture: Option<crate::cli_server::Capture>,
    /// The text goes to a terminal or editor (or an agent), where "attach
    /// the diff" and "look at this" are commands rather than prose.
    pub agent_app: bool,
    /// Safety net for the raw transcript (see `stop_guard.rs`): a failed
    /// delivery copies it to the clipboard, and the early History entry is
    /// replaced by the final one. `None` where there is no raw stage
    /// (ambient dictation).
    pub rescue: Option<&'a Rescue>,
}

fn ms_or_dash(ms: Option<u64>) -> String {
    ms.map_or_else(|| "-".to_string(), |ms| format!("{ms}ms"))
}

/// Runs a cleaned transcript through the formatting pipeline (lists,
/// punctuation, backtrack, voice commands, snippets, casing, boilerplate,
/// mode formatting, LLM refinement) and delivers it.
pub(crate) fn process_transcript(app: &AppHandle, text: String, mut ctx: TranscriptContext) {
    let TranscriptContext {
        cfg,
        settings,
        app_name,
        duration_ms,
        ..
    } = &ctx;
    let (cfg, settings, app_name, duration_ms) = (*cfg, *settings, app_name.clone(), *duration_ms);
    let pipeline::Formatted {
        text: formatted,
        mode_label,
        press_enter: should_press_enter,
        append_clipboard: should_append_clipboard,
        attach_error: should_attach_error,
        attachments,
        undo_last,
        paste_edit,
        features_used,
        spoken_words,
        llm_ms,
        unrefined,
    } = pipeline::format_in_project(
        text,
        cfg,
        settings,
        ctx.project.as_deref(),
        ctx.agent_app,
        &pipeline::OllamaRefiner {
            on_progress: &|percent| {
                let _ = app.emit("refine-progress", percent);
            },
            cancel: &app.state::<RecordingState>().skip_refine,
        },
        &mut |model| {
            let _ = app.emit("refining-started", model.to_string());
        },
    );

    if undo_last {
        crate::applog!("stop: \"scratch that\" command, nothing to deliver");
        if ctx.capture.take().is_some() {
            // Answering an agent's question: "scratch that" withdraws the
            // answer. Undoing would hit whatever app is in front.
            crate::applog!("cli: answer withdrawn by \"scratch that\"");
            let _ = app.emit("transcript-copied", "Answer cancelled".to_string());
        } else if ctx.reply_target.is_some() {
            // In a reply, "scratch that" cancels the reply. Undoing would
            // hit whatever app is in front, which isn't the agent's.
            crate::applog!("agents: reply cancelled by \"scratch that\"");
            let _ = app.emit("transcript-copied", "Reply cancelled".to_string());
        } else {
            undo_last_paste(app);
        }
        return;
    }
    if let Some(edit) = paste_edit {
        crate::applog!("stop: edit-last-paste command, nothing new to deliver");
        if ctx.capture.take().is_some() || ctx.reply_target.is_some() {
            // Not pasted here, so there's nothing in front of us to edit.
            let _ = app.emit("transcript-copied", "Nothing to fix here".to_string());
        } else {
            edit_last_paste(app, &edit);
        }
        return;
    }

    // "Attach the error": the error block goes in after the dictated text,
    // fenced, and isn't run through mode formatting or the LLM either.
    // Read before the paste below replaces the clipboard.
    let mut note: Option<&'static str> = None;
    let formatted = if should_attach_error {
        match find_error_block(app) {
            Some(block) => crate::error_context::attach(&formatted, &block),
            None => {
                note = Some("No error found to attach");
                formatted
            }
        }
    } else {
        formatted
    };

    // "Attach the selection / the diff", "look at this": read now, before
    // pasting moves anything, and appended in the order they were said.
    let formatted = if attachments.is_empty() {
        formatted
    } else {
        let (text, attach_note) = append_attachments(app, formatted, &attachments, &ctx);
        if attach_note.is_some() {
            note = attach_note;
        }
        text
    };

    // Applied uniformly after whichever branch above resolved
    // `formatted` — clipboard content is appended raw, not run
    // through mode formatting or LLM refinement, the same way a
    // snippet body would be. A trigger with nothing on the
    // clipboard (or a non-text clipboard) leaves `formatted`
    // unchanged rather than pasting a Rust error string.
    let (formatted, unrefined) = if should_append_clipboard {
        match crate::clipboard::read_clipboard_text() {
            Some(clip) => (
                crate::clipboard::append(&formatted, &clip),
                unrefined.map(|u| crate::clipboard::append(&u, &clip)),
            ),
            None => {
                crate::applog!("clipboard: append triggered but clipboard was empty or unreadable");
                (formatted, unrefined)
            }
        }
    } else {
        (formatted, unrefined)
    };

    // An answer to an agent's question goes back to it, not to the cursor.
    if let Some(capture) = ctx.capture.take() {
        let delivered = !formatted.is_empty() && capture.tx.send(formatted.clone()).is_ok();
        if delivered {
            save_final_entry(
                app,
                ctx.rescue,
                crate::history::NewEntry {
                    text: formatted.clone(),
                    app_name: Some("Agent question".to_string()),
                    mode: Some(mode_label),
                    duration_ms,
                    features_used,
                    spoken_words,
                    latency_ms: ctx.stopped_at.map(|t| t.elapsed().as_millis() as u64),
                    original_text: unrefined,
                },
            );
            crate::sounds::play(app, crate::sounds::Cue::Done);
            let _ = app.emit(
                "transcript-copied",
                "Sent to the agent that asked".to_string(),
            );
        } else {
            crate::applog!("stop: the agent stopped waiting for the answer");
            let message = "The agent stopped waiting for an answer.";
            let message = match ctx.rescue {
                Some(rescue) => rescue.fail(&AppEffects(app), message, false),
                None => message.to_string(),
            };
            let _ = app.emit("transcript-error", message);
            crate::sounds::play(app, crate::sounds::Cue::Error);
        }
        return;
    }

    // Compare mode: the text is saved next to Superwhisper's and Wispr
    // Flow's, and pasted as usual. Only if their pasting couldn't be
    // blocked is ours held back.
    if !formatted.is_empty()
        && crate::compare::claim(
            app,
            crate::compare::Ours {
                text: formatted.clone(),
                mode: mode_label.clone(),
                latency_ms: ctx.stopped_at.map(|t| t.elapsed().as_millis() as u64),
            },
        )
    {
        crate::applog!("stop: saved for comparison instead of pasting");
        crate::sounds::play(app, crate::sounds::Cue::Done);
        let _ = app.emit(
            "transcript-copied",
            "Saved for comparison, not pasted".to_string(),
        );
        return;
    }

    // A fully-consumed "press enter"-only utterance formats down
    // to an empty string — nothing to paste/copy in that case
    // (would otherwise silently overwrite the clipboard with
    // nothing), but Enter still needs to fire below.
    // Ambient dictation passes the app that was frontmost when the speech
    // arrived; if focus moved during transcription, pasting would type into
    // whatever took focus, so the text goes to the clipboard instead.
    let focus_moved = ctx.paste_guard.as_deref().is_some_and(|expected| {
        let now = crate::app_detect::frontmost_bundle_id_blocking(app);
        if now.as_deref() != Some(expected) {
            crate::applog!("paste guard: frontmost changed from {expected:?} to {now:?}, copying instead of pasting");
            true
        } else {
            false
        }
    });
    // The paste was cancelled while this was being prepared: copy the text
    // instead, so the words aren't lost.
    if app
        .state::<crate::discard::DiscardState>()
        .cancel_requested()
    {
        crate::applog!("stop: paste cancelled, copying instead");
        let notice = match crate::paste::copy_text(&formatted) {
            Ok(()) if !formatted.is_empty() => "Paste cancelled · copied to clipboard",
            Err(err) if !formatted.is_empty() => {
                crate::applog!("stop: copy after cancelled paste failed: {err}");
                let message = match ctx.rescue {
                    Some(rescue) => rescue.fail(&AppEffects(app), "Paste cancelled.", false),
                    None => format!("Paste cancelled. {err}"),
                };
                let _ = app.emit("transcript-error", message);
                return;
            }
            _ => "Paste cancelled",
        };
        let _ = app.emit("transcript-copied", notice.to_string());
        return;
    }

    // A reply goes to the waiting agent's window (or the clipboard if that
    // can't be reached safely); Enter, if asked for, is pressed over there.
    let reply = ctx.reply_target.as_ref().map(|target| {
        crate::agents::deliver_reply(app, target, &formatted, should_press_enter, cfg.copy_only)
    });
    // Without Accessibility the paste can't happen: copy instead, so the
    // words aren't lost, and the widget offers to fix it.
    let needs_access = !cfg.copy_only
        && reply.is_none()
        && !formatted.is_empty()
        && !crate::paste::accessibility_trusted();
    if needs_access {
        crate::applog!("paste: no Accessibility permission, copied instead");
    }
    let copy_only =
        cfg.copy_only || focus_moved || needs_access || reply.as_ref().is_some_and(|r| r.copied);
    let deliver_started = std::time::Instant::now();
    let deliver = if let Some(reply) = &reply {
        reply.result.clone()
    } else if formatted.is_empty() {
        Ok(())
    } else if copy_only {
        crate::paste::copy_text(&formatted)
    } else {
        crate::paste::paste_dictation(app, &formatted)
    };
    let latency_ms = ctx.stopped_at.map(|t| t.elapsed().as_millis() as u64);
    crate::applog!(
        "perf: stt={} llm={} deliver={}ms total={}",
        ms_or_dash(ctx.stt_ms),
        ms_or_dash(llm_ms),
        deliver_started.elapsed().as_millis(),
        ms_or_dash(latency_ms),
    );

    match deliver {
        Ok(()) => {
            // Copy-only means the user opted out of synthetic
            // keystrokes entirely (that's the point of the mode,
            // and why it doesn't need Accessibility permission),
            // so "press enter" is skipped rather than sending one
            // anyway.
            // A reply's Enter was already pressed in the agent's window.
            let submitted = should_press_enter && !copy_only && reply.is_none();
            if submitted {
                if let Err(err) = crate::paste::press_enter() {
                    crate::applog!("press_enter: failed to simulate Enter: {err}");
                }
            }

            // Remember the paste for "scratch that". Copies don't count,
            // and an Enter after it means the line is gone from the input.
            // A reply landed in another window and focus has moved back,
            // so there is nothing here to undo.
            if !copy_only && reply.is_none() {
                let state = app.state::<RecordingState>();
                if !formatted.is_empty() {
                    let bundle = crate::app_detect::frontmost_bundle_id_blocking(app);
                    *state.last_paste.lock().unwrap() = Some(crate::undo::LastPaste::new(
                        &formatted,
                        bundle,
                        submitted,
                        std::time::Instant::now(),
                    ));
                } else if submitted {
                    if let Some(last) = state.last_paste.lock().unwrap().as_mut() {
                        last.submitted = true;
                    }
                }
            }

            // Cloned before the moves into `append_entry` below —
            // the webhook payload needs its own copies of whatever
            // it fires after.
            let webhook_app_name = app_name.clone();
            let webhook_mode = mode_label.clone();

            // Only log to history what actually reached the user —
            // a failed paste/copy shouldn't silently show up as
            // history, and neither should an empty "press enter
            // only" utterance with nothing to show.
            let timestamp_ms = if !formatted.is_empty() {
                Some(save_final_entry(
                    app,
                    ctx.rescue,
                    crate::history::NewEntry {
                        text: formatted.clone(),
                        app_name,
                        mode: Some(mode_label),
                        duration_ms,
                        features_used,
                        spoken_words,
                        latency_ms,
                        original_text: unrefined,
                    },
                ))
            } else {
                None
            };

            // Mirrors the history-logging condition above — an
            // empty "press enter only" utterance has no real
            // transcript to send downstream either.
            if let (Some(webhook_url), Some(timestamp_ms)) = (cfg.webhook_url.clone(), timestamp_ms)
            {
                crate::webhook::send_entry(
                    webhook_url,
                    crate::webhook::WebhookPayload {
                        timestamp_ms,
                        text: formatted.clone(),
                        // Known v1 gap: the journal summary (if
                        // enabled) is generated asynchronously
                        // below and isn't available yet — see
                        // BACKLOG.md.
                        summary: None,
                        app_name: webhook_app_name,
                        mode: Some(webhook_mode),
                    },
                );
            }

            // Journal summarization happens after the entry is
            // already saved and the transcript already delivered —
            // a slow/unreachable Ollama call here should never add
            // latency to the thing the user is actually waiting on.
            if let (true, Some(timestamp_ms)) = (cfg.journal_enabled, timestamp_ms) {
                let journal_app = app.clone();
                let journal_text = formatted.clone();
                let journal_model = cfg.llm_model.clone();
                std::thread::spawn(move || {
                    match crate::llm::summarize_for_journal(&journal_text, &journal_model) {
                        Some(Ok(summary)) => {
                            crate::history::set_entry_summary(&journal_app, timestamp_ms, summary);
                        }
                        Some(Err(err)) => {
                            crate::applog!("journal: summarization failed: {err}");
                        }
                        None => {}
                    }
                });
            }

            crate::sounds::play(app, crate::sounds::Cue::Done);
            if let Some(reply) = &reply {
                let _ = app.emit("transcript-copied", reply.notice.clone());
            } else if needs_access {
                let _ = app.emit("paste-needs-access", ());
            } else if focus_moved {
                let _ = app.emit(
                    "transcript-copied",
                    "Copied — you switched apps before it could paste".to_string(),
                );
            } else if copy_only && !formatted.is_empty() {
                let _ = app.emit("transcript-copied", "Copied to clipboard".to_string());
            } else if let Some(note) = note {
                // `transcript-copied` is just the widget's quiet,
                // non-error status line.
                let _ = app.emit("transcript-copied", note.to_string());
            } else {
                let _ = app.emit("transcript-ready", formatted);
            }
        }
        Err(err) => {
            crate::applog!("stop: delivery failed: {err}");
            // `paste_text` may have put the formatted text on the clipboard
            // before failing; don't replace it with the raw transcript.
            let clipboard_has_text = !copy_only
                && !formatted.is_empty()
                && crate::pasteboard::read_text()
                    .ok()
                    .flatten()
                    .is_some_and(|clip| clip == formatted);
            let message = match ctx.rescue {
                Some(rescue) => rescue.fail(&AppEffects(app), &err, clipboard_has_text),
                None => err,
            };
            let _ = app.emit("transcript-error", message);
            crate::sounds::play(app, crate::sounds::Cue::Error);
        }
    }
}

/// Saves the delivered text to History: over the raw transcript's early
/// entry when there is one (so a dictation shows up once), else as a new entry.
fn save_final_entry(
    app: &AppHandle,
    rescue: Option<&Rescue>,
    entry: crate::history::NewEntry,
) -> u64 {
    match rescue.and_then(Rescue::delivered) {
        Some(key) => crate::history::replace_entry(app, key, entry),
        None => crate::history::append_entry(app, entry),
    }
}

/// Reads and appends each requested attachment. Returns the text and, if
/// something couldn't be attached, a note for the widget.
fn append_attachments(
    app: &AppHandle,
    mut text: String,
    kinds: &[crate::attachments::Kind],
    ctx: &TranscriptContext,
) -> (String, Option<&'static str>) {
    use crate::attachments::{self as att, Kind};
    let front = crate::app_detect::frontmost_bundle_and_pid_blocking(app);
    let front_pid = front.as_ref().map(|(_, pid)| *pid);
    let front_bundle = front.as_ref().map(|(b, _)| b.as_str());
    let to_terminal =
        ctx.reply_target.is_some() || front_bundle.is_some_and(crate::project::is_terminal);
    let mut note = None;
    for kind in kinds {
        match kind {
            Kind::Selection => match front_pid.and_then(crate::error_context::read_selected_text) {
                Some(sel) => {
                    crate::applog!("attach: selection, {} chars", sel.chars().count());
                    text = att::fence(&text, &att::cap_selection(&sel), "");
                }
                None => note = Some("Nothing selected to attach"),
            },
            Kind::Diff | Kind::StagedDiff => {
                let staged = *kind == Kind::StagedDiff;
                // A reply is about the agent's repo, not whichever app is
                // in front.
                let root = match &ctx.reply_target {
                    Some(agent) if !agent.cwd.is_empty() => {
                        Some(std::path::PathBuf::from(&agent.cwd))
                    }
                    _ => ctx.project.as_ref().map(|p| p.root.clone()),
                };
                match root.map(|root| att::read_diff(&root, staged)) {
                    Some(Ok(Some(diff))) => {
                        crate::applog!("attach: diff, {} lines", diff.lines().count());
                        text = att::fence(&text, &diff, "diff");
                    }
                    Some(Ok(None)) => note = Some("No changes to attach"),
                    Some(Err(err)) => {
                        crate::applog!("attach: diff failed: {err}");
                        note = Some("Couldn't read the changes");
                    }
                    None => note = Some("No project found for the diff"),
                }
            }
            Kind::Screenshot => match att::capture_window(front_pid, front_bundle) {
                Ok(path) => {
                    crate::applog!("attach: screenshot saved");
                    text = att::screenshot_reference(&text, &path, to_terminal);
                }
                Err(err) => {
                    crate::applog!("attach: screenshot failed: {err}");
                    note = Some(if err.contains("Screen Recording") {
                        "Allow Screen Recording for Mouthpiece to attach screenshots"
                    } else {
                        "Couldn't take the screenshot"
                    });
                }
            },
        }
    }
    (text, note)
}

/// The most recent error output, for "attach the error": the frontmost
/// terminal's visible text if it's a terminal that exposes it, else the
/// clipboard if that looks like an error. Logs line counts only.
fn find_error_block(app: &AppHandle) -> Option<String> {
    if let Some((bundle_id, pid)) = crate::app_detect::frontmost_bundle_and_pid_blocking(app) {
        if crate::error_context::is_terminal_app(&bundle_id) {
            // Accessibility calls can hang on a busy app; give up after 3s.
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(crate::error_context::read_terminal_text(pid));
            });
            match rx.recv_timeout(std::time::Duration::from_secs(3)) {
                Ok(Some(text)) => {
                    let found = crate::error_context::extract_error_block(&text);
                    crate::applog!(
                        "attach error: read {} terminal lines, error block: {}",
                        text.lines().count(),
                        found.as_ref().map_or("none".to_string(), |b| format!(
                            "{} lines",
                            b.lines().count()
                        ))
                    );
                    if found.is_some() {
                        return found;
                    }
                }
                Ok(None) => crate::applog!(
                    "attach error: terminal text not readable via Accessibility, trying clipboard"
                ),
                Err(_) => crate::applog!("attach error: terminal read timed out, trying clipboard"),
            }
        }
    }
    let clip = crate::clipboard::read_clipboard_text()?;
    let found = crate::error_context::clipboard_error_text(&clip);
    crate::applog!(
        "attach error: clipboard has {} lines, error-like: {}",
        clip.lines().count(),
        found.is_some()
    );
    found
}

/// "Scratch that" as a whole dictation: undo the last paste if that can be
/// done safely (see `undo.rs`), and tell the widget either way.
fn undo_last_paste(app: &AppHandle) {
    let state = app.state::<RecordingState>();
    let last = state.last_paste.lock().unwrap().clone();
    let frontmost = crate::app_detect::frontmost_bundle_id_blocking(app);
    let plan = crate::undo::plan(
        last.as_ref(),
        frontmost.as_deref(),
        std::time::Instant::now(),
    );
    crate::applog!("undo: plan={plan:?}");
    const UNDID: &str = "Undid the last paste";
    let result = match plan {
        crate::undo::Plan::CmdZ => crate::paste::send_undo().map(|()| UNDID),
        crate::undo::Plan::Backspaces(n) => crate::paste::send_backspaces(n).map(|()| UNDID),
        crate::undo::Plan::Refuse(note) => Ok(note),
    };
    match result {
        Ok(note) => {
            if note == UNDID {
                // One undo per paste: a second "scratch that" must not
                // reach further back.
                *state.last_paste.lock().unwrap() = None;
            }
            let _ = app.emit("transcript-copied", note.to_string());
        }
        Err(err) => {
            let _ = app.emit("transcript-error", err);
        }
    }
}

/// "Fix paste, …" as a whole dictation: work out the edited text, then
/// replace the last paste with it under `undo.rs`'s safety rules. Editors
/// get Cmd+Z and the new text; terminals get backspaces for only the part
/// that changed and the new ending (`paste_edit::terminal_steps`).
fn edit_last_paste(app: &AppHandle, edit: &crate::paste_edit::Edit) {
    use crate::undo::Plan;
    let state = app.state::<RecordingState>();
    let note = |text: String| {
        let _ = app.emit("transcript-copied", text);
    };
    let last = state.last_paste.lock().unwrap().clone();
    let frontmost = crate::app_detect::frontmost_bundle_id_blocking(app);
    let plan = crate::undo::plan(
        last.as_ref(),
        frontmost.as_deref(),
        std::time::Instant::now(),
    );
    crate::applog!("paste edit: {} plan={plan:?}", edit.id());
    let Some(last) = last else {
        return note("Nothing to fix".to_string());
    };
    if let Plan::Refuse(_) = plan {
        return note("Couldn't fix the paste safely here".to_string());
    }
    let edited = match crate::paste_edit::apply(edit, &last.text) {
        Ok(edited) => edited,
        Err(miss) => return note(miss.note()),
    };
    let result = match plan {
        Plan::CmdZ => crate::paste::send_undo().and_then(|()| {
            // Let the undo land before the new paste.
            std::thread::sleep(std::time::Duration::from_millis(80));
            crate::paste::paste_dictation(app, &edited)
        }),
        Plan::Backspaces(_) => {
            if edited.contains('\n') {
                return note("Can't add new lines in a terminal".to_string());
            }
            let (erase, tail) = crate::paste_edit::terminal_steps(&last.text, &edited);
            crate::paste::send_backspaces(erase).and_then(|()| {
                if tail.is_empty() {
                    Ok(())
                } else {
                    crate::paste::paste_dictation(app, &tail)
                }
            })
        }
        Plan::Refuse(_) => unreachable!("refused above"),
    };
    match result {
        Ok(()) => {
            // The edited text is now the last paste, so edits can chain and
            // "scratch that" takes back the new version.
            *state.last_paste.lock().unwrap() = Some(crate::undo::LastPaste::new(
                &edited,
                last.bundle_id.clone(),
                false,
                std::time::Instant::now(),
            ));
            note("Fixed the paste".to_string());
        }
        Err(err) => {
            let _ = app.emit("transcript-error", err);
        }
    }
}

/// "Paste as-is": while recording, stops and skips refinement; while
/// refining, stops the LLM and pastes the unrefined text now. From the
/// widget's refining bar or the skip shortcut (hotkey + Shift).
pub fn paste_as_is(app: &AppHandle) {
    let state = app.state::<RecordingState>();
    state
        .skip_refine
        .store(true, std::sync::atomic::Ordering::Relaxed);
    crate::applog!("llm: paste as-is requested");
    if matches!(
        state.capture.state(),
        crate::capture::CaptureState::Dictating { .. }
    ) {
        request_dictation(app, Request::StopDictation(Trigger::Hotkey));
    }
}

#[tauri::command]
pub fn paste_as_is_command(app: AppHandle) {
    paste_as_is(&app);
}

#[tauri::command]
pub fn toggle_recording_command(app: AppHandle) {
    toggle_recording(&app, Trigger::Button);
}

/// Which mic capture is actually using (or falling back from). Read once by
/// the widget on mount; changes after that arrive as `audio-device-status`.
#[tauri::command]
pub fn get_audio_device_status(
    state: tauri::State<RecordingState>,
) -> Option<crate::audio::DeviceStatus> {
    state.audio.device_status()
}

// Off the main thread: sync commands run on it, and this one does I/O.
#[tauri::command(async)]
pub fn list_input_devices() -> Vec<String> {
    crate::audio::list_device_names()
}

/// Whichever device recording will actually use next: the explicit
/// selection if one was made, otherwise whatever cpal resolves as default.
#[tauri::command]
pub fn get_active_input_device(state: tauri::State<RecordingState>) -> Option<String> {
    state
        .audio
        .selected_device()
        .or_else(crate::audio::default_device_name)
}

/// Picks a mic from Settings or the widget. Off the main thread: moving a
/// recording to a slow device (an iPhone over Continuity) can take seconds.
#[tauri::command(async)]
pub fn set_input_device(app: AppHandle, name: Option<String>) {
    pick_mic_now(&app, name);
}

/// Picks a mic (Settings, the widget's mic list, or the "Switch mic" menu):
/// it becomes the chosen mic, and a recording in progress moves to it right
/// away instead of at the next one. Without that, picking a mic while
/// recording looked like it did nothing.
pub fn pick_mic_now(app: &AppHandle, name: Option<String>) {
    // One pick at a time: `set_input_device` runs off the main thread, so
    // two quick picks could otherwise interleave and leave the recording on
    // the first mic while the second is saved as the choice.
    static PICKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = PICKING.lock().unwrap_or_else(|e| e.into_inner());
    let state = app.state::<RecordingState>();
    let from = current_mic_name(&state);
    state.audio.set_device(name.clone());
    let mut cfg = crate::config::load(app);
    cfg.input_device = name.clone();
    let _ = crate::config::save(app, &cfg);
    let target = name.or_else(crate::audio::default_device_name);
    if let Some(to) = target.and_then(|t| state.audio.switch_now(Some(t))) {
        let _ = app.emit("mic-switched", MicSwitched { from, to });
    }
}

#[tauri::command]
pub fn get_vocabulary(app: AppHandle) -> Vec<String> {
    crate::config::load(&app).vocabulary
}

#[tauri::command]
pub fn set_vocabulary(
    app: AppHandle,
    terms: Vec<String>,
    origins: Option<std::collections::HashMap<String, String>>,
    state: tauri::State<RecordingState>,
) {
    state.whisper.set_vocabulary(terms.clone());

    let mut cfg = crate::config::load(&app);
    cfg.vocabulary = terms;
    // `origins` names the set of each term just added ("custom",
    // "book:frontend"); terms it doesn't name keep what they had.
    for (term, source) in origins.unwrap_or_default() {
        crate::config::note_origins(&mut cfg, &[term], &source);
    }
    crate::config::note_origins(&mut cfg, &[], "");
    let _ = crate::config::save(&app, &cfg);
}

/// Where each vocabulary term came from (see `config::TermOrigin`).
#[tauri::command]
pub fn get_vocabulary_origins(
    app: AppHandle,
) -> std::collections::HashMap<String, crate::config::TermOrigin> {
    let cfg = crate::config::load(&app);
    let mut origins = cfg.vocabulary_origins;
    // Starter terms from before origins were kept.
    for term in crate::stt::default_vocabulary() {
        if cfg.vocabulary.contains(&term) && !origins.contains_key(&term) {
            origins.insert(
                term,
                crate::config::TermOrigin {
                    source: "starter".into(),
                    added_ms: 0,
                },
            );
        }
    }
    origins
}

#[tauri::command]
pub fn get_copy_only(app: AppHandle) -> bool {
    crate::config::load(&app).copy_only
}

#[tauri::command]
pub fn set_copy_only(app: AppHandle, enabled: bool) {
    let mut cfg = crate::config::load(&app);
    cfg.copy_only = enabled;
    let _ = crate::config::save(&app, &cfg);
}

#[tauri::command]
pub fn get_isolated_voice_enabled(app: AppHandle) -> bool {
    crate::config::load(&app).isolated_voice_enabled
}

#[tauri::command]
pub fn set_isolated_voice_enabled(app: AppHandle, enabled: bool) {
    let mut cfg = crate::config::load(&app);
    cfg.isolated_voice_enabled = enabled;
    let _ = crate::config::save(&app, &cfg);
    // Settings, the widget's hover menu and the native menu all show it.
    let _ = app.emit("mic-mode-changed", enabled);
}

/// Set (or clear, with `None`) the one-shot mode override for the next
/// dictation — see `RecordingState::mode_override`. Not persisted to
/// config: this is deliberately session/one-shot state, not a setting.
#[tauri::command]
pub fn set_next_mode_override(mode_name: Option<String>, state: tauri::State<RecordingState>) {
    *state.mode_override.lock().unwrap() = mode_name;
}

#[tauri::command]
pub fn get_next_mode_override(state: tauri::State<RecordingState>) -> Option<String> {
    state.mode_override.lock().unwrap().clone()
}

#[tauri::command]
pub fn get_keep_clipboard(app: AppHandle) -> bool {
    crate::config::load(&app).keep_clipboard
}

#[tauri::command]
pub fn set_keep_clipboard(app: AppHandle, enabled: bool) -> Result<(), String> {
    crate::config::update(&app, |cfg| cfg.keep_clipboard = enabled).map(|_| ())
}

#[tauri::command]
pub fn get_hold_to_talk(app: AppHandle) -> bool {
    crate::config::load(&app).hold_to_talk
}

#[tauri::command]
pub fn set_hold_to_talk(app: AppHandle, enabled: bool) -> Result<(), String> {
    crate::config::update(&app, |cfg| cfg.hold_to_talk = enabled).map(|_| ())
}

#[tauri::command]
pub fn get_press_enter_enabled(app: AppHandle) -> bool {
    crate::config::load(&app).press_enter_enabled
}

#[tauri::command]
pub fn set_press_enter_enabled(app: AppHandle, enabled: bool) {
    let mut cfg = crate::config::load(&app);
    cfg.press_enter_enabled = enabled;
    let _ = crate::config::save(&app, &cfg);
}

#[derive(serde::Serialize)]
pub struct FrontmostAppPayload {
    pub bundle_id: String,
    pub name: String,
    pub icon_data_uri: Option<String>,
}

/// The app the most recent recording was started in — used by Settings to
/// offer "add a mode rule for the app you just came from".
#[tauri::command]
pub fn get_last_frontmost_app(state: tauri::State<RecordingState>) -> Option<FrontmostAppPayload> {
    state
        .active_app
        .lock()
        .unwrap()
        .as_ref()
        .map(|info| FrontmostAppPayload {
            bundle_id: info.bundle_id.clone(),
            name: info.name.clone(),
            icon_data_uri: info.icon_data_uri.clone(),
        })
}

static MIC_CHECK_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static MIC_CHECK_EMIT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Starts live Mic Check level + 3-band streaming for Settings without
/// recording anything. Emits `"audio-level"` and `"audio-bands"` at 20Hz to
/// the Settings window only (never the widget), and not while dictating.
#[tauri::command]
pub fn start_mic_check(app: AppHandle) {
    use std::sync::atomic::Ordering;
    let gen = {
        let _guard = MIC_CHECK_EMIT_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if app.get_webview_window("settings").is_none() {
            return;
        }
        let g = MIC_CHECK_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        let state = app.state::<RecordingState>();
        state.audio.set_mic_check(true);
        g
    };
    let meter_app = app.clone();
    std::thread::spawn(move || {
        let state = meter_app.state::<RecordingState>();
        loop {
            {
                let _guard = MIC_CHECK_EMIT_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if MIC_CHECK_GEN.load(Ordering::SeqCst) != gen {
                    break;
                }
                if meter_app.get_webview_window("settings").is_none() {
                    state.audio.set_mic_check(false);
                    break;
                }
                // Not while dictating, whose own meter loop emits these
                // (two loops at once flicker). During a meeting this is the
                // mic on its own; the meeting's mix goes to the widget only.
                if !matches!(
                    state.capture.state(),
                    crate::capture::CaptureState::Dictating { .. }
                ) {
                    let level = state.audio.current_level();
                    let bands = state.audio.current_bands();
                    let _ = meter_app.emit_to(
                        "settings",
                        "audio-level",
                        crate::audio::meter_level(level),
                    );
                    let _ =
                        meter_app.emit_to("settings", "audio-bands", AudioBands::from_array(bands));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });
}

/// Stops live Mic Check metering and zeroes the Settings audio meters.
/// Safe to call from both the Tauri command and the Settings window close hook.
pub fn stop_mic_check_internal(app: &AppHandle) {
    use std::sync::atomic::Ordering;
    let _guard = MIC_CHECK_EMIT_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    MIC_CHECK_GEN.fetch_add(1, Ordering::SeqCst);
    let state = app.state::<RecordingState>();
    state.audio.set_mic_check(false);
    if matches!(state.capture.state(), crate::capture::CaptureState::Idle) {
        let _ = app.emit_to("settings", "audio-level", 0.0f32);
        let _ = app.emit_to("settings", "audio-bands", AudioBands::ZERO);
    }
}

/// Stops live Mic Check metering and zeroes the audio meters.
#[tauri::command]
pub fn stop_mic_check(app: AppHandle) {
    stop_mic_check_internal(&app);
}
