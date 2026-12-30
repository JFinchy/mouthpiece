import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { notifyError } from "../../ui/toast";
import type { PrompterData, PrompterSettings } from "../../prompter";

// The script and the checklist stay in this window's storage, so they're
// there next time.
const DRAFT_KEYS = { script: "prompter-script", list: "prompter-list" };

export function PrompterSection() {
  const [drafts, setDrafts] = useState(() => ({
    script: localStorage.getItem(DRAFT_KEYS.script) ?? "",
    list: localStorage.getItem(DRAFT_KEYS.list) ?? "",
  }));
  const [model, setModel] = useState("");
  const [settings, setSettings] = useState<PrompterSettings | null>(null);
  const [enrolled, setEnrolled] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const saving = useRef<number | undefined>(undefined);

  useEffect(() => {
    invoke<PrompterData>("get_prompter")
      .then((data) => {
        setSettings(data.settings);
        setEnrolled(data.voice_enrolled);
      })
      .catch((err) => notifyError("get_prompter", err));
    invoke<string>("get_llm_model")
      .then(setModel)
      .catch((err) => notifyError("get_llm_model", err));
  }, []);

  const listing = settings?.mode === "checklist";
  const kind = listing ? "list" : "script";
  const text = drafts[kind];

  function write(next: string) {
    setDrafts((now) => ({ ...now, [kind]: next }));
    setError(null);
    localStorage.setItem(DRAFT_KEYS[kind], next);
  }

  function save(next: PrompterSettings) {
    saving.current = undefined;
    return invoke("set_prompter_settings", { settings: next }).catch((err) =>
      notifyError("set_prompter_settings", err),
    );
  }

  function change(patch: Partial<PrompterSettings>) {
    if (!settings) return;
    const next = { ...settings, ...patch };
    setSettings(next);
    // A dragged slider changes on every step; only where it rests is saved,
    // so saves can't overtake each other.
    window.clearTimeout(saving.current);
    saving.current = window.setTimeout(() => void save(next), 150);
  }

  async function show() {
    if (!settings) return;
    setError(null);
    // The mode decides how the text is read, so it has to be saved first.
    if (saving.current !== undefined) {
      window.clearTimeout(saving.current);
      await save(settings);
    }
    invoke("prompter_load", { text }).catch((err) => setError(String(err)));
  }

  if (!settings) return <span className="loading loading-spinner loading-xs" />;

  return (
    <div className="mb-4 space-y-3">
      <p className="text-xs opacity-60">
        {listing
          ? "List the points you want to cover; each is struck through once you've covered it. Click one to tick or untick it yourself. "
          : "Read a script while looking at the camera. "}
        It opens under the notch and waits for you to press Start. Dictation still works while it's open, and never
        counts.
      </p>
      <textarea
        aria-label={listing ? "Checklist" : "Script"}
        className="textarea textarea-sm h-44 w-full"
        placeholder={
          listing
            ? "One point per line.\nPricing [cost, per month]\nWords in [square brackets] help a point be recognised."
            : "Paste or type your script. Markdown is fine.\n[square brackets] are cues you don't read; a line with --- starts a new page."
        }
        value={text}
        onChange={(e) => write(e.target.value)}
      />
      <div className="flex flex-wrap items-center gap-2">
        <button className="btn btn-sm btn-primary" onClick={show} disabled={!text.trim()}>
          Show prompter
        </button>
        <label className="btn btn-sm">
          Open file…
          <input
            type="file"
            aria-label={listing ? "Open checklist file" : "Open script file"}
            accept=".md,.markdown,.txt,text/plain,text/markdown"
            className="sr-only"
            onChange={(e) => {
              const file = e.target.files?.[0];
              if (file) file.text().then(write).catch((err) => setError(String(err)));
              e.target.value = "";
            }}
          />
        </label>
      </div>
      {error && (
        <p role="alert" className="text-xs text-error">
          {error}
        </p>
      )}

      <div className="grid grid-cols-[auto_1fr] items-center gap-x-3 gap-y-2 text-xs">
        <label htmlFor="prompter-mode">Mode</label>
        <select
          id="prompter-mode"
          className="select select-sm"
          value={settings.mode}
          onChange={(e) => change({ mode: e.target.value as PrompterSettings["mode"] })}
        >
          <option value="follow">Follow my words</option>
          <option value="voice">Scroll while I talk</option>
          <option value="steady">Fixed speed (no microphone)</option>
          <option value="checklist">Checklist: tick off what I cover</option>
        </select>
        <label htmlFor="prompter-placement">Window</label>
        <select
          id="prompter-placement"
          className="select select-sm"
          value={settings.placement}
          onChange={(e) => change({ placement: e.target.value as PrompterSettings["placement"] })}
        >
          <option value="notch">Under the camera</option>
          <option value="floating">Floating</option>
          <option value="fullscreen">Full screen</option>
        </select>
        {(settings.mode === "voice" || settings.mode === "steady") && (
          <>
            <label htmlFor="prompter-speed">Speed</label>
            <span className="flex items-center gap-2">
              <input
                id="prompter-speed"
                type="range"
                className="range range-xs flex-1"
                min={60}
                max={260}
                step={10}
                value={settings.words_per_minute}
                onChange={(e) => change({ words_per_minute: Number(e.target.value) })}
              />
              <span className="w-16 tabular-nums">{settings.words_per_minute} wpm</span>
            </span>
          </>
        )}
        <label htmlFor="prompter-size">Text size</label>
        <span className="flex items-center gap-2">
          <input
            id="prompter-size"
            type="range"
            className="range range-xs flex-1"
            min={16}
            max={56}
            step={2}
            value={settings.font_size}
            onChange={(e) => change({ font_size: Number(e.target.value) })}
          />
          <span className="w-16 tabular-nums">{settings.font_size} px</span>
        </span>
      </div>

      {listing && (
        <div className="space-y-1">
          <label className="flex items-center gap-2 text-xs">
            <input
              type="checkbox"
              className="toggle toggle-xs"
              checked={settings.use_model}
              onChange={(e) => change({ use_model: e.target.checked })}
            />
            Check with my local AI model{model && ` (${model})`}
          </label>
          <p className="text-xs opacity-60">
            It can tell a point made in other words from one only mentioned, a few seconds after you make it. It can
            still be wrong, and very small models (around 1B) tick things you haven't covered. Without it, or if it
            isn't running, keywords are matched.
          </p>
        </div>
      )}

      {settings.mode !== "steady" && (
        <label className="flex items-center gap-2 text-xs">
          <input
            type="checkbox"
            className="toggle toggle-xs"
            checked={settings.only_my_voice}
            disabled={!enrolled && !settings.only_my_voice}
            onChange={(e) => change({ only_my_voice: e.target.checked })}
          />
          Only my voice{!enrolled && " (enroll it under Isolated Voice first)"}
        </label>
      )}

      <p className="text-xs opacity-60">
        macOS 15 and later can include the prompter in screen shares and recordings. Share a single window rather than
        the whole screen to keep it private.
      </p>
      <p className="text-xs opacity-60">
        From a terminal: <code>mouthpiece prompt script.md</code>. Coding agents can send one with the{" "}
        <code>show_script</code> tool. In checklist mode each line becomes a point.
      </p>
    </div>
  );
}
