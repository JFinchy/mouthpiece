//! Opt-in clipboard history and explicit, pinned Pockets. Likely secrets are
//! classified in memory and never persisted as text; only a metadata marker
//! is kept. Raw clip values never appear in events or logs.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_COMBINED_BYTES: usize = 1024 * 1024;
const MAX_TOTAL_TEXT_BYTES: usize = 4 * 1024 * 1024;
const MAX_ORDINARY: usize = 100;
const MAX_PINNED: usize = 25;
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
            storage_error: Mutex::new(None),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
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

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ClipEntry {
    id: String,
    sequence: u64,
    generation: i64,
    created_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default)]
    source: Option<ClipSource>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    sensitive: bool,
    #[serde(default)]
    tags: Vec<String>,
}

impl ClipEntry {
    fn text_bytes(&self) -> usize {
        self.text.as_ref().map_or(0, String::len)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    next_sequence: u64,
    entries: Vec<ClipEntry>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            next_sequence: 1,
            entries: Vec::new(),
        }
    }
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
}

impl ClipView {
    fn from_entry(entry: &ClipEntry) -> Self {
        let preview = if entry.sensitive {
            "Likely sensitive content · not stored".to_string()
        } else {
            preview(entry.text.as_deref().unwrap_or_default())
        };
        Self {
            id: entry.id.clone(),
            created_ms: entry.created_ms,
            preview,
            source: entry.source.clone(),
            pinned: entry.pinned,
            sensitive: entry.sensitive,
            tags: entry.tags.clone(),
        }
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

fn store_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(store_dir(app)?.join("pockets.json"))
}

pub fn make_private(app: &AppHandle) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(path) = store_path(app) {
            if path.exists() {
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

fn read_store(app: &AppHandle) -> Result<Store, String> {
    read_store_at(&store_path(app)?)
}

fn read_store_at(path: &Path) -> Result<Store, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| format!("Clipboard history is unreadable ({e}); it wasn't overwritten.")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(err) => Err(format!("Couldn't read clipboard history: {err}")),
    }
}

fn write_store_at(path: &Path, store: &Store) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or("Clipboard history has no parent folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    let tmp = dir.join(format!(
        ".pockets.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut file, store).map_err(|e| e.to_string())?;
        file.write_all(b"\n").map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        // Point of no return: the mutation has landed. Permission tightening
        // and the parent sync are best effort from here — reporting them as
        // failures would tell the caller a persisted change did not happen.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(err) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            {
                crate::applog!("clipboard: couldn't tighten store permissions after write: {err}");
            }
        }
        if let Err(err) = std::fs::File::open(dir).and_then(|parent| parent.sync_all()) {
            crate::applog!("clipboard: couldn't sync store folder after write: {err}");
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn write_store(app: &AppHandle, store: &Store) -> Result<(), String> {
    write_store_at(&store_path(app)?, store)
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

fn persist_mutation(app: &AppHandle, store: &Store) -> Result<(), String> {
    match write_store(app, store) {
        Ok(()) => {
            set_storage_error(app, None);
            announce(app);
            Ok(())
        }
        Err(err) => {
            set_storage_error(app, Some(err.clone()));
            Err(err)
        }
    }
}

/// Applies retention/caps. Returns whether any entry was removed, so
/// retention-only callers can skip a rewrite (and its announce) entirely.
fn enforce_limits(store: &mut Store, retention_days: u32, now: u64) -> Result<bool, String> {
    let before = store.entries.len();
    let cutoff = now.saturating_sub(retention_days as u64 * 24 * 60 * 60 * 1000);
    store
        .entries
        .retain(|entry| entry.pinned || entry.created_ms >= cutoff);

    let pinned = store.entries.iter().filter(|entry| entry.pinned).count();
    if pinned > MAX_PINNED {
        return Err(format!(
            "Pocket is full ({MAX_PINNED} pinned clips maximum)."
        ));
    }
    let pinned_bytes: usize = store
        .entries
        .iter()
        .filter(|entry| entry.pinned)
        .map(ClipEntry::text_bytes)
        .sum();
    if pinned_bytes > MAX_TOTAL_TEXT_BYTES {
        return Err(
            "Pinned clips exceed the total storage limit. Unpin or delete one first.".into(),
        );
    }

    // Oldest ordinary entries are evicted first. Pinned entries never get
    // silently sacrificed to make room.
    store
        .entries
        .sort_by_key(|entry| (entry.created_ms, entry.sequence));
    let mut ordinary_count = store.entries.iter().filter(|entry| !entry.pinned).count();
    let mut total_bytes: usize = store.entries.iter().map(ClipEntry::text_bytes).sum();
    let mut index = 0;
    while index < store.entries.len()
        && (ordinary_count > MAX_ORDINARY || total_bytes > MAX_TOTAL_TEXT_BYTES)
    {
        if !store.entries[index].pinned {
            total_bytes = total_bytes.saturating_sub(store.entries[index].text_bytes());
            store.entries.remove(index);
            ordinary_count -= 1;
        } else {
            index += 1;
        }
    }
    Ok(store.entries.len() != before)
}

/// Retention under the store lock: read, enforce, and persist all observe
/// the same snapshot, so a concurrent ingest/Clear can never be overwritten
/// by a stale retention write. No-op when nothing was evicted.
fn retain_store(app: &AppHandle) {
    let _guard = STORE_LOCK.lock().unwrap();
    let mut store = match read_store(app) {
        Ok(store) => store,
        Err(err) => {
            set_storage_error(app, Some(err));
            return;
        }
    };
    match enforce_limits(
        &mut store,
        crate::config::load(app).clipboard_retention_days,
        now_ms(),
    ) {
        Ok(true) => {
            let _ = persist_mutation(app, &store);
        }
        Ok(false) => {}
        Err(err) => set_storage_error(app, Some(err)),
    }
}

fn likely_secret(text: &str) -> bool {
    static RULES: OnceLock<Vec<regex::Regex>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----",
            r"(?i)\b(?:password|passwd|secret|api[_-]?key|access[_-]?token|auth[_-]?token|client[_-]?secret)\b\s*[:=]\s*\S+",
            r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b",
            r"\bgithub_pat_[A-Za-z0-9_]{20,}\b",
            r"\bsk-[A-Za-z0-9_-]{20,}\b",
            r"\bAKIA[0-9A-Z]{16}\b",
            r"\bxox[baprs]-[A-Za-z0-9-]{16,}\b",
            r"(?i)\bBearer\s+[A-Za-z0-9._~+/-]{16,}=*",
            r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b",
        ]
        .iter()
        .map(|pattern| regex::Regex::new(pattern).expect("valid secret regex"))
        .collect()
    });
    rules.iter().any(|rule| rule.is_match(text))
}

