// The prompter panel: the script with what's been read dimmed and the next
// word lit, kept scrolled so that word stays near the top (by the camera).

import { Fragment, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { applyTheme, type ThemeId } from "./theme";
import type { PrompterAction, PrompterData, PrompterProgress } from "./prompter";

const MODE_LABEL = { follow: "Following your words", voice: "Scrolls as you talk", steady: "Fixed speed" };

const KEYS: Record<string, PrompterAction> = {
  " ": "toggle",
  ArrowLeft: "back",
  ArrowUp: "back",
  ArrowRight: "forward",
  ArrowDown: "forward",
  PageUp: "previous_page",
  PageDown: "next_page",
  Home: "restart",
  Escape: "close",
};

function control(action: PrompterAction) {
  invoke("prompter_control", { action }).catch(console.error);
}

function Button({ label, action, children }: { label: string; action: PrompterAction; children: string }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      className="rounded-md px-2 py-0.5 text-white/80 hover:bg-white/15 hover:text-white"
      // Keeps focus off the button, so Space stays play/pause.
      onMouseDown={(e) => e.preventDefault()}
      onClick={() => control(action)}
    >
      {children}
    </button>
  );
}

export default function PrompterView() {
  const [data, setData] = useState<PrompterData | null>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const current = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    invoke<ThemeId>("get_theme").then(applyTheme).catch(console.error);
    const load = () => invoke<PrompterData>("get_prompter").then(setData).catch(console.error);
    void load();
    const loaded = listen("prompter-loaded", () => void load());
    const progressed = listen<PrompterProgress>("prompter-progress", (e) =>
      setData((now) => (now ? { ...now, ...e.payload } : now)),
    );
    return () => {
      loaded.then((stop) => stop());
      progressed.then((stop) => stop());
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const action = KEYS[e.key];
      if (!action || e.metaKey || e.ctrlKey || e.altKey) return;
      e.preventDefault();
      control(action);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const position = data?.position;
  const tokens = data?.tokens;
  useEffect(() => {
    const box = scroller.current;
    if (!box) return;
    const word = current.current;
    // One line of what was just read stays above the next word.
    const top = word ? word.offsetTop - word.offsetHeight : box.scrollHeight;
    box.scrollTo({ top: Math.max(0, top), behavior: "smooth" });
  }, [position, tokens]);

  if (!data) return null;
  const { settings, paused } = data;
  const last = data.tokens.length - 1;
  const page = data.tokens[Math.min(data.position, last)]?.page ?? 0;
  const pages = (data.tokens[last]?.page ?? 0) + 1;
  const done = data.tokens.length > 0 && data.position >= data.tokens.length;
  const shape = settings.placement === "notch" ? "rounded-b-3xl" : settings.placement === "floating" ? "rounded-2xl" : "";

  return (
    <main
      className={`group relative flex h-screen flex-col overflow-hidden bg-black text-white ${shape}`}
      style={{ paddingTop: data.inset }}
    >
      {settings.placement === "floating" && <div data-tauri-drag-region className="h-4 shrink-0 cursor-grab" />}
      <div
        ref={scroller}
        className={`relative min-h-0 flex-1 overflow-y-auto px-5 font-medium [scrollbar-width:none] ${
          settings.placement === "fullscreen" ? "mx-auto w-full max-w-5xl text-left" : "text-center"
        }`}
        style={{ fontSize: settings.font_size, lineHeight: 1.4 }}
        aria-label="Script"
      >
        {data.tokens.length === 0 && <p className="text-white/50">Add a script in Settings → Prompter.</p>}
        {data.tokens.map((token, i) => {
          if (token.page !== page) return null;
          const isNext = i === data.position;
          const read = i < data.position;
          return (
            <Fragment key={i}>
              {token.break !== "none" && <br />}
              {token.break === "paragraph" && <span className="block h-[0.5em]" />}
              <span
                ref={isNext ? current : undefined}
                aria-current={isNext ? "true" : undefined}
                data-read={read || undefined}
                className={[
                  "cursor-pointer rounded",
                  token.heading ? "text-[0.7em] uppercase tracking-wider" : "",
                  token.cue ? "italic text-white/45" : read ? "text-white/30" : "",
                  isNext ? "text-(--dw-accent-bright)" : "",
                ].join(" ")}
                onClick={() => invoke("prompter_jump", { position: i }).catch(console.error)}
              >
                {token.text}
              </span>{" "}
            </Fragment>
          );
        })}
        {/* Lets the last lines scroll up to the reading line. */}
        <div className="h-full" />
      </div>

      {data.error && (
        // Above the controls, which are drawn over the bottom of the panel.
        <p role="alert" className="relative z-10 mb-11 shrink-0 px-4 text-center text-xs text-error">
          {data.error}
        </p>
      )}
      <div
        className={`absolute inset-x-0 bottom-0 flex items-center justify-center gap-1 bg-gradient-to-t from-black via-black/90 to-transparent px-3 pb-2 pt-4 text-sm transition-opacity ${
          paused ? "opacity-100" : "opacity-0 group-hover:opacity-100 focus-within:opacity-100"
        }`}
      >
        <span className="absolute left-4 bottom-2.5 text-xs text-white/50">{done ? "Done" : MODE_LABEL[settings.mode]}</span>
        <Button label="Start from the top" action="restart">⏮</Button>
        <Button label="Back a sentence" action="back">‹</Button>
        <Button label={paused ? "Start" : "Pause"} action="toggle">
          {paused ? "▶ Start" : "❚❚"}
        </Button>
        <Button label="Forward a sentence" action="forward">›</Button>
        {pages > 1 && (
          <>
            <Button label="Previous page" action="previous_page">«</Button>
            <span className="text-xs tabular-nums text-white/60">
              {page + 1}/{pages}
            </span>
            <Button label="Next page" action="next_page">»</Button>
          </>
        )}
        <span className="absolute right-3 bottom-1.5">
          <Button label="Close prompter" action="close">✕</Button>
        </span>
      </div>
      {!paused && settings.mode !== "steady" && (
        <span
          aria-label={data.speaking ? "Hearing you" : "Microphone on"}
          className={`absolute right-3 top-2 size-2 rounded-full ${data.speaking ? "bg-success" : "bg-success/35"}`}
        />
      )}
    </main>
  );
}
