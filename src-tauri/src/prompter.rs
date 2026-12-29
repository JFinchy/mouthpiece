//! The prompter: a script in a panel under the notch (or floating, or full
//! screen) that keeps your place as you read it aloud.
//!
//! Three ways to move: follow the words (speech recognition on a short
//! rolling window, matched in `prompter_script.rs`), scroll while you're
//! talking (speech detection only), or scroll at a fixed speed (no mic).
//!
//! The mic is only attached while the prompter is running, never while it's
//! paused, and nothing loads and starts on its own: a script arriving from
//! the command line or a coding agent waits for Start. Push-to-talk
//! dictation takes priority, and what you dictate never moves the script.
//!
//! The panel asks to be left out of screen captures, but macOS 15 and later
//! ignore that for ScreenCaptureKit, so nothing here may promise it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sherpa_onnx::VoiceActivityDetector;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::audio::AudioChunk;
use crate::capture::CaptureState;
use crate::prompter_script::{Script, Token};
use crate::recording::RecordingState;

const LABEL: &str = "prompter";
const SAMPLE_RATE: usize = crate::stt::WHISPER_SAMPLE_RATE as usize;
/// Silero's frame size at 16kHz.
const VAD_WINDOW: usize = 512;
const fn ms(n: usize) -> usize {
    n * SAMPLE_RATE / 1000
}
/// Most recent speech given to the recognizer: enough words to place, short
/// enough that the quick pass stays quick.
const MAX_CLIP: usize = ms(4_000);
const MIN_CLIP: usize = ms(400);
/// New speech needed, and time passed, before listening again.
const MIN_FRESH: usize = ms(250);
const EVERY: usize = ms(400);
/// Silence after which you still count as talking.
const HANGOVER: usize = ms(750);
/// Audio kept around speech so word edges aren't clipped.
const PAD: usize = ms(300);
/// After this much silence the old words are dropped.
const FORGET: usize = ms(2_000);
/// Speech needed to tell whose voice it is.
const VOICE_CHECK_CLIP: usize = ms(1_000);
const POLL: Duration = Duration::from_millis(50);

/// Height kept clear for the camera notch when the menu bar is hidden.
const MIN_NOTCH_INSET: f64 = 32.0;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Keeps your place from the words you say.
    #[default]
    Follow,
    /// Scrolls while you're talking.
    Voice,
    /// Scrolls at a fixed speed, without the microphone.
    Steady,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    #[default]
    Notch,
    Floating,
    Fullscreen,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    pub placement: Placement,
    pub words_per_minute: u32,
    pub font_size: u32,
    /// Ignore speech that doesn't match the enrolled voice.
    pub only_my_voice: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Follow,
            placement: Placement::Notch,
            words_per_minute: 140,
            font_size: 24,
            only_my_voice: false,
        }
    }
}

impl Settings {
    fn clamped(mut self) -> Self {
        self.words_per_minute = self.words_per_minute.clamp(40, 400);
        self.font_size = self.font_size.clamp(14, 72);
        self
    }
}

#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Start,
    Pause,
    Toggle,
    Back,
    Forward,
    Restart,
    NextPage,
    PreviousPage,
    Close,
}

/// The last stretch of speech, and when it's worth recognizing again.
#[derive(Default)]
pub struct SpeechWindow {
    clip: Vec<f32>,
    /// The latest silence, put back in front if speech resumes.
    lead: Vec<f32>,
    heard_speech: bool,
    quiet: usize,
    fresh: usize,
    since_take: usize,
}

impl SpeechWindow {
    pub fn push(&mut self, samples: &[f32], speech: bool) {
        self.since_take = self.since_take.saturating_add(samples.len());
        if speech {
            self.heard_speech = true;
            self.quiet = 0;
            self.fresh += samples.len();
            self.clip.append(&mut self.lead);
            self.clip.extend_from_slice(samples);
        } else {
            self.quiet = self.quiet.saturating_add(samples.len());
            if self.heard_speech && self.quiet <= PAD {
                self.clip.extend_from_slice(samples);
            } else {
                self.lead.extend_from_slice(samples);
                let excess = self.lead.len().saturating_sub(PAD);
                self.lead.drain(..excess);
            }
            if self.quiet >= FORGET {
                self.clip.clear();
                self.fresh = 0;
            }
        }
        let excess = self.clip.len().saturating_sub(MAX_CLIP);
        self.clip.drain(..excess);
    }

