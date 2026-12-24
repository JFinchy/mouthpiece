// The floating clipboard popup (⌥V). Keyboard first: the search box keeps
// focus and the arrows move through the list beneath it. Clip text stays in
// Rust for copy and paste; this view only names the clip.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { applyTheme, type ThemeId } from "./theme";
import { Palette, type Action } from "./PopupPalette";
import { LockedHistory, useHistoryLock } from "./settings/sections/privacy";

type Clip = {
  id: string;
  created_ms: number;
  preview: string;
  source: { app_name: string } | null;
  pinned: boolean;
  sensitive: boolean;
  kind: string;
  labels: string[];
  vault: boolean;
  ai: string[];
};

type Pocket = { id: number; name: string; delimiter: string; active: boolean; items: string[] };

type Transform = "pretty_json" | "strip_ansi" | "decode" | "code_fence" | "flatten";

const TRANSFORMS: { id: Transform; label: string }[] = [
  { id: "pretty_json", label: "Pretty-print JSON" },
  { id: "strip_ansi", label: "Strip ANSI codes" },
  { id: "decode", label: "Decode Base64 / JWT" },
  { id: "code_fence", label: "Wrap in code fence" },
  { id: "flatten", label: "Flatten to one line" },
];

const TYPES = ["Code", "Command", "JSON", "Text", "URL", "Image", "File", "OCR", "Vault", "Sensitive"];
const VAULT_LABELS = ["password", "key", "token"];
const MONO = new Set(["Code", "Command", "JSON", "URL"]);
const DENSITY_KEY = "popup-density";

function age(ms: number): string {
  const minutes = Math.max(0, Math.floor((Date.now() - ms) / 60_000));
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  if (minutes < 1440) return `${Math.floor(minutes / 60)}h`;
  return `${Math.floor(minutes / 1440)}d`;
}

function TagInput({ onAdd, onDone, id }: { onAdd: (tag: string) => void; onDone: () => void; id: string }) {
  const [value, setValue] = useState("");
  return (
    <input
      id={id}
      data-tag-input
      list="popup-tags"
      className="input input-bordered input-xs w-32"
      placeholder="+ add tag"
      aria-label="Add tag"
      value={value}
      onChange={(event) => setValue(event.target.value)}
      onKeyDown={(event) => {
        if (event.key !== "Enter") return;
        // Enter on an empty box goes back to the list.
        if (!value.trim()) return onDone();
        onAdd(value);
        setValue("");
      }}
    />
  );
}

