// An in-memory stand-in for the Rust backend, so the UI runs in a plain
// browser: Playwright e2e tests drive it (see e2e/), and `bun run dev:mock`
// uses it for UI work without building the app. Only loaded when
// VITE_MOCK_BACKEND=1, so it never ships (see main.tsx).
//
// Tests shape the starting state through `window.__DW_SCENARIO__` (set
// with page.addInitScript before load), then drive and inspect it through
// `window.__dw`: `emit` plays a backend event, `calls` records every
// command the UI sent.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import type { PrompterData } from "../prompter";

type Json = unknown;
type Call = { cmd: string; args: Record<string, Json> | undefined };

/// Mirrors `paste_edit::CATALOG`.
const PASTE_EDITS = [
      {"id": "undo", "name": "Take back the paste", "say": "Scratch that", "result": "(the paste is removed)", "description": "Also \"undo that\". Said on its own; mid-sentence it corrects what you're saying instead."},
      {"id": "delete_after", "name": "Delete everything after", "say": "Fix paste, delete all after the tests", "result": "Deploy the staging build and run the tests", "description": "Keeps the words you name. Also \"delete everything after\". Uses the last place they appear."},
      {"id": "delete_from", "name": "Delete from a word on", "say": "Fix paste, delete from then on", "result": "Deploy the staging build and run the tests,", "description": "Removes the words you name too. Also \"delete from … onward\"."},
      {"id": "delete_before", "name": "Delete everything before", "say": "Fix paste, delete all before run", "result": "Run the tests, then ping the team.", "description": "Keeps the words you name. Uses the first place they appear."},
      {"id": "remove", "name": "Delete a word or phrase", "say": "Fix paste, delete staging", "result": "Deploy the build and run the tests, then ping the team.", "description": "Also \"remove …\". Removes every place it appears."},
      {"id": "replace", "name": "Replace a word or phrase", "say": "Fix paste, replace staging with production", "result": "Deploy the production build and run the tests, then ping the team.", "description": "Also \"change … to …\". Replaces every place it appears."},
      {"id": "backticks", "name": "Wrap in backticks", "say": "Fix paste, wrap it in backticks", "result": "`Deploy the staging build and run the tests, then ping the team`", "description": "Inline code. Also \"make it code\"."},
      {"id": "code_block", "name": "Make it a code block", "say": "Fix paste, make it a code block", "result": "```\nDeploy the staging build and run the tests, then ping the team.\n```", "description": "Not in terminals, where a new line could run a command."},
      {"id": "wrap", "name": "Wrap in quotes or parentheses", "say": "Fix paste, wrap it in quotes", "result": "\"Deploy the staging build and run the tests, then ping the team.\"", "description": "Also \"wrap it in parentheses\"."},
      {"id": "recase", "name": "Change the casing", "say": "Fix paste, snake case", "result": "deploy_the_staging_build_and_run_the_tests_then_ping_the_team", "description": "Snake, camel, Pascal, kebab, constant or title case. Also \"make it camel case\"."},
];

export type Scenario = {
  /// A script already in the prompter when the page loads.
  script?: string;
  /// A checklist already in the prompter when the page loads.
  checklist?: string;
  readiness?: { id: string; level: "ok" | "warn" | "error"; title: string; detail: string; fix: string | null }[];
  devices?: string[];
  /// The speech model in use, downloaded or not. Base by default.
  activeModel?: string;
  deviceStatus?: Json;
  /// How long `set_input_device` takes to report the new mic, like a real
  /// device switch (seconds for an iPhone mic). 0 (the default) is instant.
  micSwitchMs?: number;
  /// Commands that reject, with this message.
  failing?: Record<string, string>;
  widgetMode?: "minimal" | "compact" | "detailed" | "pill" | "notch" | "caption" | "stacked";
  /// Settings > General: "Show the widget only while dictating".
  onlyWhileDictating?: boolean;
  layout?: "sidebar" | "chain";
  insights?: Json;
  /// The project Settings reports as last detected.
  projectStatus?: { name: string; names: number; repo_file?: Json | null } | null;
  /// Correction suggestions Settings > Vocabulary shows (already past the threshold).
  corrections?: { from: string; to: string; source: "edit" | "original"; count: number }[];
  /// Coding agents already waiting when the page loads.
  agents?: Json[];
  /// History lock already turned on (and closed) when the page loads.
  historyLock?: boolean;
  /// Clipboard history starts enabled in Settings.
  clipboardEnabled?: boolean;
  /// Modern macOS pasteboard behavior reported by Settings.
  clipboardAccess?: "unsupported" | "default" | "ask" | "always_allow" | "always_deny";
  /// Forces the reported capture status (paused_compare / storage_error).
  clipboardStatus?: string;
  /// Pocket shortcut registration fails with this message.
  pocketShortcutError?: string;
  ///Saved clips. Defaults to code, a pinned stack trace, and a sensitive marker.
  clips?: { id: string; created_ms: number; preview: string; source: { app_name: string; bundle_id: string; declared: boolean } | null; pinned: boolean; sensitive: boolean; tags: string[]; text?: string; ai?: string[] }[];
  /// What Vision returns for file/clipboard OCR; null means no text found.
  ocrText?: string | null;
  /// OCR command fails with this message.
  ocrError?: string;
  /// The compression note OCR returns for a downscaled image.
  ocrNote?: string;
  /// Saved meetings; defaults to one transcribed and one not.
  meetings?: { id: string; title: string; detail: string | null; state: string; text?: string }[];
  /// What Jargon's "Explain it aloud" hears, and the grade the model gives.
  jargonHeard?: string;
  jargonGrade?: { score: number; feedback: string };
};

declare global {
  interface Window {
    __DW_SCENARIO__?: Scenario;
    __dw?: {
      emit: (event: string, payload?: Json) => Promise<void>;
      calls: Call[];
      state: ReturnType<typeof initialState>;
      /** Events the page has subscribed to, so a test can wait for one. */
      listening: Set<string>;
    };
  }
}

const READY: NonNullable<Scenario["readiness"]> = [
  { id: "model", level: "ok", title: "Speech model ready", detail: "Base (English)", fix: null },
  { id: "paste", level: "ok", title: "Pasting allowed", detail: "Accessibility permission is granted.", fix: null },
  { id: "hotkey", level: "ok", title: "Hotkey ready", detail: "Press it anywhere to start dictating.", fix: null },
  { id: "microphone", level: "ok", title: "Microphone ready", detail: "MacBook Pro Microphone", fix: null },
];