    pub fn speaking(&self) -> bool {
        self.heard_speech && self.quiet < HANGOVER
    }

    /// The audio to recognize now, if there's enough that's new.
    pub fn take(&mut self) -> Option<&[f32]> {
        let due = self.fresh >= MIN_FRESH
            && self.clip.len() >= MIN_CLIP
            && (self.since_take >= EVERY || !self.speaking());
        if !due {
            return None;
        }
        self.fresh = 0;
        self.since_take = 0;
        Some(&self.clip)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

struct Inner {
    script: Arc<Script>,
    position: usize,
    paused: bool,
    speaking: bool,
    error: Option<String>,
    /// Stops the running session, if any.
    worker: Option<Arc<AtomicBool>>,
    /// The running session has the mic.
    mic: bool,
    /// Read by the running session, so a speed change needs no restart.
    words_per_minute: u32,
    /// Counts moves made by hand, so speech from before one is discarded.
    moves: u64,
    inset: f64,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            script: Arc::default(),
            position: 0,
            paused: true,
            speaking: false,
            error: None,
            worker: None,
            mic: false,
            words_per_minute: Settings::default().words_per_minute,
            moves: 0,
            inset: 0.0,
        }
    }
}

#[derive(Default)]
pub struct PrompterState {
    inner: Mutex<Inner>,
    /// Held while starting or stopping, so two can't overlap.
    op: Mutex<()>,
}

#[derive(Serialize, Clone)]
pub struct Progress {
    position: usize,
    paused: bool,
    speaking: bool,
    error: Option<String>,
}

#[derive(Serialize)]
pub struct View {
    tokens: Vec<Token>,
    #[serde(flatten)]
    progress: Progress,
    settings: Settings,
    /// Space to leave at the top for the menu bar or notch.
    inset: f64,
    voice_enrolled: bool,
}

fn progress(inner: &Inner) -> Progress {
    Progress {
        position: inner.position,
        paused: inner.paused,
        speaking: inner.speaking,
        error: inner.error.clone(),
    }
}

fn publish(app: &AppHandle) {
    let progress = progress(&app.state::<PrompterState>().inner.lock().unwrap());
    let _ = app.emit("prompter-progress", progress);
}

/// Whether the prompter is using the microphone.
pub fn is_listening(app: &AppHandle) -> bool {
    app.try_state::<PrompterState>()
        .is_some_and(|state| state.inner.lock().unwrap().mic)
}

/// Whether a script is scrolling right now.
pub fn is_running(app: &AppHandle) -> bool {
    app.try_state::<PrompterState>()
        .is_some_and(|state| state.inner.lock().unwrap().worker.is_some())
}

fn settings(app: &AppHandle) -> Settings {
    crate::config::load(app).prompter.clamped()
}

/// Puts a script in the prompter, paused at the top, and shows it.
pub fn load(app: &AppHandle, text: &str) -> Result<(), String> {
    let script = Script::parse(text)?;
    let state = app.state::<PrompterState>();
    let _op = state.op.lock().unwrap();
    end_session(app);
    {
        let mut inner = state.inner.lock().unwrap();
        inner.position = script.skip_cues(0);
        inner.script = Arc::new(script);
        inner.error = None;
        inner.moves += 1;
    }
    show(app);
    let _ = app.emit("prompter-loaded", ());
    Ok(())
}

/// Stops the session and detaches the mic. The caller holds `op`.
fn end_session(app: &AppHandle) {
    let state = app.state::<PrompterState>();
    let mut inner = state.inner.lock().unwrap();
    if let Some(stop) = inner.worker.take() {
        stop.store(true, Ordering::SeqCst);
        app.state::<RecordingState>().audio.set_prompter_tap(None);
        crate::applog!("prompter: paused");
    }
    inner.paused = true;
    inner.speaking = false;
    inner.mic = false;
}

fn pause(app: &AppHandle) {
    let state = app.state::<PrompterState>();
    let op = state.op.lock().unwrap();
    end_session(app);
    drop(op);
    publish(app);
}

struct Ear {
    audio: Receiver<AudioChunk>,
    vad: VoiceActivityDetector,
}

