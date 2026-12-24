// ⌘K: every popup action, found by typing.

import { useState } from "react";

export type Action = { label: string; keys?: string; run: () => void };

export function Palette({ actions, onClose }: { actions: Action[]; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const found = actions.filter((action) => words.every((word) => action.label.toLowerCase().includes(word)));
  const index = Math.min(at, Math.max(found.length - 1, 0));

  function choose(action: Action | undefined) {
    if (!action) return;
    onClose();
    action.run();
  }

  return (
    <div className="absolute inset-x-8 top-12 z-10 rounded-lg border border-base-content/20 bg-base-100 p-2 shadow-2xl" role="dialog" aria-label="Actions">
      <input
        data-palette
        autoFocus
        className="input input-bordered input-sm w-full"
        placeholder="What do you want to do?"
        aria-label="Find an action"
        value={query}
        onChange={(event) => {
          setQuery(event.target.value);
          setAt(0);
        }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            const step = event.key === "ArrowDown" ? 1 : -1;
            setAt((index + step + found.length) % Math.max(found.length, 1));
          } else if (event.key === "Enter") {
            event.preventDefault();
            choose(found[index]);
          }
        }}
      />
      <ul className="mt-1 max-h-64 overflow-y-auto" aria-label="Matching actions">
        {found.map((action, i) => (
          <li
            key={action.label}
            ref={i === index ? (node) => node?.scrollIntoView({ block: "nearest" }) : undefined}
            aria-current={i === index}
            className={`flex cursor-pointer justify-between gap-2 rounded px-2 py-1 text-xs ${i === index ? "bg-primary/20" : ""}`}
            onMouseMove={() => setAt(i)}
            onClick={() => choose(action)}
          >
            <span className="truncate">{action.label}</span>
            <span className="shrink-0 opacity-50">{action.keys}</span>
          </li>
        ))}
        {!found.length && <li className="px-2 py-1 text-xs opacity-60">No action matches.</li>}
      </ul>
    </div>
  );
}
