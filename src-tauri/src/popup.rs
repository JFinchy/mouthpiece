//! The floating clipboard popup (⌥V): a borderless, non-activating panel that
//! takes the keyboard without switching apps, so a paste lands where you
//! were. Built on first use, so it can't affect startup or dictation.
//!
//! It asks to be left out of screen captures, but macOS 15 and later ignore
//! that for ScreenCaptureKit, so nothing here may promise it.

use crate::config::ShortcutConfig;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "popup";
const SIZE: (f64, f64) = (920.0, 580.0);

pub fn default_shortcut() -> ShortcutConfig {
    ShortcutConfig {
        meta: false,
        ctrl: false,
        alt: true,
        shift: false,
        code: "KeyV".to_string(),
    }
}

#[derive(Default)]
pub struct PopupState {
    /// The registered chord; `None` when switched off or it failed.
    active: Mutex<Option<ShortcutConfig>>,
    error: Mutex<Option<String>>,
    /// The app that was in front when the popup opened.
    target: Mutex<Option<i32>>,
    /// The Touch ID sheet takes focus; the popup mustn't close for that.
    authenticating: AtomicBool,
}

impl PopupState {
    pub fn is_shortcut(&self, candidate: &tauri_plugin_global_shortcut::Shortcut) -> bool {
        self.active
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|cfg| crate::shortcut::to_shortcut(cfg).ok())
            .is_some_and(|shortcut| shortcut == *candidate)
    }

    fn record(&self, chord: ShortcutConfig, result: Result<(), String>) {
        *self.active.lock().unwrap() = result.is_ok().then_some(chord);
        *self.error.lock().unwrap() = result.err();
    }
}

fn configured(cfg: &crate::config::AppConfig) -> ShortcutConfig {
    cfg.popup_shortcut.clone().unwrap_or_else(default_shortcut)
}

pub fn init(app: &AppHandle, cfg: &crate::config::AppConfig) {
    if cfg.popup_enabled {
        let chord = configured(cfg);
        let result = crate::shortcut::register_popup(app, &chord);
        app.state::<PopupState>().record(chord, result);
    }
}

#[cfg(target_os = "macos")]
mod panel {
    use objc2::runtime::AnyObject;
    use objc2::{define_class, ClassType};
    use objc2_app_kit::{NSPanel, NSWindow, NSWindowCollectionBehavior as B, NSWindowStyleMask};

    define_class!(
        // SAFETY: NSPanel may be subclassed, and this adds no state.
        #[unsafe(super(NSPanel))]
        #[name = "MouthpiecePopupPanel"]
        struct PopupPanel;

        impl PopupPanel {
            // A borderless window can't take typing unless it says so.
            #[unsafe(method(canBecomeKeyWindow))]
            fn can_become_key(&self) -> bool {
                true
            }

            #[unsafe(method(canBecomeMainWindow))]
            fn can_become_main(&self) -> bool {
                false
            }
        }
    );

    define_class!(
        // SAFETY: as above.
        #[unsafe(super(NSPanel))]
        #[name = "MouthpieceToastPanel"]
        struct ToastPanel;

        impl ToastPanel {
            // Clicking a tag must leave the keyboard where the user is typing.
            #[unsafe(method(canBecomeKeyWindow))]
            fn can_become_key(&self) -> bool {
                false
            }

            #[unsafe(method(canBecomeMainWindow))]
            fn can_become_main(&self) -> bool {
                false
            }
        }
    );

    /// Turns the window Tauri made into a non-activating panel. Only one that
    /// `takes_keyboard` can ever become key. Main thread.
    pub fn convert(window: &tauri::WebviewWindow, takes_keyboard: bool) -> Result<(), String> {
        let pointer = window.ns_window().map_err(|e| e.to_string())?;
        // SAFETY: the pointer is this live window. NSPanel adds no storage
        // over NSWindow that the object would lack, and we're on the main
        // thread.
        unsafe {
            let class = if takes_keyboard {
                PopupPanel::class()
            } else {
                ToastPanel::class()
            };
            AnyObject::set_class(&*(pointer as *const AnyObject), class);
            let ns_window: &NSWindow = &*(pointer as *const NSWindow);
            ns_window.setStyleMask(ns_window.styleMask() | NSWindowStyleMask::NonactivatingPanel);
            ns_window.setCollectionBehavior(
                B::CanJoinAllSpaces | B::FullScreenAuxiliary | B::IgnoresCycle,
            );
            // Above full-screen apps' own content.
            ns_window.setLevel(objc2_app_kit::NSStatusWindowLevel);
            ns_window.setHidesOnDeactivate(false);
            // Setting the style mask after creation doesn't tell the window
            // server, so a click would still activate this app. AppKit has no
            // public call for that.
            let selector = objc2::sel!(_setPreventsActivation:);
            let responds: bool = objc2::msg_send![ns_window, respondsToSelector: selector];
            if responds {
                let _: () = objc2::msg_send![ns_window, _setPreventsActivation: true];
            }
        }
        Ok(())
    }
}

