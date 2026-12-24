//! Opt-in clipboard history and explicit, pinned Pockets. Likely secrets are
//! classified in memory and never persisted as text; only a metadata marker
//! is kept. Raw clip values never appear in events or logs. Storage lives in
//! `clipstore.rs`.

use crate::clipstore::{Clip, Db, Kind, NewClip, Source, Tx, DB_ERROR};
use crate::secrets::{is_secret, likely_secret};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_COMBINED_BYTES: usize = 1024 * 1024;
const POLL: Duration = Duration::from_millis(500);
const RETENTION_INTERVAL: Duration = Duration::from_secs(60 * 60);
const PREVIEW_CHARS: usize = 1_200;
static STORE_LOCK: Mutex<()> = Mutex::new(());
static HOTKEY_QUEUE: OnceLock<std::sync::mpsc::Sender<AppHandle>> = OnceLock::new();

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn default_retention_days() -> u32 {
    7
}

pub fn default_shortcut() -> crate::config::ShortcutConfig {
    crate::config::ShortcutConfig {
        meta: true,
        ctrl: true,
        alt: true,
        shift: true,
        code: "KeyC".to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureStatus {
    Disabled,
    Capturing,
    PermissionNeeded,
    Denied,
    PausedCompare,
    StorageError,
}

pub struct PocketState {
    /// Serializes enable/disable and shortcut replacement so registration,
    /// in-memory state, and persisted config can't interleave.
    lifecycle: Mutex<()>,
    enabled: AtomicBool,
    generation: AtomicU64,
    epoch: AtomicU64,
    last_change: Mutex<Option<i64>>,
    last_retention: Mutex<Instant>,
    last_hotkey: Mutex<Option<Instant>>,
    shortcut: Mutex<crate::config::ShortcutConfig>,
    shortcut_error: Mutex<Option<String>>,
    /// Whether `shortcut` is ours in the OS right now. When it failed to
    /// register, the chord belongs to someone else and is left alone.
    registered: AtomicBool,
    storage_error: Mutex<Option<String>>,
}

impl PocketState {
    pub fn new(cfg: &crate::config::AppConfig) -> Self {
        Self {
            lifecycle: Mutex::new(()),
            enabled: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            last_change: Mutex::new(None),
            last_retention: Mutex::new(Instant::now()),
            last_hotkey: Mutex::new(None),
            shortcut: Mutex::new(cfg.pocket_shortcut.clone().unwrap_or_else(default_shortcut)),
            shortcut_error: Mutex::new(None),
            registered: AtomicBool::new(false),
            storage_error: Mutex::new(None),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    /// Whether this key press is the Pocket's.
    pub fn owns_hotkey(&self, pressed: &tauri_plugin_global_shortcut::Shortcut) -> bool {
        self.registered.load(Ordering::SeqCst) && self.is_pocket_shortcut(pressed)
    }

    pub fn is_pocket_shortcut(&self, candidate: &tauri_plugin_global_shortcut::Shortcut) -> bool {
        crate::shortcut::to_shortcut(&self.shortcut.lock().unwrap())
            .is_ok_and(|shortcut| shortcut == *candidate)
    }

    fn current_epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    fn invalidate_work(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        *self.last_change.lock().unwrap() = None;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipSource {
    pub app_name: String,
    pub bundle_id: String,
    pub declared: bool,
}

/// The pre-SQLite `pockets.json`, read once to import it.
#[derive(Deserialize)]
struct LegacyEntry {
    sequence: u64,
    created_ms: u64,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    source: Option<ClipSource>,
    #[serde(default)]
    pinned: bool,
}

#[derive(Deserialize)]
struct LegacyStore {
    entries: Vec<LegacyEntry>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ClipView {
    id: String,
    created_ms: u64,
    preview: String,
    source: Option<ClipSource>,
    pinned: bool,
    sensitive: bool,
    tags: Vec<String>,
    /// The Type on its own, and the descriptor tags without it.
    kind: String,
    labels: Vec<String>,
    vault: bool,
    /// Suggested by the local model and not yet confirmed.
    ai: Vec<String>,
}

impl ClipView {
    fn from_clip(clip: Clip) -> Self {
        let preview = if clip.sensitive {
            "Likely sensitive content · not stored".to_string()
        } else {
            preview(clip.body.as_deref().unwrap_or_default())
        };
        // The webview filters on one list: the Type first, then the tags.
        let label = if clip.sensitive {
            "Sensitive"
        } else {
            type_label(&clip.kind)
        };
        let label = if clip.vault { "Vault" } else { label };
        let kind = label.to_string();
        let labels = clip.tags.clone();
        let mut tags = vec![kind.clone()];
        tags.extend(clip.tags);
        Self {
            id: clip.id,
            created_ms: clip.updated_ms,
            preview,
            source: clip.source.map(|s| ClipSource {
                app_name: s.app_name,
                bundle_id: s.bundle_id,
                declared: s.declared,
            }),
            pinned: clip.pinned,
            sensitive: clip.sensitive,
            tags,
            kind,
            labels,
            vault: clip.vault,
            ai: clip.ai_tags,
        }
    }
}

/// `#SQL query` → `sql-query`.
fn tag_name(raw: &str) -> Result<String, String> {
    let name = raw
        .trim()
        .trim_start_matches('#')
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-");
    let valid = !name.is_empty()
        && name.chars().count() <= 32
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err("Tags are up to 32 letters, numbers, - or _.".to_string());
    }
    Ok(name)
}

fn type_label(kind: &str) -> &'static str {
    match kind {
        "code" => "Code",
        "command" => "Command",
        "json" => "JSON",
        "url" => "URL",
        "image" => "Image",
        "file" => "File",
        "ocr" => "OCR",
        _ => "Text",
    }
}

fn preview(text: &str) -> String {
    let mut chars = text.chars();
    let mut preview: String = chars.by_ref().take(PREVIEW_CHARS).collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    preview
}

#[derive(Serialize)]
pub struct ClipboardSettings {
    enabled: bool,
    retention_days: u32,
    shortcut: crate::config::ShortcutConfig,
    shortcut_error: Option<String>,
    access: crate::pasteboard::AccessBehavior,
    status: CaptureStatus,
    entries: usize,
    pinned: usize,
    text_bytes: usize,
}

fn store_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("clipboard");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

fn db_path(dir: &Path) -> PathBuf {
    dir.join("clips.db")
}

fn legacy_path(dir: &Path) -> PathBuf {
    dir.join("pockets.json")
}

/// Opens the database, first importing `pockets.json` if it is still there.
/// The old file is removed only after the import has committed.
fn open_at(dir: &Path) -> Result<Db, String> {
    let legacy = legacy_path(dir);
    let old = match std::fs::read(&legacy) {
        Ok(bytes) => {
            let store = serde_json::from_slice::<LegacyStore>(&bytes).map_err(|e| {
                format!("Clipboard history is unreadable ({e}); it wasn't overwritten.")
            })?;
            Some((store, crate::clipstore::fingerprint(&bytes)))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(format!("Couldn't read clipboard history: {err}")),
    };
    let mut db = Db::open(&db_path(dir))?;
    if let Some((mut old, fingerprint)) = old {
        old.entries.sort_by_key(|e| (e.created_ms, e.sequence));
        db.transaction(|tx| {
            // Already imported if removing the file failed last time.
            if tx.imported(fingerprint)? {
                return Ok(());
            }
            for entry in &old.entries {
                import_entry(tx, entry)?;
            }
            tx.mark_imported(fingerprint)
        })?;
        std::fs::remove_file(&legacy)
            .map_err(|e| format!("Couldn't remove the old clipboard file: {e}"))?;
        remove_legacy_leftovers(dir);
    }
    Ok(db)
}

/// Temporary files a crash in the old store may have left, with clips in them.
fn remove_legacy_leftovers(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(".pockets.") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Re-checks on the way in, since older versions let some secrets through. A
/// pinned clip was saved on purpose and has no other copy, so it loses its
/// text only to an unmistakable credential, not to a contextual guess.
fn import_entry(tx: &Tx, entry: &LegacyEntry) -> Result<(), String> {
    let secret = |text: &str| {
        if entry.pinned {
            is_secret(text)
        } else {
            likely_secret(text)
        }
    };
    let text = entry.text.as_deref().filter(|t| !secret(t));
    let (kind, tags) = text.map_or((Kind::Text, Vec::new()), classify);
    // A removed pin is stamped now, or retention would hide that it happened.
    let dropped_pin = entry.pinned && entry.text.is_some() && text.is_none();
    let saved = tx.save(NewClip {
        text,
        kind,
        tags: &tags,
        source: entry.source.clone().map(ClipSource::into_store),
        now_ms: if dropped_pin {
            now_ms()
        } else {
            entry.created_ms
        },
        pin: false,
    })?;
    if entry.pinned && text.is_some() {
        tx.keep_pin(&saved.id)?;
    }
    Ok(())
}

/// One transaction against the store. Serialized, so readers never see the
/// legacy import half done; an error rolls everything back. A store that
/// can't be opened or written is recorded; a refused action is not.
fn with_store<T>(
    app: &AppHandle,
    work: impl FnOnce(&Tx) -> Result<T, String>,
) -> Result<T, String> {
    let _guard = STORE_LOCK.lock().unwrap();
    let mut db = store_dir(app)
        .and_then(|dir| open_at(&dir))
        .inspect_err(|err| set_storage_error(app, Some(err.clone())))?;
    db.transaction(work).inspect_err(|err| {
        if err.starts_with(DB_ERROR) {
            set_storage_error(app, Some(err.clone()));
        }
    })
}

/// `with_store` for writes: clears a past storage error and tells the webview.
fn mutate<T>(app: &AppHandle, work: impl FnOnce(&Tx) -> Result<T, String>) -> Result<T, String> {
    let value = with_store(app, work)?;
    set_storage_error(app, None);
    sweep_images(app);
    announce(app);
    Ok(value)
}

/// Removes what is stopping the store from opening, without ever deleting a
/// database: Vault clips live in it and exist nowhere else.
fn clear_damaged_store(dir: &Path) -> Result<(), String> {
    let remove = |path: PathBuf| match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("Couldn't clear clipboard history: {err}"))
        }
        _ => Ok(()),
    };
    // An unreadable old history file is the usual cause.
    remove(legacy_path(dir))?;
    remove_legacy_leftovers(dir);
    // Damaged pages can let a database open and then fail on use.
    let unusable = |err: &str| err.contains("not a database") || err.contains("malformed");
    match Db::open(&db_path(dir)).and_then(|mut db| db.transaction(|tx| tx.clear())) {
        Ok(()) => Ok(()),
        // Only a file that isn't a usable database is moved; a full disk, a
        // busy file or a newer version's history is left exactly as it is.
        Err(err) if unusable(&err) => {
            let aside = dir.join(format!("clips.db.damaged-{}", now_ms()));
            std::fs::rename(db_path(dir), aside)
                .map_err(|e| format!("Couldn't set the damaged history aside: {e}"))?;
            remove(dir.join("clips.db-journal"))?;
            Db::open(&db_path(dir)).map(|_| ())
        }
        Err(err) => Err(err),
    }
}

/// Under the store lock, so a picture being saved isn't taken for an orphan.
fn sweep_images(app: &AppHandle) {
    let result = with_store(app, |tx| {
        let live = tx.image_ids()?;
        store_dir(app).map(|dir| crate::media::sweep(&dir, &live))
    });
    if let Err(err) = result {
        crate::applog!("clipboard: image cleanup skipped: {err}");
    }
}

/// Keeps a copied picture, if history is still on and was not cleared.
pub fn save_image(app: &AppHandle, image: &[u8], epoch: u64) -> Result<(), String> {
    let state = app.state::<PocketState>();
    let stale = || state.current_epoch() != epoch || !state.enabled.load(Ordering::SeqCst);
    if stale() || image.len() > crate::media::MAX_BYTES {
        return Ok(());
    }
    // Stored as PNG whatever was copied, which the clipboard may give as TIFF.
    let png = if image.starts_with(b"\x89PNG") {
        image.to_vec()
    } else {
        crate::pasteboard::image_preview(image, 8192)?.0
    };
    let (preview, width, height) =
        crate::pasteboard::image_preview(&png, crate::media::PREVIEW_EDGE)?;
    let digest: String = Sha256::digest(&png)
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect();
    let body = format!("Image {width}×{height} · {digest}");
    let dir = store_dir(app)?;
    let days = crate::config::load(app).clipboard_retention_days;
    mutate(app, |tx| {
        if stale() {
            return Ok(());
        }
        let now = now_ms();
        let saved = tx.save(NewClip {
            text: Some(&body),
            kind: Kind::Image,
            tags: &[],
            source: None,
            now_ms: now,
            pin: false,
        })?;
        crate::media::write(&crate::media::original(&dir, &saved.id), &png)?;
        crate::media::write(&crate::media::preview(&dir, &saved.id), &preview)?;
        tx.enforce_limits(days, now)?;
        Ok(())
    })
}

pub fn make_private(app: &AppHandle) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(dir) = store_dir(app) {
            for path in [db_path(&dir), legacy_path(&dir)] {
                if path.exists() {
                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                }
            }
        }
    }
}

fn set_storage_error(app: &AppHandle, error: Option<String>) {
    if let Some(state) = app.try_state::<PocketState>() {
        *state.storage_error.lock().unwrap() = error.clone();
    }
    if let Some(error) = error {
        crate::applog!("clipboard: storage unavailable: {error}");
    }
}

fn announce(app: &AppHandle) {
    // Metadata-only invalidation: no clip value ever rides on this event.
    let _ = app.emit("clipboard-changed", ());
}

/// Retention in one transaction, so a concurrent ingest or Clear can't be
/// overwritten. Announces only when something was evicted.
fn retain_store(app: &AppHandle) {
    let days = crate::config::load(app).clipboard_retention_days;
    match with_store(app, |tx| tx.enforce_limits(days, now_ms())) {
        Ok(true) => {
            sweep_images(app);
            announce(app)
        }
        Ok(false) => {}
        Err(err) => crate::applog!("clipboard: retention skipped: {err}"),
    }
}

/// The clip's Type, plus the descriptor tags that can be told from the text.
fn classify(text: &str) -> (Kind, Vec<&'static str>) {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let mut tags = Vec::new();
    static EMAIL: OnceLock<regex::Regex> = OnceLock::new();
    if EMAIL
        .get_or_init(|| regex::Regex::new(r"^[^\s@]+@[^\s@]+\.[^\s@]+$").unwrap())
        .is_match(trimmed)
    {
        tags.push("email");
    }
    if crate::error_context::clipboard_error_text(text).is_some() {
        tags.push("error");
    }
    let kind = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Kind::Url
    } else if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        Kind::Json
    } else if [
        "git ", "cargo ", "npm ", "npx ", "bun ", "pnpm ", "yarn ", "cd ", "ls ", "mkdir ",
        "docker ", "kubectl ", "python ", "pytest ", "make ", "ssh ", "curl ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
    {
        Kind::Command
    } else if [
        "fn ",
        "const ",
        "let ",
        "class ",
        "def ",
        "import ",
        "#include",
        "public ",
        "private ",
        "interface ",
        "type ",
        "function ",
        "=>",
        ");",
        "</",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        Kind::Code
    } else {
        Kind::Text
    };
    (kind, tags)
}

fn own_bundle(bundle: &str) -> bool {
    matches!(
        bundle,
        "dev.mouthpiece" | "com.devwhisper.app" | "com.devwhisper"
    )
}

fn capture_source(
    snapshot: &crate::pasteboard::Snapshot,
    before: Option<(String, String)>,
    after: Option<(String, String)>,
) -> Option<ClipSource> {
    if snapshot.remote {
        return None;
    }
    if let Some(bundle) = snapshot
        .declared_source
        .as_deref()
        .filter(|s| !s.is_empty())
    {
        return Some(ClipSource {
            app_name: bundle.to_string(),
            bundle_id: bundle.to_string(),
            declared: true,
        });
    }
    let (bundle_id, app_name) = before?;
    if after.as_ref() != Some(&(bundle_id.clone(), app_name.clone())) || own_bundle(&bundle_id) {
        return None;
    }
    Some(ClipSource {
        app_name,
        bundle_id,
        declared: false,
    })
}

struct CaptureOutcome {
    id: Option<String>,
    duplicate: bool,
    sensitive: bool,
    /// The epoch moved (Clear/disable) while the snapshot was in flight.
    /// Distinct from a duplicate so callers never report false success.
    aborted: bool,
}

fn aborted_outcome(sensitive: bool) -> CaptureOutcome {
    CaptureOutcome {
        id: None,
        duplicate: false,
        sensitive,
        aborted: true,
    }
}

/// What may be kept for a clip. Likely secrets return `None` — the value is
/// dropped before the store, DTO, event, or log layer can observe it.
fn stored_text_for(text: &str) -> Option<&str> {
    (!likely_secret(text)).then_some(text)
}

impl ClipSource {
    fn into_store(self) -> Source {
        Source {
            app_name: self.app_name,
            bundle_id: self.bundle_id,
            declared: self.declared,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn ingest_snapshot(
    app: &AppHandle,
    snapshot: crate::pasteboard::Snapshot,
    before: Option<(String, String)>,
    after: Option<(String, String)>,
    automatic: bool,
    pin: bool,
    epoch: u64,
) -> Result<CaptureOutcome, String> {
    // Copied on another of the user's devices: not kept unless they ask.
    if automatic && snapshot.remote {
        return Ok(aborted_outcome(false));
    }
    if automatic && snapshot.status == crate::pasteboard::SnapshotStatus::NoText {
        crate::screen_ocr::clipboard_image_changed(app, snapshot.start_change_count, epoch);
    }
    // Copied files are kept as their paths.
    let files = (snapshot.status == crate::pasteboard::SnapshotStatus::Files
        && snapshot.start_change_count == snapshot.end_change_count)
        .then(|| snapshot.files.as_ref().map(|files| files.join("\n")))
        .flatten();
    let is_files = files.is_some();
    let Some(text) = files.or_else(|| snapshot.coherent_text().map(str::to_string)) else {
        return Err(match snapshot.status {
            crate::pasteboard::SnapshotStatus::Excluded => {
                "This clipboard value is marked private, transient, or generated and wasn't saved."
                    .to_string()
            }
            crate::pasteboard::SnapshotStatus::Unstable => {
                "The clipboard changed while it was being read. Try again.".to_string()
            }
            _ => "The clipboard doesn't contain one unambiguous text item.".to_string(),
        });
    };
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!(
            "That clip is too large to save exactly ({} KiB maximum).",
            MAX_TEXT_BYTES / 1024
        ));
    }
    // Critical invariant: a likely secret is dropped here, before the store,
    // DTO, event, AI, or logging layer can observe it.
    let mut stored_text = stored_text_for(&text);
    if let Some(candidate) = stored_text {
        match in_vault(app, candidate) {
            Ok(false) => {}
            Ok(true) => stored_text = None,
            Err(err) if !automatic => return Err(err),
            Err(_) => return Ok(aborted_outcome(false)),
        }
    }
    let sensitive = stored_text.is_none();
    if sensitive && pin {
        // The hotkey/button must never silently create a permanent secret.
        return Err("Likely password or token · not added to Pocket.".to_string());
    }
    let source = capture_source(&snapshot, before, after).map(ClipSource::into_store);
    let (kind, tags) = stored_text.map_or((Kind::Text, Vec::new()), |text| {
        if is_files {
            (Kind::File, Vec::new())
        } else {
            classify(text)
        }
    });
    let state = app.state::<PocketState>();
    let stale =
        || state.current_epoch() != epoch || (automatic && !state.enabled.load(Ordering::SeqCst));
    if stale() {
        return Ok(aborted_outcome(sensitive));
    }
    let days = crate::config::load(app).clipboard_retention_days;
    let saved = mutate(app, |tx| {
        // Re-check under the store lock: Clear all or Disable may have won the
        // race while the native snapshot/frontmost lookup was in flight.
        if stale() {
            return Ok(None);
        }
        let now = now_ms();
        let saved = tx.save(NewClip {
            text: stored_text,
            kind,
            tags: &tags,
            source,
            now_ms: now,
            pin,
        })?;
        tx.enforce_limits(days, now)?;
        Ok(Some(saved))
    })?;
    Ok(match saved {
        None => aborted_outcome(sensitive),
        Some(saved) => CaptureOutcome {
            id: Some({
                if !sensitive && !is_files && !saved.duplicate {
                    crate::ai_tags::suggest_later(app, saved.id.clone());
                }
                saved.id
            }),
            // Pinning a clip that history already held is a new Pocket entry,
            // not a repeat of one.
            duplicate: if pin {
                saved.already_pinned
            } else {
                saved.duplicate
            },
            sensitive,
            aborted: false,
        },
    })
}

/// Changes whenever history is cleared or switched off.
pub fn epoch(app: &AppHandle) -> u64 {
    app.state::<PocketState>().current_epoch()
}

/// Adds text read from an image to history, tagged `ocr`. Returns whether it
/// was kept: not when history is off or was cleared since `epoch`, when the
/// text is too large, or (beyond a marker) when it looks like a secret.
pub fn save_recognized_text(app: &AppHandle, text: &str, epoch: u64) -> Result<bool, String> {
    let state = app.state::<PocketState>();
    let stale = || state.current_epoch() != epoch || !state.enabled.load(Ordering::SeqCst);
    if stale() || text.is_empty() || text.len() > MAX_TEXT_BYTES {
        return Ok(false);
    }
    let mut stored = stored_text_for(text);
    if let Some(candidate) = stored {
        if in_vault(app, candidate)? {
            stored = None;
        }
    }
    let (kind, mut tags) = match stored {
        Some(text) => (Kind::Ocr, classify(text).1),
        None => (Kind::Text, Vec::new()),
    };
    if stored.is_some() {
        tags.push("ocr");
    }
    let days = crate::config::load(app).clipboard_retention_days;
    let saved = mutate(app, |tx| {
        if stale() {
            return Ok(None);
        }
        let now = now_ms();
        let saved = tx.save(NewClip {
            text: stored,
            kind,
            tags: &tags,
            source: None,
            now_ms: now,
            pin: false,
        })?;
        tx.enforce_limits(days, now)?;
        Ok(Some(saved))
    })?;
    if let Some(saved) = saved.as_ref().filter(|s| stored.is_some() && !s.duplicate) {
        crate::ai_tags::suggest_later(app, saved.id.clone());
    }
    Ok(saved.is_some() && stored.is_some())
}

type Frontmost = Option<(String, String)>;

fn snapshot_with_focus(
    app: &AppHandle,
    include_generated: bool,
) -> Result<(crate::pasteboard::Snapshot, Frontmost, Frontmost), String> {
    let before = crate::app_detect::frontmost_app_blocking(app);
    let snapshot = crate::pasteboard::snapshot(include_generated)?;
    let after = crate::app_detect::frontmost_app_blocking(app);
    Ok((snapshot, before, after))
}

fn capture_now(app: &AppHandle, automatic: bool, pin: bool) -> Result<CaptureOutcome, String> {
    let epoch = app.state::<PocketState>().current_epoch();
    let mut last_error = None;
    for _ in 0..3 {
        let (snapshot, before, after) = snapshot_with_focus(app, !automatic)?;
        if snapshot.status == crate::pasteboard::SnapshotStatus::Unstable {
            last_error =
                Some("The clipboard changed while it was being read. Try again.".to_string());
            continue;
        }
        return ingest_snapshot(app, snapshot, before, after, automatic, pin, epoch);
    }
    Err(last_error.unwrap_or_else(|| "The clipboard kept changing. Try again.".to_string()))
}

fn monitor_loop(app: AppHandle, worker_generation: u64) {
    let mut last_tick = Instant::now();
    // The access setting changes rarely; re-check every few seconds instead
    // of hopping to the main thread on every 500 ms tick.
    const ACCESS_TTL: Duration = Duration::from_secs(5);
    let mut access: Option<(Instant, bool)> = None;
    loop {
        std::thread::sleep(POLL);
        let (enabled, generation, epoch) = {
            let state = app.state::<PocketState>();
            (
                state.enabled.load(Ordering::SeqCst),
                state.generation.load(Ordering::SeqCst),
                state.current_epoch(),
            )
        };
        if !enabled || generation != worker_generation {
            return;
        }
        let now = Instant::now();
        let woke = now.duration_since(last_tick) > POLL * 10;
        last_tick = now;
        if woke {
            retain_store(&app);
        }
        if crate::compare::capture_suppressed(&app) {
            *app.state::<PocketState>().last_change.lock().unwrap() =
                crate::pasteboard::change_count().ok();
            continue;
        }
        let allowed = match access {
            Some((at, allowed)) if at.elapsed() < ACCESS_TTL => allowed,
            _ => {
                let allowed = crate::pasteboard::access_behavior().allows_background();
                access = Some((Instant::now(), allowed));
                allowed
            }
        };
        if !allowed {
            if let Ok(count) = crate::pasteboard::change_count() {
                *app.state::<PocketState>().last_change.lock().unwrap() = Some(count);
            }
            continue;
        }
        let Ok(count) = crate::pasteboard::change_count() else {
            continue;
        };
        {
            let state = app.state::<PocketState>();
            let mut last = state.last_change.lock().unwrap();
            if last.is_none() {
                *last = Some(count);
                continue;
            }
            if *last == Some(count) {
                // Periodic retention even when the clipboard is idle.
                let retention_due = state
                    .last_retention
                    .lock()
                    .map(|last| last.elapsed() >= RETENTION_INTERVAL)
                    .unwrap_or(false);
                if retention_due {
                    *state.last_retention.lock().unwrap() = Instant::now();
                    drop(last);
                    retain_store(&app);
                }
                continue;
            }
            *last = Some(count);
        }
        if crate::pasteboard::is_self_generation(count) {
            continue;
        }
        if let Err(err) = capture_now(&app, true, false) {
            // Content-free and rate-limited by changeCount: a bad snapshot is
            // not retried in a tight loop and never affects dictation.
            crate::applog!("clipboard: skipped generation {count}: {err}");
        }
        let state = app.state::<PocketState>();
        if state.current_epoch() != epoch {
            continue;
        }
    }
}

fn apply_enabled(app: &AppHandle, enabled: bool) {
    let state = app.state::<PocketState>();
    // Serialized with set_pocket_shortcut: registration, in-memory state, and
    // the enabled flag move together with no orphaned chords.
    let _lifecycle = state.lifecycle.lock().unwrap();
    state.invalidate_work();
    state.enabled.store(enabled, Ordering::SeqCst);
    if enabled {
        // Prime before any snapshot, so enabling doesn't ingest an older clip.
        *state.last_change.lock().unwrap() = crate::pasteboard::change_count().ok();
        *state.last_retention.lock().unwrap() = Instant::now();
        let shortcut = state.shortcut.lock().unwrap().clone();
        let result = crate::shortcut::register_pocket(app, &shortcut);
        state.registered.store(result.is_ok(), Ordering::SeqCst);
        *state.shortcut_error.lock().unwrap() = result.err();
        let worker_generation = state.generation.load(Ordering::SeqCst);
        let worker_app = app.clone();
        std::thread::spawn(move || monitor_loop(worker_app, worker_generation));
    } else {
        if state.registered.swap(false, Ordering::SeqCst) {
            crate::shortcut::unregister(app, &state.shortcut.lock().unwrap());
        }
        *state.shortcut_error.lock().unwrap() = None;
    }
}

pub fn init(app: &AppHandle, cfg: &crate::config::AppConfig) {
    make_private(app);
    retain_store(app);
    // Pictures left by a quit between a delete and its cleanup.
    sweep_images(app);
    apply_enabled(app, cfg.clipboard_history_enabled);
}

fn current_status(app: &AppHandle) -> CaptureStatus {
    let state = app.state::<PocketState>();
    if !state.enabled.load(Ordering::SeqCst) {
        return CaptureStatus::Disabled;
    }
    if state.storage_error.lock().unwrap().is_some() {
        return CaptureStatus::StorageError;
    }
    if crate::compare::capture_suppressed(app) {
        return CaptureStatus::PausedCompare;
    }
    match crate::pasteboard::access_behavior() {
        access if access.allows_background() => CaptureStatus::Capturing,
        crate::pasteboard::AccessBehavior::AlwaysDeny => CaptureStatus::Denied,
        _ => CaptureStatus::PermissionNeeded,
    }
}

#[tauri::command(async)]
pub fn get_clipboard_settings(app: AppHandle) -> Result<ClipboardSettings, String> {
    let cfg = crate::config::load(&app);
    let state = app.state::<PocketState>();
    let stats = with_store(&app, |tx| tx.stats()).ok();
    let shortcut = state.shortcut.lock().unwrap().clone();
    let shortcut_error = state.shortcut_error.lock().unwrap().clone();
    // Counts are disclosure too: while History is locked they read as zero.
    let locked = crate::privacy::history_locked(&app);
    Ok(ClipboardSettings {
        enabled: cfg.clipboard_history_enabled,
        retention_days: cfg.clipboard_retention_days,
        shortcut,
        shortcut_error,
        access: crate::pasteboard::access_behavior(),
        status: current_status(&app),
        entries: stats.as_ref().filter(|_| !locked).map_or(0, |s| s.entries),
        pinned: stats.as_ref().filter(|_| !locked).map_or(0, |s| s.pinned),
        text_bytes: stats.filter(|_| !locked).map_or(0, |s| s.text_bytes),
    })
}

#[tauri::command(async)]
pub fn set_clipboard_history_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    crate::config::update(&app, |cfg| cfg.clipboard_history_enabled = enabled)?;
    apply_enabled(&app, enabled);
    Ok(())
}

#[tauri::command(async)]
pub fn set_clipboard_retention_days(app: AppHandle, days: u32) -> Result<(), String> {
    if ![1, 7, 30, 90].contains(&days) {
        return Err("Choose 1, 7, 30, or 90 days.".to_string());
    }
    crate::config::update(&app, |cfg| cfg.clipboard_retention_days = days)?;
    if with_store(&app, |tx| tx.enforce_limits(days, now_ms()))? {
        sweep_images(&app);
        announce(&app);
    }
    Ok(())
}

#[tauri::command(async)]
pub fn request_clipboard_access(app: AppHandle) -> Result<ClipboardSettings, String> {
    if !crate::pasteboard::access_behavior().allows_background() {
        // Explicit user action: lets macOS show its one consent alert. The
        // snapshot is discarded and no content is stored or emitted.
        let _ = crate::pasteboard::snapshot(false);
    }
    get_clipboard_settings(app)
}

#[tauri::command(async)]
pub fn open_clipboard_access_settings() -> Result<(), String> {
    crate::pasteboard::open_access_settings()
}

#[tauri::command(async)]
pub fn list_clipboard_entries(
    app: AppHandle,
    query: Option<String>,
) -> Result<Vec<ClipView>, String> {
    crate::privacy::require_history_unlocked(&app)?;
    let query = query.unwrap_or_default();
    let clips = with_store(&app, |tx| tx.search(&query))?;
    Ok(clips.into_iter().map(ClipView::from_clip).collect())
}

#[tauri::command(async)]
pub fn list_clipboard_tags(app: AppHandle) -> Result<Vec<String>, String> {
    crate::privacy::require_history_unlocked(&app)?;
    with_store(&app, |tx| tx.tag_names())
}

#[tauri::command(async)]
pub fn tag_clipboard_entries(
    app: AppHandle,
    ids: Vec<String>,
    tag: String,
    add: bool,
) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    // Removing must work for any existing tag, reserved or not.
    let name = if add { tag_name(&tag)? } else { tag };
    // Tagging a clip `#key`, `#password` or `#token` moves it to the Vault.
    if add && crate::vault::LABELS.contains(&name.as_str()) {
        let key = crate::vault::key(&app)?;
        return mutate(&app, |tx| {
            for id in &ids {
                let clip = tx.get(id)?.ok_or("That clip no longer exists.")?;
                if clip.vault {
                    tx.set_tag(std::slice::from_ref(id), &name, true)?;
                    continue;
                }
                let text = clip
                    .body
                    .ok_or("That clip has no stored text to protect.")?;
                let (nonce, data) = crate::vault::encrypt(&key, id, &text)?;
                let print = crate::vault::fingerprint(&key, &text);
                tx.move_to_vault(id, &name, &nonce, &data, &print)?;
            }
            Ok(())
        });
    }
    mutate(&app, |tx| tx.set_tag(&ids, &name, add))
}