function initialState(scenario: Scenario) {
  const devices = scenario.devices ?? ["MacBook Pro Microphone", "AIRHUG 28", "Microsoft Teams Audio"];
  return {
    readiness: scenario.readiness ?? READY,
    devices,
    selectedDevice: null as string | null,
    deviceStatus: scenario.deviceStatus ?? { kind: "system_default", using: devices[0] },
    widgetMode: scenario.widgetMode ?? "compact",
    onlyWhileDictating: scenario.onlyWhileDictating ?? false,
    dictationSounds: false,
    layout: scenario.layout ?? "sidebar",
    theme: "terminal",
    waveformConfig: {
      engine: "precision" as "precision" | "silk" | "matrix" | "hyperdom",
      colorway: "ember" as string,
      needle_bars: 56,
      sensitivity: 1.35,
      snap_ms: 36,
      needle_width: 2.0,
      hyper_mode: "center" as "center" | "scroll",
      phosphor_glow: true,
      show_in_flyout: true,
    },
    shortcut: { meta: true, ctrl: false, alt: false, shift: true, code: "Space" },
    doubleTap: false,
    agents: (scenario.agents ?? []) as { session_id: string }[],
    agentShortcut: { meta: false, ctrl: true, alt: true, shift: false, code: "KeyR" },
    agentSound: true,
    agentAddressing: true,
    historyLockEnabled: scenario.historyLock ?? false,
    meetingSpeakers: 0,
    meetingAutoDetect: true,
    detectedMeeting: null as { platform: string; app_name: string; bundle_id: string; pid: number } | null,
    meetingStatus: {
      recording: null as { id: string; started_ms: number; limit_ms?: number } | null,
      processing: null as { id: string; step: string; percent: number | null } | null,
      queued: [] as string[],
    },
    meetings: scenario.meetings ?? [
      {
        id: "2026-10-26-093000",
        title: "Meeting, Mon 26 Oct 2026, 09:30",
        detail: "24 min · 3 speakers",
        state: "ready",
        text: "# Meeting, Mon 26 Oct 2026, 09:30\n\n24 min · 3 speakers\n\n**You** · 00:00\nLet's get started.\n\n**Speaker 1** · 00:05\nSounds good.\n\n**Speaker 2** · 00:12\nI'll share the launch timeline.\n",
      },
      {
        id: "2026-10-25-161500",
        title: "Meeting, Sun 25 Oct 2026, 16:15",
        detail: null,
        state: "not_transcribed",
      },
    ],
    historyUnlocked: false,
    clipboardEnabled: scenario.clipboardEnabled ?? false,
    clipboardAccess: scenario.clipboardAccess ?? "always_allow",
    clipboardRetentionDays: 7,
    pocketShortcut: { meta: true, ctrl: true, alt: true, shift: true, code: "KeyC" },
    pocketShortcutError: null as string | null,
    clips: (scenario.clips ?? [
      {
        id: "clip-code",
        created_ms: Date.now() - 120_000,
        preview: "const answer = 42;",
        source: { app_name: "Visual Studio Code", bundle_id: "com.microsoft.VSCode", declared: false },
        pinned: false,
        sensitive: false,
        tags: ["Code"],
        text: "const answer = 42;",
      },
      {
        id: "clip-error",
        created_ms: Date.now() - 60_000,
        preview: "TypeError: checkout failed",
        source: { app_name: "Terminal", bundle_id: "com.apple.Terminal", declared: false },
        pinned: true,
        sensitive: false,
        tags: ["Error"],
        text: "TypeError: checkout failed",
      },
      {
        id: "clip-sensitive",
        created_ms: Date.now() - 30_000,
        preview: "Likely sensitive content · not stored",
        source: null,
        pinned: false,
        sensitive: true,
        tags: ["Sensitive"],
      },
    ]) as { id: string; created_ms: number; preview: string; source: { app_name: string; bundle_id: string; declared: boolean } | null; pinned: boolean; sensitive: boolean; tags: string[]; text?: string }[],
    vaultUnlocked: false,
    activePocket: 1,
    delimiter: "\n\n",
    pockets: [] as { id: number; name: string; delimiter: string; items: string[] }[],
    popup: { enabled: true, keep_images: false, compress_images: false, ai_tagging: false, agent_clipboard: false, shortcut: { meta: false, ctrl: false, alt: true, shift: false, code: "KeyV" }, shortcut_error: null as string | null },
    ocr: {
      max_edge: 2560,
      auto_ocr: false,
      region_enabled: true,
      shortcut: { meta: true, ctrl: false, alt: false, shift: true, code: "KeyO" },
      shortcut_error: null as string | null,
    },
    ocrText: scenario.ocrText === undefined ? "function retry() {\n  return true;\n}" : scenario.ocrText,
    copiedText: null as string | null,
    combinedIds: [] as string[],
    logTranscripts: false,
    copyOnly: false,
    pressEnter: false,
    holdToTalk: true,
    escPasses: true,
    keepClipboard: false,
    isolatedVoice: false,
    liveTranscribe: true,
    ambient: false,
    autostart: false,
    journal: false,
    retentionDays: 90,
    webhookUrl: null as string | null,
    llmModel: "qwen3.5:4b",
    llmOnlyWhenNeeded: true,
    modelFiles: [
      {
        path: "/Users/me/.lmstudio/models/lmstudio-community/gemma-3-4b-it-GGUF/gemma-3-4b-it-Q4_K_M.gguf",
        file_name: "gemma-3-4b-it-Q4_K_M.gguf",
        size_gb: 3.3,
        location: "LM Studio",
        ollama_name: "gemma-3-4b-it-q4_k_m",
        in_ollama: false,
      },
    ],
    nextModeOverride: null as string | null,
    vocabulary: ["kubectl", "JSON", "macOS", "Tauri", "Vite", "pgvector", "Raycast"],
    // Vite has no origin: saved before origins, found in the Frontend book.
    vocabularyOrigins: {
      kubectl: { source: "starter", added_ms: 0 },
      JSON: { source: "starter", added_ms: 0 },
      macOS: { source: "starter", added_ms: 0 },
      Tauri: { source: "starter", added_ms: 0 },
      pgvector: { source: "learned", added_ms: Date.parse("2026-12-01") },
      Raycast: { source: "custom", added_ms: Date.parse("2026-12-05") },
    } as Record<string, { source: string; added_ms: number }>,
    projectNames: true,
    aiTerms: true,
    compareEnabled: false,
    pasteEditsOff: [] as string[],
    compareTrigger: "link",
    jargon: [
      { id: "c1", term: "Blast radius", aka: [], definition: "How much breaks when something fails.", tags: [], level: 0, due: 0, reviews: 0, lapses: 0, added: 0 },
      { id: "c2", term: "CRDT", aka: ["Conflict-Free Replicated Data Type"], definition: "Data structures that merge concurrent edits without coordination.", tags: ["Engineering", "CTO signal"], level: 0, due: 0, reviews: 0, lapses: 0, added: 0 },
      { id: "c3", term: "Yak Shaving", aka: [], definition: "Doing a seemingly unrelated task to fix a larger problem.", tags: [], level: 0, due: 0, reviews: 0, lapses: 0, added: 0 },
      { id: "c4", term: "North star", aka: [], definition: "The guiding goal a team steers by.", tags: ["Business"], level: 3, due: 4102444800, reviews: 3, lapses: 0, added: 0 },
    ] as { id: string; term: string; aka: string[]; definition: string; tags: string[]; level: number; due: number; reviews: number; lapses: number; added: number }[],
    jargonNextId: 5,
    projectStatus: scenario.projectStatus ?? null,
    snippets: [{ trigger: "pr checklist", body: "- [ ] Tests pass locally\n- [ ] Self-reviewed the diff" }],
    modes: [
      { name: "Default", behavior: "plain", apps: [], stt_model: null, llm_refinement: "off", custom_instructions: null, is_default: true },
      { name: "Terminal", behavior: "cli", apps: [{ bundle_id: "com.apple.Terminal", app_name: "Terminal" }], stt_model: null, llm_refinement: "global", custom_instructions: null, is_default: false },
      { name: "Messaging", behavior: "casual", apps: [{ bundle_id: "com.tinyspeck.slackmacgap", app_name: "Slack" }], stt_model: null, llm_refinement: "global", custom_instructions: null, is_default: false },
    ],
    models: [
      { id: "tiny.en", label: "Tiny (English) — fastest, least accurate", size_mb: 32, downloaded: false, active: false },
      { id: "base.en", label: "Base (English) — balanced", size_mb: 57, downloaded: true, active: true },
      { id: "small.en", label: "Small (English) — more accurate, slower", size_mb: 190, downloaded: false, active: false },
      { id: "cohere-nano", label: "Cohere Nano (English) — most accurate, fast", size_mb: 528, downloaded: false, active: false, system: false },
      { id: "apple", label: "Apple Speech — built into macOS, fastest", size_mb: 0, downloaded: false, active: false, system: true },
    ].map((m) => (scenario.activeModel ? { ...m, active: m.id === scenario.activeModel } : m)),
    history: [
      { timestamp_ms: Date.now() - 60_000, text: "Look at @recording.rs and fix the crash", app_name: "Terminal", mode: "Cli", summary: null },
      { timestamp_ms: Date.now() - 3_600_000, text: "Let's meet at three.", app_name: "Slack", mode: "Casual", summary: null, original_text: "um let's meet at three" },
    ] as { timestamp_ms: number; text: string; app_name: string; mode: string; summary: string | null; original_text?: string }[],
    learnCorrections: true,
    corrections: scenario.corrections ?? [],
    replacements: [] as { from: string; to: string }[],
    logs: [{ timestamp_ms: Date.now(), message: "lifecycle: started version=0.1.2 (mock backend)" }],
    insights: scenario.insights ?? {
      total_dictations: 42,
      total_words: 1337,
      smart_formatting_count: 12,
      avg_words_per_minute: 148,
      personal_best_wpm: 171,
      latency: { median_ms: 640, p90_ms: 1900, samples: 42 },
      app_usage: [
        { app_name: "Terminal", dictations: 30, percent: 71 },
        { app_name: "Slack", dictations: 12, percent: 29 },
      ],
      streak: { current_days: 3, longest_days: 9, daily_counts: {} },
      adoption: { score_percent: 50, items: [] },
    },
  };
}