/// Opens what the mode needs to hear. `None` for a fixed speed.
fn open_ear(app: &AppHandle, settings: &Settings) -> Result<Option<Ear>, String> {
    if settings.mode == Mode::Steady {
        return Ok(None);
    }
    let access = crate::mic_permission::request();
    if let Some(problem) = crate::mic_permission::silence_explanation(access) {
        return Err(problem.to_string());
    }
    if settings.only_my_voice
        && app
            .state::<crate::voice_isolation::VoiceIsolationState>()
            .enrolled_embedding()
            .is_none()
    {
        return Err(
            "Enroll your voice first (Settings → Isolated Voice), or turn off “Only my voice”."
                .into(),
        );
    }
    let model = crate::ambient::vad_model_path(app)
        .ok_or("speech detection model (silero_vad.onnx) not found")?;
    let vad = crate::live::vad_from_model(&model)?;
    let (tx, audio) = mpsc::channel();
    app.state::<RecordingState>()
        .audio
        .set_prompter_tap(Some(tx));
    Ok(Some(Ear { audio, vad }))
}

fn start(app: &AppHandle) {
    let state = app.state::<PrompterState>();
    let _op = state.op.lock().unwrap();
    {
        let inner = state.inner.lock().unwrap();
        if inner.worker.is_some() || inner.script.tokens.is_empty() {
            return;
        }
    }
    let settings = settings(app);
    let ear = open_ear(app, &settings);
    let mut inner = state.inner.lock().unwrap();
    match ear {
        Ok(ear) => {
            // Starting at the end reads it again from the top.
            if inner.script.finished(inner.position) {
                inner.position = inner.script.skip_cues(0);
            }
            let stop = Arc::new(AtomicBool::new(false));
            inner.worker = Some(stop.clone());
            inner.paused = false;
            inner.error = None;
            inner.mic = ear.is_some();
            inner.words_per_minute = settings.words_per_minute;
            crate::applog!("prompter: started ({:?})", settings.mode);
            let app = app.clone();
            std::thread::spawn(move || run(&app, ear, &settings, &stop));
        }
        Err(err) => {
            crate::applog!("prompter: couldn't start: {err}");
            inner.error = Some(err);
        }
    }
    drop(inner);
    publish(app);
}

/// Moves by hand. `to` gets the script and the current position.
fn move_to(app: &AppHandle, to: impl FnOnce(&Script, usize) -> usize) {
    {
        let state = app.state::<PrompterState>();
        let mut inner = state.inner.lock().unwrap();
        let position = to(&inner.script, inner.position);
        inner.position = inner.script.skip_cues(position);
        inner.moves += 1;
    }
    publish(app);
}

pub fn control(app: &AppHandle, action: Action) {
    match action {
        Action::Start => start(app),
        Action::Pause => pause(app),
        Action::Toggle => {
            let paused = app.state::<PrompterState>().inner.lock().unwrap().paused;
            if paused {
                start(app);
            } else {
                pause(app);
            }
        }
        Action::Back => move_to(app, |s, at| s.previous_sentence(at)),
        Action::Forward => move_to(app, |s, at| s.next_sentence(at)),
        Action::Restart => move_to(app, |_, _| 0),
        Action::NextPage => move_to(app, |s, at| s.next_page(at)),
        Action::PreviousPage => move_to(app, |s, at| {
            s.page_position(s.page_of(at).saturating_sub(1))
        }),
        Action::Close => {
            pause(app);
            if let Some(window) = app.get_webview_window(LABEL) {
                let _ = window.hide();
            }
        }
    }
}

/// Where the prompter is, while running.
struct Session<'a> {
    app: &'a AppHandle,
    stop: &'a AtomicBool,
}

impl Session<'_> {
    /// Applies a change unless the session has been stopped meanwhile, and
    /// tells the window if anything visible moved.
    fn update(&self, change: impl FnOnce(&mut Inner)) -> bool {
        let state = self.app.state::<PrompterState>();
        let mut inner = state.inner.lock().unwrap();
        if self.stop.load(Ordering::SeqCst) {
            return false;
        }
        let before = (inner.position, inner.speaking);
        change(&mut inner);
        let changed = before != (inner.position, inner.speaking);
        let finished = inner.script.finished(inner.position);
        let now = changed.then(|| progress(&inner));
        drop(inner);
        if let Some(now) = now {
            let _ = self.app.emit("prompter-progress", now);
        }
        finished
    }
}