/// The stored text of a clip, after a transform if one is named.
fn clip_text(
    app: &AppHandle,
    id: &str,
    transform: Option<crate::transforms::Transform>,
) -> Result<String, String> {
    crate::privacy::require_history_unlocked(app)?;
    let clip = with_store(app, |tx| tx.get(id))?.ok_or("That clip no longer exists.")?;
    let text = clip
        .body
        .ok_or("Sensitive content was not stored and can't be used.")?;
    if transform.is_some() && matches!(clip.kind.as_str(), "image" | "file") {
        return Err("Transforms work on text clips.".to_string());
    }
    match transform {
        Some(transform) => crate::transforms::apply(transform, &text),
        None => Ok(text),
    }
}

/// Encrypts what is on the clipboard now, without it ever entering history.
#[tauri::command(async)]
pub fn save_clipboard_to_vault(app: AppHandle, label: String) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    if !crate::vault::LABELS.contains(&label.as_str()) {
        return Err("Choose key, password or token.".to_string());
    }
    let text = crate::pasteboard::read_text()?
        .filter(|text| !text.trim().is_empty())
        .ok_or("The clipboard has no text to save. Values marked private can't be read.")?;
    if text.len() > MAX_TEXT_BYTES {
        return Err("That's too large for the Vault.".to_string());
    }
    let key = crate::vault::key(&app)?;
    let id = uuid::Uuid::new_v4().to_string();
    let (nonce, data) = crate::vault::encrypt(&key, &id, &text)?;
    let print = crate::vault::fingerprint(&key, &text);
    mutate(&app, |tx| {
        tx.add_vault_clip(&id, &text, &label, (&nonce, &data, &print), now_ms())
    })
}

