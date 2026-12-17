//! A safety net for the work after a dictation stops (transcribe, format,
//! deliver), so a long dictation can't vanish.
//!
//! The raw speech-to-text output is saved to History the moment it exists.
//! If anything after that fails, or panics, it is also copied to the
//! clipboard and the widget is told. If delivery succeeds, the early History
//! entry is replaced in place by the final one, so nothing shows up twice.
//! Panics are caught, logged and reported instead of silently killing the
//! thread. The I/O goes through `Effects` so the logic is testable.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};

/// Everything the guard does to the outside world.
pub trait Effects {
    fn log(&self, line: &str);
    /// Puts text on the clipboard through the app's own generated-text path.
    fn copy(&self, text: &str) -> Result<(), String>;
    /// Saves the raw transcript to History; returns its key.
    fn save_raw(&self, text: &str) -> Option<u64>;
    fn remove_entry(&self, key: u64);
    fn emit_error(&self, message: String);
    fn reset_processing(&self);
}

#[derive(Default)]
struct State {
    raw: Option<String>,
    entry: Option<u64>,
    /// The final text reached the user (and History).
    delivered: bool,
    /// The failure path already ran and told the user.
    failed: bool,
}

#[derive(Default)]
pub struct Rescue {
    state: Mutex<State>,
}

impl Rescue {
    /// Call as soon as speech-to-text produced text, before any cleanup.
    pub fn record_raw(&self, fx: &dyn Effects, raw: &str) {
        let entry = fx.save_raw(raw);
        fx.log(&format!(
            "stop: raw transcript kept ({} chars, history entry saved: {})",
            raw.chars().count(),
            entry.is_some()
        ));
        let mut state = self.state.lock().unwrap();
        state.raw = Some(raw.to_string());
        state.entry = entry;
    }

    /// The final text was delivered. Returns the early History entry the
    /// caller should overwrite with the final one, if there is one.
    pub fn delivered(&self) -> Option<u64> {
        let mut state = self.state.lock().unwrap();
        state.delivered = true;
        state.entry
    }

    /// Something failed after the raw transcript existed (or before: then
    /// there is nothing to rescue). Copies the raw text to the clipboard and
    /// returns `message` extended to say where the words are.
    pub fn fail(&self, fx: &dyn Effects, message: &str) -> String {
        let mut state = self.state.lock().unwrap();
        state.failed = true;
        let Some(raw) = state.raw.as_deref().filter(|_| !state.delivered) else {
            return message.to_string();
        };
        let saved = state.entry.is_some();
        match fx.copy(raw) {
            Ok(()) => {
                fx.log("stop: raw transcript copied to the clipboard");
                let kept = if saved {
                    "copied to the clipboard and saved in History"
                } else {
                    "copied to the clipboard"
                };
                format!("{message} Your raw transcript was {kept}.")
            }
            Err(err) => {
                fx.log(&format!("stop: could not copy the raw transcript: {err}"));
                let kept = if saved {
                    ". It is saved in History"
                } else {
                    ""
                };
                format!("{message} Copying your raw transcript failed{kept}.")
            }
        }
    }

    /// The run ended without delivering or failing (a voice command like
    /// "scratch that", compare mode): the early entry isn't a dictation the
    /// user wanted kept, so it goes.
    fn settle(&self, fx: &dyn Effects) {
        let state = self.state.lock().unwrap();
        if state.delivered || state.failed {
            return;
        }
        if let Some(key) = state.entry {
            fx.remove_entry(key);
        }
    }
}

/// Runs the post-stop work, turning a panic into a log line, a clean
/// processing state and an error in the widget.
pub fn run_guarded(
    fx: &dyn Effects,
    rescue: &Rescue,
    audio_secs: Option<u64>,
    body: impl FnOnce(),
) {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(()) => rescue.settle(fx),
        Err(payload) => {
            let what = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            fx.log(&format!(
                "stop: PANIC after stop, recording was {} s: {what}",
                audio_secs.map_or_else(|| "?".to_string(), |s| s.to_string())
            ));
            fx.reset_processing();
            let length = match audio_secs {
                Some(s) => format!("the recording was {} min long", s.div_ceil(60)),
                None => "the recording length is unknown".to_string(),
            };
            let message = rescue.fail(
                fx,
                &format!("Transcription crashed — {length}. Details are in the log."),
            );
            fx.emit_error(message);
        }
    }
}

/// The real thing, bound to the running app.
pub struct AppEffects<'a>(pub &'a AppHandle);