export function installMockBackend() {
  const scenario = window.__DW_SCENARIO__ ?? {};
  const label = new URLSearchParams(window.location.search).get("window") ?? "widget";
  mockWindows(label, ...["widget", "settings", "popup", "toast"].filter((l) => l !== label));

  const state = initialState(scenario);
  const calls: Call[] = [];
  const historyLocked = () => state.historyLockEnabled && !state.historyUnlocked;
  const lockStatus = () => ({ enabled: state.historyLockEnabled, locked: historyLocked() });
  const setter = <K extends keyof typeof state>(key: K, argName: string) => (args: Record<string, Json>) => {
    state[key] = args[argName] as (typeof state)[K];
    return null;
  };

  // Stands in for `prompter.rs`: whitespace tokens, no audio. Tests move
  // the highlight by emitting `prompter-progress`.
  const prompter: PrompterData = {
    tokens: [],
    items: [],
    ticked: [],
    checking: "",
    position: 0,
    paused: true,
    speaking: false,
    error: null,
    inset: 38,
    voice_enrolled: false,
    settings: {
      mode: "follow",
      placement: "notch",
      words_per_minute: 140,
      font_size: 24,
      only_my_voice: false,
      use_model: true,
    },
  };
  const loadScript = (text: string) => {
    let page = 0;
    const listing = prompter.settings.mode === "checklist";
    prompter.items = listing ? text.split("\n").filter((line) => line.trim()) : [];
    prompter.ticked = [];
    prompter.tokens = (listing ? [] : text.split("\n")).flatMap((line) => {
      if (line.trim() === "---") {
        page += 1;
        return [];
      }
      return line
        .split(/\s+/)
        .filter(Boolean)
        .map((word, i) => ({
          text: word,
          cue: /^\[.*\]$/.test(word),
          heading: false,
          break: (i === 0 ? "line" : "none") as "line" | "none",
          page,
        }));
    });
    prompter.position = 0;
    prompter.paused = true;
  };
  if (scenario.script) loadScript(scenario.script);
  if (scenario.checklist) {
    prompter.settings.mode = "checklist";
    loadScript(scenario.checklist);
  }
  const progressed = () => {
    const { position, paused, speaking, error, ticked, checking } = prompter;
    void emit("prompter-progress", { position, paused, speaking, error, ticked, checking });
  };

  const handlers: Record<string, (args: Record<string, Json>) => Json> = {
    // prompter
    get_prompter: () => structuredClone(prompter),
    set_prompter_settings: (args) => {
      prompter.settings = args.settings as PrompterData["settings"];
      void emit("prompter-loaded", null);
      return null;
    },
    prompter_load: (args) => {
      loadScript(String(args.text));
      void emit("prompter-loaded", null);
      return null;
    },
    prompter_control: (args) => {
      if (args.action === "toggle") prompter.paused = !prompter.paused;
      if (args.action === "restart") prompter.position = 0;
      progressed();
      return null;
    },
    prompter_jump: (args) => {
      const at = Number(args.position);
      if (prompter.items.length) {
        prompter.ticked = prompter.ticked.includes(at)
          ? prompter.ticked.filter((i) => i !== at)
          : [...prompter.ticked, at];
      } else prompter.position = at;
      progressed();
      return null;
    },
    // readiness + recording
    get_readiness: () => state.readiness,
    open_accessibility_settings: () => null,
    request_accessibility: () => null,
    show_mic_menu: () => null,
    show_widget_menu: () => null,
    toggle_recording_command: () => null,
    paste_as_is_command: () => null,
    ui_ready: () => null,
    get_audio_device_status: () => state.deviceStatus,
    list_input_devices: () => state.devices,
    get_active_input_device: () => state.selectedDevice ?? state.devices[0],
    start_mic_check: () => null,
    stop_mic_check: () => null,
    set_input_device: (args) => {
      const picked = (args.name as string | null) ?? null;
      state.selectedDevice = picked;
      // Reports the mic this call switched to, not whatever was picked
      // since: two quick picks report in turn, as the real backend does.
      const switched = () => {
        state.deviceStatus = picked
          ? { kind: "preferred", using: picked }
          : { kind: "system_default", using: state.devices[0] };
        void emit("audio-device-status", state.deviceStatus);
        return null;
      };
      const delay = scenario.micSwitchMs ?? 0;
      return delay > 0 ? new Promise((resolve) => setTimeout(() => resolve(switched()), delay)) : switched();
    },
    get_next_mode_override: () => state.nextModeOverride,
    set_next_mode_override: setter("nextModeOverride", "modeName"),
    get_last_frontmost_app: () => ({ bundle_id: "com.apple.Terminal", name: "Terminal", icon_data_uri: null }),
    // widget + window
    get_widget_mode: () => state.widgetMode,
    set_widget_mode: (args) => {
      state.widgetMode = args.mode as typeof state.widgetMode;
      void emit("widget-mode-changed", state.widgetMode);
      return null;
    },
    set_widget_size: () => null,
    get_dictation_sounds: () => state.dictationSounds,
    set_dictation_sounds: setter("dictationSounds", "enabled"),
    get_widget_only_while_dictating: () => state.onlyWhileDictating,
    set_widget_only_while_dictating: (args) => {
      state.onlyWhileDictating = args.enabled as boolean;
      void emit("widget-only-while-dictating-changed", state.onlyWhileDictating);
      return null;
    },
    hide_idle_widget: () => null,
    open_settings: () => null,
    open_meeting_in_settings: (args) => {
      const nav = { page: "meetings", meeting_id: (args.id as string | null) ?? null };
      void emit("navigate-settings", nav);
      return null;
    },
    take_settings_navigation: () => null,
    get_theme: () => state.theme,
    set_theme: (args) => {
      state.theme = args.theme as typeof state.theme;
      void emit("theme-changed", state.theme);
      return null;
    },
    get_layout: () => state.layout,
    set_layout: (args) => {
      state.layout = args.layout as typeof state.layout;
      void emit("layout-changed", state.layout);
      return null;
    },
    get_waveform_config: () => ({ ...state.waveformConfig }),
    set_waveform_config: (args) => {
      const VALID_COLORWAYS = new Set([
        "ember",
        "aurora",
        "mint",
        "arctic",
        "titanium",
        "solid-red",
        "solid-white",
        "solid-amber",
        "solid-emerald",
        "solid-cyan",
      ]);
      const clamp = (value: unknown, min: number, max: number, fallback: number, round = false) => {
        const n = typeof value === "number" && Number.isFinite(value) ? value : fallback;
        const clamped = Math.min(max, Math.max(min, n));
        return round ? Math.round(clamped) : clamped;
      };
      const incoming = (args.config ?? {}) as Partial<typeof state.waveformConfig>;
      const merged = { ...state.waveformConfig, ...incoming };
      state.waveformConfig = {
        ...merged,
        colorway: VALID_COLORWAYS.has(String(merged.colorway)) ? merged.colorway : "ember",
        needle_bars: clamp(merged.needle_bars, 16, 140, 56, true),
        sensitivity: clamp(merged.sensitivity, 0.5, 2.5, 1.35),
        snap_ms: clamp(merged.snap_ms, 12, 110, 36, true),
        needle_width: clamp(merged.needle_width, 1.0, 4.0, 2.0),
      };
      void emit("waveform-config-changed", { ...state.waveformConfig });
      return null;
    },
    // simple settings
    get_shortcut: () => state.shortcut,
    set_shortcut: (args) => {
      state.shortcut = args.newCfg as typeof state.shortcut;
      void emit("shortcut-changed", state.shortcut);
      return state.shortcut;
    },
    get_double_tap_enabled: () => state.doubleTap,
    set_double_tap_enabled: setter("doubleTap", "enabled"),
    get_copy_only: () => state.copyOnly,
    set_copy_only: setter("copyOnly", "enabled"),
    get_keep_clipboard: () => state.keepClipboard,
    set_keep_clipboard: setter("keepClipboard", "enabled"),
    get_esc_passes_through: () => state.escPasses,
    set_esc_passes_through: setter("escPasses", "enabled"),
    get_hold_to_talk: () => state.holdToTalk,
    set_hold_to_talk: setter("holdToTalk", "enabled"),
    get_press_enter_enabled: () => state.pressEnter,
    set_press_enter_enabled: setter("pressEnter", "enabled"),
    get_isolated_voice_enabled: () => state.isolatedVoice,
    set_isolated_voice_enabled: (args) => {
      state.isolatedVoice = args.enabled as typeof state.isolatedVoice;
      void emit("mic-mode-changed", state.isolatedVoice);
      return null;
    },
    get_live_transcribe_enabled: () => state.liveTranscribe,
    set_live_transcribe_enabled: setter("liveTranscribe", "enabled"),
    get_ambient_enabled: () => state.ambient,
    set_ambient_enabled: setter("ambient", "enabled"),
    get_ambient_phase: () => (state.ambient ? "listening" : "off"),
    get_autostart_enabled: () => state.autostart,
    set_autostart_enabled: setter("autostart", "enabled"),
    get_journal_enabled: () => state.journal,
    set_journal_enabled: setter("journal", "enabled"),
    get_history_retention_days: () => state.retentionDays,
    set_history_retention_days: setter("retentionDays", "days"),
    get_webhook_url: () => state.webhookUrl,
    set_webhook_url: setter("webhookUrl", "url"),
    send_test_webhook: () => null,
    get_vocabulary: () => state.vocabulary,
    set_vocabulary: (args) => {
      state.vocabulary = args.terms as string[];
      const added = (args.origins ?? {}) as Record<string, string>;
      for (const [term, source] of Object.entries(added)) {
        state.vocabularyOrigins[term] ??= { source, added_ms: Date.now() };
      }
      for (const term of Object.keys(state.vocabularyOrigins)) {
        if (!state.vocabulary.includes(term)) delete state.vocabularyOrigins[term];
      }
      return null;
    },
    get_vocabulary_origins: () => structuredClone(state.vocabularyOrigins),
    get_project_names_enabled: () => state.projectNames,
    set_project_names_enabled: setter("projectNames", "enabled"),
    get_jargon_deck: () => structuredClone(state.jargon),
    add_jargon_card: (args) => {
      const term = String(args.term ?? "").trim();
      if (!term) throw "A card needs a term.";
      const dup = state.jargon.find((c) => c.term.toLowerCase() === term.toLowerCase());
      if (dup) throw `'${dup.term}' is already in your deck.`;
      const card = {
        id: `c${state.jargonNextId++}`,
        term,
        aka: [],
        definition: String(args.definition ?? ""),
        tags: (args.tags as string[]) ?? [],
        level: 0,
        due: 0,
        reviews: 0,
        lapses: 0,
        added: Math.floor(Date.now() / 1000),
      };
      state.jargon.push(card);
      return structuredClone(card);
    },
    update_jargon_card: (args) => {
      const card = state.jargon.find((c) => c.id === args.id);
      if (!card) throw "That card is no longer in your deck.";
      card.term = String(args.term);
      card.definition = String(args.definition);
      card.tags = (args.tags as string[]) ?? [];
      return structuredClone(card);
    },
    delete_jargon_card: (args) => {
      state.jargon = state.jargon.filter((c) => c.id !== args.id);
      return null;
    },
    import_jargon: (args) => {
      let added = 0;
      let skipped = 0;
      for (const line of String(args.text ?? "").split("\n")) {
        const [term, definition = ""] = line.split(/ — | - |: /);
        if (!term?.trim()) continue;
        if (state.jargon.some((c) => c.term.toLowerCase() === term.trim().toLowerCase())) {
          skipped++;
          continue;
        }
        state.jargon.push({
          id: `c${state.jargonNextId++}`,
          term: term.trim(),
          aka: [],
          definition: definition.trim(),
          tags: [],
          level: 0,
          due: 0,
          reviews: 0,
          lapses: 0,
          added: Math.floor(Date.now() / 1000),
        });
        added++;
      }
      if (!added && !skipped) throw "Nothing to import.";
      return { added, skipped };
    },
    review_jargon_card: (args) => {
      const card = state.jargon.find((c) => c.id === args.id);
      if (!card) throw "That card is no longer in your deck.";
      card.reviews++;
      if (args.knew) {
        card.level = Math.min(card.level + 1, 6);
        card.due = Math.floor(Date.now() / 1000) + 86400 * [1, 3, 7, 14, 30, 60][card.level - 1];
      } else {
        card.level = 0;
        card.due = Math.floor(Date.now() / 1000);
      }
      return structuredClone(card);
    },
    listen_jargon_explanation: () => scenario.jargonHeard ?? "It's how much of the system breaks when one thing fails.",
    grade_jargon_explanation: () => scenario.jargonGrade ?? { score: 2, feedback: "Spot on: you named the spread of damage." },
    get_paste_edits: () => ({
      example_paste: "Deploy the staging build and run the tests, then ping the team.",
      edits: PASTE_EDITS.map((e) => ({ ...e, enabled: !state.pasteEditsOff.includes(e.id) })),
    }),
    set_paste_edit_enabled: (args) => {
      const id = args.id as string;
      state.pasteEditsOff = state.pasteEditsOff.filter((off) => off !== id);
      if (!args.enabled) state.pasteEditsOff.push(id);
      return null;
    },
    get_compare_settings: () => ({
      enabled: state.compareEnabled,
      superwhisper_trigger: state.compareTrigger,
      superwhisper_installed: true,
      superwhisper_shortcut: "⌥Space",
      flow_installed: true,
      runs: 2,
      folder: "/Users/you/Library/Application Support/com.devwhisper.app/comparisons",
    }),
    set_compare_enabled: setter("compareEnabled", "enabled"),
    set_compare_superwhisper_trigger: setter("compareTrigger", "trigger"),
    reveal_comparisons: () => null,
    get_ai_terms_enabled: () => state.aiTerms,
    set_ai_terms_enabled: setter("aiTerms", "enabled"),
    get_ai_terms: () => [
      { label: "Anthropic", names: ["Anthropic", "Claude", "Claude Code", "Claude Opus 5.5"] },
      { label: "OpenAI", names: ["OpenAI", "ChatGPT", "Codex", "GPT-6.2 Sol"] },
      { label: "Google", names: ["Gemini", "Gemini 4 Argon", "Nano Banana"] },
    ],
    get_project_status: () => structuredClone(state.projectStatus),
    get_snippets: () => state.snippets,
    set_snippets: setter("snippets", "snippets"),
    get_modes: () => state.modes,
    set_modes: (args) => {
      state.modes = args.modes as typeof state.modes;
      void emit("modes-changed", null);
      return null;
    },
    preview_mode_transform: (args) => {
      const rawText = String(args.text ?? "");
      const behavior = String(args.behavior ?? "plain");
      const llmRefinement = (args.llmRefinement ?? args.llm_refinement ?? "off") as
        | "off"
        | "global"
        | { model: string };
      const customInstructions = args.customInstructions ?? args.custom_instructions;
      const structureLongPrompts = Boolean(args.structureLongPrompts ?? args.structure_long_prompts);
      const trimmed = rawText.trim();
      const wordCount = trimmed ? trimmed.split(/\s+/).length : 0;
      const structured = structureLongPrompts && wordCount >= 80;
      const usedLlm = llmRefinement !== "off" || structured;
      const model =
        llmRefinement === "off"
          ? structured
            ? state.llmModel
            : null
          : llmRefinement === "global"
            ? state.llmModel
            : typeof llmRefinement === "object" && llmRefinement !== null && "model" in llmRefinement
              ? String(llmRefinement.model)
              : null;

      let cleaned = trimmed.replace(/\s+/g, " ");
      if (usedLlm) {
        cleaned = cleaned
          .replace(/\b(?:um+|uh+)\b[,\s]*/gi, " ")
          .replace(/\s+/g, " ")
          .trim();
      }

      const capitalize = (s: string) => (s ? s.charAt(0).toUpperCase() + s.slice(1) : s);

      let output = "";
      if (cleaned) {
        if (structured) {
          const sentences = cleaned
            .split(/(?<=[.!?])\s+/)
            .map((s) => s.trim())
            .filter(Boolean);
          const goal = capitalize(sentences[0] ?? cleaned);
          const context =
            sentences.length > 1
              ? capitalize(sentences.slice(1, Math.max(2, sentences.length - 1)).join(" "))
              : capitalize(cleaned);
          const constraints =
            typeof customInstructions === "string" && customInstructions.trim()
              ? customInstructions.trim()
              : "Keep changes focused and preserve existing behavior.";
          const doneWhen =
            sentences.length > 2
              ? capitalize(sentences[sentences.length - 1])
              : "Output is verified and ready to use.";
          output = `Goal:\n${goal}\n\nContext:\n${context}\n\nConstraints:\n${constraints}\n\nDone when:\n${doneWhen}`;
        } else if (behavior === "cli") {
          let cli = cleaned
            .replace(/\bdash dash\s+/gi, "--")
            .replace(/\bpipe\b/gi, "|")
            .replace(/\s+/g, " ")
            .trim();
          if (/^(git|npm|bun|cargo|docker|kubectl|rg|ls|cd|pnpm|yarn|python|pytest|make|ssh)\b/i.test(cli)) {
            cli = cli.replace(/^([a-z]+)/i, (m) => m.toLowerCase()).replace(/\.$/, "");
          } else {
            cli = capitalize(cli);
          }
          output = cli;
        } else {
          output = capitalize(cleaned);
          if (usedLlm && !/[.!?]$/.test(output)) {
            output = `${output}.`;
          }
        }
      }

      return {
        output,
        elapsed_ms: usedLlm ? 280 : 2,
        used_llm: usedLlm,
        model,
        structured,
      };
    },
    list_running_apps: () => [
      { bundle_id: "com.apple.Terminal", name: "Terminal", icon_data_uri: null, is_running: true },
      { bundle_id: "com.tinyspeck.slackmacgap", name: "Slack", icon_data_uri: null, is_running: true },
    ],
    // coding agents
    get_waiting_agents: () => state.agents,
    get_known_agents: () => state.agents,
    set_repo_config_trusted: (args) => {
      const repo = (state.projectStatus as { repo_file?: { trusted: boolean } } | null)?.repo_file;
      if (repo) repo.trusted = Boolean(args.trusted);
    },
    get_agent_hook_setups: () => {
      const path = "/Users/me/Library/Application Support/dev.mouthpiece/bin/mouthpiece-hook";
      const entry = [{ hooks: [{ type: "command", command: `'${path}'` }] }];
      return [
        {
          id: "claude",
          name: "Claude Code",
          file: "~/.claude/settings.json",
          how: "Merge this into the hooks you already have.",
          snippet: JSON.stringify({ hooks: { Notification: entry, Stop: entry, UserPromptSubmit: entry } }, null, 2),
        },
        {
          id: "codex",
          name: "Codex",
          file: "~/.codex/config.toml",
          how: "Add this line near the top, outside any [section].",
          snippet: `notify = ["${path}"]`,
        },
      ];
    },
    get_cli_info: () => ({
      command_path: "/Users/me/Library/Application Support/dev.mouthpiece/bin/mouthpiece",
      running: true,
    }),
    get_agent_addressing_enabled: () => state.agentAddressing,
    set_agent_addressing_enabled: (args) => {
      state.agentAddressing = Boolean(args.enabled);
    },
    show_agents_menu: () => null,
    dismiss_waiting_agent: (args) => {
      state.agents = state.agents.filter((a) => a.session_id !== args.sessionId);
      void emit("agents-changed", state.agents);
      return null;
    },
    focus_waiting_agent: () => "Terminal",
    get_agent_reply_shortcut: () => state.agentShortcut,
    get_agent_reply_shortcut_error: () => null,
    set_agent_reply_shortcut: (args) => {
      state.agentShortcut = args.newCfg as typeof state.agentShortcut;
      return state.agentShortcut;
    },
    get_agent_sound_enabled: () => state.agentSound,
    set_agent_sound_enabled: setter("agentSound", "enabled"),
    get_agent_hook_config: () => ({
      script_path: "/Users/me/Library/Application Support/dev.mouthpiece/bin/mouthpiece-hook",
      json: JSON.stringify(
        {
          hooks: Object.fromEntries(
            ["Notification", "Stop", "UserPromptSubmit"].map((event) => [
              event,
              [
                {
                  hooks: [
                    {
                      type: "command",
                      command: "'/Users/me/Library/Application Support/dev.mouthpiece/bin/mouthpiece-hook'",
                    },
                  ],
                },
              ],
            ]),
          ),
        },
        null,
        2,
      ),
    }),
    // models
    list_models: () => state.models,
    download_model: (args) => {
      const id = args.id as string;
      setTimeout(() => {
        state.models = state.models.map((m) => (m.id === id ? { ...m, downloaded: true } : m));
        void emit("model-download-complete", id);
      }, 50);
      return null;
    },
    set_active_model: (args) => {
      state.models = state.models.map((m) => ({ ...m, active: m.id === args.id }));
      return null;
    },
    // LLM
    list_llm_catalog: () => [
      { id: "gemma3:1b", label: "Gemma 3 (1B) — fastest", size_gb: 0.8, downloaded: false, last_latency_ms: null, source: "Ollama" },
      { id: "qwen3.5:4b", label: "qwen3.5:4b", size_gb: 0, downloaded: true, last_latency_ms: 820, source: "Ollama" },
      { id: "lmstudio::google/gemma-3-4b", label: "google/gemma-3-4b", size_gb: 0, downloaded: true, last_latency_ms: null, source: "LM Studio" },
    ],
    // .gguf files already on the Mac (local_llm.rs)
    find_local_model_files: () => state.modelFiles,
    choose_model_file: () => null,
    import_model_file: (args) => {
      const path = args.path as string;
      setTimeout(() => {
        void emit("llm-import-progress", { path, stage: "Copying into Ollama", percent: 40 });
        setTimeout(() => {
          state.modelFiles = state.modelFiles.map((f) => (f.path === path ? { ...f, in_ollama: true } : f));
          void emit("llm-import-complete", { path, model: "gemma-3-4b-it-q4_k_m" });
        }, 50);
      }, 50);
      return null;
    },
    get_llm_model: () => state.llmModel,
    get_llm_only_when_needed: () => state.llmOnlyWhenNeeded,
    set_llm_only_when_needed: setter("llmOnlyWhenNeeded", "enabled"),
    set_llm_model: setter("llmModel", "model"),
    pull_llm_model: () => null,
    // voice isolation
    get_voice_enrollment_status: () => ({ enrolled: false, enrolled_at_ms: null }),
    start_voice_enrollment: () => null,
    stop_voice_enrollment: () => null,
    // history, insights, logs
    list_history_entries: () => (historyLocked() ? Promise.reject("History is locked.") : state.history),
    search_history_entries: (args) =>
      historyLocked()
        ? Promise.reject("History is locked.")
        : state.history.filter((h) => h.text.toLowerCase().includes(String(args.query).toLowerCase())),
    // privacy (Touch ID always succeeds here)
    pause_dictation: () => {
      void emit("dictation-paused", null);
      return null;
    },
    resume_dictation: () => {
      void emit("dictation-resumed", null);
      return null;
    },
    delete_dictation: () => {
      void emit("dictation-discarded", "recording");
      return null;
    },
    cancel_paste_command: () => null,
    request_microphone_access: () => "authorized",
    open_microphone_settings: () => null,
    get_meeting_status: () => state.meetingStatus,
    start_meeting: () => {
      state.meetingStatus = { ...state.meetingStatus, recording: { id: "2026-10-26-174005", started_ms: Date.now(), limit_ms: 150 * 60_000 } };
      void emit("recording-started", "meeting");
      void emit("meeting-changed", state.meetingStatus);
      return null;
    },
    stop_meeting: () => {
      const id = state.meetingStatus.recording?.id;
      if (!id) return Promise.reject("Not recording a meeting");
      state.meetingStatus = {
        recording: null,
        processing: { id, step: "Finding who spoke", percent: null },
        queued: [...state.meetingStatus.queued, id],
      };
      void emit("meeting-stopped");
      void emit("meeting-changed", state.meetingStatus);
      return null;
    },
    list_meetings: () =>
      historyLocked()
        ? Promise.reject("History is locked.")
        : state.meetings.map(({ text: _, ...m }) => m),
    read_meeting: (args) => {
      if (historyLocked()) return Promise.reject("History is locked.");
      const m = state.meetings.find((x) => x.id === args.id);
      return m?.text ?? Promise.reject("That meeting has no transcript yet.");
    },
    copy_meeting: (args) => {
      if (historyLocked()) return Promise.reject("History is locked.");
      const m = state.meetings.find((x) => x.id === args.id);
      return m?.text ? null : Promise.reject("That meeting has no transcript yet.");
    },
    rename_meeting_title: (args) => {
      if (historyLocked()) return Promise.reject("History is locked.");
      const m = state.meetings.find((x) => x.id === args.id);
      if (!m) return Promise.reject("That meeting has no transcript yet.");
      m.title = String(args.title);
      if (m.text) {
        m.text = m.text.replace(/^# .*/m, `# ${m.title}`);
      }
      const { text: _, ...summary } = m;
      return summary;
    },
    rename_meeting_speaker: (args) => {
      if (historyLocked()) return Promise.reject("History is locked.");
      const m = state.meetings.find((x) => x.id === args.id);
      if (!m || !m.text) return Promise.reject("That meeting has no transcript yet.");
      const oldSpeaker = String(args.oldSpeaker);
      const newSpeaker = String(args.newSpeaker);
      m.text = m.text.split(`**${oldSpeaker}** · `).join(`**${newSpeaker}** · `);
      return m.text;
    },
    summarize_meeting: (args) => {
      if (historyLocked()) return Promise.reject("History is locked.");
      const m = state.meetings.find((x) => x.id === args.id);
      if (!m || !m.text) return Promise.reject("That meeting has no transcript yet.");
      const notes =
        "## Notes\n- **Summary**: Reviewed the launch timeline.\n- **Action items**: Ship the release.";
      if (!m.text.includes("## Notes")) {
        const firstTurnIdx = m.text.indexOf("\n\n**");
        if (firstTurnIdx >= 0) {
          m.text = `${m.text.slice(0, firstTurnIdx)}\n\n${notes}${m.text.slice(firstTurnIdx)}`;
        }
      }
      return m.text;
    },
    open_meeting: () => (historyLocked() ? Promise.reject("History is locked.") : null),
    delete_meeting: (args) => {
      if (historyLocked()) return Promise.reject("History is locked.");
      state.meetings = state.meetings.filter((x) => x.id !== args.id);
      return null;
    },
    transcribe_meeting: (args) => {
      if (historyLocked()) return Promise.reject("History is locked.");
      state.meetingStatus = { ...state.meetingStatus, queued: [...state.meetingStatus.queued, String(args.id)] };
      void emit("meeting-changed", state.meetingStatus);
      return null;
    },
    transcribe_audio_file: () => true,
    get_meeting_speakers: () => state.meetingSpeakers,
    set_meeting_speakers: (args) => {
      state.meetingSpeakers = Number(args.speakers);
      return null;
    },
    get_meeting_auto_detect: () => state.meetingAutoDetect,
    set_meeting_auto_detect: (args) => {
      state.meetingAutoDetect = Boolean(args.enabled);
      if (!state.meetingAutoDetect) {
        state.detectedMeeting = null;
        void emit("meeting-detect-cleared");
      }
      return null;
    },
    dismiss_meeting_prompt: () => {
      state.detectedMeeting = null;
      void emit("meeting-detect-cleared");
      return null;
    },
    get_detected_meeting: () => state.detectedMeeting,
    get_history_lock: () => lockStatus(),
    set_history_lock_enabled: (args) => {
      state.historyLockEnabled = Boolean(args.enabled);
      state.historyUnlocked = !state.historyLockEnabled;
      const status = lockStatus();
      void emit("history-lock-changed", status);
      return status;
    },
    unlock_history: () => {
      state.historyUnlocked = true;
      const status = lockStatus();
      void emit("history-lock-changed", status);
      return status;
    },
    lock_history: () => {
      state.historyUnlocked = false;
      const status = lockStatus();
      void emit("history-lock-changed", status);
      return status;
    },
    get_log_transcripts: () => state.logTranscripts,
    set_log_transcripts: setter("logTranscripts", "enabled"),
    // OCR + clipboard history/Pockets
    choose_ocr_image: () => {
      if (scenario.ocrError) throw scenario.ocrError;
      return { text: state.ocrText ?? "", source: "file", note: scenario.ocrNote ?? null };
    },
    read_clipboard_image: () => {
      if (scenario.ocrError) throw scenario.ocrError;
      return { text: state.ocrText ?? "", source: "clipboard", note: scenario.ocrNote ?? null };
    },
    copy_ocr_text: (args) => {
      if (!String(args.text ?? "")) throw "There is no recognized text to copy.";
      state.copiedText = String(args.text);
      return null;
    },
    cancel_ocr: () => null,
    get_ocr_settings: () => ({ ...state.ocr, shortcut: { ...state.ocr.shortcut } }),
    set_ocr_max_edge: (args) => {
      state.ocr.max_edge = Number(args.maxEdge);
      return null;
    },
    set_auto_ocr: (args) => {
      state.ocr.auto_ocr = Boolean(args.enabled);
      return null;
    },
    set_region_ocr_enabled: (args) => {
      state.ocr.region_enabled = Boolean(args.enabled);
      return null;
    },
    set_region_ocr_shortcut: (args) => {
      state.ocr.shortcut = args.newCfg as typeof state.ocr.shortcut;
      return state.ocr.shortcut;
    },
    capture_region_ocr: () => null,
    copy_text_command: (args) => {
      state.copiedText = String(args.text ?? "");
      return null;
    },
    get_clipboard_settings: () => {
      const status = scenario.clipboardStatus ?? (!state.clipboardEnabled
        ? "disabled"
        : state.clipboardAccess === "always_deny" ? "denied"
        : state.clipboardAccess === "always_allow" || state.clipboardAccess === "unsupported" ? "capturing"
        : "permission_needed");
      return {
        enabled: state.clipboardEnabled,
        retention_days: state.clipboardRetentionDays,
        shortcut: { ...state.pocketShortcut },
        shortcut_error: state.pocketShortcutError,
        access: state.clipboardAccess,
        status,
        entries: state.clips.length,
        pinned: state.clips.filter((clip) => clip.pinned).length,
        text_bytes: state.clips.reduce((sum, clip) => sum + (clip.text?.length ?? 0), 0),
      };
    },
    set_clipboard_history_enabled: (args) => {
      state.clipboardEnabled = Boolean(args.enabled);
      return null;
    },
    set_clipboard_retention_days: (args) => {
      state.clipboardRetentionDays = Number(args.days);
      return null;
    },
    request_clipboard_access: () => {
      const handled = handlers.get_clipboard_settings({});
      return handled;
    },
    open_clipboard_access_settings: () => null,
    list_clipboard_entries: (args) => {
      if (historyLocked()) throw "History is locked.";
      const query = String(args.query ?? "").trim().toLowerCase();
      const clips = state.clips
        .filter((clip) => !query || clip.preview.toLowerCase().includes(query) || clip.tags.join(" ").toLowerCase().includes(query) || (clip.source?.app_name.toLowerCase().includes(query) ?? false) || (clip.source?.bundle_id.toLowerCase().includes(query) ?? false))
        .sort((a, b) => b.created_ms - a.created_ms || a.id.localeCompare(b.id));
      return clips.map(({ text: _text, ...clip }) => ({ ...clip, source: clip.source ? { ...clip.source } : null, tags: [...clip.tags], kind: clip.tags[0], labels: clip.tags.slice(1), vault: clip.tags[0] === "Vault", ai: (clip as { ai?: string[] }).ai ?? [] }));
    },
    add_pocket_from_clipboard: () => {
      if (historyLocked()) throw "History is locked.";
      const existing = state.clips.find((clip) => clip.id === "clip-current");
      if (existing) {
        existing.pinned = true;
        return { status: "already_in_pocket", id: existing.id };
      }
      state.clips.unshift({
        id: "clip-current",
        created_ms: Date.now(),
        preview: "Current clipboard clip",
        source: { app_name: "Terminal", bundle_id: "com.apple.Terminal", declared: false },
        pinned: true,
        sensitive: false,
        tags: ["Text"],
        text: "Current clipboard clip",
      });
      void emit("clipboard-changed", null);
      return { status: "added", id: "clip-current" };
    },
    copy_clipboard_entry: (args) => {
      if (historyLocked()) throw "History is locked.";
      const clip = state.clips.find((entry) => entry.id === args.id);
      if (clip?.sensitive) throw "Sensitive content was not stored and cannot be copied.";
      if (!clip?.text) throw "That clip has no stored text.";
      state.copiedText = clip.text;
      return null;
    },
    set_clipboard_entry_pinned: (args) => {
      if (historyLocked()) throw "History is locked.";
      const clip = state.clips.find((entry) => entry.id === args.id);
      if (!clip) throw "That clip no longer exists.";
      if (clip.sensitive && args.pinned) throw "Sensitive content can't be pinned.";
      clip.pinned = Boolean(args.pinned);
      return null;
    },
    list_clipboard_tags: () => {
      if (historyLocked()) throw "History is locked.";
      return [...new Set(state.clips.flatMap((clip) => clip.tags.slice(1)))].sort();
    },
    tag_clipboard_entries: (args) => {
      if (historyLocked()) throw "History is locked.";
      const tag = args.add ? String(args.tag).trim().replace(/^#/, "").toLowerCase() : String(args.tag);
      for (const clip of state.clips.filter((c) => (args.ids as string[]).includes(c.id))) {
        const rest = clip.tags.slice(1).filter((t) => t !== tag);
        clip.tags = [clip.tags[0], ...(args.add ? [...rest, tag] : rest)];
      }
      void emit("clipboard-changed", null);
      return null;
    },
    get_clipboard_text: (args) => {
      if (historyLocked()) throw "History is locked.";
      const text = state.clips.find((c) => c.id === args.id)?.text;
      if (!text) throw "Sensitive content was not stored and can't be used.";
      // Only one transform is faked; the real ones are covered in Rust.
      return args.transform === "flatten" ? text.split(/\s+/).join(" ") : text;
    },
    use_clipboard_entry: () => {
      if (historyLocked()) throw "History is locked.";
      return null;
    },
    set_compress_images: (args) => {
      state.popup.compress_images = Boolean(args.enabled);
      return null;
    },
    set_keep_images: (args) => {
      state.popup.keep_images = Boolean(args.enabled);
      return null;
    },
    get_clipboard_image: () => {
      if (historyLocked()) throw "History is locked.";
      return "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhWQNWwAAAABJRU5ErkJggg==";
    },
    ocr_clipboard_entry: () => {
      if (historyLocked()) throw "History is locked.";
      return "recognized text";
    },
    quick_look_clipboard_entry: () => null,
    get_vault_status: () => ({ unlocked: state.vaultUnlocked }),
    unlock_vault: () => {
      state.vaultUnlocked = true;
      void emit("vault-changed", { unlocked: true });
      return { unlocked: true };
    },
    lock_vault: () => {
      state.vaultUnlocked = false;
      void emit("vault-changed", { unlocked: false });
      return null;
    },
    save_clipboard_to_vault: () => null,
    list_pockets: () => {
      if (historyLocked()) throw "History is locked.";
      // The first Pocket mirrors the clips' pinned flag, as in Rust.
      return [
        { id: 1, name: "Pocket", delimiter: state.delimiter, active: state.activePocket === 1, items: state.clips.filter((c) => c.pinned).map((c) => c.id) },
        ...state.pockets.map((p) => ({ ...p, active: state.activePocket === p.id, items: [...p.items] })),
      ];
    },
    create_pocket: (args) => {
      const id = state.pockets.length + 2;
      state.pockets.push({ id, name: String(args.name), delimiter: "\n\n", items: [] });
      state.activePocket = id;
      state.pockets[state.pockets.length - 1].items = (args.ids as string[] | undefined) ?? [];
      return null;
    },
    add_pocket_items: (args) => {
      const ids = args.ids as string[];
      const pocket = state.pockets.find((p) => p.id === args.pocket);
      if (pocket) pocket.items = [...new Set([...pocket.items, ...ids])];
      else for (const clip of state.clips) if (ids.includes(clip.id)) clip.pinned = true;
      return null;
    },
    delete_pocket: (args) => {
      state.pockets = state.pockets.filter((p) => p.id !== args.pocket);
      state.activePocket = 1;
      return null;
    },
    set_active_pocket: (args) => {
      state.activePocket = Number(args.pocket);
      return null;
    },
    set_pocket_delimiter: (args) => {
      state.delimiter = String(args.delimiter);
      return null;
    },
    set_pocket_item: (args) => {
      const clip = state.clips.find((c) => c.id === args.id);
      if (!clip) throw "That clip no longer exists.";
      const pocket = state.pockets.find((p) => p.id === args.pocket);
      if (!pocket) clip.pinned = Boolean(args.member);
      else pocket.items = [...pocket.items.filter((i) => i !== clip.id), ...(args.member ? [clip.id] : [])];
      return null;
    },
    use_pocket_combined: () => null,
    start_pocket_sequence: () => {
      void emit("sequence-changed", { remaining: 2 });
      return null;
    },
    get_sequence: () => ({ remaining: 0 }),
    stop_sequence: () => {
      void emit("sequence-changed", { remaining: 0 });
      return null;
    },
    drag_clipboard_entry: () => null,
    get_toast: () => ({ id: "clip-code", message: "Added to Pocket", suggestions: ["dev", "sql"] }),
    hover_toast: () => null,
    hide_toast: () => null,
    set_ai_tagging: (args) => {
      state.popup.ai_tagging = Boolean(args.enabled);
      return null;
    },
    set_agent_clipboard: (args) => {
      state.popup.agent_clipboard = Boolean(args.enabled);
      return null;
    },
    copy_context_bundle: (args) => (args.ids as string[]).length,
    voice_clip_command: () => "Tagged #dev",
    stop_voice_command: () => null,
    show_popup: () => null,
    hide_popup: () => null,
    get_popup_settings: () => ({ ...state.popup, shortcut: { ...state.popup.shortcut } }),
    set_popup_enabled: (args) => {
      state.popup.enabled = Boolean(args.enabled);
      return null;
    },
    set_popup_shortcut: (args) => {
      state.popup.shortcut = args.newCfg as typeof state.popup.shortcut;
      return state.popup.shortcut;
    },
    delete_clipboard_entry: (args) => {
      if (historyLocked()) throw "History is locked.";
      const before = state.clips.length;
      state.clips = state.clips.filter((clip) => clip.id !== args.id);
      if (state.clips.length === before) throw "That clip no longer exists.";
      return null;
    },
    clear_clipboard_entries: () => {
      if (historyLocked()) throw "History is locked.";
      state.clips = [];
      void emit("clipboard-changed", null);
      return null;
    },
    copy_clipboard_entries: (args) => {
      if (historyLocked()) throw "History is locked.";
      const ids = (args.ids as string[]) ?? [];
      const selected = ids
        .map((id) => state.clips.find((clip) => clip.id === id))
        .filter((clip): clip is NonNullable<typeof clip> => Boolean(clip?.text));
      if (selected.length !== ids.length) throw "A selected clip no longer exists. Refresh and try again.";
      state.combinedIds = ids;
      selected.sort((a, b) => a.created_ms - b.created_ms);
      state.copiedText = selected.map((clip) => clip.text).join("\n\n");
      return null;
    },
    get_pocket_shortcut: () => ({ ...state.pocketShortcut }),
    set_pocket_shortcut: (args) => {
      if (scenario.pocketShortcutError) throw scenario.pocketShortcutError;
      const next = args.newCfg as typeof state.pocketShortcut;
      const clashesWithPushToTalk =
        next.meta && !next.ctrl && !next.alt && next.shift && next.code === "Space";
      const clashesWithPasteAsIs =
        next.meta && !next.ctrl && next.alt && next.shift && next.code === "Space";
      if (clashesWithPushToTalk || clashesWithPasteAsIs) {
        throw "That clashes with push-to-talk or paste-as-is.";
      }
      state.pocketShortcut = next;
      state.pocketShortcutError = null;
      return { ...state.pocketShortcut };
    },
    reprocess_history_text: (args) => String(args.text),
    update_history_entry_text: (args) => {
      state.history = state.history.map((h) => (h.timestamp_ms === args.timestampMs ? { ...h, text: String(args.text) } : h));
      return null;
    },
    use_original_history_text: (args) => {
      state.history = state.history.map((h) => {
        if (h.timestamp_ms !== args.timestampMs || !h.original_text) return h;
        const { original_text, ...rest } = h;
        return { ...rest, text: original_text };
      });
      return null;
    },
    // learning from corrections
    get_learn_corrections: () => state.learnCorrections,
    set_learn_corrections: setter("learnCorrections", "enabled"),
    get_correction_suggestions: () => state.corrections,
    accept_correction_suggestion: (args) => {
      const hit = state.corrections.find((c) => c.from === args.from && c.to === args.to);
      state.corrections = state.corrections.filter((c) => c !== hit);
      if (!state.vocabulary.includes(String(args.to))) {
        state.vocabulary = [...state.vocabulary, String(args.to)];
        state.vocabularyOrigins[String(args.to)] = { source: "learned", added_ms: Date.now() };
      }
      if (hit?.source === "edit") state.replacements = [...state.replacements, { from: String(args.from), to: String(args.to) }];
      return null;
    },
    dismiss_correction_suggestion: (args) => {
      state.corrections = state.corrections.filter((c) => !(c.from === args.from && c.to === args.to));
      return null;
    },
    get_replacements: () => state.replacements,
    set_replacements: setter("replacements", "replacements"),
    delete_history_entry: (args) => {
      state.history = state.history.filter((h) => h.timestamp_ms !== args.timestampMs);
      return null;
    },
    clear_history: () => {
      state.history = [];
      return null;
    },
    get_insights: () => state.insights,
    get_logs: () => state.logs,
    clear_logs: () => {
      state.logs = [];
      return null;
    },
    // plugins
    "plugin:app|version": () => "0.1.2",
    "plugin:updater|check": () => null,
    "plugin:window|start_dragging": () => null,
    "plugin:opener|open_url": () => null,
  };

  mockIPC(
    (cmd, args) => {
      const payload = args as Record<string, Json> | undefined;
      calls.push({ cmd, args: payload });
      const failure = scenario.failing?.[cmd];
      if (failure) return Promise.reject(failure);
      const handler = handlers[cmd];
      if (!handler) {
        console.warn(`[mock backend] unhandled command ${cmd}`, args);
        return null;
      }
      return handler(payload ?? {});
    },
    { shouldMockEvents: true },
  );

  // Note each subscription: the page subscribes in effects after its first
  // render, and an event a test plays before then would be lost.
  const listening = new Set<string>();
  const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke: (...a: unknown[]) => unknown } })
    .__TAURI_INTERNALS__;
  const invokeEvent = internals.invoke;
  internals.invoke = (cmd, args, options) => {
    if (cmd === "plugin:event|listen") listening.add((args as { event: string }).event);
    return invokeEvent(cmd, args, options);
  };

  window.__dw = { emit: (event, payload) => emit(event, payload), calls, state, listening };
}