fn push_tag(tags: &mut Vec<String>, tag: &str) {
    if !tags.iter().any(|existing| existing == tag) {
        tags.push(tag.to_string());
    }
}

fn deterministic_tags(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let mut tags = Vec::new();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        push_tag(&mut tags, "URL");
    }
    static EMAIL: OnceLock<regex::Regex> = OnceLock::new();
    if EMAIL
        .get_or_init(|| regex::Regex::new(r"^[^\s@]+@[^\s@]+\.[^\s@]+$").unwrap())
        .is_match(trimmed)
    {
        push_tag(&mut tags, "Email");
    }
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        push_tag(&mut tags, "JSON");
    }
    if crate::error_context::clipboard_error_text(text).is_some() {
        push_tag(&mut tags, "Error");
    }
    if [
        "git ", "cargo ", "npm ", "npx ", "bun ", "pnpm ", "yarn ", "cd ", "ls ", "mkdir ",
        "docker ", "kubectl ", "python ", "pytest ", "make ", "ssh ", "curl ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
    {
        push_tag(&mut tags, "Command");
    }
    if [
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
        push_tag(&mut tags, "Code");
    }
    if tags.is_empty() {
        tags.push("Text".to_string());
    }
    tags.truncate(3);
    tags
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
fn stored_text_for(text: &str) -> Option<String> {
    (!likely_secret(text)).then(|| text.to_string())
}

static PROCESS_START_MS: OnceLock<u64> = OnceLock::new();

fn process_start_ms() -> u64 {
    *PROCESS_START_MS.get_or_init(now_ms)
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
    let Some(text) = snapshot.coherent_text().map(str::to_string) else {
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
    let sensitive = likely_secret(&text);
    if sensitive && pin {
        // The hotkey/button must never silently create a permanent secret.
        return Err("Likely password or token · not added to Pocket.".to_string());
    }
    let source = capture_source(&snapshot, before, after);
    let generation = snapshot.start_change_count;
    let stored_text = stored_text_for(&text);
    let tags = if sensitive {
        vec!["Sensitive".to_string()]
    } else {
        deterministic_tags(&text)
    };
    let state = app.state::<PocketState>();
    if state.current_epoch() != epoch || (automatic && !state.enabled.load(Ordering::SeqCst)) {
        return Ok(aborted_outcome(sensitive));
    }

    let _guard = STORE_LOCK.lock().unwrap();
    // Re-check under the store lock: Clear all or Disable may have won the
    // race while the native snapshot/frontmost lookup was in flight.
    if state.current_epoch() != epoch || (automatic && !state.enabled.load(Ordering::SeqCst)) {
        return Ok(aborted_outcome(sensitive));
    }
    let mut store = read_store(app)?;
    // Generation dedupe is scoped to this process lifetime: changeCount
    // resets across reboot, so an older persisted entry with the same
    // generation+text must not swallow a fresh copy (or inherit its pin).
    if let Some(index) = store.entries.iter().position(|entry| {
        entry.generation == generation
            && entry.created_ms >= process_start_ms()
            && entry.text.as_deref() == Some(text.as_str())
    }) {
        let id = store.entries[index].id.clone();
        if pin && !store.entries[index].sensitive {
            store.entries[index].pinned = true;
            enforce_limits(
                &mut store,
                crate::config::load(app).clipboard_retention_days,
                now_ms(),
            )?;
            persist_mutation(app, &store)?;
        }
        return Ok(CaptureOutcome {
            id: Some(id),
            duplicate: true,
            sensitive,
            aborted: false,
        });
    }

    let sequence = store.next_sequence;
    store.next_sequence = store
        .next_sequence
        .checked_add(1)
        .ok_or("Clipboard sequence exhausted")?;
    let id = uuid::Uuid::new_v4().to_string();
    store.entries.push(ClipEntry {
        id: id.clone(),
        sequence,
        generation,
        created_ms: now_ms(),
        // Critical invariant: stored_text is None for likely secrets, dropped
        // before the store, DTO, event, AI, or logging layer can observe it.
        text: stored_text,
        source,
        pinned: pin,
        sensitive,
        tags,
    });
    enforce_limits(
        &mut store,
        crate::config::load(app).clipboard_retention_days,
        now_ms(),
    )?;
    persist_mutation(app, &store)?;
    Ok(CaptureOutcome {
        id: Some(id),
        duplicate: false,
        sensitive,
        aborted: false,
    })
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
        if let Err(err) = crate::shortcut::register_pocket(app, &shortcut) {
            *state.shortcut_error.lock().unwrap() = Some(err);
        } else {
            *state.shortcut_error.lock().unwrap() = None;
        }
        let worker_generation = state.generation.load(Ordering::SeqCst);
        let worker_app = app.clone();
        std::thread::spawn(move || monitor_loop(worker_app, worker_generation));
    } else {
        crate::shortcut::unregister_pocket(app, &state.shortcut.lock().unwrap());
        *state.shortcut_error.lock().unwrap() = None;
    }
}

pub fn init(app: &AppHandle, cfg: &crate::config::AppConfig) {
    make_private(app);
    retain_store(app);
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
    let store = match read_store(&app) {
        Ok(store) => store,
        Err(err) => {
            set_storage_error(&app, Some(err));
            Store::default()
        }
    };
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
        entries: if locked { 0 } else { store.entries.len() },
        pinned: if locked {
            0
        } else {
            store.entries.iter().filter(|entry| entry.pinned).count()
        },
        text_bytes: if locked {
            0
        } else {
            store.entries.iter().map(ClipEntry::text_bytes).sum()
        },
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
    let _guard = STORE_LOCK.lock().unwrap();
    let mut store = read_store(&app)?;
    if enforce_limits(&mut store, days, now_ms())? {
        persist_mutation(&app, &store)?;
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
    let query = query.unwrap_or_default().trim().to_lowercase();
    let store = read_store(&app)?;
    let mut entries: Vec<&ClipEntry> = store
        .entries
        .iter()
        .filter(|entry| {
            if query.is_empty() {
                return true;
            }
            let metadata = format!(
                "{} {} {}",
                entry
                    .source
                    .as_ref()
                    .map(|s| s.app_name.as_str())
                    .unwrap_or(""),
                entry
                    .source
                    .as_ref()
                    .map(|s| s.bundle_id.as_str())
                    .unwrap_or(""),
                entry.tags.join(" ")
            )
            .to_lowercase();
            metadata.contains(&query)
                || (!entry.sensitive
                    && entry
                        .text
                        .as_deref()
                        .is_some_and(|text| text.to_lowercase().contains(&query)))
        })
        .collect();
    entries.sort_by_key(|entry| std::cmp::Reverse((entry.created_ms, entry.sequence)));
    Ok(entries.into_iter().map(ClipView::from_entry).collect())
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
                match add_current(&app) {
                    Ok(action) if action.id.is_some() => {
                        let message = if action.status == "already_in_pocket" {
                            "Already in Pocket"
                        } else {
                            "Added to Pocket"
                        };
                        let _ = app.emit("transcript-copied", message.to_string());
                    }
                    Ok(_) => {
                        let _ = app.emit(
                            "transcript-copied",
                            "Not added — clipboard history changed. Try again.".to_string(),
                        );
                    }
                    Err(err) => {
                        let _ = app.emit("transcript-copied", err);
                    }
                }
            }
        });
        tx
    });
    let _ = queue.send(app.clone());
}

