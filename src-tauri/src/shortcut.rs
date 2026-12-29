use crate::capture::{Request, Trigger};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};

use crate::config::{self, ShortcutConfig};

/// Named `PushToTalk...` to avoid clashing with
/// `tauri_plugin_global_shortcut::ShortcutState` (the press/release enum).
pub struct PushToTalkState {
    pub current: Mutex<ShortcutConfig>,
    /// Why the current shortcut isn't registered (another app owns the
    /// combination, or a hand-edited config holds an invalid one). `None`
    /// means the hotkey works. Surfaced by the readiness checks.
    pub error: Mutex<Option<String>>,
    /// The press that started the current recording: when the key went
    /// down, and which recording, so letting go of a held key can end it.
    held: Mutex<Option<(Instant, u64)>>,
}

/// A press at least this long is a hold, and releasing it ends the recording.
/// Anything shorter is a tap, and recording goes on until the next press.
const HOLD: Duration = Duration::from_millis(500);

fn is_hold(pressed: Instant, released: Instant) -> bool {
    released.saturating_duration_since(pressed) >= HOLD
}

/// The dictation hotkey went down: start, or stop what's recording.
pub fn hotkey_pressed(app: &AppHandle) {
    let at = Instant::now();
    let started =
        crate::recording::request_dictation_session(app, Request::ToggleDictation(Trigger::Hotkey));
    *app.state::<PushToTalkState>().held.lock().unwrap() = started.map(|session| (at, session));
}

/// The dictation hotkey came up: hold to talk ends the recording here.
pub fn hotkey_released(app: &AppHandle) {
    let released = Instant::now();
    let Some((pressed, session)) = app.state::<PushToTalkState>().held.lock().unwrap().take()
    else {
        return;
    };
    let recording = app.state::<crate::recording::RecordingState>();
    // A recording paused with Esc while the key was down stays paused.
    if is_hold(pressed, released)
        && crate::config::load(app).hold_to_talk
        && recording.capture.is_session_active(session)
        && !recording.audio.is_paused()
    {
        crate::recording::request_dictation(app, Request::StopDictation(Trigger::Hotkey));
    }
}

/// The "paste as-is" shortcut: the push-to-talk hotkey plus Shift (or
/// plus Option when the hotkey already uses Shift), so it's one extra key
/// on a combination the user already knows. ⌘D → ⇧⌘D.
pub fn skip_variant(cfg: &ShortcutConfig) -> ShortcutConfig {
    let mut skip = cfg.clone();
    if skip.shift {
        skip.alt = true;
    } else {
        skip.shift = true;
    }
    skip
}

/// Registers the skip shortcut for `cfg`, logging rather than failing:
/// it's a convenience on top of the widget's click target.
fn register_skip(app: &AppHandle, cfg: &ShortcutConfig) {
    if let Ok(skip) = to_shortcut(&skip_variant(cfg)) {
        if let Err(err) = app.global_shortcut().register(skip) {
            crate::applog!("hotkey: paste-as-is shortcut unavailable: {err}");
        }
    }
}

fn unregister_skip(app: &AppHandle, cfg: &ShortcutConfig) {
    if let Ok(skip) = to_shortcut(&skip_variant(cfg)) {
        if app.global_shortcut().is_registered(skip) {
            let _ = app.global_shortcut().unregister(skip);
        }
    }
}

/// Registers the saved shortcut at launch. Failure is recorded rather than
/// returned: a hotkey taken by another app must not stop Mouthpiece from
/// starting, since the widget button, tray and deep links still work and
/// Settings is where the user picks a different combination.
pub fn register_initial(app: &AppHandle, cfg: ShortcutConfig) -> PushToTalkState {
    let error = to_shortcut(&cfg)
        .and_then(|shortcut| {
            app.global_shortcut()
                .register(shortcut)
                .map_err(|e| e.to_string())
        })
        .err();
    if let Some(err) = &error {
        crate::applog!("hotkey: could not register {cfg:?}: {err}");
    }
    register_skip(app, &cfg);
    PushToTalkState {
        held: Mutex::new(None),
        current: Mutex::new(cfg),
        error: Mutex::new(error),
    }
}

