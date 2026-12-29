import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { notifyError } from "../../ui/toast";
import { shortcutLabel, type ShortcutConfig } from "../../shortcut";
import { IGNORED_KEYS } from "./dictation";
import { LockedHistory, useHistoryLock } from "./privacy";

type OcrResult = { text: string; source: string; note: string | null };
type OcrSettings = {
  max_edge: number;
  auto_ocr: boolean;
  region_enabled: boolean;
  shortcut: ShortcutConfig;
  shortcut_error: string | null;
};
type CaptureStatus = "disabled" | "capturing" | "permission_needed" | "denied" | "paused_compare" | "storage_error";
type AccessBehavior = "unsupported" | "default" | "ask" | "always_allow" | "always_deny";
type ClipboardSettings = {
  enabled: boolean;
  retention_days: number;
  shortcut: ShortcutConfig;
  shortcut_error: string | null;
  access: AccessBehavior;
  status: CaptureStatus;
  entries: number;
  pinned: number;
  text_bytes: number;
};
function OcrOptions() {
  const [settings, setSettings] = useState<OcrSettings | null>(null);
  const [edge, setEdge] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(() => {
    invoke<OcrSettings>("get_ocr_settings")
      .then(setSettings)
      .catch((err) => notifyError("get_ocr_settings", err));
  }, []);
  useEffect(refresh, [refresh]);

  function change(command: string, args: Record<string, unknown>) {
    setError(null);
    invoke(command, args)
      .catch((err) => setError(String(err)))
      .finally(refresh);
  }

  if (!settings) return null;
  const shownEdge = edge ?? settings.max_edge;
  const saveEdge = () => {
    if (edge !== null) change("set_ocr_max_edge", { maxEdge: edge });
    setEdge(null);
  };

  return (
    <div className="mt-4 space-y-3 border-t border-base-content/10 pt-3 text-xs">
      <label className="flex flex-wrap items-center gap-2">
        <span className="opacity-60">Shrink images larger than {shownEdge}px before reading</span>
        <input
          type="range"
          className="range range-xs w-40"
          min={1440}
          max={3840}
          step={160}
          value={shownEdge}
          onChange={(event) => setEdge(Number(event.target.value))}
          onPointerUp={saveEdge}
          onKeyUp={saveEdge}
          aria-label="Shrink images larger than"
        />
      </label>
      <label className="flex items-center gap-2">
        <input
          type="checkbox"
          className="toggle toggle-xs"
          checked={settings.auto_ocr}
          onChange={(event) => change("set_auto_ocr", { enabled: event.target.checked })}
        />
        Read copied images and screenshots into clipboard history
      </label>
      <p className="opacity-50">Needs clipboard history on. Only the text is kept, never the image.</p>
      <label className="flex items-center gap-2">
        <input
          type="checkbox"
          className="toggle toggle-xs"
          checked={settings.region_enabled}
          onChange={(event) => change("set_region_ocr_enabled", { enabled: event.target.checked })}
        />
        Region OCR shortcut: drag over any part of the screen to copy its text
      </label>
      <ShortcutRecorder
        label="Region OCR shortcut"
        shortcut={settings.shortcut}
        command="set_region_ocr_shortcut"
        hint="While on, the app in front no longer receives this combination."
        error={settings.shortcut_error}
        onChange={refresh}
      />
      <button className="btn btn-sm" onClick={() => change("capture_region_ocr", {})}>
        Capture a region now
      </button>
      {error && <p className="text-error" role="alert">{error}</p>}
    </div>
  );
}

