import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { notifyError } from "../../ui/toast";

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
