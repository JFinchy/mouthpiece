use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

/// How much the floating widget shows. The window itself isn't
/// user-resizable (no titlebar, no drag handles — see tauri.conf.json), so
/// switching modes resizes it programmatically instead.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WidgetMode {
    /// Icon-only recording button. No status text, no settings button —
    /// errors surface as a color change plus a native tooltip on hover.
    /// Settings is still reachable via the tray menu.
    Minimal,
    /// The original pill: button, one line of status/flash text, settings
    /// gear. Default. Auto-grows temporarily (see WidgetView.tsx) when an
    /// error/status message is too long to fit on one line, instead of
    /// silently truncating it.
    #[default]
    Compact,
    /// Larger fixed panel: full status line, a persistent (not
    /// auto-dismissing) wrapped message area, and the active app-mode —
    /// for when you want the detail visible at a glance rather than
    /// digging through Settings > Logs after the fact.
    Detailed,
    /// Slim capsule: status dot and live waveform; text on hover.
    Pill,
    /// Docked top-center under the menu bar (or notch), Dynamic Island
    /// style: small when idle, wider while recording or working. Always
    /// re-centered there, not draggable.
    Notch,
    /// A card that shows your words as you speak (live transcription),
    /// then what was pasted.
    Caption,
    /// Compact with a second line: mic, and the mode for the next dictation.
    Stacked,
}

/// Every style, in the order the pickers show them.
pub const ALL_MODES: [WidgetMode; 7] = [
    WidgetMode::Minimal,
    WidgetMode::Pill,
    WidgetMode::Compact,
    WidgetMode::Stacked,
    WidgetMode::Notch,
    WidgetMode::Caption,
    WidgetMode::Detailed,
];

impl WidgetMode {
    /// Logical-pixel size for the base state of each mode. Compact grows
    /// further at runtime (frontend-driven) while an error/status message
    /// is showing; this is its resting size.
    pub fn base_size(self) -> (f64, f64) {
        match self {
            WidgetMode::Minimal => (46.0, 46.0),
            WidgetMode::Compact => (280.0, 60.0),
            WidgetMode::Detailed => (320.0, 170.0),
            WidgetMode::Pill => (156.0, 34.0),
            WidgetMode::Notch => (184.0, 32.0),
            WidgetMode::Caption => (380.0, 116.0),
            WidgetMode::Stacked => (280.0, 66.0),
        }
    }

    /// Name in the menu bar's "Widget style" menu.
    pub fn label(self) -> &'static str {
        match self {
            WidgetMode::Minimal => "Minimal",
            WidgetMode::Pill => "Pill",
            WidgetMode::Compact => "Compact",
            WidgetMode::Stacked => "Compact, two-line",
            WidgetMode::Notch => "Notch",
            WidgetMode::Caption => "Live caption",
            WidgetMode::Detailed => "Detailed",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            WidgetMode::Minimal => "minimal",
            WidgetMode::Pill => "pill",
            WidgetMode::Compact => "compact",
            WidgetMode::Stacked => "stacked",
            WidgetMode::Notch => "notch",
            WidgetMode::Caption => "caption",
            WidgetMode::Detailed => "detailed",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        ALL_MODES.into_iter().find(|m| m.id() == id)
    }
}

pub fn apply_size(app: &AppHandle, width: f64, height: f64) {
    if let Some(window) = app.get_webview_window("widget") {
        let _ = window.set_size(tauri::LogicalSize::new(width, height));
        if crate::config::load(app).widget_mode == WidgetMode::Notch {
            dock_top_center(&window, width);
        }
    }
}

/// Notch style: centered under the menu bar of the screen the widget is
/// on, re-done on every resize so it grows from the middle.
fn dock_top_center(window: &tauri::WebviewWindow, width: f64) {
    let Some(monitor) = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())
    else {
        return;
    };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let logical_x = area.position.x as f64 / scale + (area.size.width as f64 / scale - width) / 2.0;
    let logical_y = area.position.y as f64 / scale;
    let _ = window.set_position(tauri::LogicalPosition::new(
        logical_x.round(),
        logical_y.round(),
    ));
}

#[tauri::command]
pub fn get_widget_mode(app: AppHandle) -> WidgetMode {
    crate::config::load(&app).widget_mode
}

