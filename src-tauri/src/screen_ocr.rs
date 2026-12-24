//! Region OCR (a global shortcut that reads text from a dragged screen area),
//! opt-in Auto-OCR of copied images, and their settings. Images are held in
//! memory, or for the moment `screencapture` needs a file, in an owner-only
//! folder that is removed straight after.

use crate::config::ShortcutConfig;
use crate::ocr::{Lane, MAX_EDGE_RANGE};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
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
    /// `None` while the shortcut is switched off, so it clashes with nothing.
    active: Mutex<Option<ShortcutConfig>>,
    error: Mutex<Option<String>>,
    capturing: AtomicBool,
}

impl ScreenOcrState {
    pub fn new(cfg: &crate::config::AppConfig) -> Self {
        let shortcut = cfg
            .region_ocr_shortcut
            .clone()
            .unwrap_or_else(default_shortcut);
        Self {
            active: Mutex::new(cfg.region_ocr_enabled.then_some(shortcut)),
            error: Mutex::new(None),
            capturing: AtomicBool::new(false),
        }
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

pub fn init(app: &AppHandle, cfg: &crate::config::AppConfig) {
    if cfg.region_ocr_enabled {
        let shortcut = cfg
            .region_ocr_shortcut
            .clone()
            .unwrap_or_else(default_shortcut);
        let state = app.state::<ScreenOcrState>();
        *state.error.lock().unwrap() = crate::shortcut::register_region_ocr(app, &shortcut).err();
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
        shortcut: cfg.region_ocr_shortcut.unwrap_or_else(default_shortcut),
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
    let mut active = state.active.lock().unwrap();
    let cfg = crate::config::update(&app, |cfg| cfg.region_ocr_enabled = enabled)?;
    let shortcut = cfg.region_ocr_shortcut.unwrap_or_else(default_shortcut);
    if let Some(old) = active.take() {
        crate::shortcut::unregister(&app, &old);
    }
    // Released while registering: the collision check reads it.
    drop(active);
    let error = enabled
        .then(|| crate::shortcut::register_region_ocr(&app, &shortcut).err())
        .flatten();
    *state.active.lock().unwrap() = enabled.then_some(shortcut);
    *state.error.lock().unwrap() = error;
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
    let old = state.active.lock().unwrap().clone();
    if let Some(old) = &old {
        crate::shortcut::replace_registration(
            &app,
            old,
            &new_cfg,
            crate::shortcut::Owner::RegionOcr,
            "Region OCR",
        )?;
    }
    if let Err(err) =
        crate::config::update(&app, |cfg| cfg.region_ocr_shortcut = Some(new_cfg.clone()))
    {
        // Put the old chord back so the session matches what's on disk.
        if let Some(old) = &old {
            crate::shortcut::unregister(&app, &new_cfg);
            let _ = crate::shortcut::register_region_ocr(&app, old);
        }
        return Err(err);
    }
    if old.is_some() {
        *state.active.lock().unwrap() = Some(new_cfg.clone());
        *state.error.lock().unwrap() = None;
    }
    Ok(new_cfg)
}

fn tell(app: &AppHandle, message: impl Into<String>) {
    let _ = app.emit("transcript-copied", message.into());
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
        match region_text(&app) {
            Ok(Some(message)) => tell(&app, message),
            Ok(None) => {}
            Err(err) => tell(&app, err),
        }
        app.state::<ScreenOcrState>()
            .capturing
            .store(false, Ordering::SeqCst);
    });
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
    let secret = crate::pockets::likely_secret(&result.text);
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
    let dir = std::env::temp_dir().join(format!("mouthpiece-region-{}", uuid::Uuid::new_v4()));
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
    if !crate::config::load(app).auto_ocr {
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
    if queue(app).try_send(Copied { image, epoch }).is_err() {
        crate::applog!("auto-ocr: busy, skipped an image");
    }
}

fn queue(app: &AppHandle) -> &'static SyncSender<Copied> {
    static QUEUE: OnceLock<SyncSender<Copied>> = OnceLock::new();
    let app = app.clone();
    QUEUE.get_or_init(move || {
        let (tx, rx) = sync_channel::<Copied>(AUTO_QUEUE);
        std::thread::spawn(move || {
            while let Ok(copied) = rx.recv() {
                let cfg = crate::config::load(&app);
                if !cfg.auto_ocr || crate::pockets::epoch(&app) != copied.epoch {
                    continue;
                }
                let saved =
                    crate::ocr::recognize_bytes(copied.image, cfg.ocr_max_edge, Lane::Queued)
                        .and_then(|result| {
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
    fn a_switched_off_shortcut_matches_nothing() {
        let chord = crate::shortcut::to_shortcut(&default_shortcut()).unwrap();
        let mut cfg = crate::config::AppConfig::default();
        assert!(ScreenOcrState::new(&cfg).is_shortcut(&chord));
        cfg.region_ocr_enabled = false;
        assert!(!ScreenOcrState::new(&cfg).is_shortcut(&chord));
    }
}