function OcrSection() {
  const [result, setResult] = useState<OcrResult | null>(null);
  const [busy, setBusy] = useState<"file" | "clipboard" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const request = useRef(0);

  useEffect(() => () => {
    request.current += 1;
    invoke("cancel_ocr").catch(() => {});
  }, []);

  // OCR text can come from anything on screen: clear it when the window is
  // hidden or the History lock closes, like the Pocket list below.
  useEffect(() => {
    const clear = () => {
      request.current += 1;
      setResult(null);
      setError(null);
      setCopied(false);
    };
    const onVisibility = () => {
      if (document.hidden) clear();
    };
    document.addEventListener("visibilitychange", onVisibility);
    const unlisten = listen("history-lock-changed", clear);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      unlisten.then((stop) => stop());
    };
  }, []);

  async function recognize(kind: "file" | "clipboard") {
    const sequence = ++request.current;
    setBusy(kind);
    setError(null);
    setCopied(false);
    try {
      const command = kind === "file" ? "choose_ocr_image" : "read_clipboard_image";
      const next = await invoke<OcrResult | null>(command);
      if (sequence !== request.current) return;
      setResult(next);
      if (!next) setError(null);
    } catch (err) {
      if (sequence === request.current) {
        setResult(null);
        setError(String(err));
      }
    } finally {
      if (sequence === request.current) setBusy(null);
    }
  }

  async function copy() {
    if (!result?.text) return;
    try {
      await invoke("copy_ocr_text", { text: result.text });
      setCopied(true);
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  }

  return (
    <div className="mb-4 rounded-lg border border-base-content/10 bg-base-100 p-4" data-testid="ocr-section">
      <h3 className="mb-1 text-xs font-semibold uppercase tracking-wide opacity-60">Read text from an image</h3>
      <p className="mb-3 text-xs opacity-60">
        Apple Vision reads text on this Mac. Images aren't saved. Line order is best effort, especially for
        columns and code layouts.
      </p>
      <div className="flex flex-wrap gap-2">
        <button className="btn btn-primary btn-sm" onClick={() => recognize("file")}>
          {busy === "file" ? <span className="loading loading-spinner loading-xs" /> : "Choose image…"}
        </button>
        <button className="btn btn-sm" onClick={() => recognize("clipboard")}>
          {busy === "clipboard" ? <span className="loading loading-spinner loading-xs" /> : "Read clipboard image"}
        </button>
      </div>
      {busy && <p className="mt-2 text-xs opacity-60">Reading image… starting another request cancels this one.</p>}
      {error && <p className="mt-3 rounded-md bg-error/10 px-3 py-2 text-xs text-error" role="alert">{error}</p>}
      {result && (
        <div className="mt-3 rounded-md bg-base-200 p-3" data-testid="ocr-result">
          <div className="mb-2 flex items-center justify-between gap-2 text-xs">
            <span className="opacity-60">{result.source}</span>
            <button className="btn btn-ghost btn-xs" disabled={!result.text} onClick={copy}>
              {copied ? "Copied" : "Copy text"}
            </button>
          </div>
          {result.note && <p className="mb-2 text-xs opacity-60">{result.note}</p>}
          {result.text ? (
            <pre className="max-h-64 overflow-auto whitespace-pre-wrap font-mono text-xs">{result.text}</pre>
          ) : (
            <p className="text-xs opacity-60">No text found in this image. The clipboard was left unchanged.</p>
          )}
        </div>
      )}
      <PopupOptions />
      <OcrOptions />
    </div>
  );
}

