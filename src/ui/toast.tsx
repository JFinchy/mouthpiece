import { useEffect, useState } from "react";
import { ErrorIcon, tidyError } from "./errorText";

// A minimal toast store: any module can call `notifyError`, and the one
// <Toaster /> mounted in the Settings window renders whatever is queued.
// Exists so a failed save is visible instead of a silent console.error
// that makes it look like the change stuck.

export type Toast = { id: number; title: string; detail?: string };

let nextId = 1;
let toasts: Toast[] = [];
const listeners = new Set<(t: Toast[]) => void>();

function publish(next: Toast[]) {
  toasts = next;
  listeners.forEach((l) => l(toasts));
}

export function dismissToast(id: number) {
  publish(toasts.filter((t) => t.id !== id));
}

export function showToast(title: string, detail?: string) {
  const toast = { id: nextId++, title, detail };
  // Repeats of the same failure (a section retrying) collapse into one.
  publish([...toasts.filter((t) => t.title !== title), toast].slice(-3));
  setTimeout(() => dismissToast(toast.id), 7000);
}

const VERBS: Record<string, string> = {
  get: "load",
  list: "load",
  set: "save",
  update: "save",
  delete: "delete",
  clear: "clear",
  download: "download",
  pull: "download",
  send: "send",
  start: "start",
  stop: "stop",
  open: "open",
  search: "search",
  reprocess: "reprocess",
};

// Titles people would write, for commands whose names don't read well.
const TITLES: Record<string, string> = {
  set_input_device: "Couldn't switch microphones",
  list_input_devices: "Couldn't list your microphones",
  set_isolated_voice_enabled: "Couldn't change Voice Isolation",
  set_copy_only: "Couldn't change Copy only",
  set_press_enter_enabled: "Couldn't change Press Enter",
  set_autostart_enabled: "Couldn't change Open at login",
  set_double_tap_enabled: "Couldn't change double-tap Fn",
  set_dictation_sounds: "Couldn't change dictation sounds",
  set_live_transcribe_enabled: "Couldn't change Transcribe while you talk",
  set_llm_only_when_needed: "Couldn't change when the AI model runs",
  set_llm_model: "Couldn't switch AI models",
  set_waveform_config: "Couldn't save the waveform style",
  set_widget_mode: "Couldn't switch widget style",
  set_widget_only_while_dictating: "Couldn't change when the widget shows",
  set_theme: "Couldn't switch themes",
  set_layout: "Couldn't switch layouts",
  set_history_retention_days: "Couldn't change how long history is kept",
  set_log_transcripts: "Couldn't change transcript logging",
  set_journal_enabled: "Couldn't change the journal setting",
  set_learn_corrections: "Couldn't change learning from corrections",
  set_project_names_enabled: "Couldn't change project names",
  set_agent_addressing_enabled: "Couldn't change talking to agents by name",
  set_agent_sound_enabled: "Couldn't change the agent sound",
  set_webhook_url: "Couldn't save the webhook",
  set_modes: "Couldn't save your modes",
  set_vocabulary: "Couldn't save your vocabulary",
  set_replacements: "Couldn't save your replacements",
  set_snippets: "Couldn't save your snippets",
  update_history_entry_text: "Couldn't save your edit",
  use_original_history_text: "Couldn't restore the original text",
  request_microphone_access: "Couldn't ask for microphone access",
  request_accessibility: "Couldn't ask for Accessibility access",
  open_microphone_settings: "Couldn't open System Settings",
  stop_voice_enrollment: "Couldn't stop voice enrollment",
  get_readiness: "Couldn't check your setup",
  get_waiting_agents: "Couldn't load your coding agents",
  getVersion: "Couldn't read the app version",
};

/// "set_input_device" → "Couldn't switch microphones"; otherwise worked out
/// from the name ("set_vocabulary" → "Couldn't save vocabulary").
export function describeFailure(command: string): string {
  if (TITLES[command]) return TITLES[command];
  const [verb, ...rest] = command.split("_");
  const action = VERBS[verb] ?? verb;
  const subject = rest.join(" ").replace(/\benabled\b/, "setting").trim();
  return `Couldn't ${action}${subject ? ` ${subject}` : ""}`;
}

/// Logs and surfaces a failed backend call. `command` is the Tauri command
/// name, or a sentence for anything that isn't one.
export function notifyError(command: string, err: unknown) {
  console.error(`${command} failed:`, err);
  const title = command.includes(" ") ? command : describeFailure(command);
  showToast(title, tidyError(err instanceof Error ? err.message : String(err)));
}

export function Toaster() {
  const [items, setItems] = useState<Toast[]>(toasts);
  useEffect(() => {
    listeners.add(setItems);
    return () => {
      listeners.delete(setItems);
    };
  }, []);

  if (items.length === 0) return null;
  return (
    <div className="dw-toasts" role="status" aria-live="polite">
      {items.map((t) => (
        <div key={t.id} className="dw-toast" data-testid="toast">
          <ErrorIcon />
          <div className="dw-toast-text">
            <strong>{t.title}</strong>
            {t.detail && <span>{t.detail}</span>}
          </div>
          <button type="button" className="dw-toast-close" aria-label="Dismiss" onClick={() => dismissToast(t.id)}>
            ×
          </button>
        </div>
      ))}
    </div>
  );
}
