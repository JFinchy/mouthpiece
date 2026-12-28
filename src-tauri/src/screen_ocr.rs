//! Region OCR (a global shortcut that reads text from a dragged screen area),
//! opt-in Auto-OCR of copied images, and their settings. Images are held in
//! memory, or for the moment `screencapture` needs a file, in an owner-only
//! folder that is removed straight after.

use crate::config::ShortcutConfig;
use crate::ocr::{Lane, MAX_EDGE_RANGE};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager, State};

/// Copied images waiting to be read. Past this, new ones are dropped.
const AUTO_QUEUE: usize = 4;

pub fn default_shortcut() -> ShortcutConfig {
    ShortcutConfig {
        meta: true,
        ctrl: false,
        alt: false,
        shift: true,
        code: "KeyO".to_string(),
    }
}

pub struct ScreenOcrState {
    /// The chord this feature has actually registered. Only this one is ever
    /// matched or unregistered: a configured chord that failed to register
    /// belongs to someone else, such as push-to-talk.
    active: Mutex<Option<ShortcutConfig>>,
    error: Mutex<Option<String>>,
    capturing: AtomicBool,
}

impl ScreenOcrState {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(None),
            error: Mutex::new(None),
            capturing: AtomicBool::new(false),
        }
    }

    /// Records how registering `chord` went.
    fn record(&self, chord: ShortcutConfig, result: Result<(), String>) {
        *self.active.lock().unwrap() = result.is_ok().then_some(chord);
        *self.error.lock().unwrap() = result.err();
    }

    pub fn is_shortcut(&self, candidate: &tauri_plugin_global_shortcut::Shortcut) -> bool {
        self.active
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|cfg| crate::shortcut::to_shortcut(cfg).ok())
            .is_some_and(|shortcut| shortcut == *candidate)
    }
}

fn configured(cfg: &crate::config::AppConfig) -> ShortcutConfig {
    cfg.region_ocr_shortcut
        .clone()
        .unwrap_or_else(default_shortcut)
}

pub fn init(app: &AppHandle, cfg: &crate::config::AppConfig) {
    sweep_captures();
    if cfg.region_ocr_enabled {
        let chord = configured(cfg);
        let result = crate::shortcut::register_region_ocr(app, &chord);
        app.state::<ScreenOcrState>().record(chord, result);
    }
}

#[derive(Serialize)]
pub struct OcrSettings {
    max_edge: u32,
    auto_ocr: bool,
    region_enabled: bool,
    shortcut: ShortcutConfig,
    shortcut_error: Option<String>,
}

#[tauri::command(async)]
pub fn get_ocr_settings(app: AppHandle, state: State<ScreenOcrState>) -> OcrSettings {
    let cfg = crate::config::load(&app);
    OcrSettings {
        max_edge: cfg.ocr_max_edge,
        auto_ocr: cfg.auto_ocr,
        region_enabled: cfg.region_ocr_enabled,
        shortcut: configured(&cfg),
        shortcut_error: state.error.lock().unwrap().clone(),
    }
}

#[tauri::command(async)]
pub fn set_ocr_max_edge(app: AppHandle, max_edge: u32) -> Result<(), String> {
    if !MAX_EDGE_RANGE.contains(&max_edge) {
        return Err(format!(
            "Choose between {} and {} pixels.",
            MAX_EDGE_RANGE.start(),
            MAX_EDGE_RANGE.end()
        ));
    }
    crate::config::update(&app, |cfg| cfg.ocr_max_edge = max_edge)?;
    Ok(())
}

#[tauri::command(async)]
pub fn set_auto_ocr(app: AppHandle, enabled: bool) -> Result<(), String> {
    crate::config::update(&app, |cfg| cfg.auto_ocr = enabled)?;
    Ok(())
}

#[tauri::command]
pub fn set_region_ocr_enabled(
    app: AppHandle,
    enabled: bool,
    state: State<ScreenOcrState>,
) -> Result<(), String> {
    let cfg = crate::config::update(&app, |cfg| cfg.region_ocr_enabled = enabled)?;
    // Taken in its own statement: registering reads this lock again.
    let old = state.active.lock().unwrap().take();
    if let Some(old) = old {
        crate::shortcut::unregister(&app, &old);
    }
    if enabled {
        let chord = configured(&cfg);
        let result = crate::shortcut::register_region_ocr(&app, &chord);
        state.record(chord, result);
    } else {
        *state.error.lock().unwrap() = None;
    }
    Ok(())
}

