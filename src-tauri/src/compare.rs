//! Compare mode: one dictation, three dictation apps.
//!
//! With Compare mode on, starting a dictation also starts Superwhisper and
//! Wispr Flow, and stopping stops them, so all three hear the same speech
//! from the same mic. Only Mouthpiece pastes: the keys the other two send
//! are dropped while a run is active (`compare_block.rs`). If macOS won't
//! allow that, they paste and Mouthpiece holds back instead. Once all
//! three are done, the three transcripts (plus raw speech text, timings and
//! a copy of the audio) go into `comparisons/runs.jsonl` in the app's data
//! folder, one JSON object per line, for side-by-side analysis.
//!
//! The other apps' results are read from their own local history, not the
//! clipboard: Superwhisper writes `~/Documents/superwhisper/recordings/<unix
//! seconds>/meta.json` per dictation, and Wispr Flow keeps a `History` table
//! in `~/Library/Application Support/Wispr Flow/flow.sqlite`. Clipboard
//! capture would race, since all three paste at once and Flow restores the
//! previous clipboard straight after pasting.
//!
//! Triggering: Wispr Flow has `wispr-flow://start-hands-free` and
//! `stop-hands-free` links. Superwhisper documents `superwhisper://record/
//! start` and `record/stop` (https://superwhisper.com/docs/modes/switching-modes),
//! which do nothing if it's already in that state, so they can't get out of
//! step. The fallback presses Superwhisper's own start/stop shortcut, read
//! from its preferences. Links open with `open -g` so focus stays where it is.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

const SUPERWHISPER_APP: &str = "/Applications/superwhisper.app";
const FLOW_APP: &str = "/Applications/Wispr Flow.app";
const SUPERWHISPER_PREFS: &str = "com.superduper.superwhisper";

/// How long to wait for Mouthpiece's own result after stopping. Generous,
/// since a slow local LLM can take a while.
const OURS_TIMEOUT: Duration = Duration::from_secs(120);
/// How long after stopping to keep looking for the other apps' results.
/// Flow is a cloud service and Superwhisper may run a big local model.
const THEIRS_TIMEOUT: Duration = Duration::from_secs(45);
const POLL: Duration = Duration::from_millis(500);
/// The same, for a dictation that was deleted: nothing is kept, we only
/// wait so the block outlasts their paste.
const DISCARDED_TIMEOUT: Duration = Duration::from_secs(15);
/// An app can save its result a moment before it pastes it.
const PASTE_GRACE: Duration = Duration::from_secs(3);
/// Clock slack when matching the other apps' history entries to this run:
/// they may stamp a dictation a moment before our own start time.
const SLACK_SECS: i64 = 3;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SuperwhisperTrigger {
    /// `superwhisper://record/start` and `record/stop`.
    #[default]
    Link,
    /// Superwhisper's own start/stop shortcut, pressed for it.
    Shortcut,
}

/// What Mouthpiece made of the dictation.
pub struct Ours {
    pub text: String,
    pub mode: String,
    pub latency_ms: Option<u64>,
}

/// Owned by `Run`: dropping it (overwrite, discard, collector finish, or
/// panic unwind) releases the active-run count exactly once, saturating at
/// zero so an imbalance can never wrap the counter or wedge capture.
struct ActiveRunGuard(AppHandle);

impl Drop for ActiveRunGuard {
    fn drop(&mut self) {
        if let Some(state) = self.0.try_state::<CompareState>() {
            let _ = state
                .active_runs
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                    Some(count.saturating_sub(1))
                });
        }
    }
}

struct Run {
    started: chrono::DateTime<chrono::Utc>,
    superwhisper: bool,
    flow: bool,
    /// Stops the other apps pasting while the run lasts. `None` if macOS
    /// wouldn't allow it.
    block: Option<crate::compare_block::Hold>,
    _guard: ActiveRunGuard,
}

/// A stopped run waiting for Mouthpiece's result.
struct Claim {
    tx: mpsc::Sender<Ours>,
    raw: Arc<Mutex<Option<String>>>,
    /// The other apps are blocked from pasting, so ours should be pasted.
    paste_ours: bool,
}

#[derive(Default)]
pub struct CompareState {
    run: Mutex<Option<Run>>,
    claim: Mutex<Option<Claim>>,
    /// Number of comparison collectors still running, including the window
    /// after Mouthpiece's own result is claimed while the other apps paste
    /// and restore the clipboard. Clipboard history pauses for all of it.
    active_runs: AtomicU64,
}