impl Effects for AppEffects<'_> {
    fn log(&self, line: &str) {
        crate::applog!("{line}");
    }

    fn copy(&self, text: &str) -> Result<(), String> {
        crate::paste::copy_text(text)
    }

    fn save_raw(&self, text: &str) -> Option<u64> {
        Some(crate::history::append_entry(
            self.0,
            crate::history::NewEntry {
                text: text.to_string(),
                app_name: None,
                mode: Some("Raw transcript".to_string()),
                duration_ms: None,
                features_used: Vec::new(),
                spoken_words: None,
                latency_ms: None,
                original_text: None,
            },
        ))
    }

    fn remove_entry(&self, key: u64) {
        crate::history::remove_entry(self.0, key);
    }

    fn emit_error(&self, message: String) {
        let _ = self.0.emit("transcript-error", message);
        crate::sounds::play(self.0, crate::sounds::Cue::Error);
    }

    fn reset_processing(&self) {
        crate::discard::set_processing(self.0, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        logs: RefCell<Vec<String>>,
        clipboard: RefCell<Option<String>>,
        history: RefCell<Vec<(u64, String)>>,
        errors: RefCell<Vec<String>>,
        resets: RefCell<u32>,
        copy_fails: bool,
    }

    impl Effects for Fake {
        fn log(&self, line: &str) {
            self.logs.borrow_mut().push(line.to_string());
        }
        fn copy(&self, text: &str) -> Result<(), String> {
            if self.copy_fails {
                return Err("no pasteboard".into());
            }
            *self.clipboard.borrow_mut() = Some(text.to_string());
            Ok(())
        }
        fn save_raw(&self, text: &str) -> Option<u64> {
            let key = self.history.borrow().len() as u64 + 1;
            self.history.borrow_mut().push((key, text.to_string()));
            Some(key)
        }
        fn remove_entry(&self, key: u64) {
            self.history.borrow_mut().retain(|(k, _)| *k != key);
        }
        fn emit_error(&self, message: String) {
            self.errors.borrow_mut().push(message);
        }
        fn reset_processing(&self) {
            *self.resets.borrow_mut() += 1;
        }
    }

    #[test]
    fn a_panic_is_caught_logged_reset_and_reported() {
        let fx = Fake::default();
        let rescue = Rescue::default();
        run_guarded(&fx, &rescue, Some(25 * 60), || panic!("boom"));
        assert_eq!(*fx.resets.borrow(), 1);
        let errors = fx.errors.borrow();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("25 min long"), "{}", errors[0]);
        assert!(errors[0].contains("log"));
        // No transcript existed yet, so nothing is claimed to be saved.
        assert!(!errors[0].contains("clipboard"));
        let logs = fx.logs.borrow().join("\n");
        assert!(logs.contains("PANIC") && logs.contains("1500 s") && logs.contains("boom"));
    }

    #[test]
    fn a_panic_after_stt_rescues_the_raw_transcript() {
        let fx = Fake::default();
        let rescue = Rescue::default();
        run_guarded(&fx, &rescue, Some(1300), || {
            rescue.record_raw(&fx, "the raw words");
            panic!("formatting blew up");
        });
        assert_eq!(fx.clipboard.borrow().as_deref(), Some("the raw words"));
        assert_eq!(fx.history.borrow().len(), 1);
        let errors = fx.errors.borrow();
        assert!(errors[0].contains("copied to the clipboard and saved in History"));
        assert!(!fx.logs.borrow().join("\n").contains("the raw words"));
    }

    #[test]
    fn a_failure_after_stt_copies_raw_and_keeps_history() {
        let fx = Fake::default();
        let rescue = Rescue::default();
        rescue.record_raw(&fx, "hello there");
        let message = rescue.fail(&fx, "Paste failed.");
        assert_eq!(fx.clipboard.borrow().as_deref(), Some("hello there"));
        assert_eq!(fx.history.borrow().len(), 1);
        assert!(message.starts_with("Paste failed."));
        assert!(message.contains("copied to the clipboard and saved in History"));
        // A later clean exit must not delete the entry that was rescued.
        run_guarded(&fx, &rescue, None, || {});
        assert_eq!(fx.history.borrow().len(), 1);
    }

    #[test]
    fn a_failed_copy_is_admitted() {
        let fx = Fake {
            copy_fails: true,
            ..Fake::default()
        };
        let rescue = Rescue::default();
        rescue.record_raw(&fx, "words");
        let message = rescue.fail(&fx, "Nope.");
        assert!(message.contains("Copying your raw transcript failed"));
        assert!(message.contains("saved in History"));
    }

    #[test]
    fn delivery_leaves_the_clipboard_alone_and_hands_back_the_entry() {
        let fx = Fake::default();
        let rescue = Rescue::default();
        run_guarded(&fx, &rescue, Some(60), || {
            rescue.record_raw(&fx, "raw");
            assert_eq!(rescue.delivered(), Some(1));
        });
        assert!(fx.clipboard.borrow().is_none());
        assert!(fx.errors.borrow().is_empty());
        assert_eq!(fx.history.borrow().len(), 1);
    }

    #[test]
    fn a_panic_after_delivery_does_not_overwrite_the_clipboard() {
        let fx = Fake::default();
        let rescue = Rescue::default();
        run_guarded(&fx, &rescue, Some(60), || {
            rescue.record_raw(&fx, "raw");
            rescue.delivered();
            panic!("webhook");
        });
        assert!(fx.clipboard.borrow().is_none());
        assert!(!fx.errors.borrow()[0].contains("clipboard"));
    }

    #[test]
    fn a_command_that_delivers_nothing_removes_the_early_entry() {
        let fx = Fake::default();
        let rescue = Rescue::default();
        run_guarded(&fx, &rescue, Some(5), || {
            rescue.record_raw(&fx, "scratch that")
        });
        assert!(fx.history.borrow().is_empty());
    }
}