/// Hands the mouse-down on to a native drag session.
pub fn start_drag(app: &AppHandle, payload: String, is_files: bool) -> Result<(), String> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        #[cfg(target_os = "macos")]
        if let Some(pointer) = handle
            .get_webview_window(LABEL)
            .and_then(|window| window.ns_window().ok())
        {
            extern "C" {
                fn mp_window_start_drag(
                    window: *mut std::ffi::c_void,
                    bytes: *const u8,
                    count: usize,
                    is_files: bool,
                );
            }
            // SAFETY: a live window on the main thread; the slice outlives
            // the call, which copies it.
            unsafe { mp_window_start_drag(pointer, payload.as_ptr(), payload.len(), is_files) };
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (handle, payload, is_files);
    })
    .map_err(|e| format!("Couldn't start the drag: {e}"))
}

/// A panel that doesn't activate the app, but takes keys once clicked.
/// Main thread.
pub fn make_key_panel(window: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    panel::convert(window, true)?;
    Ok(())
}

/// A panel that neither activates the app nor takes the keyboard. Main thread.
pub fn make_passive_panel(window: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    panel::convert(window, false)?;
    Ok(())
}

/// Shows a panel and leaves the keyboard where it is. Main thread only.
pub fn order_front_without_focus(window: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let pointer = window.ns_window().map_err(|e| e.to_string())?;
        // SAFETY: this live window, on the main thread.
        let ns_window: &objc2_app_kit::NSWindow = unsafe { &*(pointer as *const _) };
        ns_window.orderFrontRegardless();
    }
    #[cfg(not(target_os = "macos"))]
    window.show().map_err(|e| e.to_string())?;
    Ok(())
}

/// Main thread only.
fn build(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        return Ok(window);
    }
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::default())
        .title("Mouthpiece Clipboard")
        .inner_size(SIZE.0, SIZE.1)
        .decorations(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .content_protected(true)
        .visible(false)
        .focused(false)
        .center()
        .build()
        .map_err(|e| format!("Couldn't open the clipboard popup: {e}"))?;
    #[cfg(target_os = "macos")]
    panel::convert(&window, true)?;
    let blurred = window.clone();
    window.on_window_event(move |event| {
        // Clicking anywhere else puts it away.
        let authenticating = || {
            blurred
                .state::<PopupState>()
                .authenticating
                .load(Ordering::SeqCst)
        };
        if matches!(event, tauri::WindowEvent::Focused(false)) && !authenticating() {
            let _ = blurred.hide();
            crate::cli_server::end_popup_voice(blurred.app_handle(), true);
        }
    });
    Ok(window)
}

#[cfg(target_os = "macos")]
fn frontmost_other_app() -> Option<i32> {
    let pid = objc2_app_kit::NSWorkspace::sharedWorkspace()
        .frontmostApplication()?
        .processIdentifier();
    (pid != std::process::id() as i32).then_some(pid)
}

/// Should this app have become active anyway, hands the keyboard back.
#[cfg(target_os = "macos")]
fn reactivate_target(app: &AppHandle) {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
    let Some(pid) = *app.state::<PopupState>().target.lock().unwrap() else {
        return;
    };
    if !NSRunningApplication::currentApplication().isActive() {
        return;
    }
    if let Some(target) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        target.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

#[cfg(not(target_os = "macos"))]
fn frontmost_other_app() -> Option<i32> {
    None
}

#[cfg(not(target_os = "macos"))]
fn reactivate_target(_app: &AppHandle) {}

fn show_now(app: &AppHandle) {
    // Read before building: creating a webview can activate this app.
    *app.state::<PopupState>().target.lock().unwrap() = frontmost_other_app();
    match build(app) {
        Ok(window) => {
            let _ = window.center();
            // This makes the panel key. `set_focus` would activate the app.
            let _ = window.show();
            let _ = window.emit("popup-shown", ());
        }
        Err(err) => crate::screen_ocr::notice(app, err, true),
    }
}

/// Asks for Touch ID without losing the popup to the system sheet.
pub fn authenticate(app: &AppHandle, reason: &str) -> Result<(), String> {
    let state = app.state::<PopupState>();
    state.authenticating.store(true, Ordering::SeqCst);
    let result = crate::privacy::authenticate(reason);
    state.authenticating.store(false, Ordering::SeqCst);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle
            .get_webview_window(LABEL)
            .filter(|w| w.is_visible().unwrap_or(false))
        {
            let _ = window.show();
        }
    });
    result
}

pub fn toggle(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        match handle
            .get_webview_window(LABEL)
            .filter(|w| w.is_visible().unwrap_or(false))
        {
            Some(window) => {
                let _ = window.hide();
                crate::cli_server::end_popup_voice(&handle, true);
            }
            None => show_now(&handle),
        }
    });
}