/// Whether this exact value is in the Vault, so it isn't stored again in the
/// clear. An error means it can't be told, and nothing should be kept: not
/// even a marker, which would push real history out.
fn in_vault(app: &AppHandle, text: &str) -> Result<bool, String> {
    if !with_store(app, |tx| tx.has_vault())? {
        return Ok(false);
    }
    let key = crate::vault::key(app)?;
    with_store(app, |tx| {
        tx.is_vaulted(&crate::vault::fingerprint(&key, text))
    })
}

/// A Vault clip's text. Needs the Vault unlocked.
fn vault_text(app: &AppHandle, id: &str) -> Result<String, String> {
    crate::vault::require_open(app)?;
    let (nonce, data) = with_store(app, |tx| tx.vault_blob(id))?;
    crate::vault::decrypt(&crate::vault::key(app)?, id, &nonce, &data)
}

#[tauri::command(async)]
pub fn list_pockets(app: AppHandle) -> Result<Vec<crate::clipstore::Pocket>, String> {
    crate::privacy::require_history_unlocked(&app)?;
    with_store(&app, |tx| tx.pockets())
}

#[tauri::command(async)]
pub fn create_pocket(app: AppHandle, name: String, ids: Option<Vec<String>>) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 32 {
        return Err("Pocket names are 1 to 32 characters.".to_string());
    }
    let days = crate::config::load(&app).clipboard_retention_days;
    mutate(&app, |tx| {
        let pocket = tx.create_pocket(name)?;
        tx.add_all_to_pocket(pocket, ids.as_deref().unwrap_or_default())?;
        tx.enforce_limits(days, now_ms()).map(|_| ())
    })
}

