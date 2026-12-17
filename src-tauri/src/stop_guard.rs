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

/// Runs an effect so that a panic in it can't escape.
fn shielded<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

/// Joins sentences: the first gets its full stop if it lacks one.
fn join_sentences(first: &str, second: &str) -> String {
    let first = first.trim_end();
    let ends = first.ends_with(['.', '!', '?']);
    format!("{first}{} {second}", if ends { "" } else { "." })
}

impl Rescue {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Call as soon as speech-to-text produced text, before any cleanup.
    pub fn record_raw(&self, fx: &dyn Effects, raw: &str) {
        let entry = shielded(|| fx.save_raw(raw)).flatten();
        shielded(|| {
            fx.log(&format!(
                "stop: raw transcript kept ({} chars, history entry saved: {})",
                raw.chars().count(),
                entry.is_some()
            ))
        });
        let mut state = self.state();
        state.raw = Some(raw.to_string());
        state.entry = entry;
    }

    /// The final text was delivered. Returns the early History entry the
    /// caller should overwrite with the final one, if there is one.
    pub fn delivered(&self) -> Option<u64> {
        let mut state = self.state();
        state.delivered = true;
        state.entry
    }

    /// Whether `fail` already told the user.
    pub fn has_failed(&self) -> bool {
        self.state().failed
    }

    /// Something failed. If a raw transcript exists and wasn't delivered, it
    /// goes to the clipboard (unless `clipboard_has_text`: the text to
    /// deliver is already there, and the raw one must not replace it) and the
    /// returned message, `message` plus a sentence, says only what really
    /// happened to it.
    pub fn fail(&self, fx: &dyn Effects, message: &str, clipboard_has_text: bool) -> String {
        let (raw, saved) = {
            let mut state = self.state();
            state.failed = true;
            if state.delivered {
                return message.to_string();
            }
            (state.raw.clone(), state.entry.is_some())
        };
        let Some(raw) = raw else {
            return message.to_string();
        };
        let chars = raw.chars().count();
        let tail = if clipboard_has_text {
            if saved {
                "Your text is on the clipboard, and the raw transcript is saved in History."
            } else {
                "Your text is on the clipboard."
            }
        } else {
            match shielded(|| fx.copy(&raw)) {
                Some(Ok(())) => {
                    shielded(|| fx.log("stop: raw transcript copied to the clipboard"));
                    if saved {
                        "Your raw transcript was copied to the clipboard and saved in History."
                    } else {
                        "Your raw transcript was copied to the clipboard."
                    }
                }
                other => {
                    let why = match other {
                        Some(Err(err)) => err,
                        _ => "copy panicked".to_string(),
                    };
                    shielded(|| {
                        fx.log(&format!(
                            "stop: could not copy the raw transcript ({chars} chars, saved in History: {saved}): {why}"
                        ))
                    });
                    if saved {
                        "Copying your raw transcript failed, but it is saved in History."
                    } else {
                        "Your raw transcript could not be saved or copied."
                    }
                }
            }
        };
        join_sentences(message, tail)
    }

    /// The run ended without delivering or failing (a voice command like
    /// "scratch that", compare mode): the early entry isn't a dictation the
    /// user wanted kept, so it goes.
    fn settle(&self, fx: &dyn Effects) {
        let key = {
            let state = self.state();
            if state.delivered || state.failed {
                return;
            }
            state.entry
        };
        if let Some(key) = key {
            shielded(|| fx.remove_entry(key));
        }
    }
}