pub fn capture_suppressed(app: &AppHandle) -> bool {
    app.try_state::<CompareState>()
        .is_some_and(|state| state.active_runs.load(Ordering::SeqCst) > 0)
}

fn installed(path: &str) -> bool {
    Path::new(path).exists()
}

// ---------------------------------------------------------------------------
// Triggering the other apps

fn open_link(url: &str) -> Result<(), String> {
    let status = std::process::Command::new("/usr/bin/open")
        .args(["-g", url])
        .status()
        .map_err(|e| format!("couldn't run open: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("open {url} failed ({status})"))
    }
}

/// Superwhisper's toggle shortcut as (macOS key code, Carbon modifiers),
/// from its preferences: `{"carbonKeyCode":49,"carbonModifiers":2048}`.
fn superwhisper_shortcut() -> Option<(u16, u32)> {
    let out = std::process::Command::new("/usr/bin/defaults")
        .args([
            "read",
            SUPERWHISPER_PREFS,
            "KeyboardShortcuts_toggleRecording",
        ])
        .output()
        .ok()?;
    parse_carbon_shortcut(&String::from_utf8_lossy(&out.stdout))
}

fn parse_carbon_shortcut(raw: &str) -> Option<(u16, u32)> {
    let value: Value = serde_json::from_str(raw.trim()).ok()?;
    let key = value.get("carbonKeyCode")?.as_u64()?;
    let modifiers = value.get("carbonModifiers")?.as_u64().unwrap_or(0);
    Some((u16::try_from(key).ok()?, modifiers as u32))
}

// Carbon modifier bits, as KeyboardShortcuts stores them.
const CARBON_CMD: u32 = 256;
const CARBON_SHIFT: u32 = 512;
const CARBON_OPTION: u32 = 2048;
const CARBON_CONTROL: u32 = 4096;

/// "⌥Space" for Settings.
fn shortcut_label((key, modifiers): (u16, u32)) -> String {
    let mut label = String::new();
    for (bit, symbol) in [
        (CARBON_CONTROL, "⌃"),
        (CARBON_OPTION, "⌥"),
        (CARBON_SHIFT, "⇧"),
        (CARBON_CMD, "⌘"),
    ] {
        if modifiers & bit != 0 {
            label.push_str(symbol);
        }
    }
    label.push_str(match key {
        49 => "Space",
        36 => "Return",
        48 => "Tab",
        53 => "Esc",
        _ => "a key",
    });
    label
}

#[cfg(target_os = "macos")]
fn press_shortcut((key, modifiers): (u16, u32)) -> Result<(), String> {
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    if !crate::paste::accessibility_trusted() {
        return Err("needs Accessibility permission to press Superwhisper's shortcut".into());
    }
    let mut flags = CGEventFlags::CGEventFlagNull;
    for (bit, flag) in [
        (CARBON_CMD, CGEventFlags::CGEventFlagCommand),
        (CARBON_SHIFT, CGEventFlags::CGEventFlagShift),
        (CARBON_OPTION, CGEventFlags::CGEventFlagAlternate),
        (CARBON_CONTROL, CGEventFlags::CGEventFlagControl),
    ] {
        if modifiers & bit != 0 {
            flags |= flag;
        }
    }
    // Explicit flags on a private source, like the paste chord: what the
    // user is physically holding (the push-to-talk key) doesn't leak in.
    for down in [true, false] {
        let source = CGEventSource::new(CGEventSourceStateID::Private)
            .map_err(|()| "couldn't create a keyboard event source".to_string())?;
        let event = CGEvent::new_keyboard_event(source, key, down)
            .map_err(|()| "couldn't create a keyboard event".to_string())?;
        event.set_flags(flags);
        event.post(CGEventTapLocation::HID);
        std::thread::sleep(Duration::from_millis(15));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn press_shortcut(_: (u16, u32)) -> Result<(), String> {
    Err("Compare mode only works on macOS".into())
}

fn switch_superwhisper(trigger: SuperwhisperTrigger, start: bool) -> Result<(), String> {
    match trigger {
        SuperwhisperTrigger::Link => open_link(if start {
            "superwhisper://record/start"
        } else {
            "superwhisper://record/stop"
        }),
        SuperwhisperTrigger::Shortcut => {
            let shortcut = superwhisper_shortcut()
                .ok_or("couldn't read Superwhisper's start/stop shortcut")?;
            press_shortcut(shortcut)
        }
    }
}

fn flow(start: bool) -> Result<(), String> {
    open_link(if start {
        "wispr-flow://start-hands-free"
    } else {
        "wispr-flow://stop-hands-free"
    })
}

fn trigger_all(superwhisper: Option<SuperwhisperTrigger>, flow_on: bool, start: bool) {
    let verb = if start { "start" } else { "stop" };
    std::thread::spawn(move || {
        if let Some(trigger) = superwhisper {
            if let Err(err) = switch_superwhisper(trigger, start) {
                crate::applog!("compare: couldn't {verb} Superwhisper: {err}");
            }
        }
        if flow_on {
            if let Err(err) = flow(start) {
                crate::applog!("compare: couldn't {verb} Wispr Flow: {err}");
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Hooks called from recording.rs

/// A dictation started. Starts the other apps if Compare mode is on and
/// this is a plain dictation (not an agent reply or a `mouthpiece listen`).
pub fn on_start(app: &AppHandle, cfg: &crate::config::AppConfig) {
    let state = app.state::<CompareState>();
    *state.run.lock().unwrap() = None;
    if !cfg.compare_enabled {
        return;
    }
    let for_agent = app.state::<crate::cli_server::CliState>().has_pending()
        || app
            .state::<crate::agents::AgentState>()
            .pending_reply()
            .is_some();
    if for_agent {
        return;
    }
    let superwhisper = installed(SUPERWHISPER_APP);
    let flow_on = installed(FLOW_APP);
    if !superwhisper && !flow_on {
        crate::applog!("compare: neither Superwhisper nor Wispr Flow is installed");
        return;
    }
    crate::applog!("compare: starting Superwhisper={superwhisper} Wispr Flow={flow_on}");
    state.active_runs.fetch_add(1, Ordering::SeqCst);
    let block = crate::compare_block::hold();
    if block.is_none() {
        crate::applog!("compare: couldn't block the other apps' pasting, so not pasting ours");
    }
    trigger_all(
        superwhisper.then_some(cfg.compare_superwhisper_trigger),
        flow_on,
        true,
    );
    // Overwriting an orphaned Run drops its guard first (decrement), then
    // this assignment stores the new guard — the count stays balanced.
    *state.run.lock().unwrap() = Some(Run {
        started: chrono::Utc::now(),
        superwhisper,
        flow: flow_on,
        block,
        _guard: ActiveRunGuard(app.clone()),
    });
}

/// The dictation stopped (or was deleted). Stops the other apps. For a
/// plain stop, `audio` is the recording, copied before it's deleted, and a
/// collector waits for all three results.
pub fn on_stop(app: &AppHandle, audio: Option<&Path>, discarded: bool) {
    let state = app.state::<CompareState>();
    let Some(run) = state.run.lock().unwrap().take() else {
        return;
    };
    let cfg = crate::config::load(app);
    trigger_all(
        run.superwhisper.then_some(cfg.compare_superwhisper_trigger),
        run.flow,
        false,
    );
    if discarded {
        // Stopping them still makes them paste what they heard.
        if run.block.is_some() {
            std::thread::spawn(move || {
                wait_for_others(&run, Instant::now() + DISCARDED_TIMEOUT);
                std::thread::sleep(PASTE_GRACE);
                drop(run);
            });
        }
        return;
    }
    let dir = match comparisons_dir(app) {
        Ok(dir) => dir,
        Err(err) => {
            crate::applog!("compare: {err}");
            return;
        }
    };
    let id = run.started.format("%Y%m%d-%H%M%S").to_string();
    let audio_file = audio.and_then(|path| {
        let dest = dir.join(format!("{id}.wav"));
        match std::fs::copy(path, &dest) {
            Ok(_) => Some(format!("{id}.wav")),
            Err(err) => {
                crate::applog!("compare: couldn't keep the audio: {err}");
                None
            }
        }
    });
    let duration_ms = audio.and_then(crate::stt::wav_duration_ms);
    let (tx, rx) = mpsc::channel();
    let raw = Arc::new(Mutex::new(None));
    let app = app.clone();
    *state.claim.lock().unwrap() = Some(Claim {
        tx,
        raw: raw.clone(),
        paste_ours: run.block.is_some(),
    });
    let stopped = Instant::now();
    std::thread::spawn(move || {
        // `run` is owned by this thread; its guard releases the active-run
        // count when the collector ends or unwinds.
        let ours = rx.recv_timeout(OURS_TIMEOUT).ok();
        let raw = raw.lock().unwrap().take();
        let (superwhisper, flow) = wait_for_others(&run, stopped + THEIRS_TIMEOUT);
        let our_text = ours.as_ref().map(|o| o.text.clone());
        let mut notes = Vec::new();
        if run.superwhisper && superwhisper.is_none() {
            notes.push("No new Superwhisper recording showed up.");
        }
        if run.flow && flow.is_none() {
            notes
                .push("No new Wispr Flow history entry showed up (is history turned on in Flow?).");
        }
        if ours.is_none() {
            notes.push("Mouthpiece didn't produce a transcript.");
        }
        let record = json!({
            "id": id,
            "started_at": run.started.to_rfc3339(),
            "duration_ms": duration_ms,
            "audio": audio_file,
            "mouthpiece": ours.map(|o| json!({
                "text": o.text,
                "raw": raw,
                "mode": o.mode,
                "latency_ms": o.latency_ms,
            })),
            "superwhisper": superwhisper,
            "wispr_flow": flow,
            "notes": notes,
        });
        match append(&dir, &record) {
            Ok(()) => crate::applog!("compare: saved run {id}"),
            Err(err) => crate::applog!("compare: couldn't save run {id}: {err}"),
        }
        if run.block.is_some() {
            std::thread::sleep(PASTE_GRACE);
            if let Some(ours) = our_text {
                take_back_clipboard(
                    &app,
                    &ours,
                    [&record["superwhisper"], &record["wispr_flow"]],
                );
            }
        }
    });
}

/// Waits until each app in the run has saved its result, or `deadline`.
fn wait_for_others(run: &Run, deadline: Instant) -> (Option<Value>, Option<Value>) {
    let superwhisper = run
        .superwhisper
        .then(|| wait_for(deadline, || find_superwhisper(run.started)))
        .flatten();
    let flow = run
        .flow
        .then(|| wait_for(deadline, || find_flow(run.started)))
        .flatten();
    (superwhisper, flow)
}

/// Whether the clipboard was left holding one of the other apps' results.
fn holds_their_text(clipboard: &str, theirs: [&Value; 2]) -> bool {
    theirs.iter().any(|result| {
        ["text", "raw", "formatted", "asr"].iter().any(|key| {
            result[*key]
                .as_str()
                .is_some_and(|text| !text.trim().is_empty() && text.trim() == clipboard.trim())
        })
    })
}

/// The other apps copy their text before pasting it, so after a run the
/// clipboard can hold theirs although ours is what was pasted.
fn take_back_clipboard(app: &AppHandle, ours: &str, theirs: [&Value; 2]) {
    // With "keep my clipboard" on, ours isn't meant to stay there. And
    // reading it without permission would raise macOS's paste prompt.
    if crate::config::load(app).keep_clipboard
        || !crate::pasteboard::access_behavior().allows_background()
    {
        return;
    }
    let Ok(Some(current)) = crate::pasteboard::read_text() else {
        return;
    };
    if current != ours && holds_their_text(&current, theirs) {
        if let Err(err) = crate::paste::copy_text(ours) {
            crate::applog!("compare: couldn't put our text back on the clipboard: {err}");
        }
    }
}

/// Whisper's raw text for the run being collected, before any formatting.
pub fn note_raw(app: &AppHandle, text: &str) {
    if let Some(claim) = app.state::<CompareState>().claim.lock().unwrap().as_ref() {
        *claim.raw.lock().unwrap() = Some(text.to_string());
    }
}

/// Hands Mouthpiece's finished text to the comparison, if this dictation is
/// part of one. Returns true when it shouldn't be pasted, because the other
/// apps couldn't be stopped from pasting theirs.
pub fn claim(app: &AppHandle, ours: Ours) -> bool {
    let claim = app.state::<CompareState>().claim.lock().unwrap().take();
    match claim {
        Some(claim) => {
            let _ = claim.tx.send(ours);
            !claim.paste_ours
        }
        None => false,
    }
}

/// Transcription is over. A run that never got a transcript (no speech,
/// an error, "scratch that") is saved without one.
pub fn release(app: &AppHandle) {
    drop(app.state::<CompareState>().claim.lock().unwrap().take());
}

// ---------------------------------------------------------------------------
// Reading the other apps' results

fn wait_for<T>(deadline: Instant, mut find: impl FnMut() -> Option<T>) -> Option<T> {
    loop {
        if let Some(found) = find() {
            return Some(found);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(POLL);
    }
}

fn superwhisper_recordings() -> Option<PathBuf> {
    Some(dirs_home()?.join("Documents/superwhisper/recordings"))
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// The first Superwhisper recording made since `started` that has a result.
fn find_superwhisper(started: chrono::DateTime<chrono::Utc>) -> Option<Value> {
    find_superwhisper_in(&superwhisper_recordings()?, started.timestamp())
}

fn find_superwhisper_in(recordings: &Path, started_secs: i64) -> Option<Value> {
    let mut candidates: Vec<(i64, PathBuf)> = std::fs::read_dir(recordings)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let secs: i64 = entry.file_name().to_str()?.parse().ok()?;
            (secs >= started_secs - SLACK_SECS).then(|| (secs, entry.path()))
        })
        .collect();
    candidates.sort();
    candidates.into_iter().find_map(|(_, dir)| {
        let meta: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).ok()?).ok()?;
        let text = meta.get("result")?.as_str()?;
        if text.trim().is_empty() {
            return None;
        }
        let field = |key: &str| meta.get(key).cloned().unwrap_or(Value::Null);
        Some(json!({
            "text": text,
            "raw": field("rawResult"),
            "processing_ms": field("processingTime"),
            "duration_ms": field("duration"),
            "model": field("modelName"),
            "mode": field("modeName"),
            "language_model": field("languageModelName"),
            "recording": dir.to_string_lossy(),
        }))
    })
}

fn flow_db() -> Option<PathBuf> {
    Some(dirs_home()?.join("Library/Application Support/Wispr Flow/flow.sqlite"))
}

/// Flow stamps rows like `2026-08-24 17:22:41.055 +00:00`, which sorts as
/// text.
fn flow_timestamp(at: chrono::DateTime<chrono::Utc>) -> String {
    at.format("%Y-%m-%d %H:%M:%S%.3f +00:00").to_string()
}

/// The first Wispr Flow history entry since `started` that has text.
fn find_flow(started: chrono::DateTime<chrono::Utc>) -> Option<Value> {
    let db = flow_db()?;
    if !db.exists() {
        return None;
    }
    let since = flow_timestamp(started - chrono::Duration::seconds(SLACK_SECS));
    // Read-only, so Flow's own writes are never disturbed. `since` is our
    // own formatted timestamp, never user text.
    let query = format!(
        "select timestamp, asrText, formattedText, editedText, pastedText, e2eLatency, \
         duration, status, app from History where timestamp >= '{since}' \
         and coalesce(formattedText, asrText, '') != '' order by timestamp asc limit 1;"
    );
    let uri = format!("file:{}?mode=ro", db.to_string_lossy());
    let out = std::process::Command::new("/usr/bin/sqlite3")
        .args(["-json", &uri, &query])
        .output()
        .ok()?;
    if !out.status.success() {
        crate::applog!(
            "compare: couldn't read Wispr Flow's history: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        return None;
    }
    parse_flow_rows(&String::from_utf8_lossy(&out.stdout))
}

fn parse_flow_rows(raw: &str) -> Option<Value> {
    if raw.trim().is_empty() {
        return None;
    }
    let rows: Vec<Value> = serde_json::from_str(raw).ok()?;
    let row = rows.into_iter().next()?;
    let field = |key: &str| row.get(key).cloned().unwrap_or(Value::Null);
    let text = ["pastedText", "formattedText", "asrText"]
        .iter()
        .find_map(|key| row.get(*key)?.as_str().filter(|s| !s.trim().is_empty()))?
        .to_string();
    // e2eLatency is in milliseconds (402.0 for a 1.4 s clip).
    let latency_ms = row
        .get("e2eLatency")
        .and_then(Value::as_f64)
        .map(|ms| ms.round() as u64);
    Some(json!({
        "text": text,
        "formatted": field("formattedText"),
        "asr": field("asrText"),
        "edited": field("editedText"),
        "latency_ms": latency_ms,
        "duration_s": field("duration"),
        "status": field("status"),
        "app": field("app"),
        "timestamp": field("timestamp"),
    }))
}

// ---------------------------------------------------------------------------
// Storage

fn comparisons_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("comparisons");
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't create {}: {e}", dir.display()))?;
    Ok(dir)
}

fn append(dir: &Path, record: &Value) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("runs.jsonl"))
        .map_err(|e| e.to_string())?;
    writeln!(file, "{record}").map_err(|e| e.to_string())
}

fn run_count(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("runs.jsonl"))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Commands

#[derive(Serialize)]
pub struct CompareSettings {
    enabled: bool,
    superwhisper_trigger: SuperwhisperTrigger,
    superwhisper_installed: bool,
    superwhisper_shortcut: Option<String>,
    flow_installed: bool,
    runs: usize,
    folder: Option<String>,
}

#[tauri::command]
pub fn get_compare_settings(app: AppHandle) -> CompareSettings {
    let cfg = crate::config::load(&app);
    let dir = comparisons_dir(&app).ok();
    CompareSettings {
        enabled: cfg.compare_enabled,
        superwhisper_trigger: cfg.compare_superwhisper_trigger,
        superwhisper_installed: installed(SUPERWHISPER_APP),
        superwhisper_shortcut: superwhisper_shortcut().map(shortcut_label),
        flow_installed: installed(FLOW_APP),
        runs: dir.as_deref().map_or(0, run_count),
        folder: dir.map(|d| d.to_string_lossy().to_string()),
    }
}

#[tauri::command]
pub fn set_compare_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut cfg = crate::config::load(&app);
    cfg.compare_enabled = enabled;
    crate::config::save(&app, &cfg)
}

#[tauri::command]
pub fn set_compare_superwhisper_trigger(
    app: AppHandle,
    trigger: SuperwhisperTrigger,
) -> Result<(), String> {
    let mut cfg = crate::config::load(&app);
    cfg.compare_superwhisper_trigger = trigger;
    crate::config::save(&app, &cfg)
}

#[tauri::command]
pub fn reveal_comparisons(app: AppHandle) -> Result<(), String> {
    let dir = comparisons_dir(&app)?;
    std::process::Command::new("/usr/bin/open")
        .arg(&dir)
        .status()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_superwhispers_shortcut() {
        let raw = "{\"carbonKeyCode\":49,\"mouseButtonNumbers\":[],\"carbonModifiers\":2048}\n";
        assert_eq!(parse_carbon_shortcut(raw), Some((49, 2048)));
        assert_eq!(shortcut_label((49, 2048)), "⌥Space");
        assert_eq!(shortcut_label((49, 2048 | 4096)), "⌃⌥Space");
        assert_eq!(parse_carbon_shortcut(""), None);
    }

    #[test]
    fn flow_timestamps_sort_like_flows_own() {
        let at = chrono::DateTime::parse_from_rfc3339("2026-08-24T17:22:41.055Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(flow_timestamp(at), "2026-08-24 17:22:41.055 +00:00");
        assert!(flow_timestamp(at).as_str() < "2026-08-24 17:22:41.100 +00:00");
    }

    #[test]
    fn knows_when_the_clipboard_holds_another_apps_text() {
        let superwhisper = json!({"text": "Ship it.", "raw": "um ship it"});
        let flow = json!({"text": "Ship it!", "asr": null});
        let theirs = [&superwhisper, &flow];
        assert!(holds_their_text("um ship it", theirs));
        assert!(holds_their_text("Ship it! ", theirs));
        // Something the user copied, or nothing came back from an app.
        assert!(!holds_their_text("https://example.com", theirs));
        assert!(!holds_their_text("", [&Value::Null, &Value::Null]));
    }

    #[test]
    fn reads_a_flow_row() {
        let raw = r#"[{"timestamp":"2026-12-07 15:00:01.000 +00:00","asrText":"um ship it","formattedText":"Ship it.","editedText":null,"pastedText":"Ship it.","e2eLatency":840.4,"duration":2.1,"status":"formatted","app":"Terminal"}]"#;
        let row = parse_flow_rows(raw).unwrap();
        assert_eq!(row["text"], "Ship it.");
        assert_eq!(row["asr"], "um ship it");
        assert_eq!(row["latency_ms"], 840);
        assert_eq!(parse_flow_rows(""), None);
        // Nothing pasted: falls back to the formatted text.
        let raw = r#"[{"asrText":"hi","formattedText":"Hi.","pastedText":""}]"#;
        assert_eq!(parse_flow_rows(raw).unwrap()["text"], "Hi.");
    }

    #[test]
    fn finds_the_first_superwhisper_recording_since_the_start() {
        let root = std::env::temp_dir().join(format!("compare-sw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |name: &str, result: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("meta.json"),
                json!({"result": result, "rawResult": result, "processingTime": 900, "modelName": "Ultra"})
                    .to_string(),
            )
            .unwrap();
        };
        write("1000", "too old");
        write("1999", "");
        write("2001", "this one");
        write("2050", "later");
        let found = find_superwhisper_in(&root, 2000).unwrap();
        assert_eq!(found["text"], "this one");
        assert_eq!(found["processing_ms"], 900);
        assert_eq!(find_superwhisper_in(&root, 3000), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