#[tauri::command(async)]
pub fn add_pocket_items(app: AppHandle, pocket: i64, ids: Vec<String>) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let days = crate::config::load(&app).clipboard_retention_days;
    mutate(&app, |tx| {
        tx.add_all_to_pocket(pocket, &ids)?;
        tx.enforce_limits(days, now_ms()).map(|_| ())
    })
}

#[tauri::command(async)]
pub fn delete_pocket(app: AppHandle, pocket: i64) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let days = crate::config::load(&app).clipboard_retention_days;
    mutate(&app, |tx| {
        tx.delete_pocket(pocket)?;
        tx.enforce_limits(days, now_ms()).map(|_| ())
    })
}

#[tauri::command(async)]
pub fn set_active_pocket(app: AppHandle, pocket: i64) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    mutate(&app, |tx| tx.set_active_pocket(pocket))
}

#[tauri::command(async)]
pub fn set_pocket_delimiter(app: AppHandle, pocket: i64, delimiter: String) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    if delimiter.chars().count() > 16 {
        return Err("Keep the separator to 16 characters.".to_string());
    }
    mutate(&app, |tx| tx.set_delimiter(pocket, &delimiter))
}

#[tauri::command(async)]
pub fn set_pocket_item(
    app: AppHandle,
    pocket: i64,
    id: String,
    member: bool,
) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let days = crate::config::load(&app).clipboard_retention_days;
    mutate(&app, |tx| {
        tx.set_pocket_item(pocket, &id, member)?;
        tx.enforce_limits(days, now_ms()).map(|_| ())
    })
}