#[tauri::command(async)]
pub fn copy_clipboard_entry(app: AppHandle, id: String) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let store = read_store(&app)?;
    let entry = store
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .ok_or("That clip no longer exists.")?;
    if entry.sensitive {
        return Err("Sensitive content was not stored and cannot be copied.".to_string());
    }
    let text = entry
        .text
        .as_deref()
        .ok_or("That clip has no stored text.")?;
    // Mouthpiece authored this copy: claim Mouthpiece as the declared source,
    // never spoof the original clip's app as provenance for our own write.
    crate::pasteboard::write_generated_text(text, Some(crate::pasteboard::GENERATED_SOURCE))
        .map(|_| ())
}

#[tauri::command(async)]
pub fn set_clipboard_entry_pinned(app: AppHandle, id: String, pinned: bool) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let _guard = STORE_LOCK.lock().unwrap();
    let mut store = read_store(&app)?;
    let entry = store
        .entries
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or("That clip no longer exists.")?;
    if entry.sensitive && pinned {
        return Err("Sensitive content can't be pinned.".to_string());
    }
    entry.pinned = pinned;
    enforce_limits(
        &mut store,
        crate::config::load(&app).clipboard_retention_days,
        now_ms(),
    )?;
    persist_mutation(&app, &store)
}

#[tauri::command(async)]
pub fn delete_clipboard_entry(app: AppHandle, id: String) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let _guard = STORE_LOCK.lock().unwrap();
    let mut store = read_store(&app)?;
    let before = store.entries.len();
    store.entries.retain(|entry| entry.id != id);
    if store.entries.len() == before {
        return Err("That clip no longer exists.".to_string());
    }
    persist_mutation(&app, &store)
}

