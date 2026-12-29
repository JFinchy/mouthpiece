use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ShortcutConfig {
    pub meta: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub code: String,
}

impl Default for ShortcutConfig {
    fn default() -> Self {
        Self {
            meta: true,
            ctrl: false,
            alt: false,
            shift: true,
            code: "Space".to_string(),
        }
    }
}

/// Where a vocabulary term came from: "custom" (typed in Settings),
/// "learned" (an accepted correction), "agent" (the CLI or MCP),
/// "book:<id>" (a vocabulary book), or "starter".
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TermOrigin {
    pub source: String,
    pub added_ms: u64,
}

impl TermOrigin {
    pub fn now(source: &str) -> Self {
        let added_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        Self {
            source: source.to_string(),
            added_ms,
        }
    }
}

/// Records `source` for each of `terms` that has no origin yet, and drops
/// origins of terms no longer in the list.
pub fn note_origins(cfg: &mut AppConfig, terms: &[String], source: &str) {
    for term in terms {
        cfg.vocabulary_origins
            .entry(term.clone())
            .or_insert_with(|| TermOrigin::now(source));
    }
    let kept: std::collections::HashSet<&String> = cfg.vocabulary.iter().collect();
    cfg.vocabulary_origins.retain(|term, _| kept.contains(term));
}