/// A Pocket's texts in order, with its separator.
fn pocket_texts(app: &AppHandle, pocket: i64) -> Result<(Vec<String>, String), String> {
    crate::privacy::require_history_unlocked(app)?;
    with_store(app, |tx| {
        let pocket = tx
            .pockets()?
            .into_iter()
            .find(|p| p.id == pocket)
            .ok_or("That Pocket no longer exists.")?;
        let mut texts = Vec::new();
        for id in &pocket.items {
            let Some(clip) = tx.get(id)? else { continue };
            if clip.kind == "image" {
                return Err("Remove the pictures from this Pocket first.".to_string());
            }
            texts.extend(clip.body);
        }
        if texts.is_empty() {
            return Err("That Pocket is empty.".to_string());
        }
        Ok((texts, pocket.delimiter))
    })
}

/// Pastes (or copies) a whole Pocket as one text.
#[tauri::command(async)]
pub fn use_pocket_combined(app: AppHandle, pocket: i64, paste: bool) -> Result<(), String> {
    let (texts, delimiter) = pocket_texts(&app, pocket)?;
    let combined = texts.join(&delimiter);
    if combined.len() > MAX_COMBINED_BYTES {
        return Err(format!(
            "Combined clips must be under {} KiB.",
            MAX_COMBINED_BYTES / 1024
        ));
    }
    if paste {
        crate::popup::paste_into_front_app(&app, &combined)
    } else {
        crate::paste::copy_text(&combined)
    }
}

#[tauri::command(async)]
pub fn start_pocket_sequence(app: AppHandle, pocket: i64) -> Result<(), String> {
    if !crate::paste::accessibility_trusted() {
        return Err("Allow Accessibility for Mouthpiece to paste one by one.".to_string());
    }
    let (texts, _) = pocket_texts(&app, pocket)?;
    crate::popup::hide_popup(app.clone());
    crate::sequence::start(&app, texts)
}

/// Starts a drag of a clip out of the popup: a picture or files as
/// themselves, anything else as text. Called while the mouse is down.
#[tauri::command(async)]
pub fn drag_clipboard_entry(app: AppHandle, id: String) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let clip = with_store(&app, |tx| tx.get(&id))?.ok_or("That clip no longer exists.")?;
    if clip.sensitive || clip.vault {
        return Err("This clip can't be dragged.".to_string());
    }
    let (payload, is_files) = match clip.kind.as_str() {
        "image" => {
            let path = crate::media::original(&store_dir(&app)?, &clip.id);
            (path.to_string_lossy().into_owned(), true)
        }
        "file" => (clip.body.unwrap_or_default(), true),
        _ => (clip.body.unwrap_or_default(), false),
    };
    crate::popup::start_drag(&app, payload, is_files)
}