fn run(app: &AppHandle, mut ear: Option<Ear>, settings: &Settings, stop: &AtomicBool) {
    let session = Session { app, stop };
    let mut window = SpeechWindow::default();
    let mut pending: Vec<f32> = Vec::new();
    let mut owed = 0.0f32;
    let mut mine = !settings.only_my_voice;
    let mut seen_moves = app.state::<PrompterState>().inner.lock().unwrap().moves;
    let mut last = Instant::now();

    while !stop.load(Ordering::SeqCst) {
        let mut chunks = Vec::new();
        match &ear {
            Some(ear) => match ear.audio.recv_timeout(POLL) {
                Ok(chunk) => {
                    chunks.push(chunk);
                    chunks.extend(ear.audio.try_iter());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => std::thread::sleep(POLL),
        }
        let elapsed = last.elapsed().as_secs_f32();
        last = Instant::now();

        let (moves, words_per_minute) = {
            let state = app.state::<PrompterState>();
            let inner = state.inner.lock().unwrap();
            (inner.moves, inner.words_per_minute)
        };
        // Dictation and enrollment own the mic; and after a jump by hand,
        // what was said before it mustn't be matched.
        let dictating = matches!(
            app.state::<RecordingState>().capture.state(),
            CaptureState::Dictating { .. } | CaptureState::Enrolling { .. }
        );
        if dictating || moves != seen_moves {
            seen_moves = moves;
            window.clear();
            pending.clear();
            owed = 0.0;
            if let Some(ear) = &ear {
                ear.vad.reset();
            }
            session.update(|inner| inner.speaking = false);
            continue;
        }

        if let Some(ear) = &mut ear {
            for chunk in chunks {
                let mono = crate::stt::downmix(&chunk.samples, chunk.channels);
                pending.extend(crate::stt::resample_linear(
                    &mono,
                    chunk.sample_rate,
                    SAMPLE_RATE as u32,
                ));
            }
            while pending.len() >= VAD_WINDOW {
                let frame: Vec<f32> = pending.drain(..VAD_WINDOW).collect();
                ear.vad.accept_waveform(&frame);
                window.push(&frame, ear.vad.detected());
                ear.vad.clear();
            }
        }

        let speaking = window.speaking();
        session.update(|inner| inner.speaking = speaking);

        if ear.is_some() {
            if let Some(clip) = window.take() {
                let clip = clip.to_vec();
                if settings.only_my_voice && clip.len() >= VOICE_CHECK_CLIP {
                    mine = matches!(
                        crate::isolate::enrolled_speaker_similarity(app, &clip),
                        Some(Ok(s)) if s >= crate::isolate::SIMILARITY_THRESHOLD
                    );
                }
                if settings.mode == Mode::Follow && mine {
                    follow(&session, &clip, moves);
                }
            }
        }

        let timed = match settings.mode {
            Mode::Steady => true,
            Mode::Voice => speaking && mine,
            Mode::Follow => false,
        };
        if timed {
            owed += elapsed * words_per_minute as f32 / 60.0;
        }
        let steps = owed as usize;
        owed -= steps as f32;
        let finished = session.update(|inner| {
            if steps > 0 {
                inner.position = inner.script.advance_by(inner.position, steps);
            }
        });
        if finished {
            break;
        }
    }

    // Reached the end (or lost the mic): stop, unless someone else already
    // did and may have started a new session.
    let state = app.state::<PrompterState>();
    let op = state.op.lock().unwrap();
    if !stop.load(Ordering::SeqCst) {
        end_session(app);
        drop(op);
        publish(app);
    }
}

/// Recognizes a clip and moves the script to match.
fn follow(session: &Session, clip: &[f32], moves: u64) {
    let app = session.app;
    let model = crate::recording::resolve_mode(app, false, None).model;
    let started = Instant::now();
    // The script is deliberately not part of the prompt: the recognizer
    // would "hear" lines that haven't been said.
    let text = match app
        .state::<RecordingState>()
        .whisper
        .transcribe_for_prompter(clip, model)
    {
        Ok(text) => crate::stt::strip_non_speech(&text),
        Err(err) => {
            crate::applog!("prompter: recognition failed: {err}");
            return;
        }
    };
    let took = started.elapsed().as_millis();
    session.update(|inner| {
        if inner.moves != moves {
            return;
        }
        if let Some(position) = inner.script.follow(inner.position, &text) {
            crate::applog!(
                "prompter: {:.1}s heard in {took}ms, word {} -> {position}",
                clip.len() as f32 / SAMPLE_RATE as f32,
                inner.position
            );
            inner.position = position;
        }
    });
}

/// Gives the keyboard back before Mouthpiece types somewhere else. The
/// panel takes it when clicked, and a paste meant for the app in front
/// would otherwise land here and vanish.
pub fn release_keyboard(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let Some(window) = app.get_webview_window(LABEL) else {
            return;
        };
        let (held, answer) = mpsc::channel();
        let _ = app.run_on_main_thread(move || {
            let Ok(pointer) = window.ns_window() else {
                return;
            };
            // SAFETY: this live window, on the main thread.
            let ns_window = unsafe { &*(pointer as *const objc2_app_kit::NSWindow) };
            let key = ns_window.isKeyWindow();
            if key {
                // Ordering it out is what gives up the keyboard; it comes
                // straight back without it.
                ns_window.orderOut(None);
                ns_window.orderFrontRegardless();
            }
            let _ = held.send(key);
        });
        if answer.recv_timeout(Duration::from_secs(1)) == Ok(true) {
            // As the popup does: time for the keyboard to move.
            std::thread::sleep(Duration::from_millis(80));
        }
    }
}

/// A screen in logical points, and the height of its menu bar.
#[derive(Clone, Copy)]
struct Screen {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    menu_bar: f64,
}

/// The window's `(x, y, width, height)` and top inset.
fn frame(placement: Placement, screen: Screen, font_size: u32) -> ([f64; 4], f64) {
    let inset = screen.menu_bar.max(MIN_NOTCH_INSET);
    // Room for about four lines.
    let text = f64::from(font_size) * 1.4 * 4.0 + 40.0;
    match placement {
        Placement::Notch => {
            let width = 560.0f64.min(screen.width);
            let x = screen.x + (screen.width - width) / 2.0;
            ([x, screen.y, width, inset + text], inset)
        }
        Placement::Floating => {
            let width = 560.0f64.min(screen.width);
            let height = (text + 80.0).min(screen.height);
            let x = screen.x + (screen.width - width) / 2.0;
            let y = screen.y + screen.menu_bar + 60.0;
            ([x, y, width, height], 0.0)
        }
        Placement::Fullscreen => ([screen.x, screen.y, screen.width, screen.height], inset),
    }
}

/// Main thread only.
fn present(app: &AppHandle) -> Result<(), String> {
    let window = match app.get_webview_window(LABEL) {
        Some(window) => window,
        None => {
            let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::default())
                .title("Mouthpiece Prompter")
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .content_protected(true)
                .accept_first_mouse(true)
                .visible(false)
                .focused(false)
                .build()
                .map_err(|e| e.to_string())?;
            crate::popup::make_key_panel(&window)?;
            let closing = app.clone();
            window.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let app = closing.clone();
                    std::thread::spawn(move || control(&app, Action::Close));
                }
            });
            window
        }
    };
    place(app, &window)?;
    crate::popup::order_front_without_focus(&window)
}