#[derive(Serialize, Deserialize, Clone)]
pub struct AppConfig {
    pub input_device: Option<String>,
    pub shortcut: Option<ShortcutConfig>,
    pub active_model: Option<String>,
    /// Legacy one-app-per-rule mode assignments, from before modes became
    /// named/multi-app. Only ever read once, by `migrate_legacy_mode_rules`
    /// in `load()` below, which folds them into `modes` and clears this —
    /// kept only so a `config.json` saved before that migration existed
    /// still deserializes.
    #[serde(default)]
    pub mode_rules: Vec<crate::modes::AppModeRule>,
    /// Named, user-editable dictation modes (formatting behavior + apps +
    /// model choices) — see `modes::ModeDefinition`. Defaults to
    /// `modes::seed_default_modes()` both for fresh installs and for
    /// configs saved before named modes existed (migrated up from
    /// `mode_rules` in `load()` below).
    #[serde(default = "crate::modes::seed_default_modes")]
    pub modes: Vec<crate::modes::ModeDefinition>,
    /// Developer-jargon terms biasing Whisper's recognition. Defaults to
    /// `stt::default_vocabulary()` both for fresh installs (via `impl
    /// Default`) and for configs saved before this field existed (via
    /// the serde default below) — never silently empty.
    #[serde(default = "crate::stt::default_vocabulary")]
    pub vocabulary: Vec<String>,
    /// Where each vocabulary term came from and when, keyed by the term,
    /// for the colour-coded list in Settings. Terms added before this
    /// existed have no entry; the UI works their set out from the starter
    /// list and the books.
    #[serde(default)]
    pub vocabulary_origins: std::collections::HashMap<String, TermOrigin>,
    /// How many days of transcript history to keep before auto-purging.
    /// Conservative default (not "forever") since dictated text can
    /// contain sensitive content.
    #[serde(default = "default_history_retention_days")]
    pub history_retention_days: u32,
    /// Which locally-pulled Ollama model to use for LLM refinement (see
    /// `llm.rs`) when a mode's `llm_refinement` is `Global` rather than a
    /// specific pinned model.
    #[serde(default = "crate::llm::default_model")]
    pub llm_model: String,
    /// Last dragged position of the widget window (logical coordinates),
    /// so it reopens where the user left it instead of always
    /// re-centering. `None` until the user drags it at least once.
    #[serde(default)]
    pub widget_position: Option<(f64, f64)>,
    /// When true, transcripts are copied to the clipboard but never pasted
    /// via a simulated keystroke — for users who'd rather paste manually
    /// (e.g. Cmd+V themselves) or whose setup makes the synthetic keystroke
    /// unreliable. Also means Accessibility permission isn't needed.
    #[serde(default)]
    pub copy_only: bool,
    /// Which of the widget's display modes (minimal/compact/detailed) is
    /// active — see widget.rs.
    #[serde(default)]
    pub widget_mode: crate::widget::WidgetMode,
    /// When true, the widget appears only for a dictation (or meeting) and
    /// hides itself once it's done, like most dictation apps. When false
    /// it stays on screen.
    #[serde(default)]
    pub widget_only_while_dictating: bool,
    /// Play a short sound when dictation starts, stops, and finishes
    /// pasting (see `sounds.rs`). Off by default.
    #[serde(default)]
    pub dictation_sounds: bool,
    /// When true, each pasted dictation gets a one-line LLM-generated
    /// summary attached in History (see `llm::summarize_for_journal`),
    /// turning the raw transcript log into a scannable work journal. Off
    /// by default — it's an extra background LLM call per dictation, and
    /// this app defaults background LLM/system activity to opt-in (see
    /// `copy_only`, autostart).
    #[serde(default)]
    pub journal_enabled: bool,
    /// How many people a meeting recording has, if known; 0 = work it out
    /// (see `meeting.rs`).
    #[serde(default)]
    pub meeting_speakers: u32,
    /// Automatically detect when Zoom, Google Meet, Microsoft Teams, Slack
    /// Huddles, Webex, FaceTime, or Discord start/stop an active call and
    /// offer a non-intrusive Record / Stop prompt in the widget.
    #[serde(default = "default_true")]
    pub meeting_auto_detect: bool,
    /// When true, recordings are filtered to the primary user's voice before
    /// transcription — see `isolate.rs`. Auto-selects between an enrolled
    /// speaker-embedding check and a weaker energy-based fallback depending
    /// on `voice_enrolled`.
    #[serde(default)]
    pub isolated_voice_enabled: bool,
    /// Transcribe push-to-talk speech in chunks while it's being spoken, so
    /// only the last few seconds are left at stop, and skip silences — see
    /// `live.rs`. On by default; off restores whole-recording transcription.
    #[serde(default = "default_true")]
    pub live_transcribe_enabled: bool,
    /// How the prompter scrolls and where it sits (see `prompter.rs`).
    #[serde(default)]
    pub prompter: crate::prompter::Settings,
    /// Whether a voice profile has been enrolled (see `voice_isolation.rs`).
    /// Mirrors whether `voice_profile.json` exists on disk; kept in config
    /// too so callers don't need filesystem access just to check status.
    #[serde(default)]
    pub voice_enrolled: bool,
    /// Fires a `POST` with the delivered transcript to this URL after every
    /// successful paste — a generic primitive covering Notion/Slack/n8n/
    /// Zapier/Make.com/webhook.site, since all of them accept incoming
    /// webhooks natively (see `webhook.rs`). `None`/empty disables it.
    /// Off by default: sending dictated text off-device is a deliberate
    /// opt-in, matching `copy_only`/autostart/`journal_enabled`.
    #[serde(default)]
    pub webhook_url: Option<String>,
    /// Settings window color theme (and the widget's accent color) — see
    /// `theme.rs`. Defaults to Terminal.
    #[serde(default)]
    pub theme: crate::theme::Theme,
    /// When true, a trailing "press enter" in a dictation is stripped and
    /// replaced with a simulated Enter keystroke after paste (see
    /// `punctuation::extract_press_enter`, `paste::press_enter`). Off by
    /// default — an unexpected Enter keystroke (e.g. submitting a form or
    /// sending a chat message early) is a much worse failure mode than an
    /// unexpected paste, so this needs an explicit opt-in rather than
    /// just working out of the box like the other punctuation commands.
    #[serde(default)]
    pub press_enter_enabled: bool,
    /// Releasing the hotkey after holding it ends the recording; a tap still
    /// starts one that runs until the next press.
    #[serde(default = "default_true")]
    pub hold_to_talk: bool,
    /// Give the clipboard back after a dictation pastes through it. Off by
    /// default: on, the dictated text is no longer there to paste again.
    #[serde(default)]
    pub keep_clipboard: bool,
    /// Whether an Esc that acts on a dictation also reaches the app in front.
    #[serde(default = "default_true")]
    pub esc_passes_through: bool,
    /// Skip LLM refinement when the transcript is already clean (see
    /// `pipeline::refinement_needed`). Refinement costs seconds per
    /// dictation and mostly returned the text unchanged. On by default.
    #[serde(default = "default_true")]
    pub llm_only_when_needed: bool,
    /// Always-on listening (see `ambient.rs`). Off by default — it keeps
    /// the mic open, so it's an explicit opt-in, and it also requires an
    /// enrolled voice.
    #[serde(default)]
    pub ambient_enabled: bool,
    /// Spoken-cue -> saved-text-block expansions (see `snippets.rs`).
    /// Defaults to `snippets::default_snippets()`, same reasoning as
    /// `vocabulary` above — useful out of the box, not an empty list a
    /// user has to populate before the feature does anything.
    #[serde(default = "crate::snippets::default_snippets")]
    pub snippets: Vec<crate::snippets::Snippet>,
    /// When true, double-tapping the Fn/Globe key toggles recording, as an
    /// alternative to the modifier+key push-to-talk shortcut above — see
    /// `doubletap.rs`. Off by default: unlike the registered hotkey, this
    /// needs a global raw-input listener (macOS Input Monitoring
    /// permission), which shouldn't be requested unless the user actually
    /// wants the feature.
    #[serde(default)]
    pub double_tap_fn_enabled: bool,
    /// Settings window navigation shape (sidebar vs. signal-chain pipeline)
    /// — see `theme::Layout`. Defaults to Sidebar.
    #[serde(default)]
    pub layout: crate::theme::Layout,
    /// Use names from the project open in the frontmost terminal or editor
    /// (see `project.rs`, `names.rs`). On by default; nothing leaves the Mac.
    #[serde(default = "default_true")]
    pub project_names_enabled: bool,
    /// Spell AI model, company and tool names the way their makers write
    /// them (see `ai_terms.rs`). On by default.
    #[serde(default = "default_true")]
    pub ai_terms_enabled: bool,
    /// Compare mode (see `compare.rs`): each dictation also runs in
    /// Superwhisper and Wispr Flow, and the three results are saved side by
    /// side instead of pasted. Off by default.
    #[serde(default)]
    pub compare_enabled: bool,
    /// How Compare mode starts and stops Superwhisper.
    #[serde(default)]
    pub compare_superwhisper_trigger: crate::compare::SuperwhisperTrigger,
    /// Last-paste edits turned off in Settings -> Clipboard, by catalogue id
    /// (`paste_edit::CATALOG`, "undo" being "scratch that"). All on by
    /// default.
    #[serde(default)]
    pub paste_edits_off: Vec<String>,
    /// Opt-in text clipboard history and Pockets (see `pockets.rs`). Off by
    /// default; modern macOS also requires Always Allow for background reads.
    #[serde(default)]
    pub clipboard_history_enabled: bool,
    /// Ordinary clipboard entries expire after this many days. Pinned Pocket
    /// entries are bounded separately and kept until deleted.
    #[serde(default = "crate::pockets::default_retention_days")]
    pub clipboard_retention_days: u32,
    /// The floating clipboard popup's shortcut: on by default, ⌥V.
    /// Keep copied pictures in history. Off by default: they can't be
    /// checked for secrets.
    #[serde(default)]
    pub keep_images: bool,
    /// Shrink copied pictures and put the smaller one back on the clipboard.
    #[serde(default)]
    pub compress_images: bool,
    /// Ask the local model to suggest tags for new clips.
    #[serde(default)]
    pub ai_tagging: bool,
    /// Let coding agents read the active Pocket or search clips over MCP.
    #[serde(default)]
    pub agent_clipboard: bool,
    #[serde(default = "default_true")]
    pub popup_enabled: bool,
    #[serde(default)]
    pub popup_shortcut: Option<ShortcutConfig>,
    /// Images whose longest side exceeds this are downscaled before OCR.
    #[serde(default = "crate::ocr::default_max_edge")]
    pub ocr_max_edge: u32,
    /// Read text from copied images into clipboard history. Off by default.
    #[serde(default)]
    pub auto_ocr: bool,
    /// Region OCR global shortcut: on by default, ⇧⌘O.
    #[serde(default = "default_true")]
    pub region_ocr_enabled: bool,
    #[serde(default)]
    pub region_ocr_shortcut: Option<ShortcutConfig>,
    /// Global Add current clipboard to Pocket chord. Defaults to Hyper-C.
    #[serde(default)]
    pub pocket_shortcut: Option<ShortcutConfig>,
    /// Learn recurring word-level fixes from History edits (see
    /// `corrections.rs`) and suggest them as vocabulary. On by default; the
    /// store only keeps the changed words, locally.
    #[serde(default = "default_true")]
    pub learn_corrections: bool,
    /// Whole-word rewrites applied to every transcript before formatting,
    /// added by accepting a correction suggestion.
    #[serde(default)]
    pub replacements: Vec<crate::corrections::Replacement>,
    /// Shortcut that records a reply for the most recent waiting coding
    /// agent — see `agents.rs`. `None` uses `agents::default_reply_shortcut`.
    #[serde(default)]
    pub agent_reply_shortcut: Option<ShortcutConfig>,
    /// Play a soft sound when a coding agent starts waiting. On by default.
    #[serde(default = "default_true")]
    pub agent_sound_enabled: bool,
    /// Starting a dictation with an agent's folder name ("to esc pause,
    /// ...") sends it to that agent. On by default.
    #[serde(default = "default_true")]
    pub agent_addressing_enabled: bool,
    /// Repo `.mouthpiece.json` files whose replacements the user allowed,
    /// by folder and file hash (see `repo_config.rs`).
    #[serde(default)]
    pub trusted_repo_configs: Vec<crate::repo_config::Trusted>,
    /// Write dictated text into `app.log`. Off by default: logs then keep
    /// events and timings, with each transcript replaced by its length.
    #[serde(default)]
    pub log_transcripts: bool,
    /// Ask for Touch ID or the Mac password before showing History in
    /// Settings (`privacy.rs`). Off by default.
    #[serde(default)]
    pub history_lock_enabled: bool,
    /// Visual settings for the widget's live recording waveform — see
    /// `theme::WaveformConfig`.
    #[serde(default)]
    pub waveform: crate::theme::WaveformConfig,
}