pub fn to_shortcut(cfg: &ShortcutConfig) -> Result<Shortcut, String> {
    let code = parse_code(&cfg.code).ok_or_else(|| format!("unsupported key: {}", cfg.code))?;

    let mut modifiers = Modifiers::empty();
    if cfg.meta {
        modifiers |= Modifiers::SUPER;
    }
    if cfg.ctrl {
        modifiers |= Modifiers::CONTROL;
    }
    if cfg.alt {
        modifiers |= Modifiers::ALT;
    }
    if cfg.shift {
        modifiers |= Modifiers::SHIFT;
    }
    if modifiers.is_empty() {
        return Err("shortcut needs at least one modifier key".to_string());
    }

    Ok(Shortcut::new(Some(modifiers), code))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    PushToTalk,
    AgentReply,
    Pocket,
    RegionOcr,
    Popup,
}

/// One collision check for every persistent shortcut owner, plus the Escape
/// chords reserved temporarily during recording. Registration success alone
/// isn't a conflict check: foreground apps may use the same menu chord.
pub fn validate_shortcut_available(
    app: &AppHandle,
    candidate: &ShortcutConfig,
    owner: Owner,
) -> Result<(), String> {
    let candidate = to_shortcut(candidate)?;
    if owner != Owner::PushToTalk
        && (candidate == crate::discard::escape() || candidate == crate::discard::resume_key())
    {
        return Err("Esc and Shift-Esc are reserved while a dictation is active.".to_string());
    }
    if owner != Owner::PushToTalk {
        if let Some(state) = app.try_state::<PushToTalkState>() {
            let main = state.current.lock().unwrap().clone();
            if [main.clone(), skip_variant(&main)]
                .iter()
                .filter_map(|cfg| to_shortcut(cfg).ok())
                .any(|shortcut| shortcut == candidate)
            {
                return Err("That clashes with push-to-talk or paste-as-is.".to_string());
            }
        }
    }
    if owner != Owner::AgentReply {
        if let Some(agents) = app.try_state::<crate::agents::AgentState>() {
            if agents.is_reply_shortcut(&candidate) {
                return Err("That clashes with the reply-to-agent shortcut.".to_string());
            }
        }
    }
    if owner != Owner::Pocket {
        if let Some(pockets) = app.try_state::<crate::pockets::PocketState>() {
            if pockets.is_pocket_shortcut(&candidate) {
                return Err("That clashes with the Add to Pocket shortcut.".to_string());
            }
        }
    }
    if owner != Owner::RegionOcr {
        if let Some(ocr) = app.try_state::<crate::screen_ocr::ScreenOcrState>() {
            if ocr.is_shortcut(&candidate) {
                return Err("That clashes with the Region OCR shortcut.".to_string());
            }
        }
    }
    if owner != Owner::Popup {
        if let Some(popup) = app.try_state::<crate::popup::PopupState>() {
            if popup.is_shortcut(&candidate) {
                return Err("That clashes with the clipboard popup shortcut.".to_string());
            }
        }
    }
    Ok(())
}

pub fn register_pocket(app: &AppHandle, cfg: &ShortcutConfig) -> Result<(), String> {
    register_owned(app, cfg, Owner::Pocket, "Add to Pocket")
}

pub fn register_region_ocr(app: &AppHandle, cfg: &ShortcutConfig) -> Result<(), String> {
    register_owned(app, cfg, Owner::RegionOcr, "Region OCR")
}

pub fn register_popup(app: &AppHandle, cfg: &ShortcutConfig) -> Result<(), String> {
    register_owned(app, cfg, Owner::Popup, "Clipboard popup")
}

fn register_owned(
    app: &AppHandle,
    cfg: &ShortcutConfig,
    owner: Owner,
    label: &str,
) -> Result<(), String> {
    validate_shortcut_available(app, cfg, owner)?;
    let shortcut = to_shortcut(cfg)?;
    if app.global_shortcut().is_registered(shortcut) {
        return Ok(());
    }
    app.global_shortcut()
        .register(shortcut)
        .map_err(|e| format!("{label} shortcut isn't available: {e}"))
}