#[tauri::command(async)]
pub fn clear_clipboard_entries(app: AppHandle) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    let state = app.state::<PocketState>();
    state.epoch.fetch_add(1, Ordering::SeqCst);
    let _guard = STORE_LOCK.lock().unwrap();
    persist_mutation(&app, &Store::default())
}

#[tauri::command(async)]
pub fn copy_clipboard_entries(app: AppHandle, ids: Vec<String>) -> Result<(), String> {
    crate::privacy::require_history_unlocked(&app)?;
    if ids.is_empty() {
        return Err("Select at least one clip.".to_string());
    }
    let store = read_store(&app)?;
    let mut selected = Vec::new();
    for id in &ids {
        let entry = store
            .entries
            .iter()
            .find(|entry| &entry.id == id)
            .ok_or("A selected clip no longer exists. Refresh and try again.")?;
        if entry.sensitive {
            return Err("A sensitive marker has no stored text and can't be combined.".to_string());
        }
        selected.push(entry);
    }
    selected.sort_by_key(|entry| (entry.created_ms, entry.sequence));
    let combined = selected
        .iter()
        .map(|entry| entry.text.as_deref().unwrap_or_default())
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
        if let Err(err) = crate::shortcut::replace_pocket_registration(&app, &old, &new_cfg) {
            let _ = crate::config::update(&app, |cfg| cfg.pocket_shortcut = Some(old));
            return Err(err);
        }
    }
    *state.shortcut.lock().unwrap() = new_cfg.clone();
    Ok(new_cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, sequence: u64, created_ms: u64, text: &str, pinned: bool) -> ClipEntry {
        ClipEntry {
            id: id.to_string(),
            sequence,
            generation: sequence as i64,
            created_ms,
            text: Some(text.to_string()),
            source: None,
            pinned,
            sensitive: false,
            tags: vec!["Text".to_string()],
        }
    }

    #[test]
    fn secret_canaries_are_detected_but_ordinary_code_is_not() {
        for secret in [
            "api_key = \"canary-value\"",
            "-----BEGIN PRIVATE KEY-----\nabc",
            "token: ghp_12345678901234567890",
            "Bearer abcdefghijklmnop123456",
            "AKIA1234567890ABCDEF",
        ] {
            assert!(likely_secret(secret), "should detect {secret}");
        }
        for ordinary in [
            "let password_policy = \"at least 12 characters\";",
            "https://example.com",
            "fix the secret handling",
            "const apiKeyName = 'API_KEY';",
        ] {
            assert!(!likely_secret(ordinary), "false positive: {ordinary}");
        }
    }

    #[test]
    fn likely_secrets_have_no_stored_text_and_ordinary_text_is_exact() {
        assert_eq!(stored_text_for("api_key = \"canary-value\""), None);
        assert_eq!(stored_text_for("-----BEGIN PRIVATE KEY-----\ncanary"), None);
        assert_eq!(
            stored_text_for("ordinary clip  ").as_deref(),
            Some("ordinary clip  ")
        );
    }

    #[test]
    fn preview_is_unicode_safe_and_bounded() {
        let text = "🦀".repeat(PREVIEW_CHARS + 2);
        let result = preview(&text);
        assert_eq!(result.chars().count(), PREVIEW_CHARS + 1);
        assert!(result.ends_with('…'));
    }

    #[test]
    fn retention_and_overflow_preserve_finite_pins_and_evict_oldest_ordinary() {
        let mut store = Store::default();
        store.entries.push(entry("pin", 1, 1, "keep", true));
        for sequence in 2..=105 {
            store.entries.push(entry(
                &format!("e{sequence}"),
                sequence,
                sequence,
                "x",
                false,
            ));
        }
        enforce_limits(&mut store, 7, 200).unwrap();
        assert!(store.entries.iter().any(|entry| entry.id == "pin"));
        assert_eq!(
            store.entries.iter().filter(|entry| !entry.pinned).count(),
            MAX_ORDINARY
        );
        assert!(!store.entries.iter().any(|entry| entry.id == "e2"));
        assert!(store.entries.iter().any(|entry| entry.id == "e105"));
    }

    #[test]
    fn too_many_pins_fail_instead_of_deleting_an_old_pin() {
        let mut store = Store::default();
        for sequence in 0..=MAX_PINNED as u64 {
            store.entries.push(entry(
                &format!("p{sequence}"),
                sequence,
                sequence,
                "x",
                true,
            ));
        }
        assert!(enforce_limits(&mut store, 7, 100).is_err());
        assert_eq!(store.entries.len(), MAX_PINNED + 1);
    }

    #[test]
    fn total_byte_limit_rejects_oversize_pins_and_evicts_ordinary() {
        let large = "x".repeat(MAX_TOTAL_TEXT_BYTES);
        let mut store = Store::default();
        store.entries.push(entry("pin", 1, 1, &large, true));
        store.entries.push(entry("ordinary", 2, 2, "x", false));
        enforce_limits(&mut store, 7, 100).unwrap();
        assert_eq!(store.entries.len(), 1);
        store.entries.push(entry("another-pin", 3, 3, "x", true));
        assert!(enforce_limits(&mut store, 7, 100).is_err());
    }

    #[test]
    fn persistence_is_private_atomic_and_corruption_is_not_empty_success() {
        let dir =
            std::env::temp_dir().join(format!("mouthpiece-pocket-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pockets.json");
        let mut store = Store::default();
        store.entries.push(entry("one", 1, 1, "héllo\0🦀", false));
        write_store_at(&path, &store).unwrap();
        let restored = read_store_at(&path).unwrap();
        assert_eq!(restored.entries[0].text.as_deref(), Some("héllo\0🦀"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        std::fs::write(&path, "{not-json").unwrap();
        assert!(read_store_at(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{not-json");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tags_cover_developer_clipboard_shapes() {
        assert_eq!(deterministic_tags("https://example.com"), vec!["URL"]);
        assert!(deterministic_tags("{\"ok\":true}").contains(&"JSON".to_string()));
        assert!(deterministic_tags("git status").contains(&"Command".to_string()));
        assert_eq!(deterministic_tags("ordinary prose"), vec!["Text"]);
    }
}
