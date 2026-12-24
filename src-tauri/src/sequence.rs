//! Paste Sequential: a Pocket's clips go onto the clipboard one at a time,
//! the next one after each ⌘V.
//!
//! It watches the key state rather than taking ⌘V over, so the paste itself
//! is untouched and nothing is left intercepted if the app quits. A paste
//! chosen from a menu isn't seen. Copying anything else ends the run.

use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

const TICK: Duration = Duration::from_millis(15);
/// Time for the app to read the clipboard before it changes.
const SETTLE: Duration = Duration::from_millis(250);
const IDLE: Duration = Duration::from_secs(10 * 60);

struct Run {
    items: Vec<String>,
    /// The item now on the clipboard, and the generation that put it there.
    at: usize,
    change: i64,
    id: u64,
}

#[derive(Default)]
pub struct SequenceState {
    run: Mutex<Option<Run>>,
    ids: std::sync::atomic::AtomicU64,
}

#[derive(Clone, Copy, Serialize, Debug, PartialEq, Eq)]
pub struct Progress {
    /// Pastes left, counting the one on the clipboard. Zero means finished.
    pub remaining: usize,
}

impl Run {
    /// What to copy after a paste; `None` ends the run.
    fn after_paste(&mut self, clipboard_change: i64) -> Option<String> {
        if clipboard_change != self.change {
            return None;
        }
        self.at += 1;
        self.items.get(self.at).cloned()
    }
}

#[cfg(target_os = "macos")]
fn paste_key_down() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }
    const COMBINED_SESSION: i32 = 0;
    const KEY_V: u16 = 9;
    const COMMAND: u64 = 0x0010_0000;
    // SAFETY: both only read the current input state.
    unsafe {
        CGEventSourceKeyState(COMBINED_SESSION, KEY_V)
            && CGEventSourceFlagsState(COMBINED_SESSION) & COMMAND != 0
    }
}

#[cfg(not(target_os = "macos"))]
fn paste_key_down() -> bool {
    false
}

fn report(app: &AppHandle, remaining: usize) {
    let message = match remaining {
        0 => "Sequence finished".to_string(),
        n => format!("⌘V pastes the next · {n} left"),
    };
    crate::screen_ocr::notice(app, message, false);
    let _ = app.emit("sequence-changed", Progress { remaining });
}

/// Puts the first item on the clipboard and waits for pastes.
pub fn start(app: &AppHandle, items: Vec<String>) -> Result<(), String> {
    let first = items.first().ok_or("That Pocket is empty.")?.clone();
    let state = app.state::<SequenceState>();
    let id = state.ids.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let change = crate::pasteboard::write_generated_text(&first, None)?;
    let remaining = items.len();
    *state.run.lock().unwrap() = Some(Run {
        items,
        at: 0,
        change,
        id,
    });
    report(app, remaining);
    let app = app.clone();
    std::thread::spawn(move || watch(app, id));
    Ok(())
}

fn watch(app: AppHandle, id: u64) {
    let state = app.state::<SequenceState>();
    let current = || state.run.lock().unwrap().as_ref().map(|run| run.id) == Some(id);
    let mut down = paste_key_down();
    let mut active = Instant::now();
    while current() && active.elapsed() < IDLE {
        std::thread::sleep(TICK);
        if crate::privacy::history_locked(&app) {
            break;
        }
        let now = paste_key_down();
        // Act on release, so a held key pastes one item.
        if down && !now {
            std::thread::sleep(SETTLE);
            active = Instant::now();
            if !advance(&app, id) {
                return;
            }
        }
        down = now;
    }
    if current() {
        stop(&app);
    }
}

fn advance(app: &AppHandle, id: u64) -> bool {
    let state = app.state::<SequenceState>();
    let mut guard = state.run.lock().unwrap();
    let Some(run) = guard.as_mut().filter(|run| run.id == id) else {
        return false;
    };
    let clipboard = crate::pasteboard::change_count().unwrap_or(-1);
    let next = run
        .after_paste(clipboard)
        .and_then(|text| crate::pasteboard::write_generated_text(&text, None).ok());
    let remaining = match next {
        Some(change) => {
            run.change = change;
            run.items.len() - run.at
        }
        None => 0,
    };
    if remaining == 0 {
        *guard = None;
    }
    drop(guard);
    report(app, remaining);
    remaining > 0
}

pub fn stop(app: &AppHandle) {
    if app
        .state::<SequenceState>()
        .run
        .lock()
        .unwrap()
        .take()
        .is_some()
    {
        report(app, 0);
    }
}

#[tauri::command(async)]
pub fn get_sequence(state: State<SequenceState>) -> Progress {
    Progress {
        remaining: state
            .run
            .lock()
            .unwrap()
            .as_ref()
            .map_or(0, |run| run.items.len() - run.at),
    }
}

#[tauri::command(async)]
pub fn stop_sequence(app: AppHandle) {
    stop(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_paste_moves_on_and_another_copy_ends_it() {
        let mut run = Run {
            items: vec!["a".into(), "b".into(), "c".into()],
            at: 0,
            change: 5,
            id: 0,
        };
        assert_eq!(run.after_paste(5).as_deref(), Some("b"));
        assert_eq!(run.after_paste(9), None);
        assert_eq!(run.after_paste(5).as_deref(), Some("c"));
        assert_eq!(run.after_paste(5), None);
    }
}