function PopupOptions() {
  const [settings, setSettings] = useState<{ enabled: boolean; keep_images: boolean; compress_images: boolean; ai_tagging: boolean; agent_clipboard: boolean; shortcut: ShortcutConfig; shortcut_error: string | null } | null>(null);
  const refresh = useCallback(() => {
    invoke<NonNullable<typeof settings>>("get_popup_settings")
      .then(setSettings)
      .catch((err) => notifyError("get_popup_settings", err));
  }, []);
  useEffect(refresh, [refresh]);
  if (!settings) return null;

  return (
    <div className="mt-4 space-y-3 border-t border-base-content/10 pt-3 text-xs">
      <label className="flex items-center gap-2">
        <input
          type="checkbox"
          className="checkbox checkbox-xs"
          checked={settings.enabled}
          onChange={(event) =>
            invoke("set_popup_enabled", { enabled: event.target.checked })
              .catch((err) => notifyError("set_popup_enabled", err))
              .finally(refresh)
          }
        />
        <span>Floating clipboard popup: search, tag and paste without leaving your app</span>
      </label>
      {settings.enabled && (
        <ShortcutRecorder
          label="Popup shortcut"
          shortcut={settings.shortcut}
          command="set_popup_shortcut"
          hint="Opens and closes the popup."
          error={settings.shortcut_error}
          onChange={refresh}
        />
      )}
      <label className="flex items-center gap-2">
        <input
          type="checkbox"
          className="checkbox checkbox-xs"
          checked={settings.keep_images}
          onChange={(event) =>
            invoke("set_keep_images", { enabled: event.target.checked })
              .catch((err) => notifyError("set_keep_images", err))
              .finally(refresh)
          }
        />
        <span>Keep copied images in history. They're stored unencrypted and not checked for passwords.</span>
      </label>
      {([
        ["compress_images", "set_compress_images", "Shrink copied screenshots and images before you paste them. Needs Clipboard history. The full-size copy is not kept."],
        ["ai_tagging", "set_ai_tagging", "Suggest tags for new clips with your local model. Likely passwords and Vault clips are never sent."],
        ["agent_clipboard", "set_agent_clipboard", "Let coding agents read your active Pocket or search clips. Vault clips are never included."],
      ] as const).map(([key, command, label]) => (
        <label key={key} className="flex items-center gap-2">
          <input
            type="checkbox"
            className="checkbox checkbox-xs"
            checked={settings[key]}
            onChange={(event) =>
              invoke(command, { enabled: event.target.checked })
                .catch((err) => notifyError(command, err))
                .finally(refresh)
            }
          />
          <span>{label}</span>
        </label>
      ))}
      <button className="btn btn-xs" onClick={() => invoke("show_popup").catch((err) => notifyError("show_popup", err))}>
        Open popup
      </button>
      <p className="opacity-60">macOS 15 and later can include the popup in screen shares and recordings.</p>
    </div>
  );
}

function ShortcutRecorder({
  label,
  shortcut,
  command,
  hint,
  error: saved,
  onChange,
}: {
  label: string;
  shortcut: ShortcutConfig;
  command: string;
  hint: string;
  error: string | null;
  onChange: () => void;
}) {
  const [listening, setListening] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!listening) return;
    function onKeyDown(event: KeyboardEvent) {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape") {
        setListening(false);
        return;
      }
      if (IGNORED_KEYS.has(event.key)) return;
      const next: ShortcutConfig = {
        meta: event.metaKey,
        ctrl: event.ctrlKey,
        alt: event.altKey,
        shift: event.shiftKey,
        code: event.code,
      };
      setListening(false);
      setError(null);
      invoke<ShortcutConfig>(command, { newCfg: next })
        .then(() => onChange())
        .catch((err) => setError(String(err)));
    }
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [command, listening, onChange]);

  return (
    <div className="mt-3 flex flex-wrap items-center gap-2 text-xs">
      <span className="opacity-60">{label}</span>
      <button className={`btn btn-xs ${listening ? "btn-primary" : ""}`} onClick={() => setListening(true)}>
        {listening ? "Press a combo… (Esc to cancel)" : shortcutLabel(shortcut)}
      </button>
      <span className="opacity-50">{hint}</span>
      {(error || saved) && (
        <span className="w-full text-error">{error || saved}</span>
      )}
    </div>
  );
}

function statusLabel(status: CaptureStatus): string {
  switch (status) {
    case "capturing": return "Capturing";
    case "permission_needed": return "Permission needed";
    case "denied": return "Capture denied";
    case "paused_compare": return "Paused for Compare mode";
    case "storage_error": return "Storage needs attention";
    default: return "Off";
  }
}