/// Runs the post-stop work, turning a panic into a log line, a clean
/// processing state and an error in the widget. The panic arm can't itself
/// panic, so the caller's cleanup always runs.
pub fn run_guarded(
    fx: &dyn Effects,
    rescue: &Rescue,
    audio_secs: Option<u64>,
    body: impl FnOnce(),
) {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(()) => rescue.settle(fx),
        Err(payload) => {
            let where_ = crate::logging::take_panic_location()
                .unwrap_or_else(|| "unknown location".to_string());
            let what = crate::logging::describe_panic(payload.as_ref());
            let already_told = rescue.has_failed();
            shielded(|| {
                fx.log(&format!(
                    "stop: PANIC after stop at {where_}, recording was {} s: {what}{}",
                    audio_secs.map_or_else(|| "?".to_string(), |s| s.to_string()),
                    if already_told {
                        " (the user was already told of a failure)"
                    } else {
                        ""
                    }
                ))
            });
            shielded(|| fx.reset_processing());
            if already_told {
                return;
            }
            let length = match audio_secs {
                Some(s) => format!("the recording was {} min long", s.div_ceil(60)),
                None => "the recording length is unknown".to_string(),
            };
            let message = shielded(|| {
                rescue.fail(
                    fx,
                    &format!("Transcription crashed — {length}. Details are in the log."),
                    false,
                )
            })
            .unwrap_or_else(|| "Transcription crashed. Details are in the log.".to_string());
            shielded(|| fx.emit_error(message));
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
        crate::history::try_append_entry(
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
        )
        .map_err(|err| crate::applog!("stop: could not save the raw transcript: {err}"))
        .ok()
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
        save_fails: bool,
        copy_panics: bool,
    }

    impl Effects for Fake {
        fn log(&self, line: &str) {
            self.logs.borrow_mut().push(line.to_string());
        }
        fn copy(&self, text: &str) -> Result<(), String> {
            if self.copy_panics {
                panic!("pasteboard exploded");
            }
            if self.copy_fails {
                return Err("no pasteboard".into());
            }
            *self.clipboard.borrow_mut() = Some(text.to_string());
            Ok(())
        }
        fn save_raw(&self, text: &str) -> Option<u64> {
            if self.save_fails {
                return None;
            }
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
        assert!(
            logs.contains("PANIC")
                && logs.contains("1500 s")
                && logs.contains("<4 chars>")
                && !logs.contains("boom")
        );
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
        let message = rescue.fail(&fx, "Paste failed", false);
        assert_eq!(fx.clipboard.borrow().as_deref(), Some("hello there"));
        assert_eq!(fx.history.borrow().len(), 1);
        assert!(message.starts_with("Paste failed. Your raw"), "{message}");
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
        let message = rescue.fail(&fx, "Nope.", false);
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

    #[test]
    fn never_claims_a_history_save_that_failed() {
        let fx = Fake {
            save_fails: true,
            ..Fake::default()
        };
        let rescue = Rescue::default();
        rescue.record_raw(&fx, "words");
        let message = rescue.fail(&fx, "Boom.", false);
        assert!(message.contains("copied to the clipboard"));
        assert!(!message.contains("History"), "{message}");
    }

    #[test]
    fn says_so_when_nothing_could_be_saved_or_copied() {
        let fx = Fake {
            save_fails: true,
            copy_fails: true,
            ..Fake::default()
        };
        let rescue = Rescue::default();
        rescue.record_raw(&fx, "words");
        let message = rescue.fail(&fx, "Boom.", false);
        assert!(
            message.contains("could not be saved or copied"),
            "{message}"
        );
        assert!(fx.logs.borrow().join("\n").contains("5 chars"));
    }

    #[test]
    fn a_panicking_copy_still_reports_and_resets() {
        let fx = Fake {
            copy_panics: true,
            ..Fake::default()
        };
        let rescue = Rescue::default();
        run_guarded(&fx, &rescue, Some(120), || {
            rescue.record_raw(&fx, "words");
            panic!("first");
        });
        assert_eq!(*fx.resets.borrow(), 1);
        let errors = fx.errors.borrow();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("saved in History"), "{}", errors[0]);
    }

    #[test]
    fn a_panic_after_the_user_was_told_does_not_copy_or_emit_again() {
        let fx = Fake::default();
        let rescue = Rescue::default();
        run_guarded(&fx, &rescue, Some(60), || {
            rescue.record_raw(&fx, "raw");
            let message = rescue.fail(&fx, "Paste failed.", false);
            fx.emit_error(message);
            *fx.clipboard.borrow_mut() = Some("user changed it".into());
            panic!("sound failed");
        });
        assert_eq!(fx.errors.borrow().len(), 1);
        assert_eq!(fx.clipboard.borrow().as_deref(), Some("user changed it"));
        assert_eq!(*fx.resets.borrow(), 1);
    }

    #[test]
    fn keeps_the_text_already_on_the_clipboard() {
        let fx = Fake::default();
        let rescue = Rescue::default();
        rescue.record_raw(&fx, "raw");
        let message = rescue.fail(&fx, "Paste failed", true);
        assert!(fx.clipboard.borrow().is_none());
        assert_eq!(
            message,
            "Paste failed. Your text is on the clipboard, and the raw transcript is saved in History."
        );
    }

    #[test]
    fn the_panic_log_has_no_payload_text_by_default() {
        let fx = Fake::default();
        let rescue = Rescue::default();
        run_guarded(&fx, &rescue, Some(60), || {
            panic!("byte index inside 'secret dictated words'")
        });
        let logs = fx.logs.borrow().join("\n");
        assert!(logs.contains("PANIC"));
        assert!(!logs.contains("secret dictated words"), "{logs}");
    }

    #[test]
    fn sentences_join_cleanly() {
        assert_eq!(join_sentences("Failed", "Next."), "Failed. Next.");
        assert_eq!(join_sentences("Failed.  ", "Next."), "Failed. Next.");
        assert_eq!(join_sentences("Failed?", "Next."), "Failed? Next.");
    }
}