#[tauri::command]
pub fn set_widget_mode(app: AppHandle, mode: WidgetMode) {
    set_mode(&app, mode);
}

/// Switches style from anywhere: Settings, the widget's hover menu, or the
/// menu bar's "Widget style" menu.
pub fn set_mode(app: &AppHandle, mode: WidgetMode) {
    let mut cfg = crate::config::load(app);
    cfg.widget_mode = mode;
    let _ = crate::config::save(app, &cfg);

    let (width, height) = mode.base_size();
    apply_size(app, width, height);
    let _ = app.emit("widget-mode-changed", mode);
    crate::sync_widget_style_menu(app, mode);
}

/// Lets the widget itself request a temporary size override (compact
/// mode's auto-grow for long messages) without going through the
/// persisted-mode path — this doesn't change the saved `widget_mode` or
/// notify other windows, it's purely "resize my own window right now".
#[tauri::command]
pub fn set_widget_size(app: AppHandle, width: f64, height: f64) {
    apply_size(&app, width, height);
}

/// Logical-pixel work-area rectangle for a connected monitor.
#[derive(Clone, Copy, Debug)]
struct LogicalRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Returns true when at least `MIN_VISIBLE` logical pixels of the widget overlap
/// some connected monitor's work area.
fn position_is_on_any_monitor(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    monitors: &[LogicalRect],
) -> bool {
    const MIN_VISIBLE: f64 = 24.0;
    let req_w = width.min(MIN_VISIBLE);
    let req_h = height.min(MIN_VISIBLE);
    monitors.iter().any(|m| {
        let overlap_w = (x + width).min(m.x + m.width) - x.max(m.x);
        let overlap_h = (y + height).min(m.y + m.height) - y.max(m.y);
        overlap_w >= req_w && overlap_h >= req_h
    })
}

fn available_work_areas(window: &tauri::WebviewWindow) -> Vec<LogicalRect> {
    window
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let scale = m.scale_factor();
            let area = m.work_area();
            LogicalRect {
                x: area.position.x as f64 / scale,
                y: area.position.y as f64 / scale,
                width: area.size.width as f64 / scale,
                height: area.size.height as f64 / scale,
            }
        })
        .collect()
}

/// Applies `saved_pos` if it still lies on a connected monitor, otherwise
/// centers the widget on the primary display so unplugging an external monitor
/// never strands the HUD off-screen.
pub fn apply_position_on_screen(
    window: &tauri::WebviewWindow,
    saved_pos: Option<(f64, f64)>,
    width: f64,
    height: f64,
) {
    let monitors = available_work_areas(window);
    if let Some((x, y)) = saved_pos {
        if monitors.is_empty() || position_is_on_any_monitor(x, y, width, height, &monitors) {
            let _ = window.set_position(tauri::LogicalPosition::new(x, y));
            return;
        }
        crate::applog!(
            "widget: saved position ({x:.0}, {y:.0}) is off-screen across {} monitor(s); recentering",
            monitors.len()
        );
    }
    let _ = window.center();
}

/// Shows the widget for a dictation or meeting starting. `show()` only,
/// never `set_focus()`: stealing keyboard focus made the paste land in the
/// widget instead of the app being dictated into.
pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("widget") {
        let mode = crate::config::load(app).widget_mode;
        if mode == WidgetMode::Notch {
            let current_width = match (window.outer_size(), window.scale_factor()) {
                (Ok(size), Ok(scale)) if scale > 0.0 => {
                    let w = size.to_logical::<f64>(scale).width;
                    if w >= 1.0 {
                        w
                    } else {
                        mode.base_size().0
                    }
                }
                _ => mode.base_size().0,
            };
            dock_top_center(&window, current_width);
        } else if let (Ok(pos), Ok(scale)) = (window.outer_position(), window.scale_factor()) {
            let logical = pos.to_logical::<f64>(scale);
            let (width, height) = mode.base_size();
            let monitors = available_work_areas(&window);
            if !monitors.is_empty()
                && !position_is_on_any_monitor(logical.x, logical.y, width, height, &monitors)
            {
                crate::applog!(
                    "widget: current position ({:.0}, {:.0}) is off-screen; recentering",
                    logical.x,
                    logical.y
                );
                let _ = window.center();
            }
        }
        order_front(&window);
    }
}

