//! macOS's own on-device speech recognition (SpeechAnalyzer with
//! SpeechTranscriber, macOS 26 and later), offered as the "apple" entry in
//! the speech model list next to the Whisper models. macOS downloads and
//! manages the model; audio never leaves the Mac. The Swift side is
//! `swift/AppleSpeech.swift`, compiled by build.rs.
//!
//! It doesn't take a prompt the way Whisper does: the vocabulary is passed
//! as contextual strings, which SpeechTranscriber currently ignores, so
//! names it mishears are left to the pipeline's corrections.

use std::ffi::{c_char, CStr, CString};

/// The model id the rest of the app uses for this engine.
pub const ID: &str = "apple";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// macOS before 26, or a Mac without the speech model.
    Unavailable,
    /// Available, but not for English.
    Unsupported,
    NotDownloaded,
    Downloading,
    Ready,
}

impl Status {
    /// Whether to list it as a model at all.
    pub fn offered(self) -> bool {
        matches!(self, Self::NotDownloaded | Self::Downloading | Self::Ready)
    }
}

#[cfg(target_os = "macos")]
mod ffi {
    use std::ffi::c_char;
    extern "C" {
        pub fn mp_apple_speech_status() -> i32;
        pub fn mp_apple_speech_install() -> *mut c_char;
        pub fn mp_apple_speech_install_progress() -> f64;
        pub fn mp_apple_speech_transcribe(
            samples: *const f32,
            count: usize,
            terms: *const c_char,
            out: *mut *mut c_char,
        ) -> bool;
        pub fn mp_apple_speech_free(pointer: *mut c_char);
    }
}

/// Takes ownership of a string the Swift side allocated.
#[cfg(target_os = "macos")]
fn take(pointer: *mut c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    // SAFETY: a non-null pointer from the Swift side is a NUL-terminated
    // strdup'd string that nothing else frees.
    let text = unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned();
    unsafe { ffi::mp_apple_speech_free(pointer) };
    Some(text)
}

/// Set once the model is seen installed: it stays installed, and the
/// check runs on every dictation that uses it.
#[cfg(target_os = "macos")]
static READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "macos")]
pub fn status() -> Status {
    if READY.load(std::sync::atomic::Ordering::Relaxed) {
        return Status::Ready;
    }
    // SAFETY: no arguments; blocks until the Speech framework answers.
    let status = match unsafe { ffi::mp_apple_speech_status() } {
        1 => Status::Unsupported,
        2 => Status::NotDownloaded,
        3 => Status::Downloading,
        4 => Status::Ready,
        _ => Status::Unavailable,
    };
    if status == Status::Ready {
        READY.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    status
}

#[cfg(not(target_os = "macos"))]
pub fn status() -> Status {
    Status::Unavailable
}

/// Downloads the model, calling `on_progress` (0-100) while it runs.
/// Blocks until it's installed.
#[cfg(target_os = "macos")]
pub fn install(on_progress: impl Fn(u8) + Send + 'static) -> Result<(), String> {
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watching = done.clone();
    let watcher = std::thread::spawn(move || {
        let mut last = None;
        while !watching.load(std::sync::atomic::Ordering::Relaxed) {
            // SAFETY: reads a lock-guarded value on the Swift side.
            let fraction = unsafe { ffi::mp_apple_speech_install_progress() };
            let percent = (fraction * 100.0).clamp(0.0, 99.0) as u8;
            if last != Some(percent) {
                on_progress(percent);
                last = Some(percent);
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    });
    // SAFETY: no arguments; the returned error string (if any) is ours.
    let error = take(unsafe { ffi::mp_apple_speech_install() });
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = watcher.join();
    error.map_or(Ok(()), Err)
}

#[cfg(not(target_os = "macos"))]
pub fn install(_on_progress: impl Fn(u8) + Send + 'static) -> Result<(), String> {
    Err("Apple's speech recognition needs macOS 26 or later.".into())
}

/// Transcribes 16 kHz mono `samples`, hinting `terms` as words to expect.
#[cfg(target_os = "macos")]
pub fn transcribe(samples: &[f32], terms: &[String]) -> Result<String, String> {
    if samples.is_empty() {
        return Err("no audio samples to transcribe".into());
    }
    let terms = CString::new(contextual_strings(terms)).unwrap_or_default();
    let mut out: *mut c_char = std::ptr::null_mut();
    // SAFETY: `samples` and `terms` outlive the (blocking) call, and `out`
    // receives a string we then own.
    let ok = unsafe {
        ffi::mp_apple_speech_transcribe(samples.as_ptr(), samples.len(), terms.as_ptr(), &mut out)
    };
    let text = take(out).unwrap_or_default();
    if ok {
        Ok(text.trim().to_string())
    } else {
        Err(format!("Apple speech recognition failed: {text}"))
    }
}

#[cfg(not(target_os = "macos"))]
pub fn transcribe(_samples: &[f32], _terms: &[String]) -> Result<String, String> {
    Err("Apple's speech recognition needs macOS 26 or later.".into())
}

/// Apple caps contextual strings at 100; the list is already ranked best
/// first. Newlines separate them on the way to Swift, so none can be in a
/// term, and NULs would end the C string early.
const MAX_CONTEXTUAL_STRINGS: usize = 100;

fn contextual_strings(terms: &[String]) -> String {
    let mut seen = std::collections::HashSet::new();
    terms
        .iter()
        .map(|t| t.replace(['\n', '\r', '\0'], " ").trim().to_string())
        .filter(|t| !t.is_empty() && seen.insert(t.to_lowercase()))
        .take(MAX_CONTEXTUAL_STRINGS)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contextual_strings_are_cleaned_deduped_and_capped() {
        let terms: Vec<String> = ["kubectl", " JSON ", "json", "a\nb", "", "nul\0x"]
            .iter()
            .map(|s| s.to_string())
            .chain((0..200).map(|i| format!("term{i}")))
            .collect();
        let joined = contextual_strings(&terms);
        let lines: Vec<&str> = joined.split('\n').collect();
        assert_eq!(&lines[..4], ["kubectl", "JSON", "a b", "nul x"]);
        assert_eq!(lines.len(), MAX_CONTEXTUAL_STRINGS);
        assert!(!joined.contains('\0'));
    }

    #[test]
    fn only_usable_states_are_offered() {
        assert!(!Status::Unavailable.offered());
        assert!(!Status::Unsupported.offered());
        assert!(Status::NotDownloaded.offered());
        assert!(Status::Ready.offered());
    }
}