function PocketManager() {
  const lock = useHistoryLock();
  const [settings, setSettings] = useState<ClipboardSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const locked = lock.status?.locked ?? false;

  const refreshSettings = useCallback(() => {
    return invoke<ClipboardSettings>("get_clipboard_settings")
      .then(setSettings)
      .catch((err) => notifyError("get_clipboard_settings", err));
  }, []);

  useEffect(() => {
    refreshSettings();
    const unlisten = listen("clipboard-changed", () => {
      refreshSettings();
    });
    return () => {
      unlisten.then((stop) => stop());
    };
  }, [refreshSettings]);

  function run(action: () => Promise<void>) {
    setError(null);
    setNotice(null);
    action().catch((err) => setError(String(err)));
  }

  return (
    <div className="mb-4 rounded-lg border border-base-content/10 bg-base-100 p-4" data-testid="pocket-manager">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h3 className="mb-1 text-xs font-semibold uppercase tracking-wide opacity-60">Clipboard history & Pocket</h3>
          <p className="text-xs opacity-60">
            Text only, off by default, and never a lossless record. Likely passwords/tokens are dropped; only a
            “not stored” marker remains. Disabling pauses capture without deleting saved clips.
          </p>
        </div>
        <span className={`badge badge-sm ${settings?.status === "capturing" ? "badge-success" : "badge-ghost"}`}>
          {settings ? statusLabel(settings.status) : "…"}
        </span>
      </div>

      {settings && lock.status && !lock.status.locked && (
        <>
          <label className="mt-3 flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              className="toggle toggle-sm"
              checked={settings.enabled}
              onChange={(event) => run(async () => {
                await invoke("set_clipboard_history_enabled", { enabled: event.target.checked });
                await refreshSettings();
              })}
              data-testid="clipboard-history-toggle"
            />
            Keep clipboard history
          </label>
          {(settings.status === "permission_needed" || settings.status === "denied") && (
            <div className="mt-3 rounded-md bg-warning/10 p-3 text-xs" data-testid="clipboard-permission">
              <p>
                {settings.status === "denied"
                  ? "macOS is denying programmatic clipboard reads. Explicit OCR/Add actions may still work when macOS considers them user-originated."
                  : "Automatic capture needs Always Allow on modern macOS. Check access once, then choose Always Allow for Mouthpiece."}
              </p>
              <div className="mt-2 flex flex-wrap gap-2">
                <button className="btn btn-xs" onClick={() => run(async () => {
                  setSettings(await invoke<ClipboardSettings>("request_clipboard_access"));
                })}>Check access</button>
                <button className="btn btn-xs" onClick={() => invoke("open_clipboard_access_settings").catch((err) => setError(String(err)))}>
                  Open Paste from Other Apps
                </button>
              </div>
            </div>
          )}
          <div className="mt-3 flex flex-wrap items-center gap-3 text-xs">
            <label className="flex items-center gap-2">
              <span className="opacity-60">Keep ordinary clips for</span>
              <select
                className="select select-bordered select-xs"
                value={settings.retention_days}
                onChange={(event) => run(async () => {
                  await invoke("set_clipboard_retention_days", { days: Number(event.target.value) });
                  await refreshSettings();
                })}
              >
                {[1, 7, 30, 90].map((days) => <option key={days} value={days}>{days} days</option>)}
              </select>
            </label>
            <span className="opacity-60" data-testid="clipboard-storage-counts">
              {settings.entries} clips · {settings.pinned}/25 pinned · {(settings.text_bytes / 1024).toFixed(0)} KiB
            </span>
          </div>
          <ShortcutRecorder
            label="Add to Pocket shortcut"
            shortcut={settings.shortcut}
            command="set_pocket_shortcut"
            hint="Customizable; avoid shortcuts used by the app in front."
            error={settings.shortcut_error}
            onChange={refreshSettings}
          />
          <p className="mt-2 text-xs opacity-50">
            Pinned items are kept until deleted (25 maximum). Clear all can't retract the system clipboard, other
            managers, backups, or APFS snapshots.
          </p>
        </>
      )}

      {lock.status === null ? (
        <span className="loading loading-spinner loading-xs mt-4" />
      ) : locked ? (
        <div className="mt-4"><LockedHistory lock={lock} subject="your clipboard history" /></div>
      ) : (
        <>
          <div className="mt-4 flex flex-wrap items-center gap-2">
            <span className="text-xs opacity-60">Browse, search, tag and paste clips in the popup. Clear all keeps Vault clips.</span>
            <div className="ml-auto flex gap-2">
              {confirmClear ? (
                <>
                  <button className="btn btn-error btn-sm" onClick={() => run(async () => {
                    await invoke("clear_clipboard_entries");
                    setConfirmClear(false);
                    setNotice("Clipboard history cleared");
                    await refreshSettings();
                  })}>Confirm clear all</button>
                  <button className="btn btn-ghost btn-sm" onClick={() => setConfirmClear(false)}>Cancel</button>
                </>
              ) : (
                <button className="btn btn-ghost btn-sm" disabled={!settings?.entries && settings?.status !== "storage_error"} onClick={() => setConfirmClear(true)}>Clear all</button>
              )}
            </div>
          </div>
          {error && <p className="mt-3 rounded-md bg-error/10 px-3 py-2 text-xs text-error" role="alert">{error}</p>}
          {notice && <p className="mt-3 rounded-md bg-success/10 px-3 py-2 text-xs text-success">{notice}</p>}
        </>
      )}
    </div>
  );
}

