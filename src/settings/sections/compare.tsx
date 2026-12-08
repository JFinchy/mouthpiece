import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { notifyError } from "../../ui/toast";

type SuperwhisperTrigger = "link" | "shortcut";

type CompareSettings = {
  enabled: boolean;
  superwhisper_trigger: SuperwhisperTrigger;
  superwhisper_installed: boolean;
  superwhisper_shortcut: string | null;
  flow_installed: boolean;
  runs: number;
  folder: string | null;
};

/// Compare mode: each dictation also runs in Superwhisper and Wispr Flow,
/// and the three transcripts are saved side by side (see `compare.rs`).
export function CompareSection() {
  const [settings, setSettings] = useState<CompareSettings | null>(null);

  function refresh() {
    invoke<CompareSettings>("get_compare_settings")
      .then(setSettings)
      .catch((err) => notifyError("get_compare_settings", err));
  }

  useEffect(refresh, []);

  if (!settings) return null;

  function setEnabled(enabled: boolean) {
    setSettings((s) => s && { ...s, enabled });
    invoke("set_compare_enabled", { enabled }).catch((err) => {
      notifyError("set_compare_enabled", err);
      refresh();
    });
  }

  function setTrigger(trigger: SuperwhisperTrigger) {
    setSettings((s) => s && { ...s, superwhisper_trigger: trigger });
    invoke("set_compare_superwhisper_trigger", { trigger }).catch((err) => {
      notifyError("set_compare_superwhisper_trigger", err);
      refresh();
    });
  }

  const neither = !settings.superwhisper_installed && !settings.flow_installed;

  return (
    <div className="mb-4 rounded-lg border border-base-content/10 bg-base-100 p-4" data-testid="compare-section">
      <h3 className="mb-3 text-xs font-semibold uppercase tracking-wide opacity-60">Compare with other apps</h3>
      <label className="flex items-center gap-2 text-sm">
        <input
          type="checkbox"
          className="checkbox checkbox-sm"
          checked={settings.enabled}
          disabled={neither && !settings.enabled}
          onChange={(e) => setEnabled(e.target.checked)}
        />
        Also run Superwhisper and Wispr Flow on each dictation
      </label>
      <p className="mt-1.5 text-xs opacity-60">
        Mouthpiece starts and stops them with you, then saves all three transcripts side by side instead of pasting
        its own. Turn off auto-paste in those apps, or dictate into a scratch note, so their text doesn't land twice.
      </p>
      <ul className="mt-3 space-y-1 text-xs" aria-label="Apps to compare with">
        <li>
          Superwhisper:{" "}
          <span className={settings.superwhisper_installed ? "" : "opacity-60"}>
            {settings.superwhisper_installed ? "installed" : "not found in Applications"}
          </span>
        </li>
        <li>
          Wispr Flow:{" "}
          <span className={settings.flow_installed ? "" : "opacity-60"}>
            {settings.flow_installed ? "installed, started in hands-free mode" : "not found in Applications"}
          </span>
        </li>
      </ul>
      {settings.superwhisper_installed && (
        <label className="mt-3 flex items-center gap-2 text-xs">
          Start and stop Superwhisper with
          <select
            className="select select-bordered select-xs"
            value={settings.superwhisper_trigger}
            onChange={(e) => setTrigger(e.target.value as SuperwhisperTrigger)}
          >
            <option value="link">its record links</option>
            <option value="shortcut" disabled={!settings.superwhisper_shortcut}>
              its shortcut{settings.superwhisper_shortcut ? ` (${settings.superwhisper_shortcut})` : ""}
            </option>
          </select>
        </label>
      )}
      <div className="mt-3 flex items-center justify-between text-xs">
        <span data-testid="compare-runs">
          {settings.runs === 0 ? "No runs saved yet" : `${settings.runs} ${settings.runs === 1 ? "run" : "runs"} saved`}
        </span>
        <button
          className="btn btn-ghost btn-xs"
          onClick={() => invoke("reveal_comparisons").catch((err) => notifyError("reveal_comparisons", err))}
        >
          Show in Finder
        </button>
      </div>
    </div>
  );
}