#[tauri::command]
pub fn set_region_ocr_shortcut(
    app: AppHandle,
    new_cfg: ShortcutConfig,
    state: State<ScreenOcrState>,
) -> Result<ShortcutConfig, String> {
    crate::shortcut::validate_shortcut_available(
        &app,
        &new_cfg,
        crate::shortcut::Owner::RegionOcr,
    )?;
    let enabled = crate::config::load(&app).region_ocr_enabled;
    let old = state.active.lock().unwrap().clone();
    let changed = old.as_ref() != Some(&new_cfg);
    // Register the new chord before letting go of the old one.
    if enabled && changed {
        crate::shortcut::register_region_ocr(&app, &new_cfg)?;
    }
    if let Err(err) =
        crate::config::update(&app, |cfg| cfg.region_ocr_shortcut = Some(new_cfg.clone()))
    {
        if enabled && changed {
            crate::shortcut::unregister(&app, &new_cfg);
        }
        return Err(err);
    }
    if enabled {
        if let Some(old) = old.filter(|_| changed) {
            crate::shortcut::unregister(&app, &old);
        }
        state.record(new_cfg.clone(), Ok(()));
    }
    Ok(new_cfg)
}

/// A message for the widget that says nothing about any dictation.
pub fn notice(app: &AppHandle, message: impl Into<String>, error: bool) {
    #[derive(Clone, Serialize)]
    struct Notice {
        message: String,
        error: bool,
    }
    let message = message.into();
    let _ = app.emit("widget-notice", Notice { message, error });
}

#[tauri::command]
pub fn capture_region_ocr(app: AppHandle) {
    capture_region(&app);
}

/// Returns at once; the capture and OCR run on their own thread.
pub fn capture_region(app: &AppHandle) {
    let state = app.state::<ScreenOcrState>();
    if state.capturing.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        // Cleared however the thread ends, or a panic would disable capture.
        let _done = ClearOnDrop(&app);
        match region_text(&app) {
            Ok(Some(message)) => notice(&app, message, false),
            Ok(None) => {}
            Err(err) => notice(&app, err, true),
        }
    });
}

struct ClearOnDrop<'a>(&'a AppHandle);

impl Drop for ClearOnDrop<'_> {
    fn drop(&mut self) {
        self.0
            .state::<ScreenOcrState>()
            .capturing
            .store(false, Ordering::SeqCst);
    }
}

const CAPTURE_PREFIX: &str = "mouthpiece-region-";