/// A clip's text and the tags in use, or `None` if it mustn't go to a model.
pub fn text_for_tagging(
    app: &AppHandle,
    id: &str,
) -> Result<Option<(String, Vec<String>)>, String> {
    with_store(app, |tx| {
        let Some(clip) = tx.get(id)? else {
            return Ok(None);
        };
        let private =
            clip.vault || clip.sensitive || matches!(clip.kind.as_str(), "image" | "file");
        match clip.body.filter(|body| !private && !likely_secret(body)) {
            Some(body) => Ok(Some((body, tx.popular_tags()?))),
            None => Ok(None),
        }
    })
}

pub fn add_ai_tags(app: &AppHandle, id: &str, tags: &[String]) -> Result<(), String> {
    mutate(app, |tx| tx.add_ai_tags(id, tags))
}

/// The bundle of these clips, in the order given.
fn context_of(app: &AppHandle, ids: &[String]) -> Result<(String, usize), String> {
    let clips = with_store(app, |tx| {
        let mut clips = Vec::new();
        for id in ids {
            clips.extend(tx.get(id)?);
        }
        Ok(clips)
    })?;
    Ok(crate::context::bundle(&clips))
}

/// Copies clips as Markdown for a chat or agent. Returns how many went in.
#[tauri::command(async)]
pub fn copy_context_bundle(app: AppHandle, ids: Vec<String>) -> Result<usize, String> {
    crate::privacy::require_history_unlocked(&app)?;
    let (markdown, count) = context_of(&app, &ids)?;
    if count == 0 {
        return Err("None of those clips can be shared.".to_string());
    }
    crate::paste::copy_text(&markdown)?;
    Ok(count)
}

/// For the MCP tool: the active Pocket, or clips matching `query`. Only when
/// the user has allowed agents to read the clipboard.
pub fn agent_context(app: &AppHandle, query: Option<&str>) -> Result<String, String> {
    if !crate::config::load(app).agent_clipboard {
        return Err(
            "Reading the clipboard is off. The user can allow it in Mouthpiece's Settings > \
             Clipboard."
                .to_string(),
        );
    }
    crate::privacy::require_history_unlocked(app)?;
    let query = query.map(str::trim).filter(|q| !q.is_empty());
    let ids = with_store(app, |tx| {
        Ok(match query {
            Some(query) => tx
                .search(query)?
                .into_iter()
                .take(20)
                .map(|clip| clip.id)
                .collect(),
            None => tx
                .pockets()?
                .into_iter()
                .find(|pocket| pocket.active)
                .map_or_else(Vec::new, |pocket| pocket.items),
        })
    })?;
    let (markdown, count) = context_of(app, &ids)?;
    if count == 0 {
        return Err(if query.is_some() {
            "No shareable clips match.".to_string()
        } else {
            "The active Pocket has nothing to share.".to_string()
        });
    }
    Ok(markdown)
}

/// Listens for one spoken command about these clips and carries it out.
/// Returns what was done.
#[tauri::command(async)]
pub fn voice_clip_command(app: AppHandle, ids: Vec<String>) -> Result<String, String> {
    crate::privacy::require_history_unlocked(&app)?;
    if ids.is_empty() {
        return Err("Select a clip first.".to_string());
    }
    let heard = crate::cli_server::listen_for_popup(
        &app,
        "Say “tag …” or an edit, then press your dictation shortcut".to_string(),
    )?;
    let disabled = crate::config::load(&app).paste_edits_off;
    match crate::voice::parse(&heard, &disabled) {
        Some(crate::voice::Command::Tag(tags)) => {
            let names = tags
                .iter()
                .map(|tag| tag_name(tag))
                .collect::<Result<Vec<_>, _>>()?;
            // Encrypting is deliberate; a misheard word mustn't do it.
            if names
                .iter()
                .any(|n| crate::vault::LABELS.contains(&n.as_str()))
            {
                return Err("Use the tag field to move a clip to the Vault.".to_string());
            }
            mutate(&app, |tx| {
                for name in &names {
                    tx.set_tag(&ids, name, true)?;
                }
                Ok(())
            })?;
            Ok(format!("Tagged #{}", names.join(" #")))
        }
        Some(crate::voice::Command::Edit(edit)) => {
            let [id] = &ids[..] else {
                return Err("Edits work on one clip at a time.".to_string());
            };
            let clip = with_store(&app, |tx| tx.get(id))?.ok_or("That clip no longer exists.")?;
            if matches!(clip.kind.as_str(), "image" | "file") {
                return Err("Edits work on text clips.".to_string());
            }
            let text = clip.body.ok_or("That clip has no stored text to edit.")?;
            let edited = crate::paste_edit::apply(&edit, &text)
                .map_err(|_| format!("Couldn't apply “{heard}” to this clip."))?;
            if likely_secret(&edited) || in_vault(&app, &edited)? {
                return Err("The result looks like a secret, so it wasn't saved.".to_string());
            }
            if edited.len() > MAX_TEXT_BYTES {
                return Err("The result is too large to save.".to_string());
            }
            // A new clip, so the original is still there.
            let (kind, tags) = classify(&edited);
            let days = crate::config::load(&app).clipboard_retention_days;
            mutate(&app, |tx| {
                let now = now_ms();
                tx.save(NewClip {
                    text: Some(&edited),
                    kind,
                    tags: &tags,
                    source: None,
                    now_ms: now,
                    pin: false,
                })?;
                tx.enforce_limits(days, now).map(|_| ())
            })?;
            Ok("Saved the edited text as a new clip".to_string())
        }
        None => Err(format!("Didn't catch a command in “{heard}”.")),
    }
}

/// Full text for the inspector; the list only carries a bounded preview.
#[tauri::command(async)]
pub fn get_clipboard_text(
    app: AppHandle,
    id: String,
    transform: Option<crate::transforms::Transform>,
) -> Result<String, String> {
    clip_text(&app, &id, transform)
}

/// Copies a clip, or pastes it into the app in front after closing the popup.
/// The webview names the clip and never supplies the text.
#[tauri::command(async)]
pub fn use_clipboard_entry(
    app: AppHandle,
    id: String,
    transform: Option<crate::transforms::Transform>,
    paste: bool,
) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let clip = with_store(&app, |tx| tx.get(&id))?.ok_or("That clip no longer exists.")?;
    if clip.vault {
        if transform.is_some() {
            return Err("Vault clips can't be transformed.".to_string());
        }
        // Marked concealed, so this and other clipboard tools don't keep it.
        crate::pasteboard::write_concealed_text(&vault_text(&app, &id)?)?;
        return if paste {
            crate::popup::paste_clipboard(&app)
        } else {
            Ok(())
        };
    }
    let text = clip_text(&app, &id, transform)?;
    let media = match clip.kind.as_str() {
        "image" => Some((read_image(&app, &id, false)?, true)),
        "file" => Some((text.clone().into_bytes(), false)),
        _ => None,
    };
    match media {
        Some((bytes, is_image)) => {
            crate::pasteboard::write_media(bytes, is_image)?;
            if paste {
                crate::popup::paste_clipboard(&app)?;
            }
            Ok(())
        }
        None if paste => crate::popup::paste_into_front_app(&app, &text),
        None => crate::paste::copy_text(&text),
    }
}

fn read_image(app: &AppHandle, id: &str, preview: bool) -> Result<Vec<u8>, String> {
    crate::privacy::require_history_unlocked(app)?;
    let clip = with_store(app, |tx| tx.get(id))?.ok_or("That clip no longer exists.")?;
    if clip.kind != "image" {
        return Err("That clip isn't an image.".to_string());
    }
    let dir = store_dir(app)?;
    let path = if preview {
        crate::media::preview(&dir, &clip.id)
    } else {
        crate::media::original(&dir, &clip.id)
    };
    std::fs::read(path).map_err(|_| "The picture is no longer on disk.".to_string())
}

/// The preview as a data URL, which the content security policy allows.
#[tauri::command(async)]
pub fn get_clipboard_image(app: AppHandle, id: String) -> Result<String, String> {
    use base64::Engine;
    let bytes = read_image(&app, &id, true)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(format!("data:image/png;base64,{encoded}"))
}