fn place(app: &AppHandle, window: &tauri::WebviewWindow) -> Result<(), String> {
    let monitor = window
        .primary_monitor()
        .map_err(|e| e.to_string())?
        .ok_or("no screen to show the prompter on")?;
    let scale = monitor.scale_factor();
    let position = monitor.position().to_logical::<f64>(scale);
    let size = monitor.size().to_logical::<f64>(scale);
    let work = monitor.work_area().position.to_logical::<f64>(scale);
    let screen = Screen {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
        menu_bar: (work.y - position.y).max(0.0),
    };
    let settings = settings(app);
    let ([x, y, width, height], inset) = frame(settings.placement, screen, settings.font_size);
    app.state::<PrompterState>().inner.lock().unwrap().inset = inset;
    window
        .set_resizable(settings.placement == Placement::Floating)
        .and_then(|()| window.set_size(tauri::LogicalSize::new(width, height)))
        .and_then(|()| window.set_position(tauri::LogicalPosition::new(x, y)))
        .map_err(|e| e.to_string())
}

fn show(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(err) = present(&handle) {
            crate::applog!("prompter: couldn't show the window: {err}");
        }
        // The window may have been placed after its first read.
        let _ = handle.emit("prompter-loaded", ());
    });
}

#[tauri::command]
pub fn get_prompter(app: AppHandle) -> View {
    let voice_enrolled = app
        .state::<crate::voice_isolation::VoiceIsolationState>()
        .enrolled_embedding()
        .is_some();
    let settings = settings(&app);
    let state = app.state::<PrompterState>();
    let inner = state.inner.lock().unwrap();
    View {
        tokens: inner.script.tokens.clone(),
        progress: progress(&inner),
        settings,
        inset: inner.inset,
        voice_enrolled,
    }
}

