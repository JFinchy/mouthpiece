//! The short "Added to Pocket" toast with one-click tag suggestions. A
//! non-activating panel that is shown without taking the keyboard.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "toast";
const SIZE: (f64, f64) = (440.0, 56.0);
const SHOWN_FOR: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub struct ToastState {
    content: Mutex<Option<Toast>>,
    /// Bumped on every show, so an older timer can't hide a newer toast.
    shown: AtomicU64,
    hovered: AtomicBool,
}

#[derive(Clone, Serialize)]
pub struct Toast {
    pub id: String,
    pub message: String,
    pub suggestions: Vec<String>,
}

/// Main thread only.
fn present(app: &AppHandle) -> Result<(), String> {
    let window = match app.get_webview_window(LABEL) {
        Some(window) => window,
        None => {
            let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::default())
                .title("Mouthpiece")
                .inner_size(SIZE.0, SIZE.1)
                .decorations(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .content_protected(true)
                .accept_first_mouse(true)
                .visible(false)
                .focused(false)
                .build()
                .map_err(|e| e.to_string())?;
            crate::popup::make_passive_panel(&window)?;
            window
        }
    };
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let scale = monitor.scale_factor();
        let size = monitor.size().to_logical::<f64>(scale);
        let _ = window.set_position(tauri::LogicalPosition::new(
            (size.width - SIZE.0) / 2.0,
            size.height - SIZE.1 - 120.0,
        ));
    }
    let _ = window.emit("toast-shown", ());
    crate::popup::order_front_without_focus(&window)
}

/// Shows the toast; `false` if it couldn't, so the caller can say so another way.
pub fn show(app: &AppHandle, toast: Toast) {
    let state = app.state::<ToastState>();
    *state.content.lock().unwrap() = Some(toast);
    state.hovered.store(false, Ordering::SeqCst);
    let shown = state.shown.fetch_add(1, Ordering::SeqCst) + 1;
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(err) = present(&handle) {
            crate::applog!("toast: {err}");
        }
    });
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(SHOWN_FOR);
        let state = app.state::<ToastState>();
        if state.shown.load(Ordering::SeqCst) != shown {
            return;
        }
        // Stays while the pointer is on it.
        if !state.hovered.load(Ordering::SeqCst) {
            return hide_toast(app.clone());
        }
    });
}

#[tauri::command]
pub fn get_toast(app: AppHandle, state: State<ToastState>) -> Option<Toast> {
    if crate::privacy::history_locked(&app) {
        return None;
    }
    state.content.lock().unwrap().clone()
}

#[tauri::command]
pub fn hover_toast(hovered: bool, state: State<ToastState>) {
    state.hovered.store(hovered, Ordering::SeqCst);
}

#[tauri::command]
pub fn hide_toast(app: AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
}