export default function PopupView() {
  const lock = useHistoryLock();
  const locked = lock.status?.locked ?? true;
  const [clips, setClips] = useState<Clip[]>([]);
  const [allTags, setAllTags] = useState<string[]>([]);
  const [query, setQuery] = useState("");
  const [type, setType] = useState("all");
  const [tag, setTag] = useState("all");
  const [slim, setSlim] = useState(() => localStorage.getItem(DENSITY_KEY) === "slim");
  const [activeId, setActiveId] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [bulkOpen, setBulkOpen] = useState(false);
  const [tab, setTab] = useState<"preview" | "pocket">("preview");
  const [text, setText] = useState<{ id: string; value: string } | null>(null);
  const [transformed, setTransformed] = useState<{ id: string; transform: Transform; value: string } | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [picture, setPicture] = useState<{ id: string; url: string } | null>(null);
  const [everything, setEverything] = useState<Clip[]>([]);
  const [pockets, setPockets] = useState<Pocket[]>([]);
  const [newPocket, setNewPocket] = useState("");
  const [vaultOpen, setVaultOpen] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const [remaining, setRemaining] = useState(0);
  const [listening, setListening] = useState(false);
  const [palette, setPalette] = useState(false);
  const anchor = useRef(0);
  const request = useRef(0);
  const search = useRef<HTMLInputElement>(null);

  const load = useCallback(() => {
    const sequence = ++request.current;
    Promise.all([
      invoke<Clip[]>("list_clipboard_entries", { query: query || null }),
      invoke<string[]>("list_clipboard_tags"),
      invoke<Pocket[]>("list_pockets"),
      // Pockets show all their clips, whatever is being searched for.
      query ? invoke<Clip[]>("list_clipboard_entries", { query: null }) : null,
    ])
      .then(([next, tags, nextPockets, unfiltered]) => {
        if (sequence !== request.current) return;
        setClips(next);
        setPockets(nextPockets);
        setEverything(unfiltered ?? next);
        setAllTags(tags);
        setSelected((current) => new Set([...current].filter((id) => next.some((c) => c.id === id))));
      })
      .catch((err) => {
        if (sequence === request.current) setMessage(String(err));
      });
  }, [query]);

  useEffect(() => {
    invoke<ThemeId>("get_theme").then(applyTheme).catch(console.error);
    const unlisten = listen<ThemeId>("theme-changed", (e) => applyTheme(e.payload));
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  useEffect(() => {
    if (locked) {
      request.current += 1;
      setClips([]);
      setAllTags([]);
      setSelected(new Set());
      setText(null);
      setPockets([]);
      setEverything([]);
      setPicture(null);
      setTransformed(null);
      return;
    }
    load();
    const unlisten = listen("clipboard-changed", load);
    return () => {
      unlisten.then((stop) => stop());
    };
  }, [locked, load]);

  useEffect(() => {
    invoke<{ unlocked: boolean }>("get_vault_status").then((s) => setVaultOpen(s.unlocked)).catch(console.error);
    invoke<{ remaining: number }>("get_sequence").then((s) => setRemaining(s.remaining)).catch(console.error);
    const vault = listen<{ unlocked: boolean }>("vault-changed", (e) => setVaultOpen(e.payload.unlocked));
    const sequence = listen<{ remaining: number }>("sequence-changed", (e) => setRemaining(e.payload.remaining));
    return () => {
      vault.then((stop) => stop());
      sequence.then((stop) => stop());
    };
  }, []);

  // Each time it opens, start from the newest clip with an empty search.
  useEffect(() => {
    const unlisten = listen("popup-shown", () => {
      setQuery("");
      setType("all");
      setTag("all");
      setSelected(new Set());
      setBulkOpen(false);
      setTab("preview");
      setTransformed(null);
      setActiveId(null);
      setMessage(null);
      setConfirmDelete(null);
      setPalette(false);
      // The idle timer may have run out while the Mac slept.
      invoke<{ unlocked: boolean }>("get_vault_status").then((s) => setVaultOpen(s.unlocked)).catch(console.error);
      search.current?.focus();
      if (!locked) load();
    });
    return () => {
      unlisten.then((stop) => stop());
    };
  }, [load, locked]);

  const visible = clips.filter((clip) => {
    if (type === "OCR") {
      if (clip.kind !== "OCR" && !clip.labels.includes("ocr")) return false;
    } else if (type !== "all" && clip.kind !== type) return false;
    return tag === "all" || clip.labels.includes(tag);
  });
  const active = visible.find((clip) => clip.id === activeId) ?? visible[0] ?? null;
  const chosen = visible.filter((clip) => selected.has(clip.id));
  const pocket = pockets.find((p) => p.active) ?? null;
  const pocketClips = (pocket?.items ?? []).flatMap((id) => everything.find((c) => c.id === id) ?? []);
  const activeTextId = active && !active.sensitive && !active.vault ? active.id : null;
  const fullText = text && text.id === activeTextId ? text.value : null;
  // A transform that arrives late never shows on, or pastes, another clip.
  const shown = transformed && transformed.id === active?.id ? transformed : null;

  useEffect(() => {
    setTransformed(null);
    if (!activeTextId) return;
    let stale = false;
    invoke<string>("get_clipboard_text", { id: activeTextId })
      .then((value) => !stale && setText({ id: activeTextId, value }))
      .catch((err) => !stale && setMessage(String(err)));
    return () => {
      stale = true;
    };
  }, [activeTextId]);

  const imageId = active?.kind === "Image" ? active.id : null;
  useEffect(() => {
    if (!imageId) return;
    let stale = false;
    invoke<string>("get_clipboard_image", { id: imageId })
      .then((url) => !stale && setPicture({ id: imageId, url }))
      .catch((err) => !stale && setMessage(String(err)));
    return () => {
      stale = true;
    };
  }, [imageId]);

  function readText(clip: Clip | null, keep: boolean) {
    if (clip?.kind !== "Image") return;
    setMessage("Reading…");
    run(async () => {
      await invoke("ocr_clipboard_entry", { id: clip.id, keep });
      setMessage(keep ? "Text added to history" : "Text copied");
      load();
    });
  }

  useEffect(() => {
    if (active) document.getElementById(`clip-${active.id}`)?.scrollIntoView({ block: "nearest" });
  }, [active?.id]);

  function run(action: () => Promise<unknown>) {
    setMessage(null);
    action().catch((err) => setMessage(String(err)));
  }

  function unlockVault() {
    run(() => invoke("unlock_vault"));
  }

  function use(clip: Clip | null, paste: boolean, transform: Transform | null = null) {
    if (!clip || clip.sensitive) return;
    if (clip.vault && !vaultOpen) return unlockVault();
    run(async () => {
      await invoke("use_clipboard_entry", { id: clip.id, transform, paste });
      if (!paste) setMessage("Copied");
    });
  }

  // Records one spoken command; the button (or your shortcut) stops it.
  function voice(ids: string[]) {
    if (listening) return run(() => invoke("stop_voice_command"));
    if (!ids.length) return;
    setListening(true);
    setMessage("Listening: say “tag …” or an edit");
    invoke<string>("voice_clip_command", { ids })
      .then((done) => {
        setMessage(done);
        load();
      })
      .catch((err) => setMessage(String(err)))
      .finally(() => setListening(false));
  }

  function copyContext(ids: string[]) {
    run(async () => {
      const count = await invoke<number>("copy_context_bundle", { ids });
      setMessage(`Copied ${count} clips as Markdown`);
    });
  }

  function setTagOn(ids: string[], name: string, add: boolean) {
    run(async () => {
      await invoke("tag_clipboard_entries", { ids, tag: name, add });
      load();
    });
  }

  function pocketAction(command: string, args: Record<string, unknown> = {}) {
    run(async () => {
      await invoke(command, args);
      load();
    });
  }

  function togglePocket(clip: Clip | null) {
    if (!clip || !pocket || clip.sensitive || clip.vault) return;
    pocketAction("set_pocket_item", { pocket: pocket.id, id: clip.id, member: !pocket.items.includes(clip.id) });
  }

  function addToPocket(targets: Clip[]) {
    const ids = targets.filter((c) => !c.vault && !c.sensitive).map((c) => c.id);
    if (!pocket || !ids.length) return;
    // One clip toggles, like Space; a selection is only ever added.
    if (targets.length === 1) return togglePocket(targets[0]);
    run(async () => {
      await invoke("add_pocket_items", { pocket: pocket.id, ids });
      setMessage(`Added ${ids.length} clips to ${pocket.name}`);
      load();
    });
  }

  function switchPocket(step: number) {
    if (!pocket || pockets.length < 2) return;
    const next = pockets[(pockets.indexOf(pocket) + step + pockets.length) % pockets.length];
    setTab("pocket");
    pocketAction("set_active_pocket", { pocket: next.id });
  }

  function pocketFromTag(name: string) {
    // Oldest first, the order they were collected in.
    const ids = everything
      .filter((c) => c.labels.includes(name) && !c.vault && !c.sensitive)
      .map((c) => c.id)
      .reverse();
    setTab("pocket");
    pocketAction("create_pocket", { name: name.slice(0, 32), ids });
  }

  function pastePocket() {
    if (pocket && pocketClips.length) run(() => invoke("use_pocket_combined", { pocket: pocket.id, paste: true }));
  }

  function openTagBox() {
    if (chosen.length >= 2) {
      setBulkOpen(true);
      focusTagInput("bulk-tag");
    } else if (active?.vault || active?.sensitive) {
      setMessage("Vault and sensitive clips can't be tagged");
    } else {
      setTab("preview");
      focusTagInput("inline-tag");
    }
  }

  function transform(clip: Clip, id: Transform) {
    run(async () => {
      if (shown?.transform === id) return setTransformed(null);
      const value = await invoke<string>("get_clipboard_text", { id: clip.id, transform: id });
      setTransformed({ id: clip.id, transform: id, value });
    });
  }

  function selectAll() {
    const all = visible.filter((clip) => !clip.vault && !clip.sensitive);
    setSelected(new Set(chosen.length === all.length ? [] : all.map((clip) => clip.id)));
  }

  function removeClips(targets: Clip[]) {
    run(async () => {
      for (const clip of targets) await invoke("delete_clipboard_entry", { id: clip.id });
      load();
    });
  }

  function saveToVault(label: string) {
    run(async () => {
      await invoke("save_clipboard_to_vault", { label });
      setMessage("Saved to Vault");
      load();
    });
  }

  function actions(): Action[] {
    const targets = chosen.length ? chosen : active ? [active] : [];
    const many = targets.length > 1;
    const what = many ? `${targets.length} clips` : "clip";
    const ids = targets.map((c) => c.id);
    const one = many ? null : (targets[0] ?? null);
    const open = one && !one.sensitive ? one : null;
    const plain = open && !open.vault ? open : null;
    const list: Action[] = [];
    const add = (label: string, run: () => void, keys?: string) => list.push({ label, run, keys });

    if (open) {
      add("Paste clip", () => use(open, true, shown?.transform), "↵");
      add("Copy clip", () => use(open, false, shown?.transform), "⌘C");
    }
    if (many) add(`Copy ${what} combined`, () => copyCombined(ids), "⌘C");
    if (many || plain) {
      add(`Tag ${what}…`, openTagBox, "⌘T");
      const member = plain && pocket?.items.includes(plain.id);
      add(member ? "Remove clip from Pocket" : `Add ${what} to Pocket`, () => addToPocket(targets), "⌘P");
      add(`Speak a command for ${what}`, () => voice(ids));
      add(`Copy ${what} as context`, () => copyContext(ids));
    }
    if (plain && plain.kind !== "Image" && plain.kind !== "File") {
      for (const { id, label } of TRANSFORMS) add(`Transform: ${label}`, () => transform(plain, id));
    }
    if (plain && (plain.kind === "Image" || plain.kind === "File")) {
      add("Quick Look", () => run(() => invoke("quick_look_clipboard_entry", { id: plain.id })), "⌘Y");
    }
    if (plain?.kind === "Image") add("Extract text from picture", () => readText(plain, true), "⌘O");
    // Vault clips have no other copy: they're deleted from the preview, twice.
    if (targets.length && !targets.some((c) => c.vault)) {
      add(`Delete ${what}`, () => {
        if (!many || confirmDelete === ids.join()) {
          setConfirmDelete(null);
          return removeClips(targets);
        }
        setConfirmDelete(ids.join());
        setMessage(`Choose Delete again to delete ${what}`);
      });
    }
    add("Select all shown", selectAll, "⌘A");

    if (pocketClips.length) {
      add("Paste the whole Pocket", pastePocket, "⌘↵");
      add("Paste Pocket one by one", () => run(() => invoke("start_pocket_sequence", { pocket: pocket!.id })));
    }
    for (const p of pockets) {
      if (!p.active) add(`Switch to Pocket: ${p.name}`, () => {
        setTab("pocket");
        pocketAction("set_active_pocket", { pocket: p.id });
      }, "⌘[ ⌘]");
    }
    add("New Pocket…", () => {
      setTab("pocket");
      focusTagInput("new-pocket");
    });
    for (const name of allTags) {
      if (everything.some((c) => c.labels.includes(name) && !c.vault && !c.sensitive)) {
        add(`New Pocket from #${name}`, () => pocketFromTag(name));
      }
    }

    if (query || type !== "all" || tag !== "all") {
      add("Clear filters", () => {
        setQuery("");
        setType("all");
        setTag("all");
      });
    }
    for (const name of allTags) add(`Show only #${name}`, () => setTag(name));
    for (const name of TYPES) add(`Show only type: ${name}`, () => setType(name));
    add("Toggle slim list", toggleDensity, "⌘D");
    for (const label of VAULT_LABELS) add(`Save clipboard to Vault as #${label}`, () => saveToVault(label));
    return list;
  }

  function toggleDensity() {
    setSlim((current) => {
      localStorage.setItem(DENSITY_KEY, current ? "comfortable" : "slim");
      return !current;
    });
  }

  function toggleSelected(id: string) {
    setSelected((current) => {
      const next = new Set(current);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }

  function clickRow(event: React.MouseEvent, clip: Clip, index: number) {
    if (event.shiftKey) {
      const [from, to] = [Math.min(anchor.current, index), Math.max(anchor.current, index)];
      setSelected((current) => new Set([...current, ...visible.slice(from, to + 1).map((c) => c.id)]));
    } else if (event.metaKey) {
      toggleSelected(clip.id);
    }
    if (!event.shiftKey) anchor.current = index;
    setActiveId(clip.id);
    setTab("preview");
  }

  function escape() {
    if (bulkOpen) setBulkOpen(false);
    else if (selected.size) setSelected(new Set());
    else if (shown) setTransformed(null);
    else if (query) setQuery("");
    else run(() => invoke("hide_popup"));
  }

  function backToList() {
    setBulkOpen(false);
    search.current?.focus();
  }

  function focusTagInput(id: string) {
    setTimeout(() => document.getElementById(id)?.focus(), 0);
  }

  function copyCombined(ids: string[]) {
    run(async () => {
      await invoke("copy_clipboard_entries", { ids });
      setMessage(`Copied ${ids.length} clips as one`);
    });
  }

  // Re-bound each render so it always sees the current list.
  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      const target = event.target as HTMLElement;
      if (event.key === "Escape") {
        event.preventDefault();
        // Leaving a tag box or the actions mustn't close the popup.
        if (palette) {
          setPalette(false);
          search.current?.focus();
        } else if (target.hasAttribute("data-tag-input")) backToList();
        else escape();
        return;
      }
      const command = event.metaKey;
      if (!locked && command && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setPalette((open) => !open);
        if (palette) search.current?.focus();
        return;
      }
      const typing = target.hasAttribute("data-tag-input") || target.hasAttribute("data-field");
      if (locked || palette || typing || target.tagName === "SELECT") return;
      if (command && /^[1-9]$/.test(event.key)) {
        event.preventDefault();
        const clip = visible[Number(event.key) - 1] ?? null;
        use(clip, true, clip?.id === active?.id ? shown?.transform : null);
      } else if (command && event.key.toLowerCase() === "a") {
        event.preventDefault();
        // Everything the filters show that can be combined; again to clear.
        selectAll();
      } else if (command && event.key.toLowerCase() === "c") {
        // Text highlighted in the search box or preview copies as usual.
        const field = search.current;
        const highlighted = window.getSelection()?.toString() || field?.selectionStart !== field?.selectionEnd;
        if (highlighted) return;
        event.preventDefault();
        if (chosen.length >= 2) copyCombined(chosen.map((c) => c.id));
        else use(chosen[0] ?? active, false, chosen.length ? null : (shown?.transform ?? null));
      } else if (command && event.key.toLowerCase() === "d") {
        event.preventDefault();
        toggleDensity();
      } else if (command && event.key.toLowerCase() === "o") {
        event.preventDefault();
        readText(active, true);
      } else if (command && event.key.toLowerCase() === "y") {
        event.preventDefault();
        if (active?.kind === "Image" || active?.kind === "File") {
          run(() => invoke("quick_look_clipboard_entry", { id: active.id }));
        }
      } else if (command && event.key.toLowerCase() === "t") {
        event.preventDefault();
        openTagBox();
      } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const at = active ? visible.indexOf(active) : -1;
        const to = at + (event.key === "ArrowDown" ? 1 : -1);
        const next = visible[to];
        if (!next) return;
        if (event.shiftKey) {
          // The range starts where Shift was first held.
          if (!selected.size) anchor.current = at;
          const range = visible.slice(Math.min(anchor.current, to), Math.max(anchor.current, to) + 1);
          setSelected(new Set(range.filter((c) => !c.vault && !c.sensitive).map((c) => c.id)));
        }
        setActiveId(next.id);
      } else if (command && event.key.toLowerCase() === "p") {
        event.preventDefault();
        addToPocket(chosen.length ? chosen : active ? [active] : []);
      } else if (command && (event.key === "[" || event.key === "]")) {
        event.preventDefault();
        switchPocket(event.key === "]" ? 1 : -1);
      } else if (command && event.key === "Enter") {
        event.preventDefault();
        pastePocket();
      } else if (event.key === "Enter" && target.tagName !== "BUTTON") {
        event.preventDefault();
        // What the preview shows is what pastes. Shift also drops terminal
        // colour codes from text.
        const plain = event.shiftKey && !["Image", "File", "Vault"].includes(active?.kind ?? "");
        use(active, true, shown?.transform ?? (plain ? "strip_ansi" : null));
      } else if (event.key === " " && !query && target.tagName !== "BUTTON") {
        event.preventDefault();
        togglePocket(active);
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  const bulkTags = [...new Set([...allTags, ...chosen.flatMap((c) => c.labels)])].sort();

  function chips(clip: Clip) {
    return clip.labels.map((label) => (
      <span key={label} className="badge badge-outline badge-xs">
        {clip.ai.includes(label) && <span aria-label="suggested">✨</span>}#{label}
      </span>
    ));
  }

  return (
    <main className="relative flex h-screen flex-col overflow-hidden bg-base-200 text-sm text-base-content">
      <header className="flex items-center gap-2 border-b border-base-content/10 p-2" data-tauri-drag-region>
        <input
          ref={search}
          autoFocus
          className="input input-bordered input-sm min-w-0 flex-1"
          placeholder="Search text, app, or #tag"
          aria-label="Search clips"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <select className="select select-bordered select-sm w-32 shrink-0" aria-label="Filter by type" value={type} onChange={(e) => setType(e.target.value)}>
          <option value="all">All types</option>
          {TYPES.map((value) => <option key={value} value={value}>{value}</option>)}
        </select>
        <select className="select select-bordered select-sm w-32 shrink-0" aria-label="Filter by tag" value={tag} onChange={(e) => setTag(e.target.value)}>
          <option value="all">All tags</option>
          {allTags.map((value) => <option key={value} value={value}>#{value}</option>)}
        </select>
        <button className="btn btn-sm" aria-pressed={slim} onClick={toggleDensity} title="Toggle density (⌘D)">
          {slim ? "Slim" : "Comfortable"}
        </button>
        <select
          className="select select-bordered select-sm w-32 shrink-0"
          aria-label="Save clipboard to Vault"
          value=""
          disabled={locked}
          onChange={(event) => saveToVault(event.target.value)}
        >
          <option value="" disabled>Save to Vault</option>
          {VAULT_LABELS.map((value) => <option key={value} value={value}>as #{value}</option>)}
        </select>
      </header>
      {palette && !locked && (
        <Palette
          actions={actions()}
          onClose={() => {
            setPalette(false);
            search.current?.focus();
          }}
        />
      )}
      <datalist id="popup-tags">{allTags.map((value) => <option key={value} value={value} />)}</datalist>

      {locked ? (
        <div className="flex-1 p-6">
          {lock.status && <LockedHistory lock={lock} subject="your clipboard history" />}
        </div>
      ) : (
        <div className="flex min-h-0 flex-1">
          <section className="relative flex w-1/2 min-w-0 flex-col border-r border-base-content/10">
            <ul className="min-h-0 flex-1 overflow-y-auto p-1" aria-label="Clips">
              {visible.map((clip, index) => (
                <li
                  key={clip.id}
                  id={`clip-${clip.id}`}
                  aria-current={clip.id === active?.id}
                  data-density={slim ? "slim" : "comfortable"}
                  className={`flex cursor-default items-start gap-2 rounded-md px-2 ${slim ? "h-8 items-center" : "mb-1 py-2"} ${clip.id === active?.id ? "bg-primary/15" : "hover:bg-base-300"}`}
                  draggable={!clip.sensitive && !clip.vault}
                  onDragStart={(event) => {
                    // The web view's own drag can't carry files; hand over to AppKit.
                    event.preventDefault();
                    run(() => invoke("drag_clipboard_entry", { id: clip.id }));
                  }}
                  onClick={(event) => clickRow(event, clip, index)}
                  onDoubleClick={() => use(clip, true)}
                  onMouseMove={() => slim && clip.id !== active?.id && setActiveId(clip.id)}
                >
                  <input
                    type="checkbox"
                    className="checkbox checkbox-xs shrink-0"
                    aria-label={`Select ${clip.preview.slice(0, 40)}`}
                    checked={selected.has(clip.id)}
                    onClick={(event) => event.stopPropagation()}
                    onChange={() => toggleSelected(clip.id)}
                  />
                  <span className="w-6 shrink-0 font-mono text-[10px] opacity-50">{index < 9 ? `⌘${index + 1}` : ""}</span>
                  <div className="min-w-0 flex-1">
                    <p className={`text-xs ${slim ? "truncate" : "line-clamp-3 whitespace-pre-wrap break-words"} ${MONO.has(clip.kind) ? "font-mono" : ""} ${clip.sensitive ? "italic opacity-60" : ""}`}>
                      {clip.preview}
                    </p>
                    {!slim && (
                      <div className="mt-1 flex flex-wrap items-center gap-1 text-[10px] opacity-70">
                        <span className="badge badge-ghost badge-xs">{clip.kind}</span>
                        {chips(clip)}
                        <span className="ml-auto">{clip.pinned ? "★ " : ""}{clip.source?.app_name} · {age(clip.created_ms)}</span>
                      </div>
                    )}
                  </div>
                  {slim && <span className="shrink-0 text-[10px] opacity-50">{clip.pinned ? "★ " : ""}{age(clip.created_ms)}</span>}
                </li>
              ))}
              {!visible.length && <li className="p-6 text-center text-xs opacity-60">No clips match.</li>}
            </ul>

            {bulkOpen && chosen.length >= 2 && (
              <div className="absolute inset-x-2 bottom-12 rounded-lg border border-base-content/20 bg-base-100 p-3 shadow-xl" role="dialog" aria-label="Bulk tag">
                <p className="mb-2 text-xs opacity-60">● on all · ◐ on some (click to apply to all)</p>
                <div className="mb-2 flex max-h-32 flex-wrap gap-1 overflow-y-auto">
                  {bulkTags.map((name) => {
                    const count = chosen.filter((c) => c.labels.includes(name)).length;
                    const all = count === chosen.length;
                    return (
                      <button
                        key={name}
                        className={`btn btn-xs ${all ? "btn-primary" : ""}`}
                        onClick={() => setTagOn(chosen.map((c) => c.id), name, !all)}
                      >
                        {all ? "●" : count ? "◐" : "+"} #{name}
                      </button>
                    );
                  })}
                </div>
                <TagInput id="bulk-tag" onDone={backToList} onAdd={(name) => setTagOn(chosen.map((c) => c.id), name, true)} />
              </div>
            )}
            {chosen.length >= 2 && (
              <div className="flex items-center gap-2 border-t border-base-content/10 p-2 text-xs" data-testid="bulk-bar">
                <span className="font-semibold">{chosen.length} selected</span>
                <button className="btn btn-primary btn-xs ml-auto" onClick={openTagBox}>Tag (⌘T)</button>
                <button className="btn btn-xs" onClick={() => copyCombined(chosen.map((c) => c.id))}>Copy combined (⌘C)</button>
                <button className="btn btn-xs" onClick={() => voice(chosen.map((c) => c.id))}>{listening ? "Stop" : "🎙 Voice tag"}</button>
                <button className="btn btn-xs" onClick={() => copyContext(chosen.map((c) => c.id))}>As context</button>
                <button className="btn btn-ghost btn-xs" onClick={() => setSelected(new Set())}>Clear</button>
              </div>
            )}
          </section>

          <aside className="flex w-1/2 min-w-0 flex-col" aria-label="Inspector">
            <div role="tablist" className="tabs tabs-bordered tabs-sm px-2 pt-1">
              <button role="tab" aria-selected={tab === "preview"} className={`tab ${tab === "preview" ? "tab-active" : ""}`} onClick={() => setTab("preview")}>
                Preview &amp; Transforms
              </button>
              <button role="tab" aria-selected={tab === "pocket"} className={`tab ${tab === "pocket" ? "tab-active" : ""}`} onClick={() => setTab("pocket")}>
                {pocket?.name ?? "Pocket"} ({pocket?.items.length ?? 0})
              </button>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto p-3">
              {tab === "pocket" ? (
                <>
                  <div className="mb-2 flex gap-2">
                    <select
                      className="select select-bordered select-xs min-w-0 flex-1"
                      aria-label="Active Pocket"
                      value={pocket?.id ?? ""}
                      onChange={(event) => pocketAction("set_active_pocket", { pocket: Number(event.target.value) })}
                    >
                      {pockets.map((p) => <option key={p.id} value={p.id}>{p.name} ({p.items.length})</option>)}
                    </select>
                    <input
                      data-field
                      id="new-pocket"
                      className="input input-bordered input-xs w-32"
                      placeholder="New Pocket"
                      aria-label="New Pocket name"
                      value={newPocket}
                      onChange={(event) => setNewPocket(event.target.value)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter" && newPocket.trim()) {
                          pocketAction("create_pocket", { name: newPocket });
                          setNewPocket("");
                        }
                      }}
                    />
                  </div>
                  <ul className="space-y-1" aria-label="Pocket">
                    {pocketClips.map((clip) => (
                      <li key={clip.id} className="flex items-center gap-2 rounded-md bg-base-100 px-2 py-1 text-xs">
                        <span className="min-w-0 flex-1 truncate">{clip.preview}</span>
                        <button className="btn btn-ghost btn-xs" aria-label={`Remove ${clip.preview.slice(0, 40)} from Pocket`} onClick={() => togglePocket(clip)}>×</button>
                      </li>
                    ))}
                  </ul>
                  {pocket && (
                    <>
                      <label className="mt-3 flex items-center gap-2 text-xs">
                        <span className="opacity-60">Separator (\n is a new line)</span>
                        <input
                          data-field
                          key={`${pocket.id}:${pocket.delimiter}`}
                          className="input input-bordered input-xs w-24 font-mono"
                          aria-label="Separator"
                          defaultValue={pocket.delimiter.replace(/\n/g, "\\n")}
                          onBlur={(event) => {
                            const delimiter = event.target.value.replace(/\\n/g, "\n");
                            if (delimiter !== pocket.delimiter) pocketAction("set_pocket_delimiter", { pocket: pocket.id, delimiter });
                          }}
                        />
                      </label>
                      <div className="mt-3 flex flex-wrap gap-2">
                        <button className="btn btn-primary btn-sm" disabled={!pocketClips.length} onClick={() => run(() => invoke("use_pocket_combined", { pocket: pocket.id, paste: true }))}>
                          Paste combined
                        </button>
                        <button className="btn btn-sm" disabled={!pocketClips.length} onClick={() => run(async () => {
                          await invoke("use_pocket_combined", { pocket: pocket.id, paste: false });
                          setMessage(`Copied ${pocketClips.length} clips as one`);
                        })}>Copy combined</button>
                        <button className="btn btn-sm" disabled={!pocketClips.length} onClick={() => run(() => invoke("start_pocket_sequence", { pocket: pocket.id }))}>
                          Paste one by one
                        </button>
                        <button className="btn btn-sm" disabled={!pocketClips.length} onClick={() => copyContext(pocketClips.map((c) => c.id))}>
                          Copy as context
                        </button>
                        {pocket.id !== 1 && (
                          <button className="btn btn-ghost btn-sm ml-auto" onClick={() => pocketAction("delete_pocket", { pocket: pocket.id })}>Delete Pocket</button>
                        )}
                      </div>
                    </>
                  )}
                </>
              ) : !active ? null : active.vault ? (
                <>
                  <p className="mb-2 text-xs opacity-60">
                    Encrypted. {vaultOpen ? "Unlocked; locks after 2 minutes unused." : "Unlock with Touch ID to paste or copy."}
                  </p>
                  <div className="mb-2 flex flex-wrap gap-1">{chips(active)}</div>
                  <div className="flex flex-wrap gap-2">
                    {vaultOpen ? (
                      <>
                        <button className="btn btn-primary btn-xs" onClick={() => use(active, true)}>Paste</button>
                        <button className="btn btn-xs" onClick={() => use(active, false)}>Copy</button>
                        <button className="btn btn-xs" onClick={() => run(() => invoke("lock_vault"))}>Lock</button>
                      </>
                    ) : (
                      <button className="btn btn-primary btn-xs" onClick={unlockVault}>Unlock Vault</button>
                    )}
                    <button
                      className="btn btn-ghost btn-xs ml-auto"
                      onClick={() => {
                        // There is no other copy, so ask twice.
                        if (confirmDelete !== active.id) return setConfirmDelete(active.id);
                        setConfirmDelete(null);
                        pocketAction("delete_clipboard_entry", { id: active.id });
                      }}
                    >
                      {confirmDelete === active.id ? "Delete for good" : "Delete"}
                    </button>
                  </div>
                </>
              ) : active.sensitive ? (
                <p className="text-xs opacity-60">Likely a password or token, so its text was never stored.</p>
              ) : (
                <>
                  <p className="mb-1 flex justify-between text-xs opacity-60">
                    <span>{active.kind}{shown ? " · transformed" : ""}</span>
                    <span>{active.source?.app_name}</span>
                  </p>
                  {active.kind === "Image" ? (
                    picture?.id === active.id && (
                      <img src={picture.url} alt={active.preview} className="max-h-56 w-full rounded-md bg-base-100 object-contain" />
                    )
                  ) : (
                  <pre data-testid="clip-text" className={`max-h-56 overflow-auto whitespace-pre-wrap break-words rounded-md bg-base-100 p-2 text-xs ${MONO.has(active.kind) || shown ? "font-mono" : "font-sans"}`}>
                    {shown?.value ?? fullText ?? active.preview}
                  </pre>
                  )}
                  <div className="mt-2 flex flex-wrap gap-2">
                    <button className="btn btn-primary btn-xs" onClick={() => use(active, true, shown?.transform)}>Paste</button>
                    <button className="btn btn-xs" onClick={() => use(active, false, shown?.transform)}>Copy</button>
                    <button className="btn btn-xs" onClick={() => voice([active.id])}>{listening ? "Stop listening" : "🎙 Voice"}</button>
                    <button className="btn btn-xs" onClick={() => togglePocket(active)}>{pocket?.items.includes(active.id) ? "Remove from Pocket" : "Add to Pocket"}</button>
                    <button className="btn btn-ghost btn-xs ml-auto" onClick={() => run(async () => {
                      await invoke("delete_clipboard_entry", { id: active.id });
                      load();
                    })}>Delete</button>
                  </div>

                  <h3 className="mb-1 mt-4 text-xs font-semibold uppercase opacity-60">Tags</h3>
                  <div className="flex flex-wrap items-center gap-1">
                    {active.labels.map((label) => (
                      <span key={label} className="badge badge-outline badge-sm gap-1">
                        {active.ai.includes(label) && <span aria-hidden="true">✨</span>}#{label}
                        {active.ai.includes(label) && (
                          <button aria-label={`Keep suggested tag ${label}`} onClick={() => setTagOn([active.id], label, true)}>✓</button>
                        )}
                        <button aria-label={`Remove tag ${label}`} onClick={() => setTagOn([active.id], label, false)}>×</button>
                      </span>
                    ))}
                    <TagInput id="inline-tag" onDone={backToList} onAdd={(name) => setTagOn([active.id], name, true)} />
                  </div>

                  {(active.kind === "Image" || active.kind === "File") && (
                    <div className="mt-3 flex flex-wrap gap-2">
                      {active.kind === "Image" && (
                        <>
                          <button className="btn btn-xs" onClick={() => readText(active, true)}>Extract text (⌘O)</button>
                          <button className="btn btn-xs" onClick={() => readText(active, false)}>Copy OCR text only</button>
                        </>
                      )}
                      <button className="btn btn-xs" onClick={() => run(() => invoke("quick_look_clipboard_entry", { id: active.id }))}>
                        Quick Look (⌘Y)
                      </button>
                    </div>
                  )}

                  {active.kind !== "Image" && active.kind !== "File" && (
                  <>
                  <h3 className="mb-1 mt-4 text-xs font-semibold uppercase opacity-60">Transforms</h3>
                  <div className="grid grid-cols-2 gap-1">
                    {TRANSFORMS.map(({ id, label }) => (
                      <button
                        key={id}
                        className={`btn btn-xs justify-start ${shown?.transform === id ? "btn-primary" : ""}`}
                        onClick={() => transform(active, id)}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                  </>
                  )}
                </>
              )}
            </div>
          </aside>
        </div>
      )}

      <footer className="flex gap-3 border-t border-base-content/10 px-3 py-1 text-[10px] opacity-70">
        <span>↑↓ Move</span><span>⇧↑↓ Select</span><span>↵ Paste</span><span>⌘K Actions</span><span>⌘A All</span><span>⌘T Tag</span><span>⌘P Pocket</span><span>Esc Close</span>
        {remaining > 0 && (
          <button className="underline" onClick={() => run(() => invoke("stop_sequence"))}>Stop sequence ({remaining} left)</button>
        )}
        {(query || type !== "all" || tag !== "all") && visible.length > 0 && (
          <button className="underline" onClick={() => copyContext(visible.map((c) => c.id))}>Copy results as context</button>
        )}
        <span className="ml-auto text-warning" role="status">{message}</span>
      </footer>
    </main>
  );
}