pub fn unregister(app: &AppHandle, cfg: &ShortcutConfig) {
    if let Ok(shortcut) = to_shortcut(cfg) {
        if app.global_shortcut().is_registered(shortcut) {
            let _ = app.global_shortcut().unregister(shortcut);
        }
    }
}

/// Registers the new chord before dropping the old one. Failure leaves the
/// previous shortcut fully operational and nothing is persisted.
pub fn replace_registration(
    app: &AppHandle,
    old: &ShortcutConfig,
    new: &ShortcutConfig,
    owner: Owner,
    label: &str,
) -> Result<(), String> {
    if to_shortcut(old)? == to_shortcut(new)? {
        return Ok(());
    }
    register_owned(app, new, owner, label)?;
    unregister(app, old);
    Ok(())
}

#[tauri::command]
pub fn get_shortcut(state: State<PushToTalkState>) -> ShortcutConfig {
    state.current.lock().unwrap().clone()
}

#[tauri::command]
pub fn set_shortcut(
    app: AppHandle,
    new_cfg: ShortcutConfig,
    state: State<PushToTalkState>,
) -> Result<ShortcutConfig, String> {
    let new_shortcut = to_shortcut(&new_cfg)?;
    validate_shortcut_available(&app, &new_cfg, Owner::PushToTalk)?;
    // The derived paste-as-is chord must also be free. Check it as the same
    // owner so the base push-to-talk chord doesn't clash with itself.
    validate_shortcut_available(&app, &skip_variant(&new_cfg), Owner::PushToTalk)?;

    let mut current = state.current.lock().unwrap();
    // The old shortcut may never have registered (see `register_initial`),
    // in which case there's nothing to unregister or restore.
    let old_shortcut = to_shortcut(&current)
        .ok()
        .filter(|old| app.global_shortcut().is_registered(*old));

    if old_shortcut != Some(new_shortcut) {
        if let Some(old) = old_shortcut {
            app.global_shortcut()
                .unregister(old)
                .map_err(|e| e.to_string())?;
        }
        if let Err(err) = app.global_shortcut().register(new_shortcut) {
            // best-effort restore so the app doesn't end up with no hotkey
            if let Some(old) = old_shortcut {
                let _ = app.global_shortcut().register(old);
            }
            return Err(err.to_string());
        }
    }

    unregister_skip(&app, &current);
    *current = new_cfg.clone();
    drop(current);
    register_skip(&app, &new_cfg);
    *state.error.lock().unwrap() = None;
    let _ = app.emit("shortcut-changed", &new_cfg);

    let _ = config::update(&app, |cfg| cfg.shortcut = Some(new_cfg.clone()));

    Ok(new_cfg)
}

