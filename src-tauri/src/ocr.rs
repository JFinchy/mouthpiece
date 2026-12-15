//! Explicit, on-device OCR using Apple Vision. Images stay in memory for the
//! duration of a request; they are not written to history or temporary files.
//! `swift/VisionOCR.swift` owns ImageIO validation, request serialization and
//! cancellation, while this module owns every buffer returned across the C ABI.

use std::path::Path;

/// Encoded input bound. The native side independently enforces this and the
/// 24-megapixel decoded bound before recognition.
pub const MAX_IMAGE_BYTES: usize = 40 * 1024 * 1024;

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "heic", "heif", "tif", "tiff", "webp", "bmp", "ico", "icns",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OcrSource {
    File,
    Clipboard,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OcrResult {
    /// Vision's candidate text with best-effort row ordering. It is not
    /// trimmed, spell-corrected or otherwise cleaned up here.
    pub text: String,
    pub source: OcrSource,
}

#[cfg(target_os = "macos")]
mod ffi {
    extern "C" {
        pub fn mp_vision_ocr_recognize(
            bytes: *const u8,
            length: usize,
            out_bytes: *mut *mut u8,
            out_length: *mut usize,
        ) -> bool;
        pub fn mp_vision_ocr_free(pointer: *mut u8);
        pub fn mp_vision_ocr_cancel();
    }
}

/// Owns a native UTF-8 allocation and its explicit length. The pointer is
/// always released by Swift, never by Rust's allocator. In particular, early
/// returns for invalid UTF-8 or a native failure cannot leak the allocation.
#[cfg(target_os = "macos")]
struct NativeBuffer {
    pointer: *mut u8,
    length: usize,
}

#[cfg(target_os = "macos")]
impl NativeBuffer {
    fn into_string(self) -> Result<String, String> {
        if self.length == 0 {
            return Ok(String::new());
        }
        if self.pointer.is_null() {
            return Err("Apple Vision returned an invalid null buffer.".into());
        }
        // SAFETY: a successful FFI call returns one allocation of `length`
        // initialized bytes. It remains alive until `self` drops below.
        let bytes = unsafe { std::slice::from_raw_parts(self.pointer, self.length) };
        decode_utf8(bytes)
    }
}

#[cfg(target_os = "macos")]
impl Drop for NativeBuffer {
    fn drop(&mut self) {
        // SAFETY: this wrapper uniquely owns the pointer returned by Swift;
        // the matching native free accepts null and deallocates exactly once.
        unsafe { ffi::mp_vision_ocr_free(self.pointer) };
    }
}

fn decode_utf8(bytes: &[u8]) -> Result<String, String> {
    String::from_utf8(bytes.to_vec())
        .map_err(|_| "Apple Vision returned text that wasn't valid UTF-8.".into())
}

fn validate_encoded_size(length: usize) -> Result<(), String> {
    if length == 0 {
        return Err("There is no image data to read.".into());
    }
    if length > MAX_IMAGE_BYTES {
        return Err("That image is larger than 40 MiB.".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn recognize_native(bytes: &[u8], source: OcrSource) -> Result<OcrResult, String> {
    validate_encoded_size(bytes.len())?;
    let mut pointer = std::ptr::null_mut();
    let mut length = 0usize;
    // SAFETY: Swift copies `bytes` before queueing work, so this slice only
    // needs to outlive the blocking call. Both output pointers are valid and
    // the returned allocation immediately becomes NativeBuffer's responsibility.
    let ok = unsafe {
        ffi::mp_vision_ocr_recognize(bytes.as_ptr(), bytes.len(), &mut pointer, &mut length)
    };
    let output = NativeBuffer { pointer, length };
    let text = output.into_string()?;
    if ok {
        Ok(OcrResult { text, source })
    } else if text.is_empty() {
        Err("Apple Vision OCR failed without an error message.".into())
    } else {
        Err(text)
    }
}

/// Recognizes encoded image bytes obtained from the clipboard. Vision/ImageIO
/// validates the content; no filename or MIME-type claim is trusted.
#[cfg(target_os = "macos")]
pub fn recognize_bytes(bytes: Vec<u8>) -> Result<OcrResult, String> {
    recognize_native(&bytes, OcrSource::Clipboard)
}

#[cfg(not(target_os = "macos"))]
pub fn recognize_bytes(_bytes: Vec<u8>) -> Result<OcrResult, String> {
    Err("Apple Vision OCR is available only on macOS.".into())
}

#[cfg(any(target_os = "macos", test))]
fn read_image_file(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;

    let file = std::fs::File::open(path)
        .map_err(|error| format!("Couldn't open the chosen image: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("Couldn't inspect the chosen image: {error}"))?;
    if !metadata.is_file() {
        return Err("The chosen path isn't an image file.".into());
    }
    // Avoid allocating based on an already-oversized file. The bounded read
    // below also catches a file that grows after this metadata check.
    if metadata.len() > MAX_IMAGE_BYTES as u64 {
        return Err("That image is larger than 40 MiB.".into());
    }

    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Couldn't read the chosen image: {error}"))?;
    validate_encoded_size(bytes.len())?;
    Ok(bytes)
}

/// Reads a user-chosen file with a hard allocation/read bound and recognizes
/// its encoded contents. ImageIO, not the extension, decides whether it is an
/// image and reads only its first frame.
#[cfg(target_os = "macos")]
pub fn recognize_file(path: impl AsRef<Path>) -> Result<OcrResult, String> {
    let bytes = read_image_file(path.as_ref())?;
    recognize_native(&bytes, OcrSource::File)
}

#[cfg(not(target_os = "macos"))]
pub fn recognize_file(_path: impl AsRef<Path>) -> Result<OcrResult, String> {
    Err("Apple Vision OCR is available only on macOS.".into())
}

/// Shows the native picker. Cancelling is `Ok(None)`, distinct from malformed
/// input, no recognized text (an empty `text`), and recognition failures.
#[tauri::command(async)]
pub async fn choose_ocr_image(app: tauri::AppHandle) -> Result<Option<OcrResult>, String> {
    use tauri_plugin_dialog::DialogExt;

    let Some(picked) = app
        .dialog()
        .file()
        .set_title("Choose an image to read")
        .add_filter("Images", IMAGE_EXTENSIONS)
        .blocking_pick_file()
    else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|error| error.to_string())?;
    // Vision blocks for seconds; keep it off the async runtime thread.
    tauri::async_runtime::spawn_blocking(move || recognize_file(path))
        .await
        .map_err(|e| format!("OCR task failed: {e}"))?
        .map(Some)
}

/// Reads actual image bytes from the native pasteboard. A copied file URL is
/// deliberately not converted into an implicit file read by this module.
#[cfg(target_os = "macos")]
#[tauri::command(async)]
pub async fn read_clipboard_image() -> Result<OcrResult, String> {
    let bytes = crate::pasteboard::read_image_bytes()?;
    tauri::async_runtime::spawn_blocking(move || recognize_bytes(bytes))
        .await
        .map_err(|e| format!("OCR task failed: {e}"))?
}

#[cfg(not(target_os = "macos"))]
#[tauri::command(async)]
pub fn read_clipboard_image() -> Result<OcrResult, String> {
    Err("Apple Vision OCR is available only on macOS.".into())
}

fn validate_copy_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        Err("There is no recognized text to copy.".into())
    } else {
        Ok(())
    }
}

/// Copy is a separate, explicit native action. Do not trim here: whitespace,
/// NULs and line endings in recognized text are part of the result.
#[tauri::command]
pub fn cancel_ocr() {
    #[cfg(target_os = "macos")]
    // SAFETY: takes no arguments and only advances the native generation.
    unsafe {
        ffi::mp_vision_ocr_cancel();
    }
}

#[tauri::command(async)]
pub fn copy_ocr_text(text: String) -> Result<(), String> {
    validate_copy_text(&text)?;
    crate::paste::copy_text(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_size_bound_is_checked_without_allocating_the_input() {
        assert!(validate_encoded_size(0).unwrap_err().contains("no image"));
        assert!(validate_encoded_size(1).is_ok());
        assert!(validate_encoded_size(MAX_IMAGE_BYTES).is_ok());
        let error = validate_encoded_size(MAX_IMAGE_BYTES + 1).unwrap_err();
        assert!(error.contains("40 MiB"), "{error}");
    }

    #[test]
    fn native_text_decoding_is_length_based_and_exact() {
        assert_eq!(
            decode_utf8(b"first\nsecond\0  ").unwrap(),
            "first\nsecond\0  "
        );
        assert!(decode_utf8(&[0xff, 0xfe]).is_err());
    }

    #[test]
    fn result_serializes_its_source_without_changing_text() {
        let result = OcrResult {
            text: "let x = \"a\0b\";\n".into(),
            source: OcrSource::Clipboard,
        };
        let json = serde_json::to_value(result).unwrap();
        assert_eq!(json["source"], "clipboard");
        assert_eq!(json["text"], "let x = \"a\0b\";\n");
    }

    #[test]
    fn copy_rejects_empty_but_does_not_trim_nonempty_text() {
        assert!(validate_copy_text("").is_err());
        assert!(validate_copy_text(" \n").is_ok());
        assert!(validate_copy_text("a\0b").is_ok());
    }

    #[test]
    fn image_filter_includes_common_imageio_formats_not_documents() {
        for extension in ["png", "jpg", "heic", "webp", "tiff"] {
            assert!(IMAGE_EXTENSIONS.contains(&extension), "missing {extension}");
        }
        assert!(!IMAGE_EXTENSIONS.contains(&"pdf"));
        assert!(IMAGE_EXTENSIONS
            .iter()
            .all(|extension| extension.bytes().all(|b| b.is_ascii_lowercase())));
    }

    struct TestFile(std::path::PathBuf);

    impl TestFile {
        fn new(name: &str) -> Self {
            let unique = format!(
                "mouthpiece-ocr-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            Self(std::env::temp_dir().join(unique))
        }
    }

    impl Drop for TestFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn chosen_file_reads_exact_bytes() {
        let file = TestFile::new("bytes");
        std::fs::write(&file.0, b"not-trusted-as-an-image\0yet").unwrap();
        assert_eq!(
            read_image_file(&file.0).unwrap(),
            b"not-trusted-as-an-image\0yet"
        );
    }

    #[test]
    fn chosen_file_rejects_empty_and_oversize_before_a_large_read() {
        let empty = TestFile::new("empty");
        std::fs::write(&empty.0, []).unwrap();
        assert!(read_image_file(&empty.0).unwrap_err().contains("no image"));

        let huge = TestFile::new("huge");
        let file = std::fs::File::create(&huge.0).unwrap();
        // Sparse on normal macOS test filesystems; importantly this exercises
        // the metadata bound without allocating a 40-MiB Vec in the test.
        file.set_len(MAX_IMAGE_BYTES as u64 + 1).unwrap();
        assert!(read_image_file(&huge.0).unwrap_err().contains("40 MiB"));
    }
}