export function ClipboardSection() {
  return (
    <>
      <OcrSection />
      <PocketManager />
      <PasteEditsSection />
    </>
  );
}

type PasteEdit = {
  id: string;
  name: string;
  say: string;
  result: string;
  description: string;
  enabled: boolean;
};

type PasteEditsSettings = {
  example_paste: string;
  edits: PasteEdit[];
};

/// Settings → Clipboard: the catalogue of last-paste edits ("fix paste,
/// …", see `paste_edit.rs`), each with an example and a switch.
export function PasteEditsSection() {
  const [settings, setSettings] = useState<PasteEditsSettings | null>(null);

  useEffect(() => {
    invoke<PasteEditsSettings>("get_paste_edits")
      .then(setSettings)
      .catch((err) => notifyError("get_paste_edits", err));
  }, []);

  function toggle(id: string, enabled: boolean) {
    const set = (on: boolean) =>
      setSettings((s) => s && { ...s, edits: s.edits.map((e) => (e.id === id ? { ...e, enabled: on } : e)) });
    set(enabled);
    invoke("set_paste_edit_enabled", { id, enabled }).catch((err) => {
      set(!enabled);
      notifyError("set_paste_edit_enabled", err);
    });
  }

  if (!settings) return null;
  return (
    <div className="rounded-lg border border-base-content/10 bg-base-100 p-4" data-testid="paste-edits">
      <h3 className="mb-1 text-xs font-semibold uppercase tracking-wide opacity-60">Edit the last paste</h3>
      <p className="mb-3 text-xs opacity-60">
        Right after a dictation pastes, start a new one with “fix paste” and say the edit. It works in the app the
        paste went to, for 30 seconds in editors and 15 in terminals (single-line pastes that weren't sent). Edits
        chain, and “scratch that” takes back the latest version. Words are matched ignoring case and punctuation.
      </p>
      <div className="mb-3 rounded-md bg-base-200 px-3 py-2 text-xs">
        <span className="opacity-50">Every example edits: </span>
        <span className="opacity-80">{settings.example_paste}</span>
      </div>
      <ul className="flex flex-col gap-2" aria-label="Paste edits">
        {settings.edits.map((e) => (
          <li key={e.id} className="rounded-md bg-base-200 px-3 py-2 text-xs">
            <label className="flex items-center gap-2 font-medium">
              <input
                type="checkbox"
                className="toggle toggle-xs"
                checked={e.enabled}
                onChange={(ev) => toggle(e.id, ev.target.checked)}
              />
              {e.name}
            </label>
            <div className={`mt-1.5 flex flex-col gap-0.5 ${e.enabled ? "" : "opacity-40"}`}>
              <p>
                <span className="opacity-50">Say </span>
                <span className="font-medium opacity-90">“{e.say}”</span>
              </p>
              <p className="flex gap-1">
                <span className="shrink-0 opacity-50">Get</span>
                <code className="whitespace-pre-wrap text-[11px] opacity-90">{e.result}</code>
              </p>
              <p className="opacity-60">{e.description}</p>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}
