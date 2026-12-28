//! Serialized native pasteboard access. AppKit work hops to the main thread
//! in the running app; Vision and persistence stay on worker threads. The
//! exact generation returned by every Mouthpiece write is remembered, so an
//! unrelated external copy is never dropped by a "skip next" heuristic.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;

static APP: OnceLock<AppHandle> = OnceLock::new();
static CLIPBOARD_IO: Mutex<()> = Mutex::new(());
static SELF_GENERATIONS: OnceLock<Mutex<VecDeque<i64>>> = OnceLock::new();
const REMEMBERED_WRITES: usize = 64;
const NATIVE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
pub const GENERATED_SOURCE: &str = "dev.mouthpiece";

pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

fn self_generations() -> &'static Mutex<VecDeque<i64>> {
    SELF_GENERATIONS.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn remember_generation(generation: i64) {
    let mut writes = self_generations().lock().unwrap();
    if let Some(index) = writes.iter().position(|g| *g == generation) {
        writes.remove(index);
    }
    writes.push_back(generation);
    while writes.len() > REMEMBERED_WRITES {
        writes.pop_front();
    }
}

pub fn is_self_generation(generation: i64) -> bool {
    self_generations().lock().unwrap().contains(&generation)
}

#[cfg(target_os = "macos")]
mod ffi {
    extern "C" {
        pub fn mp_clipboard_snapshot(
            board_name: *const u8,
            board_name_count: usize,
            include_generated: bool,
            first_string_fallback: bool,
            out: *mut *mut u8,
            out_count: *mut usize,
        ) -> bool;
        pub fn mp_clipboard_change_count(board_name: *const u8, count: usize) -> i64;
        pub fn mp_clipboard_access_behavior() -> i32;
        pub fn mp_clipboard_write_text(
            board_name: *const u8,
            board_name_count: usize,
            text: *const u8,
            text_count: usize,
            generated: bool,
            concealed: bool,
            source: *const u8,
            source_count: usize,
        ) -> i64;
        pub fn mp_clipboard_replace_image(
            board_name: *const u8,
            board_name_count: usize,
            expected: i64,
            bytes: *const u8,
            count: usize,
        ) -> i64;
        pub fn mp_clipboard_hold(board_name: *const u8, board_name_count: usize) -> i32;
        pub fn mp_clipboard_put_back(
            board_name: *const u8,
            board_name_count: usize,
            expected: i64,
        ) -> i64;
        pub fn mp_clipboard_read_image(
            board_name: *const u8,
            board_name_count: usize,
            out: *mut *mut u8,
            out_count: *mut usize,
        ) -> i32;
        pub fn mp_clipboard_write_media(
            board_name: *const u8,
            board_name_count: usize,
            bytes: *const u8,
            count: usize,
            is_image: bool,
        ) -> i64;
        pub fn mp_image_preview(
            bytes: *const u8,
            count: usize,
            max_edge: usize,
            out_size: *mut u64,
            out: *mut *mut u8,
            out_count: *mut usize,
        ) -> bool;
        pub fn mp_clipboard_is_main_thread() -> bool;
        pub fn mp_clipboard_free(pointer: *mut u8);
    }
}

/// Frees a native byte buffer even when JSON parsing or another operation
/// fails. Constructed and consumed inside the native dispatch closure, so the
/// raw pointer itself never crosses a thread boundary.
#[cfg(target_os = "macos")]
struct NativeBuffer {
    pointer: *mut u8,
    count: usize,
}

#[cfg(target_os = "macos")]
impl NativeBuffer {
    fn new(pointer: *mut u8, count: usize) -> Self {
        Self { pointer, count }
    }

    fn bytes(&self) -> &[u8] {
        if self.pointer.is_null() {
            &[]
        } else {
            // SAFETY: Swift returned a malloc'd buffer of `count` bytes that
            // remains allocated until this wrapper is dropped.
            unsafe { std::slice::from_raw_parts(self.pointer, self.count) }
        }
    }

    fn to_vec(&self) -> Vec<u8> {
        self.bytes().to_vec()
    }
}

