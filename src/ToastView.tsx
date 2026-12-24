// The "Added to Pocket" toast: a click on a pill tags the clip. It never
// takes the keyboard from the app in front.

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { applyTheme, type ThemeId } from "./theme";

type Toast = { id: string; message: string; suggestions: string[] };

export default function ToastView() {
  const [toast, setToast] = useState<Toast | null>(null);
  const [added, setAdded] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);

  useEffect(() => {
    invoke<ThemeId>("get_theme").then(applyTheme).catch(console.error);
    const load = () => {
      setAdded(null);
      setFailed(null);
      invoke<Toast | null>("get_toast").then(setToast).catch(console.error);
    };
    load();
    const unlisten = listen("toast-shown", load);
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  function tag(name: string) {
    if (!toast) return;
    invoke("tag_clipboard_entries", { ids: [toast.id], tag: name, add: true })
      .then(() => {
        setAdded(name);
        return invoke("hover_toast", { hovered: false });
      })
      .catch((err) => setFailed(String(err)));
  }

  return (
    <main
      className="flex h-screen items-center gap-2 overflow-hidden rounded-xl border border-base-content/15 bg-base-200 px-3 text-xs text-base-content"
      onMouseEnter={() => void invoke("hover_toast", { hovered: true })}
      onMouseLeave={() => void invoke("hover_toast", { hovered: false })}
    >
      <span className="shrink-0 font-semibold" role="status">
        {failed ?? (added ? `Tagged #${added}` : (toast?.message ?? "Added to Pocket"))}
      </span>
      {!added && !failed &&
        toast?.suggestions.map((name) => (
          <button key={name} className="btn btn-xs" onClick={() => tag(name)}>
            #{name}
          </button>
        ))}
    </main>
  );
}