fn default_true() -> bool {
    true
}

fn default_history_retention_days() -> u32 {
    30
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            input_device: None,
            shortcut: None,
            active_model: None,
            mode_rules: Vec::new(),
            modes: crate::modes::seed_default_modes(),
            vocabulary: crate::stt::default_vocabulary(),
            vocabulary_origins: Default::default(),
            history_retention_days: default_history_retention_days(),
            llm_model: crate::llm::default_model(),
            widget_position: None,
            copy_only: false,
            widget_mode: crate::widget::WidgetMode::default(),
            widget_only_while_dictating: false,
            dictation_sounds: false,
            journal_enabled: false,
            meeting_speakers: 0,
            meeting_auto_detect: true,
            isolated_voice_enabled: false,
            live_transcribe_enabled: true,
            prompter: Default::default(),
            voice_enrolled: false,
            webhook_url: None,
            theme: crate::theme::Theme::default(),
            press_enter_enabled: false,
            hold_to_talk: true,
            keep_clipboard: false,
            esc_passes_through: true,
            llm_only_when_needed: true,
            ambient_enabled: false,
            snippets: crate::snippets::default_snippets(),
            double_tap_fn_enabled: false,
            layout: crate::theme::Layout::default(),
            project_names_enabled: true,
            ai_terms_enabled: true,
            compare_enabled: false,
            compare_superwhisper_trigger: Default::default(),
            paste_edits_off: Vec::new(),
            clipboard_history_enabled: false,
            clipboard_retention_days: crate::pockets::default_retention_days(),
            pocket_shortcut: None,
            keep_images: false,
            compress_images: false,
            ai_tagging: false,
            agent_clipboard: false,
            popup_enabled: true,
            popup_shortcut: None,
            ocr_max_edge: crate::ocr::DEFAULT_MAX_EDGE,
            auto_ocr: false,
            region_ocr_enabled: true,
            region_ocr_shortcut: None,
            learn_corrections: true,
            replacements: Vec::new(),
            agent_reply_shortcut: None,
            agent_sound_enabled: true,
            agent_addressing_enabled: true,
            trusted_repo_configs: Vec::new(),
            log_transcripts: false,
            history_lock_enabled: false,
            waveform: crate::theme::WaveformConfig::default(),
        }
    }
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("config.json"))
}