/// Removes captures a quit left behind.
fn sweep_captures() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(CAPTURE_PREFIX)
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// What to say about a finished region capture; `None` when it was cancelled.
fn region_text(app: &AppHandle) -> Result<Option<String>, String> {
    let epoch = crate::pockets::epoch(app);
    let Some(image) = select_region()? else {
        return Ok(None);
    };
    let max_edge = crate::config::load(app).ocr_max_edge;
    let result = crate::ocr::recognize_bytes(image, max_edge, Lane::Queued)?;
    if result.text.is_empty() {
        return Ok(Some("No text found in that area".to_string()));
    }
    let secret = crate::secrets::likely_secret(&result.text);
    if secret {
        crate::pasteboard::write_concealed_text(&result.text)?;
    } else {
        crate::paste::copy_text(&result.text)?;
    }
    let kept = crate::pockets::save_recognized_text(app, &result.text, epoch)?;
    let outcome = if secret {
        "Copied text · looks like a secret, so it isn't stored"
    } else if kept {
        "Copied text · added to history"
    } else {
        "Copied text"
    };
    Ok(Some(match result.note {
        Some(note) => format!("{outcome} · {note}"),
        None => outcome.to_string(),
    }))
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// Lets the user drag out an area (Esc cancels) and returns it as PNG bytes.
#[cfg(target_os = "macos")]
fn select_region() -> Result<Option<Vec<u8>>, String> {
    use std::os::unix::fs::DirBuilderExt;

    // SAFETY: neither function takes arguments.
    if !unsafe { CGPreflightScreenCaptureAccess() } {
        unsafe { CGRequestScreenCaptureAccess() };
        return Err("Allow Screen Recording for Mouthpiece to use Region OCR".to_string());
    }
    let dir = std::env::temp_dir().join(format!("{CAPTURE_PREFIX}{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("Couldn't prepare the capture: {e}"))?;
    let path = dir.join("region.png");
    let status = std::process::Command::new("/usr/sbin/screencapture")
        .args(["-i", "-x"])
        .arg(&path)
        .status();
    let image = std::fs::read(&path).ok();
    let _ = std::fs::remove_dir_all(&dir);
    status.map_err(|e| format!("Couldn't capture the screen: {e}"))?;
    Ok(image)
}

#[cfg(not(target_os = "macos"))]
fn select_region() -> Result<Option<Vec<u8>>, String> {
    Err("Region OCR needs macOS".to_string())
}

struct Copied {
    image: Vec<u8>,
    epoch: u64,
}

/// Called by the clipboard monitor for a new value with no text. Reads the
/// image now, while it is still on the clipboard, and queues the OCR.
pub fn clipboard_image_changed(app: &AppHandle, generation: i64, epoch: u64) {
    let cfg = crate::config::load(app);
    if !cfg.auto_ocr && !cfg.keep_images && !cfg.compress_images {
        return;
    }
    // No image, a copied file, or a private value: nothing to read.
    let Ok(image) = crate::pasteboard::read_image_bytes() else {
        return;
    };
    // The bytes must belong to the value whose markers were checked.
    if crate::pasteboard::change_count() != Ok(generation) {
        return;
    }
    let mut copied = Copied { image, epoch };
    if cfg.compress_images {
        // Its own thread: a picture being read mustn't hold up the next one.
        match compressor(app).try_send((copied, generation)) {
            Ok(()) => return,
            Err(TrySendError::Full(back) | TrySendError::Disconnected(back)) => copied = back.0,
        }
    }
    pass_on(app, copied);
}

/// Hands a copied picture to history and OCR, if either wants it.
fn pass_on(app: &AppHandle, copied: Copied) {
    let cfg = crate::config::load(app);
    if (cfg.auto_ocr || cfg.keep_images) && queue(app).try_send(copied).is_err() {
        crate::applog!("auto-ocr: busy, skipped an image");
    }
}

fn compressor(app: &AppHandle) -> &'static SyncSender<(Copied, i64)> {
    static QUEUE: OnceLock<SyncSender<(Copied, i64)>> = OnceLock::new();
    let app = app.clone();
    QUEUE.get_or_init(move || {
        let (tx, rx) = sync_channel::<(Copied, i64)>(AUTO_QUEUE);
        std::thread::spawn(move || {
            while let Ok((mut copied, generation)) = rx.recv() {
                if crate::pockets::epoch(&app) != copied.epoch {
                    continue;
                }
                let started = std::time::Instant::now();
                if let Some(small) = crate::compress::png(&copied.image) {
                    // Switched off while this one was being compressed.
                    if crate::config::load(&app).compress_images {
                        let before = copied.image.len();
                        match crate::pasteboard::replace_image(generation, small.clone()) {
                            Ok(replaced) => crate::applog!(
                                "compress: {} KB to {} KB in {} ms, clipboard {}",
                                before / 1024,
                                small.len() / 1024,
                                started.elapsed().as_millis(),
                                if replaced {
                                    "replaced"
                                } else {
                                    "left as it was"
                                },
                            ),
                            Err(err) => crate::applog!("compress: {err}"),
                        }
                        copied.image = small;
                    }
                }
                pass_on(&app, copied);
            }
        });
        tx
    })
}

fn queue(app: &AppHandle) -> &'static SyncSender<Copied> {
    static QUEUE: OnceLock<SyncSender<Copied>> = OnceLock::new();
    let app = app.clone();
    QUEUE.get_or_init(move || {
        let (tx, rx) = sync_channel::<Copied>(AUTO_QUEUE);
        std::thread::spawn(move || {
            while let Ok(copied) = rx.recv() {
                let cfg = crate::config::load(&app);
                if crate::pockets::epoch(&app) != copied.epoch {
                    continue;
                }
                if cfg.keep_images {
                    if let Err(err) = crate::pockets::save_image(&app, &copied.image, copied.epoch)
                    {
                        crate::applog!("clipboard: {err}");
                    }
                }
                if !cfg.auto_ocr {
                    continue;
                }
                let saved =
                    crate::ocr::recognize_bytes(copied.image, cfg.ocr_max_edge, Lane::Queued)
                        .and_then(|result| {
                            // Switched off while this image was being read.
                            if !crate::config::load(&app).auto_ocr {
                                return Ok(false);
                            }
                            crate::pockets::save_recognized_text(&app, &result.text, copied.epoch)
                        });
                if let Err(err) = saved {
                    crate::applog!("auto-ocr: {err}");
                }
            }
        });
        tx
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_shift_command_o() {
        let shortcut = default_shortcut();
        assert!(shortcut.meta && shortcut.shift && !shortcut.alt && !shortcut.ctrl);
        assert!(crate::shortcut::to_shortcut(&shortcut).is_ok());
    }

    #[test]
    fn a_chord_that_failed_to_register_is_never_claimed() {
        let chord = crate::shortcut::to_shortcut(&default_shortcut()).unwrap();
        let state = ScreenOcrState::new();
        assert!(!state.is_shortcut(&chord));
        state.record(default_shortcut(), Err("push-to-talk has it".into()));
        assert!(!state.is_shortcut(&chord));
        assert!(state.active.lock().unwrap().is_none());
        state.record(default_shortcut(), Ok(()));
        assert!(state.is_shortcut(&chord));
    }
}