#[tauri::command]
pub fn show_popup(app: AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || show_now(&handle));
}

#[tauri::command]
pub fn hide_popup(app: AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
    crate::cli_server::end_popup_voice(&app, true);
}

#[tauri::command]
pub fn stop_voice_command(app: AppHandle) {
    crate::cli_server::end_popup_voice(&app, false);
}

/// Closes the popup, which hands the keyboard back to the app in front, then
/// pastes there. Call from a worker thread.
pub fn paste_into_front_app(app: &AppHandle, text: &str) -> Result<(), String> {
    if !crate::paste::accessibility_trusted() {
        crate::paste::copy_text(text)?;
        return Err("Copied. Allow Accessibility for Mouthpiece to paste directly.".to_string());
    }
    hide_and_wait(app);
    crate::paste::paste_text(text)
}

fn hide_and_wait(app: &AppHandle) {
    hide_popup(app.clone());
    reactivate_target(app);
    std::thread::sleep(std::time::Duration::from_millis(80));
}

/// Like `paste_into_front_app`, for a picture or files already copied.
pub fn paste_clipboard(app: &AppHandle) -> Result<(), String> {
    if !crate::paste::accessibility_trusted() {
        return Err("Copied. Allow Accessibility for Mouthpiece to paste directly.".to_string());
    }
    hide_and_wait(app);
    crate::paste::press_paste()
}

#[derive(Serialize)]
pub struct PopupSettings {
    enabled: bool,
    keep_images: bool,
    compress_images: bool,
    ai_tagging: bool,
    agent_clipboard: bool,
    shortcut: ShortcutConfig,
    shortcut_error: Option<String>,
}

#[tauri::command(async)]
pub fn get_popup_settings(app: AppHandle, state: State<PopupState>) -> PopupSettings {
    let cfg = crate::config::load(&app);
    PopupSettings {
        enabled: cfg.popup_enabled,
        keep_images: cfg.keep_images,
        compress_images: cfg.compress_images,
        ai_tagging: cfg.ai_tagging,
        agent_clipboard: cfg.agent_clipboard,
        shortcut: configured(&cfg),
        shortcut_error: state.error.lock().unwrap().clone(),
    }
}

#[tauri::command]
pub fn set_popup_enabled(
    app: AppHandle,
    enabled: bool,
    state: State<PopupState>,
) -> Result<(), String> {
    let cfg = crate::config::update(&app, |cfg| cfg.popup_enabled = enabled)?;
    let old = state.active.lock().unwrap().take();
    if let Some(old) = old {
        crate::shortcut::unregister(&app, &old);
    }
    if enabled {
        let chord = configured(&cfg);
        let result = crate::shortcut::register_popup(&app, &chord);
        state.record(chord, result);
    } else {
        *state.error.lock().unwrap() = None;
    }
    Ok(())
}

#[tauri::command]
pub fn set_keep_images(app: AppHandle, enabled: bool) -> Result<(), String> {
    crate::config::update(&app, |cfg| cfg.keep_images = enabled).map(|_| ())
}

#[tauri::command]
pub fn set_compress_images(app: AppHandle, enabled: bool) -> Result<(), String> {
    crate::config::update(&app, |cfg| cfg.compress_images = enabled).map(|_| ())
}

#[tauri::command]
pub fn set_ai_tagging(app: AppHandle, enabled: bool) -> Result<(), String> {
    crate::config::update(&app, |cfg| cfg.ai_tagging = enabled).map(|_| ())
}

#[tauri::command]
pub fn set_agent_clipboard(app: AppHandle, enabled: bool) -> Result<(), String> {
    crate::config::update(&app, |cfg| cfg.agent_clipboard = enabled).map(|_| ())
}

#[tauri::command]
pub fn set_popup_shortcut(
    app: AppHandle,
    new_cfg: ShortcutConfig,
    state: State<PopupState>,
) -> Result<ShortcutConfig, String> {
    crate::shortcut::validate_shortcut_available(&app, &new_cfg, crate::shortcut::Owner::Popup)?;
    let enabled = crate::config::load(&app).popup_enabled;
    let old = state.active.lock().unwrap().clone();
    let changed = old.as_ref() != Some(&new_cfg);
    if enabled && changed {
        crate::shortcut::register_popup(&app, &new_cfg)?;
    }
    if let Err(err) = crate::config::update(&app, |cfg| cfg.popup_shortcut = Some(new_cfg.clone()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_v_is_the_default_and_only_a_registered_chord_matches() {
        let chord = crate::shortcut::to_shortcut(&default_shortcut()).unwrap();
        let state = PopupState::default();
        assert!(!state.is_shortcut(&chord));
        state.record(default_shortcut(), Ok(()));
        assert!(state.is_shortcut(&chord));
    }
}