/// One-time upgrade path from the old one-app-per-rule `mode_rules` to
/// named/multi-app `modes` (see `modes::ModeDefinition`). Groups each
/// legacy rule into the seeded mode matching its behavior (adding the app
/// if that mode doesn't already have it) and adopts the rule's
/// stt_model/LLM choice onto that mode if it doesn't already have one set
/// — first-writer-wins if multiple old rules under the same behavior
/// disagree, which is an acceptable simplification for a one-time,
/// best-effort migration. Returns `true` if it changed anything, so the
/// caller knows to persist the result and skip this on every future load.
fn migrate_legacy_mode_rules(cfg: &mut AppConfig) -> bool {
    if cfg.mode_rules.is_empty() {
        return false;
    }

    for rule in std::mem::take(&mut cfg.mode_rules) {
        let Some(target) = cfg.modes.iter_mut().find(|m| m.behavior == rule.mode) else {
            continue;
        };
        if !target.apps.iter().any(|a| a.bundle_id == rule.bundle_id) {
            target.apps.push(crate::modes::AppRef {
                bundle_id: rule.bundle_id,
                app_name: rule.app_name,
            });
        }
        if target.stt_model.is_none() {
            target.stt_model = rule.stt_model;
        }
        if target.llm_refinement == crate::modes::LlmRefinement::Off && rule.use_llm_refinement {
            target.llm_refinement = crate::modes::LlmRefinement::Global;
        }
    }
    true
}

