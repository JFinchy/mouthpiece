import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { notifyError } from "../../ui/toast";
import type { PrompterData, PrompterSettings } from "../../prompter";

// The script stays in this window's storage, so it's there next time.
const DRAFT_KEY = "prompter-script";

export function PrompterSection() {
  const [script, setScript] = useState(() => localStorage.getItem(DRAFT_KEY) ?? "");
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
  }, []);

  function write(text: string) {
    setScript(text);
    setError(null);
    localStorage.setItem(DRAFT_KEY, text);
  }

  function change(patch: Partial<PrompterSettings>) {
    if (!settings) return;
    const next = { ...settings, ...patch };
    setSettings(next);
    // A dragged slider changes on every step; only where it rests is saved,
    // so saves can't overtake each other.
    window.clearTimeout(saving.current);
    saving.current = window.setTimeout(() => {
      invoke("set_prompter_settings", { settings: next }).catch((err) => notifyError("set_prompter_settings", err));
    }, 150);
  }

  function show() {
    setError(null);
    invoke("prompter_load", { text: script }).catch((err) => setError(String(err)));
  }

  if (!settings) return <span className="loading loading-spinner loading-xs" />;

  return (
    <div className="mb-4 space-y-3">
      <p className="text-xs opacity-60">
        Read a script while looking at the camera. It opens under the notch and waits for you to press Start. Dictation
        still works while it's open, and never moves the script.
      </p>
      <textarea
        aria-label="Script"
        className="textarea textarea-sm h-44 w-full"
        placeholder={"Paste or type your script. Markdown is fine.\n[square brackets] are cues you don't read; a line with --- starts a new page."}
        value={script}
        onChange={(e) => write(e.target.value)}
      />
      <div className="flex flex-wrap items-center gap-2">
        <button className="btn btn-sm btn-primary" onClick={show} disabled={!script.trim()}>
          Show prompter
        </button>
        <label className="btn btn-sm">
          Open file…
          <input
            type="file"
            aria-label="Open script file"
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
        <label htmlFor="prompter-mode">Scrolling</label>
        <select
          id="prompter-mode"
          className="select select-sm"
          value={settings.mode}
          onChange={(e) => change({ mode: e.target.value as PrompterSettings["mode"] })}
        >
          <option value="follow">Follow my words</option>
          <option value="voice">Scroll while I talk</option>
          <option value="steady">Fixed speed (no microphone)</option>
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
        {settings.mode !== "follow" && (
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
        From a terminal: <code>mouthpiece prompt script.md</code>. Coding agents can send a script with the{" "}
        <code>show_script</code> tool.
      </p>
    </div>
  );
}