/// Reads an image clip's text. `keep` adds it to history; otherwise it is
/// only copied.
#[tauri::command(async)]
pub fn ocr_clipboard_entry(app: AppHandle, id: String, keep: bool) -> Result<String, String> {
    let image = read_image(&app, &id, false)?;
    let epoch = epoch(&app);
    let edge = crate::config::load(&app).ocr_max_edge;
    let result = crate::ocr::recognize_bytes(image, edge, crate::ocr::Lane::Interactive)?;
    if result.text.is_empty() {
        return Err("No text found in that image.".to_string());
    }
    if keep {
        save_recognized_text(&app, &result.text, epoch)?;
    } else if likely_secret(&result.text) {
        crate::pasteboard::write_concealed_text(&result.text)?;
    } else {
        crate::paste::copy_text(&result.text)?;
    }
    Ok(result.text)
}

/// Opens Quick Look on an image or the files of a file clip.
#[tauri::command(async)]
pub fn quick_look_clipboard_entry(app: AppHandle, id: String) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let clip = with_store(&app, |tx| tx.get(&id))?.ok_or("That clip no longer exists.")?;
    let paths: Vec<PathBuf> = match clip.kind.as_str() {
        "image" => vec![crate::media::original(&store_dir(&app)?, &clip.id)],
        "file" => clip
            .body
            .unwrap_or_default()
            .lines()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() && path.exists())
            .collect(),
        _ => Vec::new(),
    };
    if paths.is_empty() {
        return Err("There's nothing on disk to preview.".to_string());
    }
    let mut child = std::process::Command::new("/usr/bin/qlmanage")
        .arg("-p")
        .args(paths)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Couldn't open Quick Look: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[derive(Serialize)]
pub struct PocketAction {
    status: String,
    id: Option<String>,
}

fn add_current(app: &AppHandle) -> Result<PocketAction, String> {
    // Every entry point (Settings button, tray, global shortcut) obeys the
    // History lock: nobody pins behind the lock at an unlocked Mac.
    crate::privacy::require_history_unlocked(app)?;
    let outcome = capture_now(app, false, true)?;
    Ok(PocketAction {
        status: if outcome.aborted {
            "aborted".to_string()
        } else if outcome.sensitive {
            "sensitive".to_string()
        } else if outcome.duplicate {
            "already_in_pocket".to_string()
        } else {
            "added".to_string()
        },
        id: outcome.id,
    })
}

#[tauri::command(async)]
pub fn add_pocket_from_clipboard(app: AppHandle) -> Result<PocketAction, String> {
    add_current(&app)
}

/// Global shortcut (`explicit = false`, gated on capture being enabled) and
/// tray (`explicit = true`) entry points: queue only. JSON, AppKit snapshots
/// and storage never run in the global-shortcut callback itself.
/// Up to four tags the clip doesn't have: what its text suggests, then the
/// user's most used, then the starter list.
fn suggest_tags(text: &str, has: &[String], popular: Vec<String>) -> Vec<String> {
    let mut hints: Vec<String> = Vec::new();
    let lower = text.trim_start().to_ascii_lowercase();
    if [
        "select ",
        "insert ",
        "update ",
        "create table",
        "delete from",
    ]
    .iter()
    .any(|start| lower.starts_with(start))
    {
        hints.push("sql".to_string());
    }
    let mut suggestions = Vec::new();
    for tag in hints
        .into_iter()
        .chain(popular)
        .chain(crate::ai_tags::STARTER.map(String::from))
    {
        let vault = crate::vault::LABELS.contains(&tag.as_str());
        if !vault && tag != "ocr" && !has.contains(&tag) && !suggestions.contains(&tag) {
            suggestions.push(tag);
        }
        if suggestions.len() == 4 {
            break;
        }
    }
    suggestions
}

fn pocket_toast(app: &AppHandle, id: &str, message: &str) -> Result<(), String> {
    let (clip, popular) = with_store(app, |tx| Ok((tx.get(id)?, tx.popular_tags()?)))?;
    let clip = clip.ok_or("That clip no longer exists.")?;
    let suggestions = suggest_tags(
        clip.body.as_deref().unwrap_or_default(),
        &clip.tags,
        popular,
    );
    crate::toast::show(
        app,
        crate::toast::Toast {
            id: id.to_string(),
            message: message.to_string(),
            suggestions,
        },
    );
    Ok(())
}

pub fn pocket_hotkey(app: &AppHandle, explicit: bool) {
    {
        let state = app.state::<PocketState>();
        if !explicit && !state.is_enabled() {
            return;
        }
        let mut last = state.last_hotkey.lock().unwrap();
        if last.is_some_and(|time| time.elapsed() < Duration::from_millis(400)) {
            return;
        }
        *last = Some(Instant::now());
    }
    let queue = HOTKEY_QUEUE.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<AppHandle>();
        std::thread::spawn(move || {
            while let Ok(app) = rx.recv() {
                let (message, error) = match add_current(&app) {
                    Ok(action) if action.id.is_some() => {
                        let message = if action.status == "already_in_pocket" {
                            "Already in Pocket"
                        } else {
                            "Added to Pocket"
                        };
                        let id = action.id.unwrap_or_default();
                        match pocket_toast(&app, &id, message) {
                            Ok(()) => continue,
                            Err(err) => {
                                crate::applog!("toast: {err}");
                                (message.to_string(), false)
                            }
                        }
                    }
                    Ok(_) => (
                        "Not added — clipboard history changed. Try again.".to_string(),
                        true,
                    ),
                    Err(err) => (err, true),
                };
                crate::screen_ocr::notice(&app, message, error);
            }
        });
        tx
    });
    let _ = queue.send(app.clone());
}

#[tauri::command(async)]
pub fn copy_clipboard_entry(app: AppHandle, id: String) -> Result<(), String> {
    // The same path as the popup, so pictures and files copy as themselves.
    use_clipboard_entry(app, id, None, false)
}

#[tauri::command(async)]
pub fn set_clipboard_entry_pinned(app: AppHandle, id: String, pinned: bool) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let days = crate::config::load(&app).clipboard_retention_days;
    mutate(&app, |tx| {
        tx.set_pinned(&id, pinned)?;
        tx.enforce_limits(days, now_ms())?;
        Ok(())
    })
}

#[tauri::command(async)]
pub fn delete_clipboard_entry(app: AppHandle, id: String) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    mutate(&app, |tx| tx.delete(&id))
}

#[tauri::command(async)]
pub fn clear_clipboard_entries(app: AppHandle) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let state = app.state::<PocketState>();
    state.epoch.fetch_add(1, Ordering::SeqCst);
    crate::sequence::stop(&app);
    if mutate(&app, |tx| tx.clear()).is_ok() {
        return Ok(());
    }
    // Clear all is also how a damaged store is recovered.
    {
        let _guard = STORE_LOCK.lock().unwrap();
        clear_damaged_store(&store_dir(&app)?)?;
    }
    mutate(&app, |tx| tx.clear())
}

#[tauri::command(async)]
pub fn copy_clipboard_entries(app: AppHandle, ids: Vec<String>) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    if ids.is_empty() {
        return Err("Select at least one clip.".to_string());
    }
    let mut selected = with_store(&app, |tx| {
        ids.iter()
            .map(|id| {
                tx.get(id)?.ok_or_else(|| {
                    "A selected clip no longer exists. Refresh and try again.".to_string()
                })
            })
            .collect::<Result<Vec<_>, String>>()
    })?;
    if selected.iter().any(|clip| clip.kind == "image") {
        return Err("Images can't be combined with text.".to_string());
    }
    if selected.iter().any(|clip| clip.vault) {
        return Err("Vault clips can't be combined or exported.".to_string());
    }
    if selected.iter().any(|clip| clip.sensitive) {
        return Err("A sensitive marker has no stored text and can't be combined.".to_string());
    }
    selected.sort_by_key(|clip| clip.updated_ms);
    let combined = selected
        .iter()
        .map(|clip| clip.body.as_deref().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n\n");
    if combined.is_empty() || combined.len() > MAX_COMBINED_BYTES {
        return Err(format!(
            "Combined clips must be between 1 byte and {} KiB.",
            MAX_COMBINED_BYTES / 1024
        ));
    }
    crate::pasteboard::write_generated_text(&combined, Some(crate::pasteboard::GENERATED_SOURCE))
        .map(|_| ())
}