pub fn load(app: &AppHandle) -> AppConfig {
    let mut cfg = match config_path(app) {
        Ok(path) => load_from(&path),
        Err(_) => AppConfig::default(),
    };

    if migrate_legacy_mode_rules(&mut cfg) {
        let _ = save(app, &cfg);
    }

    cfg
}

/// Whether writing the config can't destroy settings nobody has read: it
/// reads, or there is none yet. For writes the user didn't ask for.
pub fn safe_to_overwrite(app: &AppHandle) -> bool {
    config_path(app).is_ok_and(|path| readable_or_absent(&path))
}

fn readable_or_absent(path: &Path) -> bool {
    match std::fs::read(path) {
        Ok(_) => true,
        Err(err) => err.kind() == std::io::ErrorKind::NotFound,
    }
}

/// A missing file means a fresh install (defaults). A file that exists but
/// won't parse is moved aside instead of ignored: every setter does
/// load-modify-save, so silently returning defaults here meant the very
/// next setting change overwrote the user's real config (modes,
/// vocabulary, snippets, webhook) with defaults.
fn load_from(path: &Path) -> AppConfig {
    let contents = match std::fs::read(path) {
        Ok(contents) => contents,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return AppConfig::default(),
        Err(err) => {
            crate::applog!("config: could not read {}: {err}", path.display());
            return AppConfig::default();
        }
    };
    match serde_json::from_slice(&contents) {
        Ok(cfg) => cfg,
        Err(err) => {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let aside = path.with_extension(format!("json.corrupt-{stamp}"));
            match std::fs::rename(path, &aside) {
                Ok(()) => crate::applog!(
                    "config: {} didn't parse ({err}); moved it to {} and started from defaults",
                    path.display(),
                    aside.display()
                ),
                Err(rename_err) => crate::applog!(
                    "config: {} didn't parse ({err}) and couldn't be moved aside ({rename_err})",
                    path.display()
                ),
            }
            AppConfig::default()
        }
    }
}

