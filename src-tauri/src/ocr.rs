//! Explicit, on-device OCR using Apple Vision. Images stay in memory for the
//! duration of a request; they are not written to history or temporary files.
//! `swift/VisionOCR.swift` owns ImageIO validation, request serialization and
//! cancellation, while this module owns every buffer returned across the C ABI.

use std::path::Path;

/// Encoded input bound. The native side independently enforces this and a
/// 200-megapixel decoded bound; anything smaller is downscaled, not refused.
pub const MAX_IMAGE_BYTES: usize = 100 * 1024 * 1024;

pub const DEFAULT_MAX_EDGE: u32 = 2560;
pub const MAX_EDGE_RANGE: std::ops::RangeInclusive<u32> = 1440..=3840;

pub fn default_max_edge() -> u32 {
    DEFAULT_MAX_EDGE
}

/// The setting can be hand-edited in the config file.
fn clamp_edge(max_edge: u32) -> u32 {
    max_edge.clamp(*MAX_EDGE_RANGE.start(), *MAX_EDGE_RANGE.end())
}

/// Which queue a request joins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// The user is waiting: a newer request cancels this one.
    Interactive,
    /// Region capture and Auto-OCR: each one finishes.
    Queued,
}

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
    /// How the image was shrunk, when it was.
    pub note: Option<String>,
}

fn size_label(bytes: u64) -> String {
    match bytes {
        0..=104_857 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0)),
    }
}

/// `stats` is what the native side reports: bytes before and after, then both
/// sizes in pixels. All zeros means the image was used as it was.
fn compression_note(stats: [u64; 6], text: &str) -> Option<String> {
    let [before, after, ..] = stats;
    (before > 0).then(|| {
        let words = text.split_whitespace().count();
        format!(
            "Compressed {} → {} · {words} {} read",
            size_label(before),
            size_label(after),
            if words == 1 { "word" } else { "words" }
        )
    })
}