/// Shows the widget without giving it the keyboard: `show()` would, which
/// closes the clipboard popup in the middle of a voice command.
fn order_front(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        let handle = window.clone();
        let _ = window.run_on_main_thread(move || {
            if let Ok(pointer) = handle.ns_window() {
                // SAFETY: the window is alive, and this is the main thread.
                let ns_window = unsafe { &*(pointer as *const objc2_app_kit::NSWindow) };
                ns_window.orderFrontRegardless();
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = window.show();
}

#[tauri::command]
pub fn get_widget_only_while_dictating(app: AppHandle) -> bool {
    crate::config::load(&app).widget_only_while_dictating
}

/// Turning it off brings the widget back; turning it on lets the widget
/// hide itself once it's idle (it knows whether a dictation is running).
#[tauri::command]
pub fn set_widget_only_while_dictating(app: AppHandle, enabled: bool) {
    let mut cfg = crate::config::load(&app);
    cfg.widget_only_while_dictating = enabled;
    let _ = crate::config::save(&app, &cfg);
    if !enabled {
        show(&app);
    }
    let _ = app.emit("widget-only-while-dictating-changed", enabled);
}

/// Called by the widget once a dictation is over (pasted, or its message
/// has been read). Does nothing unless the widget is set to show only
/// while dictating.
#[tauri::command]
pub fn hide_idle_widget(app: AppHandle) {
    if !crate::config::load(&app).widget_only_while_dictating {
        return;
    }
    if let Some(window) = app.get_webview_window("widget") {
        let _ = window.hide();
    }
}

/// Keeps the widget with you: on every desktop (Space), over full-screen
/// apps, and in place during Mission Control. Without this macOS pins it to
/// the Space it first appeared on, so switching desktops left it behind.
/// Must run on the main thread (the setup hook does).
#[cfg(target_os = "macos")]
pub fn follow_across_spaces(window: &tauri::WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior as B};
    let Ok(ptr) = window.ns_window() else {
        return;
    };
    // SAFETY: Tauri hands back the live NSWindow behind this webview
    // window, and we're on the main thread.
    let ns_window: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
    let behavior = (ns_window.collectionBehavior() - B::MoveToActiveSpace - B::Managed)
        | B::CanJoinAllSpaces
        | B::FullScreenAuxiliary
        | B::Stationary
        | B::IgnoresCycle;
    ns_window.setCollectionBehavior(behavior);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_style_round_trips_through_its_id_and_serde_name() {
        for mode in ALL_MODES {
            assert_eq!(WidgetMode::from_id(mode.id()), Some(mode));
            assert_eq!(
                serde_json::to_string(&mode).unwrap(),
                format!("\"{}\"", mode.id())
            );
        }
    }

    #[test]
    fn default_widget_mode_is_compact() {
        assert_eq!(WidgetMode::default(), WidgetMode::Compact);
    }

    #[test]
    fn serializes_as_lowercase_for_the_frontend() {
        assert_eq!(
            serde_json::to_string(&WidgetMode::Minimal).unwrap(),
            "\"minimal\""
        );
        assert_eq!(
            serde_json::to_string(&WidgetMode::Compact).unwrap(),
            "\"compact\""
        );
        assert_eq!(
            serde_json::to_string(&WidgetMode::Detailed).unwrap(),
            "\"detailed\""
        );
    }

    #[test]
    fn each_mode_has_a_distinct_base_size() {
        let sizes = [
            WidgetMode::Minimal.base_size(),
            WidgetMode::Compact.base_size(),
            WidgetMode::Detailed.base_size(),
        ];
        assert_ne!(sizes[0], sizes[1]);
        assert_ne!(sizes[1], sizes[2]);
        assert_ne!(sizes[0], sizes[2]);
    }

    #[test]
    fn off_screen_saved_position_is_detected() {
        let laptop = [LogicalRect {
            x: 0.0,
            y: 38.0,
            width: 1512.0,
            height: 944.0,
        }];
        assert!(!position_is_on_any_monitor(
            86.0, -204.0, 380.0, 116.0, &laptop
        ));
        assert!(position_is_on_any_monitor(
            86.0, 120.0, 380.0, 116.0, &laptop
        ));
        assert!(!position_is_on_any_monitor(
            2200.0, 200.0, 280.0, 60.0, &laptop
        ));
    }
}