static SAVE_LOCK: Mutex<()> = Mutex::new(());
/// Serializes new read-modify-write settings so two quick Clipboard changes
/// can't lose each other's unrelated fields. Legacy setters still use
/// `load`/`save` directly; they don't participate in this lock.
static UPDATE_LOCK: Mutex<()> = Mutex::new(());

pub fn update(app: &AppHandle, mutate: impl FnOnce(&mut AppConfig)) -> Result<AppConfig, String> {
    let _guard = UPDATE_LOCK.lock().unwrap();
    let mut cfg = load(app);
    mutate(&mut cfg);
    save(app, &cfg)?;
    Ok(cfg)
}

pub fn save(app: &AppHandle, config: &AppConfig) -> Result<(), String> {
    save_to(&config_path(app)?, config)
}

/// Writes to a sibling temp file and renames it into place, so a crash or
/// kill mid-write can't leave a truncated `config.json` behind (which
/// `load_from` would then have to quarantine).
fn save_to(path: &Path, config: &AppConfig) -> Result<(), String> {
    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    let _guard = SAVE_LOCK.lock().unwrap();
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_keep_the_first_source_and_drop_removed_terms() {
        let mut cfg = AppConfig {
            vocabulary: vec!["kubectl".into(), "Tauri".into()],
            ..AppConfig::default()
        };
        note_origins(&mut cfg, &["kubectl".to_string()], "custom");
        note_origins(&mut cfg, &["kubectl".to_string()], "book:backend");
        assert_eq!(cfg.vocabulary_origins["kubectl"].source, "custom");
        cfg.vocabulary.retain(|t| t != "kubectl");
        note_origins(&mut cfg, &[], "");
        assert!(cfg.vocabulary_origins.is_empty());
    }

    #[test]
    fn shortcut_config_round_trips() {
        let original = ShortcutConfig::default();
        let json = serde_json::to_string(&original).unwrap();
        let restored: ShortcutConfig = serde_json::from_str(&json).unwrap();
        assert!(restored == original);
    }

    #[test]
    fn app_config_round_trips_with_all_fields_set() {
        let original = AppConfig {
            input_device: Some("Test Mic".to_string()),
            shortcut: Some(ShortcutConfig::default()),
            active_model: Some("base.en".to_string()),
            mode_rules: vec![crate::modes::AppModeRule {
                bundle_id: "com.apple.Terminal".to_string(),
                app_name: "Terminal".to_string(),
                mode: crate::modes::Behavior::Cli,
                stt_model: None,
                use_llm_refinement: false,
            }],
            ..AppConfig::default()
        };
        let json = serde_json::to_string(&original).unwrap();
        let restored: AppConfig = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.input_device, original.input_device);
        assert_eq!(restored.active_model, original.active_model);
        assert!(restored.shortcut.is_some());
        assert_eq!(restored.mode_rules.len(), 1);
        assert_eq!(restored.mode_rules[0].bundle_id, "com.apple.Terminal");
    }

    #[test]
    fn missing_mode_rules_field_defaults_to_empty() {
        // Simulates loading a config.json saved before mode_rules existed
        // — #[serde(default)] on that field must keep old configs loadable.
        let json = r#"{"input_device":null,"shortcut":null,"active_model":null}"#;
        let restored: AppConfig = serde_json::from_str(json).unwrap();
        assert!(restored.mode_rules.is_empty());
    }

    #[test]
    fn bare_json_object_deserializes_to_all_defaults() {
        // serde's derive treats missing `Option<T>` fields as `None`
        // even without an explicit #[serde(default)], and `mode_rules`
        // has an explicit one — so a config.json from before any of
        // these fields existed still loads cleanly instead of needing
        // `load()`'s error fallback to paper over it.
        let restored: AppConfig = serde_json::from_str("{}").unwrap();
        assert!(restored.input_device.is_none());
        assert!(restored.shortcut.is_none());
        assert!(restored.active_model.is_none());
        assert!(restored.mode_rules.is_empty());
        assert_eq!(restored.vocabulary, crate::stt::default_vocabulary());
        assert_eq!(restored.history_retention_days, 30);
        assert!(!restored.copy_only);
        assert_eq!(restored.widget_mode, crate::widget::WidgetMode::default());
        assert!(!restored.journal_enabled);
        assert!(restored.live_transcribe_enabled);
        assert!(!restored.isolated_voice_enabled);
        assert!(!restored.voice_enrolled);
        assert!(restored.webhook_url.is_none());
        assert_eq!(restored.theme, crate::theme::Theme::default());
        assert!(!restored.press_enter_enabled);
        assert_eq!(restored.snippets, crate::snippets::default_snippets());
        assert!(!restored.double_tap_fn_enabled);
        assert_eq!(restored.layout, crate::theme::Layout::default());
        assert_eq!(restored.waveform, crate::theme::WaveformConfig::default());
        assert!(restored.agent_reply_shortcut.is_none());
        assert!(restored.agent_sound_enabled);
        assert_eq!(restored.modes, crate::modes::seed_default_modes());
    }

    #[test]
    fn migration_is_a_no_op_when_there_are_no_legacy_rules() {
        let mut cfg = AppConfig::default();
        let seeded = cfg.modes.clone();
        assert!(!migrate_legacy_mode_rules(&mut cfg));
        assert_eq!(cfg.modes, seeded);
    }

    #[test]
    fn migration_folds_a_legacy_rule_into_the_matching_seeded_mode() {
        let mut cfg = AppConfig {
            mode_rules: vec![crate::modes::AppModeRule {
                bundle_id: "com.stablyai.orca".to_string(),
                app_name: "Orca".to_string(),
                mode: crate::modes::Behavior::Cli,
                stt_model: Some("base.en".to_string()),
                use_llm_refinement: true,
            }],
            ..AppConfig::default()
        };

        assert!(migrate_legacy_mode_rules(&mut cfg));
        assert!(cfg.mode_rules.is_empty());

        let cli = cfg.modes.iter().find(|m| m.name == "CLI").unwrap();
        assert!(cli.apps.iter().any(|a| a.bundle_id == "com.stablyai.orca"));
        assert_eq!(cli.stt_model, Some("base.en".to_string()));
        assert_eq!(cli.llm_refinement, crate::modes::LlmRefinement::Global);

        // Idempotent: running it again on the already-migrated config does
        // nothing further, since mode_rules is now empty.
        assert!(!migrate_legacy_mode_rules(&mut cfg));
    }
    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dev-whisper-config-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_config_loads_defaults_without_creating_files() {
        let dir = scratch_dir("missing");
        let path = dir.join("config.json");
        let _ = load_from(&path);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_config_is_moved_aside_not_silently_overwritten() {
        let dir = scratch_dir("corrupt");
        let path = dir.join("config.json");
        std::fs::write(&path, "{ \"vocabulary\": [\"kub").unwrap();

        let _ = load_from(&path);

        assert!(!path.exists(), "corrupt file should have been moved aside");
        let aside: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("corrupt-"))
            .collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(
            std::fs::read_to_string(aside[0].path()).unwrap(),
            "{ \"vocabulary\": [\"kub"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_config_that_isnt_text_is_moved_aside_too() {
        let dir = scratch_dir("bytes");
        let path = dir.join("config.json");
        std::fs::write(&path, [b'{', 0xff, b'}']).unwrap();

        let _ = load_from(&path);

        assert!(!path.exists(), "damaged file should have been moved aside");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_config_that_cant_be_read_is_not_safe_to_overwrite() {
        let dir = scratch_dir("unreadable");
        assert!(readable_or_absent(&dir.join("config.json")), "new install");
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        assert!(readable_or_absent(&dir.join("config.json")));
        // A folder where the file should be: reading fails, and not as "missing".
        assert!(!readable_or_absent(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_then_load_round_trips_and_leaves_no_temp_file() {
        let dir = scratch_dir("save");
        let path = dir.join("config.json");
        let cfg = AppConfig {
            vocabulary: vec!["kubectl".to_string()],
            ..AppConfig::default()
        };

        save_to(&path, &cfg).unwrap();

        assert_eq!(load_from(&path).vocabulary, vec!["kubectl".to_string()]);
        assert!(!dir.join("config.json.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