/// Maps a JS `KeyboardEvent.code` string to the matching `Code` variant.
/// Covers the keys realistic for a push-to-talk shortcut; unrecognized
/// codes surface as an error in the UI rather than silently no-op-ing.
fn parse_code(code: &str) -> Option<Code> {
    use Code::*;
    Some(match code {
        "Space" => Space,
        "Tab" => Tab,
        "Escape" => Escape,
        "Enter" => Enter,
        "Backspace" => Backspace,
        "CapsLock" => CapsLock,
        "ArrowUp" => ArrowUp,
        "ArrowDown" => ArrowDown,
        "ArrowLeft" => ArrowLeft,
        "ArrowRight" => ArrowRight,
        "KeyA" => KeyA,
        "KeyB" => KeyB,
        "KeyC" => KeyC,
        "KeyD" => KeyD,
        "KeyE" => KeyE,
        "KeyF" => KeyF,
        "KeyG" => KeyG,
        "KeyH" => KeyH,
        "KeyI" => KeyI,
        "KeyJ" => KeyJ,
        "KeyK" => KeyK,
        "KeyL" => KeyL,
        "KeyM" => KeyM,
        "KeyN" => KeyN,
        "KeyO" => KeyO,
        "KeyP" => KeyP,
        "KeyQ" => KeyQ,
        "KeyR" => KeyR,
        "KeyS" => KeyS,
        "KeyT" => KeyT,
        "KeyU" => KeyU,
        "KeyV" => KeyV,
        "KeyW" => KeyW,
        "KeyX" => KeyX,
        "KeyY" => KeyY,
        "KeyZ" => KeyZ,
        "Digit0" => Digit0,
        "Digit1" => Digit1,
        "Digit2" => Digit2,
        "Digit3" => Digit3,
        "Digit4" => Digit4,
        "Digit5" => Digit5,
        "Digit6" => Digit6,
        "Digit7" => Digit7,
        "Digit8" => Digit8,
        "Digit9" => Digit9,
        "F1" => F1,
        "F2" => F2,
        "F3" => F3,
        "F4" => F4,
        "F5" => F5,
        "F6" => F6,
        "F7" => F7,
        "F8" => F8,
        "F9" => F9,
        "F10" => F10,
        "F11" => F11,
        "F12" => F12,
        "Backquote" => Backquote,
        "Minus" => Minus,
        "Equal" => Equal,
        "BracketLeft" => BracketLeft,
        "BracketRight" => BracketRight,
        "Backslash" => Backslash,
        "Semicolon" => Semicolon,
        "Quote" => Quote,
        "Comma" => Comma,
        "Period" => Period,
        "Slash" => Slash,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_tap_keeps_recording_and_a_hold_ends_on_release() {
        let pressed = std::time::Instant::now();
        let after = |ms| pressed + std::time::Duration::from_millis(ms);
        assert!(!super::is_hold(pressed, after(120)));
        assert!(!super::is_hold(pressed, after(499)));
        assert!(super::is_hold(pressed, after(500)));
    }

    #[test]
    fn skip_shortcut_adds_shift_or_option() {
        let base = cfg(true, false, false, false, "KeyD");
        let skip = skip_variant(&base);
        assert!(skip.meta && skip.shift && !skip.alt);
        let with_shift = cfg(true, false, false, true, "Space");
        let skip = skip_variant(&with_shift);
        assert!(skip.meta && skip.shift && skip.alt);
        assert_ne!(
            to_shortcut(&base).unwrap(),
            to_shortcut(&skip_variant(&base)).unwrap()
        );
    }
    use super::*;

    fn cfg(meta: bool, ctrl: bool, alt: bool, shift: bool, code: &str) -> ShortcutConfig {
        ShortcutConfig {
            meta,
            ctrl,
            alt,
            shift,
            code: code.to_string(),
        }
    }

    #[test]
    fn default_shortcut_is_valid() {
        assert!(to_shortcut(&ShortcutConfig::default()).is_ok());
    }

    #[test]
    fn rejects_no_modifiers() {
        let err = to_shortcut(&cfg(false, false, false, false, "Space")).unwrap_err();
        assert!(err.contains("modifier"));
    }

    #[test]
    fn rejects_unknown_code() {
        let err = to_shortcut(&cfg(true, false, false, false, "NotAKey")).unwrap_err();
        assert!(err.contains("NotAKey"));
    }

    #[test]
    fn different_configs_produce_different_shortcuts() {
        let a = to_shortcut(&cfg(true, false, false, true, "Space")).unwrap();
        let b = to_shortcut(&cfg(true, false, false, false, "Space")).unwrap();
        let c = to_shortcut(&cfg(true, false, false, true, "KeyV")).unwrap();
        assert_ne!(
            a, b,
            "differing shift flag should produce a different shortcut"
        );
        assert_ne!(
            a, c,
            "differing key code should produce a different shortcut"
        );
    }

    #[test]
    fn same_config_produces_equal_shortcuts() {
        let a = to_shortcut(&cfg(true, true, false, true, "KeyA")).unwrap();
        let b = to_shortcut(&cfg(true, true, false, true, "KeyA")).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn covers_letters_digits_and_function_keys() {
        for code in [
            "KeyA", "KeyZ", "Digit0", "Digit9", "F1", "F12", "ArrowUp", "Tab", "Escape",
        ] {
            assert!(
                parse_code(code).is_some(),
                "expected {code} to be a recognized key"
            );
        }
    }
}