#[tauri::command(async)]
pub fn set_prompter_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    let settings = settings.clamped();
    let before = self::settings(&app);
    crate::config::update(&app, |cfg| cfg.prompter = settings.clone())?;
    let listens_differently =
        before.mode != settings.mode || before.only_my_voice != settings.only_my_voice;
    app.state::<PrompterState>()
        .inner
        .lock()
        .unwrap()
        .words_per_minute = settings.words_per_minute;
    if is_running(&app) && listens_differently {
        pause(&app);
        start(&app);
    }
    let visible = app
        .get_webview_window(LABEL)
        .is_some_and(|w| w.is_visible().unwrap_or(false));
    if visible && (before.placement, before.font_size) != (settings.placement, settings.font_size) {
        show(&app);
    }
    let _ = app.emit("prompter-loaded", ());
    Ok(())
}

#[tauri::command(async)]
pub fn prompter_load(app: AppHandle, text: String) -> Result<(), String> {
    load(&app, &text)
}

/// Async: starting may wait on the microphone prompt.
#[tauri::command(async)]
pub fn prompter_control(app: AppHandle, action: Action) {
    control(&app, action);
}

#[tauri::command]
pub fn prompter_jump(app: AppHandle, position: usize) {
    move_to(&app, |_, _| position);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(window: &mut SpeechWindow, secs: f32, speech: bool) -> Vec<usize> {
        let level = if speech { 0.5 } else { 0.0 };
        let mut taken = Vec::new();
        for _ in 0..(secs * SAMPLE_RATE as f32 / VAD_WINDOW as f32) as usize {
            window.push(&[level; VAD_WINDOW], speech);
            if let Some(clip) = window.take() {
                taken.push(clip.len());
            }
        }
        taken
    }

    #[test]
    fn silence_is_never_recognized() {
        let mut window = SpeechWindow::default();
        assert!(feed(&mut window, 10.0, false).is_empty());
        assert!(!window.speaking());
    }

    #[test]
    fn speech_is_recognized_often_in_a_bounded_clip() {
        let mut window = SpeechWindow::default();
        let taken = feed(&mut window, 10.0, true);
        assert!((18..=26).contains(&taken.len()), "{}", taken.len());
        assert!(taken
            .iter()
            .all(|&len| (MIN_CLIP..=MAX_CLIP).contains(&len)));
    }

    #[test]
    fn a_pause_ends_talking_and_then_forgets_the_words() {
        let mut window = SpeechWindow::default();
        feed(&mut window, 1.0, true);
        feed(&mut window, 0.5, false);
        assert!(window.speaking());
        feed(&mut window, 0.5, false);
        assert!(!window.speaking());
        feed(&mut window, 2.0, false);
        let after = feed(&mut window, 0.6, true);
        assert!(after[0] < ms(1_000), "{after:?}");
    }

    #[test]
    fn the_notch_panel_is_centred_at_the_very_top() {
        let screen = Screen {
            x: 100.0,
            y: 0.0,
            width: 1512.0,
            height: 982.0,
            menu_bar: 38.0,
        };
        let ([x, y, width, _], inset) = frame(Placement::Notch, screen, 24);
        assert_eq!((x, y, width, inset), (576.0, 0.0, 560.0, 38.0));
        let hidden = Screen {
            menu_bar: 0.0,
            ..screen
        };
        assert_eq!(frame(Placement::Notch, hidden, 24).1, MIN_NOTCH_INSET);
        assert_eq!(
            frame(Placement::Fullscreen, screen, 24).0,
            [100.0, 0.0, 1512.0, 982.0]
        );
    }

    #[test]
    fn settings_from_an_older_config_get_defaults_and_limits() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, Settings::default());
        let wild = Settings {
            words_per_minute: 9_000,
            font_size: 1,
            ..Settings::default()
        }
        .clamped();
        assert_eq!((wild.words_per_minute, wild.font_size), (400, 14));
    }
}