#[tauri::command]
pub fn get_pocket_shortcut(state: tauri::State<PocketState>) -> crate::config::ShortcutConfig {
    state.shortcut.lock().unwrap().clone()
}

#[tauri::command]
pub fn set_pocket_shortcut(
    app: AppHandle,
    new_cfg: crate::config::ShortcutConfig,
) -> Result<crate::config::ShortcutConfig, String> {
    let state = app.state::<PocketState>();
    // One lifecycle lock with apply_enabled: persist first, swap registration
    // second, roll the persisted value back if the swap fails. Session,
    // disk, and registration never disagree after this returns.
    let _lifecycle = state.lifecycle.lock().unwrap();
    crate::shortcut::validate_shortcut_available(&app, &new_cfg, crate::shortcut::Owner::Pocket)?;
    let old = state.shortcut.lock().unwrap().clone();
    if old == new_cfg {
        return Ok(new_cfg);
    }
    let enabled = state.is_enabled();
    crate::config::update(&app, |cfg| cfg.pocket_shortcut = Some(new_cfg.clone()))?;
    if enabled {
        // An old chord that never registered isn't ours to unregister.
        let result = if state.registered.load(Ordering::SeqCst) {
            crate::shortcut::replace_registration(
                &app,
                &old,
                &new_cfg,
                crate::shortcut::Owner::Pocket,
                "Add to Pocket",
            )
        } else {
            crate::shortcut::register_pocket(&app, &new_cfg)
        };
        if let Err(err) = result {
            let _ = crate::config::update(&app, |cfg| cfg.pocket_shortcut = Some(old));
            return Err(err);
        }
        state.registered.store(true, Ordering::SeqCst);
        *state.shortcut_error.lock().unwrap() = None;
    }
    *state.shortcut.lock().unwrap() = new_cfg.clone();
    Ok(new_cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn likely_secrets_have_no_stored_text_and_ordinary_text_is_exact() {
        assert_eq!(stored_text_for("api_key = \"canary-value\""), None);
        assert_eq!(stored_text_for("-----BEGIN PRIVATE KEY-----\ncanary"), None);
        assert_eq!(stored_text_for("ordinary clip  "), Some("ordinary clip  "));
    }

    #[test]
    fn preview_is_unicode_safe_and_bounded() {
        let text = "🦀".repeat(PREVIEW_CHARS + 2);
        let result = preview(&text);
        assert_eq!(result.chars().count(), PREVIEW_CHARS + 1);
        assert!(result.ends_with('…'));
    }

    #[test]
    fn tag_names_are_tidied_and_vault_names_are_refused() {
        assert_eq!(tag_name(" #SQL  Query ").unwrap(), "sql-query");
        for bad in ["", "#", "a!", &"x".repeat(33)] {
            assert!(tag_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tag_suggestions_are_short_new_and_never_vault_names() {
        let has = vec!["dev".to_string()];
        let popular = ["password", "work", "dev"].map(String::from).to_vec();
        assert_eq!(
            suggest_tags("SELECT 1", &has, popular),
            ["sql", "work", "email", "error"]
        );
    }

    #[test]
    fn clearing_a_damaged_store_never_deletes_the_vault() {
        let dir = std::env::temp_dir().join(format!("mouthpiece-clear-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut db = open_at(&dir).unwrap();
        db.transaction(|tx| tx.add_vault_clip("v", "x", "key", (&[0; 12], b"sealed", "f"), 1))
            .unwrap();
        drop(db);
        std::fs::write(legacy_path(&dir), "{ damaged").unwrap();
        assert!(open_at(&dir).is_err());
        clear_damaged_store(&dir).unwrap();
        let mut db = open_at(&dir).unwrap();
        assert_eq!(
            db.transaction(|tx| tx.vault_blob("v")).unwrap().1,
            b"sealed"
        );
        drop(db);

        std::fs::write(db_path(&dir), "this is not a database".repeat(100)).unwrap();
        clear_damaged_store(&dir).unwrap();
        assert!(open_at(&dir).is_ok());
        let aside = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains(".damaged-"));
        assert!(aside);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn types_and_tags_are_told_apart() {
        assert_eq!(classify("https://example.com"), (Kind::Url, vec![]));
        assert_eq!(classify("{\"ok\":true}"), (Kind::Json, vec![]));
        assert_eq!(classify("git status").0, Kind::Command);
        assert_eq!(classify("ordinary prose"), (Kind::Text, vec![]));
        assert_eq!(classify("sam@example.com"), (Kind::Text, vec!["email"]));
    }

    #[test]
    fn legacy_history_is_imported_once_and_rescanned_for_secrets() {
        let dir = std::env::temp_dir().join(format!("mouthpiece-import-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = |n: u64, text: &str, pinned: bool| {
            serde_json::json!({
                "id": format!("e{n}"), "sequence": n, "generation": n, "created_ms": n,
                "text": text, "pinned": pinned, "sensitive": false, "tags": ["Text"],
                "source": { "app_name": "Terminal", "bundle_id": "com.apple.Terminal", "declared": false },
            })
        };
        let legacy = serde_json::json!({ "next_sequence": 4, "entries": [
            entry(1, "git status", true),
            entry(2, "DB_PASSWORD=canary-value", false),
            entry(3, "plain note", false),
        ]});
        std::fs::write(legacy_path(&dir), legacy.to_string()).unwrap();

        let clips = open_at(&dir)
            .unwrap()
            .transaction(|tx| tx.search(""))
            .unwrap();
        assert!(!legacy_path(&dir).exists());
        assert_eq!(clips.len(), 3);
        assert_eq!(clips[0].body.as_deref(), Some("plain note"));
        assert!(clips[1].sensitive && clips[1].body.is_none() && !clips[1].pinned);
        assert!(clips[2].pinned && clips[2].kind == "command");
        assert_eq!(clips[2].source.as_ref().unwrap().app_name, "Terminal");
        let bytes = std::fs::read(db_path(&dir)).unwrap();
        assert!(!bytes.windows(12).any(|w| w == b"canary-value"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn upgrading_never_destroys_a_pin_on_a_guess() {
        let dir = std::env::temp_dir().join(format!("mouthpiece-import-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = |n: u64, text: &str, pinned: bool| serde_json::json!({ "sequence": n, "created_ms": n, "text": text, "pinned": pinned });
        let key = format!("ghp_{}", "a1B2".repeat(9));
        let mut entries = vec![
            entry(1, "DB_PASSWORD=canary-value", true),
            entry(2, &key, true),
        ];
        // More pins than the cap, as after a downgrade and re-pinning.
        entries.extend((3..33).map(|n| entry(n, &format!("note {n}"), true)));
        let legacy = serde_json::json!({ "entries": entries }).to_string();
        std::fs::write(legacy_path(&dir), &legacy).unwrap();
        std::fs::write(dir.join(".pockets.1.x.tmp"), "leftover").unwrap();

        let mut db = open_at(&dir).unwrap();
        db.transaction(|tx| tx.enforce_limits(7, now_ms())).unwrap();
        let clips = db.transaction(|tx| tx.search("")).unwrap();
        assert_eq!(clips.len(), 32);
        assert!(clips
            .iter()
            .any(|c| c.pinned && c.body.as_deref() == Some("DB_PASSWORD=canary-value")));
        // The real token is gone, and its marker says so.
        assert_eq!(clips.iter().filter(|c| c.sensitive).count(), 1);
        assert!(!dir.join(".pockets.1.x.tmp").exists());

        // The same file again (its removal failed) changes nothing.
        std::fs::write(legacy_path(&dir), &legacy).unwrap();
        let again = open_at(&dir)
            .unwrap()
            .transaction(|tx| tx.search(""))
            .unwrap();
        assert_eq!(again.len(), 32);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_corrupt_legacy_file_is_reported_and_left_alone() {
        let dir = std::env::temp_dir().join(format!("mouthpiece-import-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(legacy_path(&dir), "{not-json").unwrap();
        assert!(open_at(&dir).is_err());
        assert_eq!(std::fs::read(legacy_path(&dir)).unwrap(), b"{not-json");
        assert!(!db_path(&dir).exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