#[cfg(target_os = "macos")]
mod ffi {
    extern "C" {
        pub fn mp_vision_ocr_recognize(
            bytes: *const u8,
            length: usize,
            max_edge: usize,
            queued: bool,
            out_stats: *mut u64,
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
        return Err("That image is larger than 100 MiB.".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn recognize_native(
    bytes: &[u8],
    source: OcrSource,
    max_edge: u32,
    lane: Lane,
) -> Result<OcrResult, String> {
    validate_encoded_size(bytes.len())?;
    let mut pointer = std::ptr::null_mut();
    let mut length = 0usize;
    let mut stats = [0u64; 6];
    // SAFETY: Swift copies `bytes` before queueing work, so this slice only
    // needs to outlive the blocking call. Both output pointers are valid and
    // the returned allocation immediately becomes NativeBuffer's responsibility.
    let ok = unsafe {
        ffi::mp_vision_ocr_recognize(
            bytes.as_ptr(),
            bytes.len(),
            max_edge as usize,
            lane == Lane::Queued,
            stats.as_mut_ptr(),
            &mut pointer,
            &mut length,
        )
    };
    let output = NativeBuffer { pointer, length };
    let text = output.into_string()?;
    if ok {
        let note = compression_note(stats, &text);
        Ok(OcrResult { text, source, note })
    } else if text.is_empty() {
        Err("Apple Vision OCR failed without an error message.".into())
    } else {
        Err(text)
    }
}

/// Recognizes encoded image bytes obtained from the clipboard or a screen
/// region. Vision/ImageIO validates the content; no filename or MIME-type
/// claim is trusted.
#[cfg(target_os = "macos")]
pub fn recognize_bytes(bytes: Vec<u8>, max_edge: u32, lane: Lane) -> Result<OcrResult, String> {
    recognize_native(&bytes, OcrSource::Clipboard, clamp_edge(max_edge), lane)
}

#[cfg(not(target_os = "macos"))]
pub fn recognize_bytes(_bytes: Vec<u8>, _max_edge: u32, _lane: Lane) -> Result<OcrResult, String> {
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
        return Err("That image is larger than 100 MiB.".into());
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
pub fn recognize_file(path: impl AsRef<Path>, max_edge: u32) -> Result<OcrResult, String> {
    let bytes = read_image_file(path.as_ref())?;
    recognize_native(
        &bytes,
        OcrSource::File,
        clamp_edge(max_edge),
        Lane::Interactive,
    )
}

#[cfg(not(target_os = "macos"))]
pub fn recognize_file(_path: impl AsRef<Path>, _max_edge: u32) -> Result<OcrResult, String> {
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
    let max_edge = crate::config::load(&app).ocr_max_edge;
    // Vision blocks for seconds; keep it off the async runtime thread.
    tauri::async_runtime::spawn_blocking(move || recognize_file(path, max_edge))
        .await
        .map_err(|e| format!("OCR task failed: {e}"))?
        .map(Some)
}

/// Reads actual image bytes from the native pasteboard. A copied file URL is
/// deliberately not converted into an implicit file read by this module.
#[cfg(target_os = "macos")]
#[tauri::command(async)]
pub async fn read_clipboard_image(app: tauri::AppHandle) -> Result<OcrResult, String> {
    let bytes = crate::pasteboard::read_image_bytes()?;
    let max_edge = crate::config::load(&app).ocr_max_edge;
    tauri::async_runtime::spawn_blocking(move || {
        recognize_bytes(bytes, max_edge, Lane::Interactive)
    })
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
        assert!(error.contains("100 MiB"), "{error}");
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
            note: None,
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
        assert!(read_image_file(&huge.0).unwrap_err().contains("100 MiB"));
    }

    #[test]
    fn compression_note_reports_sizes_and_words_only_when_shrunk() {
        assert_eq!(compression_note([0; 6], "a b"), None);
        assert_eq!(
            compression_note([14_889_779, 1_153_434, 1, 1, 1, 1], "one two  three").unwrap(),
            "Compressed 14.2 MB → 1.1 MB · 3 words read"
        );
        assert!(compression_note([2048, 1024, 1, 1, 1, 1], "one")
            .unwrap()
            .ends_with("2 KB → 1 KB · 1 word read"));
    }

    /// An uncompressed 24-bit BMP with `word` in blocky capitals.
    #[cfg(target_os = "macos")]
    fn bmp(width: usize, height: usize, scale: usize, word: &[[u8; 7]]) -> Vec<u8> {
        let row = (width * 3).div_ceil(4) * 4;
        let mut out = vec![255u8; 54 + row * height];
        let size = out.len() as u32;
        out[..54].fill(0);
        out[..2].copy_from_slice(b"BM");
        out[2..6].copy_from_slice(&size.to_le_bytes());
        out[10..14].copy_from_slice(&54u32.to_le_bytes());
        out[14..18].copy_from_slice(&40u32.to_le_bytes());
        out[18..22].copy_from_slice(&(width as i32).to_le_bytes());
        out[22..26].copy_from_slice(&(-(height as i32)).to_le_bytes());
        out[26] = 1;
        out[28] = 24;
        for (letter, glyph) in word.iter().enumerate() {
            for (y, bits) in glyph.iter().enumerate() {
                for x in (0..5).filter(|x| bits & (16 >> x) != 0) {
                    let left = scale * (2 + letter * 6 + x);
                    let top = height / 2 - scale * 4 + scale * y;
                    for line in top..top + scale {
                        let start = 54 + line * row + left * 3;
                        out[start..start + scale * 3].fill(0);
                    }
                }
            }
        }
        out
    }

    #[cfg(target_os = "macos")]
    const HELLO: [[u8; 7]; 5] = [
        [17, 17, 17, 31, 17, 17, 17],
        [31, 16, 16, 30, 16, 16, 31],
        [16, 16, 16, 16, 16, 16, 31],
        [16, 16, 16, 16, 16, 16, 31],
        [14, 17, 17, 17, 17, 17, 14],
    ];

    #[test]
    #[cfg(target_os = "macos")]
    fn a_large_image_is_downscaled_and_still_read() {
        // 69 MiB and 24 MP: over both of the old refusal limits.
        let image = bmp(6000, 4020, 48, &HELLO);
        assert!(image.len() > 40 * 1024 * 1024);
        let result = recognize_bytes(image, DEFAULT_MAX_EDGE, Lane::Queued)
            .expect("recognize a large image");
        assert!(
            result.text.to_uppercase().contains("HELLO"),
            "{}",
            result.text
        );
        let note = result.note.expect("a compression note");
        assert!(note.starts_with("Compressed 69"), "{note}");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_small_image_is_left_as_it_is_and_junk_is_refused() {
        let result = recognize_bytes(bmp(640, 200, 14, &HELLO), DEFAULT_MAX_EDGE, Lane::Queued)
            .expect("recognize a small image");
        assert_eq!(result.note, None);
        assert!(
            result.text.to_uppercase().contains("HELLO"),
            "{}",
            result.text
        );
        let junk = recognize_bytes(b"not an image".to_vec(), DEFAULT_MAX_EDGE, Lane::Queued);
        assert!(junk.unwrap_err().contains("readable image"));
    }

    /// Sparse text on a shaded panel, in a downscaled image: a contrast
    /// stretch once flattened this to black.
    #[test]
    #[cfg(target_os = "macos")]
    fn text_on_a_shaded_panel_survives_downscaling() {
        let (width, height) = (3840, 2160);
        let mut image = bmp(width, height, 14, &HELLO);
        for y in 700..1460 {
            for x in 0..width {
                let at = 54 + y * width * 3 + x * 3;
                if image[at] == 255 {
                    image[at..at + 3].fill(170);
                }
            }
        }
        let result = recognize_bytes(image, DEFAULT_MAX_EDGE, Lane::Queued).expect("recognize");
        assert!(result.note.is_some());
        assert!(
            result.text.to_uppercase().contains("HELLO"),
            "{:?}",
            result.text
        );
    }
}