#[cfg(target_os = "macos")]
impl Drop for NativeBuffer {
    fn drop(&mut self) {
        // SAFETY: every non-null buffer comes from mp_clipboard_* and is
        // freed exactly once here.
        unsafe { ffi::mp_clipboard_free(self.pointer) };
    }
}

#[cfg(target_os = "macos")]
fn on_native<T>(operation: impl FnOnce() -> T + Send + 'static) -> Result<T, String>
where
    T: Send + 'static,
{
    on_native_cancellable(operation, None)
}

/// Like `on_native`, but a timeout sets `cancel` before returning: a queued
/// main-thread operation (above all, a clipboard write) must never execute
/// late and out of order after the caller has already given up on it.
#[cfg(target_os = "macos")]
fn on_native_cancellable<T>(
    operation: impl FnOnce() -> T + Send + 'static,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<T, String>
where
    T: Send + 'static,
{
    use std::sync::atomic::Ordering;
    // The I/O lock is taken only while the operation runs on the executing
    // (main) thread, never while a worker waits for the hop, so a caller
    // already on the main thread can't deadlock against a waiting worker.
    let operation = move || {
        let _guard = lock_io();
        operation()
    };
    // SAFETY: this only reads the current thread identity.
    if unsafe { ffi::mp_clipboard_is_main_thread() } {
        if cancel
            .as_ref()
            .is_some_and(|token| token.load(Ordering::SeqCst))
        {
            return Err("Clipboard request was cancelled.".to_string());
        }
        return Ok(operation());
    }
    let Some(app) = APP.get() else {
        // Production code fails closed: AppKit access without the app would
        // silently run on an arbitrary worker thread. Unit tests use private
        // named pasteboards and have no Tauri app, so they run directly.
        #[cfg(test)]
        return Ok(operation());
        #[cfg(not(test))]
        return Err("Clipboard access isn't initialized yet.".to_string());
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let token = cancel.clone();
    app.run_on_main_thread(move || {
        if token
            .as_ref()
            .is_some_and(|token| token.load(Ordering::SeqCst))
        {
            return;
        }
        let _ = tx.send(operation());
    })
    .map_err(|e| format!("Couldn't dispatch clipboard access to AppKit: {e}"))?;
    match rx.recv_timeout(NATIVE_TIMEOUT) {
        Ok(value) => Ok(value),
        Err(_) => {
            if let Some(token) = &cancel {
                token.store(true, Ordering::SeqCst);
            }
            Err("AppKit didn't answer the clipboard request in time.".to_string())
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn on_native<T>(operation: impl FnOnce() -> T + Send + 'static) -> Result<T, String>
where
    T: Send + 'static,
{
    let _ = operation;
    Err("Clipboard history needs macOS.".to_string())
}

#[cfg(not(target_os = "macos"))]
fn on_native_cancellable<T>(
    _operation: impl FnOnce() -> T + Send + 'static,
    _cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<T, String>
where
    T: Send + 'static,
{
    Err("Clipboard history needs macOS.".to_string())
}

fn lock_io() -> std::sync::MutexGuard<'static, ()> {
    CLIPBOARD_IO.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessBehavior {
    Unsupported,
    Default,
    Ask,
    AlwaysAllow,
    AlwaysDeny,
}

impl AccessBehavior {
    pub fn allows_background(self) -> bool {
        matches!(self, Self::Unsupported | Self::AlwaysAllow)
    }
}

pub fn access_behavior() -> AccessBehavior {
    // Shares the clipboard I/O lock like every other native access, and a
    // transient dispatch failure reads as "unknown — check again", never as
    // a false AlwaysDeny that tells the user capture was refused.
    let answer = on_native(|| {
        // SAFETY: no arguments; availability is handled on the Swift side.
        unsafe { ffi::mp_clipboard_access_behavior() }
    });
    match answer {
        Ok(0) => AccessBehavior::Default,
        Ok(1) => AccessBehavior::Ask,
        Ok(2) => AccessBehavior::AlwaysAllow,
        Ok(3) => AccessBehavior::AlwaysDeny,
        Ok(_) => AccessBehavior::Unsupported,
        Err(_) => AccessBehavior::Ask,
    }
}

pub fn change_count() -> Result<i64, String> {
    change_count_for(None)
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn change_count_for(board: Option<String>) -> Result<i64, String> {
    on_native(move || {
        let (pointer, count) = board
            .as_ref()
            .map_or((std::ptr::null(), 0), |name| (name.as_ptr(), name.len()));
        // SAFETY: the optional board name outlives this synchronous call.
        unsafe { ffi::mp_clipboard_change_count(pointer, count) }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotStatus {
    Text,
    NoText,
    Excluded,
    Unstable,
    Ambiguous,
    /// One or more copied files.
    Files,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Snapshot {
    pub start_change_count: i64,
    pub end_change_count: i64,
    pub status: SnapshotStatus,
    pub text: Option<String>,
    pub declared_source: Option<String>,
    pub remote: bool,
    #[serde(default)]
    pub files: Option<Vec<String>>,
}

impl Snapshot {
    pub fn coherent_text(&self) -> Option<&str> {
        (self.status == SnapshotStatus::Text && self.start_change_count == self.end_change_count)
            .then_some(self.text.as_deref())
            .flatten()
    }
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn snapshot(include_generated: bool) -> Result<Snapshot, String> {
    snapshot_for(None, include_generated, false)
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn snapshot_for(
    board: Option<String>,
    include_generated: bool,
    first_string_fallback: bool,
) -> Result<Snapshot, String> {
    {
        on_native(move || {
            let (board_pointer, board_count) = board
                .as_ref()
                .map_or((std::ptr::null(), 0), |name| (name.as_ptr(), name.len()));
            let mut pointer = std::ptr::null_mut();
            let mut count = 0;
            // SAFETY: inputs outlive the call; outputs are immediately owned
            // by NativeBuffer and freed on every return path.
            let ok = unsafe {
                ffi::mp_clipboard_snapshot(
                    board_pointer,
                    board_count,
                    include_generated,
                    first_string_fallback,
                    &mut pointer,
                    &mut count,
                )
            };
            let buffer = NativeBuffer::new(pointer, count);
            if !ok {
                return Err("Couldn't read the native clipboard snapshot.".to_string());
            }
            serde_json::from_slice::<Snapshot>(buffer.bytes()).map_err(|e| e.to_string())
        })?
    }
}

/// Explicit user-originated text read. Generated values are allowed here;
/// concealed/transient values are still refused by the native snapshot. A
/// multi-item clipboard falls back to its first string item here, unlike
/// automatic Pockets capture, which treats that as ambiguous.
pub fn read_text() -> Result<Option<String>, String> {
    let snapshot = snapshot_for(None, true, true)?;
    if snapshot.status == SnapshotStatus::Unstable {
        return Err("The clipboard changed while it was being read. Try again.".to_string());
    }
    Ok(snapshot.coherent_text().map(str::to_string))
}

/// Self generations are meaningful for the General pasteboard only. Private
/// named boards used by native tests have independent change-count spaces.
fn should_track_generation(generated: bool, board: &Option<String>) -> bool {
    generated && board.is_none()
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn write_text_with_options(
    board: Option<String>,
    text: String,
    generated: bool,
    concealed: bool,
    source: Option<String>,
) -> Result<i64, String> {
    let track_generation = should_track_generation(generated, &board);
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let generation = {
        on_native_cancellable(
            move || {
                let (board_pointer, board_count) = board
                    .as_ref()
                    .map_or((std::ptr::null(), 0), |name| (name.as_ptr(), name.len()));
                let (source_pointer, source_count) = source
                    .as_ref()
                    .map_or((std::ptr::null(), 0), |value| (value.as_ptr(), value.len()));
                // SAFETY: all byte slices outlive this synchronous call.
                let generation = unsafe {
                    ffi::mp_clipboard_write_text(
                        board_pointer,
                        board_count,
                        text.as_ptr(),
                        text.len(),
                        generated,
                        concealed,
                        source_pointer,
                        source_count,
                    )
                };
                // Recorded while the I/O lock is still held, so the monitor
                // can't observe the new changeCount before it is remembered.
                if track_generation && generation >= 0 {
                    remember_generation(generation);
                }
                generation
            },
            Some(cancel),
        )
    }?;
    if generation < 0 {
        return Err("The native clipboard write failed.".to_string());
    }
    Ok(generation)
}

/// Every application-originated copy goes through here. The generation is
/// registered only after the exact write has completed.
pub fn write_generated_text(text: &str, source: Option<&str>) -> Result<i64, String> {
    write_text_with_options(
        None,
        text.to_string(),
        true,
        false,
        source.map(str::to_string),
    )
}

/// For text that looks like a password or token: other clipboard tools are
/// asked not to keep it.
pub fn write_concealed_text(text: &str) -> Result<i64, String> {
    write_text_with_options(
        None,
        text.to_string(),
        true,
        true,
        Some(GENERATED_SOURCE.to_string()),
    )
}

/// Copies files (newline-separated paths) or PNG bytes.
pub fn write_media(bytes: Vec<u8>, is_image: bool) -> Result<(), String> {
    write_media_to(None, bytes, is_image).map(|_| ())
}

/// Keeps a copy of the clipboard for [`put_back`]. False when it holds
/// nothing that should be restored.
pub fn hold() -> Result<bool, String> {
    hold_on(None)
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn hold_on(board: Option<String>) -> Result<bool, String> {
    on_native(move || {
        let (pointer, count) = board
            .as_ref()
            .map_or((std::ptr::null(), 0), |name| (name.as_ptr(), name.len()));
        // SAFETY: the optional board name outlives this synchronous call.
        unsafe { ffi::mp_clipboard_hold(pointer, count) == 0 }
    })
}

/// Restores what [`hold`] kept, if nothing has been copied since
/// `generation`. False when the clipboard was left as it is.
pub fn put_back(generation: i64) -> Result<bool, String> {
    put_back_on(None, generation)
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn put_back_on(board: Option<String>, generation: i64) -> Result<bool, String> {
    let track = should_track_generation(true, &board);
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let written = on_native_cancellable(
        move || {
            let (pointer, count) = board
                .as_ref()
                .map_or((std::ptr::null(), 0), |name| (name.as_ptr(), name.len()));
            // SAFETY: the optional board name outlives this synchronous call.
            let written = unsafe { ffi::mp_clipboard_put_back(pointer, count, generation) };
            if track && written >= 0 {
                remember_generation(written);
            }
            written
        },
        Some(cancel),
    )?;
    match written {
        -2 => Ok(false),
        w if w < 0 => Err("The native clipboard write failed.".to_string()),
        _ => Ok(true),
    }
}

/// Swaps the copied picture for `bytes` if nothing else has been copied since
/// `generation` and it is all the clipboard holds. False when left alone.
pub fn replace_image(generation: i64, bytes: Vec<u8>) -> Result<bool, String> {
    replace_image_on(None, generation, bytes)
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn replace_image_on(
    board: Option<String>,
    generation: i64,
    bytes: Vec<u8>,
) -> Result<bool, String> {
    let track = should_track_generation(true, &board);
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let written = on_native_cancellable(
        move || {
            let (pointer, count) = board
                .as_ref()
                .map_or((std::ptr::null(), 0), |name| (name.as_ptr(), name.len()));
            // SAFETY: the slices outlive this synchronous call.
            let written = unsafe {
                ffi::mp_clipboard_replace_image(
                    pointer,
                    count,
                    generation,
                    bytes.as_ptr(),
                    bytes.len(),
                )
            };
            if track && written >= 0 {
                remember_generation(written);
            }
            written
        },
        Some(cancel),
    )?;
    match written {
        -2 => Ok(false),
        w if w < 0 => Err("The native clipboard write failed.".to_string()),
        _ => Ok(true),
    }
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn write_media_to(board: Option<String>, bytes: Vec<u8>, is_image: bool) -> Result<i64, String> {
    let track = should_track_generation(true, &board);
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let generation = on_native_cancellable(
        move || {
            let (pointer, count) = board
                .as_ref()
                .map_or((std::ptr::null(), 0), |name| (name.as_ptr(), name.len()));
            // SAFETY: the slices outlive this synchronous call.
            let generation = unsafe {
                ffi::mp_clipboard_write_media(pointer, count, bytes.as_ptr(), bytes.len(), is_image)
            };
            if track && generation >= 0 {
                remember_generation(generation);
            }
            generation
        },
        Some(cancel),
    )?;
    if generation < 0 {
        return Err("The native clipboard write failed.".to_string());
    }
    Ok(generation)
}

/// A bounded PNG preview and the original's width and height. Call from a
/// worker thread; ImageIO needs no main-thread hop.
#[cfg(target_os = "macos")]
pub fn image_preview(bytes: &[u8], max_edge: u32) -> Result<(Vec<u8>, u64, u64), String> {
    let mut size = [0u64; 2];
    let mut pointer = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: `size` holds the two values written; the buffer is owned below.
    let ok = unsafe {
        ffi::mp_image_preview(
            bytes.as_ptr(),
            bytes.len(),
            max_edge as usize,
            size.as_mut_ptr(),
            &mut pointer,
            &mut count,
        )
    };
    let buffer = NativeBuffer::new(pointer, count);
    if !ok {
        return Err("Couldn't decode the image.".to_string());
    }
    Ok((buffer.to_vec(), size[0], size[1]))
}

#[cfg(not(target_os = "macos"))]
pub fn image_preview(_bytes: &[u8], _max_edge: u32) -> Result<(Vec<u8>, u64, u64), String> {
    Err("Clipboard history needs macOS.".to_string())
}

pub fn read_image_bytes() -> Result<Vec<u8>, String> {
    read_image_for(None)
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn read_image_for(board: Option<String>) -> Result<Vec<u8>, String> {
    {
        on_native(move || {
            let (board_pointer, board_count) = board
                .as_ref()
                .map_or((std::ptr::null(), 0), |name| (name.as_ptr(), name.len()));
            let mut pointer = std::ptr::null_mut();
            let mut count = 0;
            // SAFETY: outputs are owned by NativeBuffer below.
            let status = unsafe {
                ffi::mp_clipboard_read_image(board_pointer, board_count, &mut pointer, &mut count)
            };
            let buffer = NativeBuffer::new(pointer, count);
            match status {
                0 => Ok(buffer.to_vec()),
                1 => Err("The clipboard doesn't contain an image.".to_string()),
                2 => Err(
                    "This clipboard image is marked sensitive or transient and wasn't read."
                        .to_string(),
                ),
                3 => Err(
                    "That's a copied file, not image data. Use Choose image to read the file."
                        .to_string(),
                ),
                5 => Err(
                    "That image is too large to read (200 megapixels / 100 MiB maximum)."
                        .to_string(),
                ),
                _ => Err("Couldn't decode the clipboard image.".to_string()),
            }
        })?
    }
}

pub fn open_access_settings() -> Result<(), String> {
    // Spawn without waiting: `open` forks the System Settings handoff, and
    // waiting on it would stall whichever thread issued the command.
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Pasteboard")
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't open Paste from Other Apps settings: {e}"))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn board_name(label: &str) -> String {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        format!(
            "dev.mouthpiece.test.{}.{}.{}",
            std::process::id(),
            label,
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )
    }

    #[test]
    fn private_pasteboard_preserves_unicode_nul_and_declared_source() {
        let board = board_name("unicode");
        let text = "héllo 🦀\0 trailing \n".to_string();
        let generation = write_text_with_options(
            Some(board.clone()),
            text.clone(),
            false,
            false,
            Some("com.example.Editor".to_string()),
        )
        .unwrap();
        assert_eq!(change_count_for(Some(board.clone())).unwrap(), generation);
        let snapshot = snapshot_for(Some(board), false, false).unwrap();
        assert_eq!(snapshot.coherent_text(), Some(text.as_str()));
        assert_eq!(
            snapshot.declared_source.as_deref(),
            Some("com.example.Editor")
        );
        assert!(!snapshot.remote);
        // A private board's changeCount lives in its own space and must never
        // be remembered as a General-pasteboard self write. Checked on the
        // decision itself: the global list is shared with parallel tests.
        assert!(!should_track_generation(
            false,
            &Some(board_name("unicode"))
        ));
        assert!(!should_track_generation(true, &Some(board_name("unicode"))));
        assert!(should_track_generation(true, &None));
        assert!(!should_track_generation(false, &None));
    }

    #[test]
    fn self_generation_tracking_matches_an_exact_generation_only() {
        let generation = -9_000_000_001;
        remember_generation(generation);
        assert!(is_self_generation(generation));
        assert!(!is_self_generation(generation + 1));
    }

    #[test]
    fn generated_and_concealed_markers_have_distinct_explicit_behavior() {
        let generated_board = board_name("generated");
        let generation = write_text_with_options(
            Some(generated_board.clone()),
            "generated".to_string(),
            true,
            false,
            Some(GENERATED_SOURCE.to_string()),
        )
        .unwrap();
        assert!(generation >= 0);
        let automatic = snapshot_for(Some(generated_board.clone()), false, false).unwrap();
        assert_eq!(automatic.status, SnapshotStatus::Excluded);
        assert_eq!(automatic.text, None);
        let explicit = snapshot_for(Some(generated_board), true, false).unwrap();
        assert_eq!(explicit.coherent_text(), Some("generated"));

        let concealed_board = board_name("concealed");
        write_text_with_options(
            Some(concealed_board.clone()),
            "canary-never-return-this".to_string(),
            true,
            true,
            None,
        )
        .unwrap();
        let concealed = snapshot_for(Some(concealed_board), true, false).unwrap();
        assert_eq!(concealed.status, SnapshotStatus::Excluded);
        assert_eq!(concealed.text, None);
    }

    #[test]
    fn a_borrowed_clipboard_comes_back_unless_something_else_was_copied() {
        let board = Some(board_name("borrow"));
        let write = |text: &str, concealed: bool| {
            write_text_with_options(board.clone(), text.into(), false, concealed, None).unwrap()
        };
        let text = || snapshot_for(board.clone(), false, false).unwrap().text;

        write("mine", false);
        assert!(hold_on(board.clone()).unwrap());
        let dictated = write("dictated", false);
        assert!(!put_back_on(board.clone(), dictated - 1).unwrap());
        assert!(put_back_on(board.clone(), dictated).unwrap());
        assert_eq!(text().as_deref(), Some("mine"));

        assert!(hold_on(board.clone()).unwrap());
        write("dictated", false);
        write("copied since", false);
        assert!(!put_back_on(board.clone(), dictated).unwrap());
        assert_eq!(text().as_deref(), Some("copied since"));

        // Our own writes, a shrunk screenshot among them, count as yours.
        write_text_with_options(board.clone(), "shrunk".into(), true, false, None).unwrap();
        assert!(hold_on(board.clone()).unwrap());

        write("hunter2", true);
        assert!(!hold_on(board.clone()).unwrap());
    }

    #[test]
    fn a_picture_is_replaced_only_while_it_is_all_that_was_copied() {
        let board = Some(board_name("replace"));
        let png = |data: &str| {
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data).unwrap()
        };
        // Two different 1x1 PNGs.
        let original = png("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhWQNWwAAAABJRU5ErkJggg==");
        let small = png("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==");
        let copied = write_media_to(board.clone(), original, true).unwrap();
        let replace = |generation| replace_image_on(board.clone(), generation, small.clone());
        assert!(!replace(copied - 1).unwrap());
        assert!(replace(copied).unwrap());
        assert_eq!(read_image_for(board.clone()).unwrap(), small);

        let text =
            write_text_with_options(board.clone(), "words".into(), false, false, None).unwrap();
        assert!(!replace(text).unwrap());
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn files_and_images_round_trip_on_a_private_board() {
        let board = Some(format!("dev.mouthpiece.test.{}", uuid::Uuid::new_v4()));
        write_media_to(board.clone(), b"/tmp/a b.txt\n/tmp/c.txt".to_vec(), false).unwrap();
        let snapshot = snapshot_for(board.clone(), true, false).unwrap();
        assert_eq!(snapshot.status, SnapshotStatus::Files);
        assert_eq!(snapshot.files.unwrap(), ["/tmp/a b.txt", "/tmp/c.txt"]);

        // A 1x1 PNG.
        let png = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhWQNWwAAAABJRU5ErkJggg==",
        )
        .unwrap();
        let (preview, width, height) = image_preview(&png, 640).unwrap();
        assert_eq!((width, height), (1, 1));
        assert!(preview.starts_with(b"\x89PNG"));
        write_media_to(board.clone(), png.clone(), true).unwrap();
        assert_eq!(read_image_for(board).unwrap(), png);
    }
}
