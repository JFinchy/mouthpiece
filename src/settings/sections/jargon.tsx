import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { notifyError } from "../../ui/toast";

// Jargon: flash cards for terms and phrases (see `jargon.rs`).

export type JargonCard = {
  id: string;
  term: string;
  aka: string[];
  definition: string;
  tags: string[];
  level: number;
  due: number;
  reviews: number;
  lapses: number;
  added: number;
};

type Grade = { score: number; feedback: string };

const ALL = "All";
const BOXES = 6;

function isDue(card: JargonCard, now: number): boolean {
  return card.due <= now;
}

function shuffle<T>(items: T[]): T[] {
  const out = [...items];
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

export function JargonSection() {
  const [cards, setCards] = useState<JargonCard[] | null>(null);
  const [tag, setTag] = useState(ALL);
  const [query, setQuery] = useState("");
  const [quiz, setQuiz] = useState<JargonCard[] | null>(null);

  function load() {
    invoke<JargonCard[]>("get_jargon_deck")
      .then(setCards)
      .catch((err) => notifyError("get_jargon_deck", err));
  }
  useEffect(load, []);

  const now = Math.floor(Date.now() / 1000);
  const tags = useMemo(() => {
    const seen = new Set<string>();
    for (const c of cards ?? []) for (const t of c.tags) seen.add(t);
    return [ALL, ...[...seen].sort()];
  }, [cards]);
  const inTag = (cards ?? []).filter((c) => tag === ALL || c.tags.includes(tag));
  const due = inTag.filter((c) => isDue(c, now));

  if (cards === null) return null;

  if (quiz) {
    return (
      <Quiz
        queue={quiz}
        onReviewed={(card) => setCards((cs) => (cs ?? []).map((c) => (c.id === card.id ? card : c)))}
        onDone={() => {
          setQuiz(null);
          load();
        }}
      />
    );
  }

  const q = query.trim().toLowerCase();
  const shown = q
    ? inTag.filter(
        (c) =>
          c.term.toLowerCase().includes(q) ||
          c.aka.some((a) => a.toLowerCase().includes(q)) ||
          c.definition.toLowerCase().includes(q),
      )
    : inTag;

  return (
    <div className="mb-4">
      <p className="mb-3 text-xs opacity-60">
        Terms and phrases to learn. Quiz yourself with flip cards, or explain a term out loud and let your local model
        grade it. Cards you know come back less often. Unusual spellings in your deck (like CRDT or PagedAttention) also
        help Whisper hear them.
      </p>

      <div className="mb-3 flex flex-wrap items-center gap-2">
        <button
          className="btn btn-sm btn-primary"
          disabled={inTag.length === 0}
          onClick={() => setQuiz(due.length > 0 ? shuffle(due) : shuffle(inTag).slice(0, 20))}
          data-testid="jargon-start"
        >
          {due.length > 0 ? `Quiz ${due.length} due` : "Practice anyway"}
        </button>
        <span className="text-xs opacity-60" data-testid="jargon-counts">
          {inTag.length.toLocaleString("en-US")} {inTag.length === 1 ? "card" : "cards"} ·{" "}
          {due.length.toLocaleString("en-US")} due
        </span>
      </div>

      {tags.length > 1 && (
        <div className="mb-3 flex flex-wrap gap-1" role="group" aria-label="Filter by tag">
          {tags.map((t) => (
            <button
              key={t}
              className={`btn btn-xs ${t === tag ? "btn-primary" : "btn-ghost"}`}
              aria-pressed={t === tag}
              onClick={() => setTag(t)}
            >
              {t}
            </button>
          ))}
        </div>
      )}

      <AddCard onAdded={load} />
      <ImportCards onImported={load} />

      <input
        className="input input-sm mb-2 w-full"
        placeholder="Search your deck"
        aria-label="Search your deck"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
      <ul className="flex flex-col divide-y divide-base-content/10" data-testid="jargon-list">
        {shown.map((c) => (
          <CardRow key={c.id} card={c} now={now} onChange={load} />
        ))}
        {shown.length === 0 && <li className="py-2 text-xs opacity-60">No cards match.</li>}
      </ul>
    </div>
  );
}

function AddCard({ onAdded }: { onAdded: () => void }) {
  const [term, setTerm] = useState("");
  const [definition, setDefinition] = useState("");
  const [tags, setTags] = useState("");
  const [error, setError] = useState<string | null>(null);

  function add() {
    if (!term.trim()) return;
    invoke("add_jargon_card", {
      term,
      definition,
      tags: tags.split(",").map((t) => t.trim()).filter(Boolean),
    })
      .then(() => {
        setTerm("");
        setDefinition("");
        setError(null);
        onAdded();
      })
      .catch((err) => setError(String(err)));
  }

  return (
    <div className="mb-3 flex flex-col gap-1 border-b border-base-content/10 pb-3">
      <label className="text-xs font-medium opacity-70">Add a card</label>
      <div className="flex gap-2">
        <input
          className="input input-sm flex-1"
          placeholder="Term or phrase (e.g. defined process)"
          aria-label="Term or phrase"
          value={term}
          onChange={(e) => setTerm(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
        />
        <input
          className="input input-sm w-36"
          placeholder="Tags, comma separated"
          aria-label="Tags"
          value={tags}
          onChange={(e) => setTags(e.target.value)}
        />
      </div>
      <textarea
        className="textarea textarea-sm w-full"
        rows={2}
        placeholder="What it means (optional; you can fill it in later)"
        aria-label="Definition"
        value={definition}
        onChange={(e) => setDefinition(e.target.value)}
      />
      <div className="flex items-center gap-2">
        <button className="btn btn-sm" onClick={add} disabled={!term.trim()}>
          Add card
        </button>
        {error && (
          <span className="text-xs text-error" role="alert">
            {error}
          </span>
        )}
      </div>
    </div>
  );
}

function ImportCards({ onImported }: { onImported: () => void }) {
  const [text, setText] = useState("");
  const [result, setResult] = useState<string | null>(null);

  function importText() {
    invoke<{ added: number; skipped: number }>("import_jargon", { text })
      .then((r) => {
        setResult(
          `Added ${r.added} card${r.added === 1 ? "" : "s"}` +
            (r.skipped ? `, skipped ${r.skipped} already in your deck.` : "."),
        );
        setText("");
        onImported();
      })
      .catch((err) => setResult(String(err)));
  }

  return (
    <details className="mb-3 text-xs">
      <summary className="cursor-pointer opacity-70">Paste a list</summary>
      <p className="mt-1 opacity-60">
        One per line, like <code>Blast radius — how much breaks when something fails</code>, or just the phrase. Lists
        copied from a page as <code>Term (TAGS) — definition</code> work too, tags included.
      </p>
      <textarea
        className="textarea textarea-sm mt-1 w-full"
        rows={4}
        aria-label="List to import"
        value={text}
        onChange={(e) => setText(e.target.value)}
      />
      <div className="mt-1 flex items-center gap-2">
        <button className="btn btn-sm" onClick={importText} disabled={!text.trim()}>
          Import
        </button>
        {result && <span data-testid="jargon-import-result">{result}</span>}
      </div>
    </details>
  );
}

function LevelDots({ level }: { level: number }) {
  return (
    <span className="flex gap-0.5" aria-label={`Box ${level} of ${BOXES}`} title={`Box ${level} of ${BOXES}`}>
      {Array.from({ length: BOXES }, (_, i) => (
        <span key={i} className={`h-1.5 w-1.5 rounded-full ${i < level ? "bg-primary" : "bg-base-content/15"}`} />
      ))}
    </span>
  );
}

function CardRow({ card, now, onChange }: { card: JargonCard; now: number; onChange: () => void }) {
  const [editing, setEditing] = useState(false);
  const [term, setTerm] = useState(card.term);
  const [definition, setDefinition] = useState(card.definition);
  const [tags, setTags] = useState(card.tags.join(", "));
  const [error, setError] = useState<string | null>(null);

  function save() {
    invoke("update_jargon_card", {
      id: card.id,
      term,
      definition,
      tags: tags.split(",").map((t) => t.trim()).filter(Boolean),
    })
      .then(() => {
        setEditing(false);
        setError(null);
        onChange();
      })
      .catch((err) => setError(String(err)));
  }

  function remove() {
    invoke("delete_jargon_card", { id: card.id })
      .then(onChange)
      .catch((err) => notifyError("delete_jargon_card", err));
  }

  if (editing) {
    return (
      <li className="flex flex-col gap-1 py-2">
        <input className="input input-sm" aria-label="Term" value={term} onChange={(e) => setTerm(e.target.value)} />
        <textarea
          className="textarea textarea-sm"
          rows={3}
          aria-label="Definition"
          value={definition}
          onChange={(e) => setDefinition(e.target.value)}
        />
        <input className="input input-sm" aria-label="Tags" value={tags} onChange={(e) => setTags(e.target.value)} />
        <div className="flex items-center gap-2">
          <button className="btn btn-xs btn-primary" onClick={save}>
            Save
          </button>
          <button className="btn btn-xs btn-ghost" onClick={() => setEditing(false)}>
            Cancel
          </button>
          {error && (
            <span className="text-xs text-error" role="alert">
              {error}
            </span>
          )}
        </div>
      </li>
    );
  }

  return (
    <li className="group flex items-start gap-3 py-2 text-xs">
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-baseline gap-x-2">
          <span className="font-semibold">{card.term}</span>
          {card.aka.length > 0 && <span className="opacity-50">{card.aka.join(" · ")}</span>}
          {card.tags.map((t) => (
            <span key={t} className="badge badge-ghost badge-xs">
              {t}
            </span>
          ))}
        </div>
        <p className={`mt-0.5 line-clamp-2 ${card.definition ? "opacity-70" : "italic opacity-40"}`}>
          {card.definition || "No definition yet"}
        </p>
      </div>
      <div className="flex shrink-0 flex-col items-end gap-1">
        <LevelDots level={card.level} />
        {isDue(card, now) && <span className="text-[10px] uppercase tracking-wide text-primary">due</span>}
        <span className="flex gap-1 opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100">
          <button className="btn btn-ghost btn-xs" onClick={() => setEditing(true)} aria-label={`Edit ${card.term}`}>
            Edit
          </button>
          <button className="btn btn-ghost btn-xs" onClick={remove} aria-label={`Delete ${card.term}`}>
            Delete
          </button>
        </span>
      </div>
    </li>
  );
}

const GRADE_LABEL = ["Not quite", "Partly", "Nailed it"];
const GRADE_CLASS = ["badge-error", "badge-warning", "badge-success"];

function Quiz({
  queue: initial,
  onReviewed,
  onDone,
}: {
  queue: JargonCard[];
  onReviewed: (card: JargonCard) => void;
  onDone: () => void;
}) {
  const [queue, setQueue] = useState(initial);
  const [index, setIndex] = useState(0);
  const [flipped, setFlipped] = useState(false);
  const [explanation, setExplanation] = useState("");
  const [listening, setListening] = useState(false);
  const [grading, setGrading] = useState(false);
  const [grade, setGrade] = useState<Grade | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tally, setTally] = useState({ knew: 0, again: 0 });
  // A missed card comes back once at the end of this session.
  const [requeued, setRequeued] = useState<Set<string>>(new Set());

  const card = queue[index];
  const finished = index >= queue.length;

  function answer(knew: boolean) {
    if (!card) return;
    invoke<JargonCard>("review_jargon_card", { id: card.id, knew })
      .then(onReviewed)
      .catch((err) => notifyError("review_jargon_card", err));
    setTally((t) => (knew ? { ...t, knew: t.knew + 1 } : { ...t, again: t.again + 1 }));
    if (!knew && !requeued.has(card.id)) {
      setQueue((q) => [...q, card]);
      setRequeued((r) => new Set(r).add(card.id));
    }
    setIndex((i) => i + 1);
    setFlipped(false);
    setExplanation("");
    setGrade(null);
    setError(null);
  }

  function gradeIt(text: string) {
    if (!card || !text.trim()) return;
    setGrading(true);
    setError(null);
    invoke<Grade>("grade_jargon_explanation", { id: card.id, explanation: text })
      .then((g) => {
        setGrade(g);
        setFlipped(true);
      })
      .catch((err) => setError(String(err)))
      .finally(() => setGrading(false));
  }

  function explainAloud() {
    if (!card) return;
    setListening(true);
    setError(null);
    invoke<string>("listen_jargon_explanation", { term: card.term })
      .then((text) => {
        setExplanation(text);
        gradeIt(text);
      })
      .catch((err) => setError(String(err)))
      .finally(() => setListening(false));
  }

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "TEXTAREA" || target.tagName === "INPUT")) return;
      if (finished) return;
      if (e.key === " " && !flipped) {
        e.preventDefault();
        setFlipped(true);
      } else if (flipped && e.key === "1") {
        answer(false);
      } else if (flipped && e.key === "2") {
        answer(true);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  if (finished) {
    return (
      <div className="mb-4 flex flex-col items-start gap-2" data-testid="jargon-done">
        <p className="text-sm font-semibold">Session done</p>
        <p className="text-xs opacity-70">
          {tally.knew} got it · {tally.again} again
        </p>
        <button className="btn btn-sm" onClick={onDone}>
          Back to the deck
        </button>
      </div>
    );
  }

  return (
    <div className="mb-4" data-testid="jargon-quiz">
      <div className="mb-2 flex items-center justify-between text-xs opacity-60">
        <span>
          {index + 1} / {queue.length}
        </span>
        <button className="btn btn-ghost btn-xs" onClick={onDone}>
          End session
        </button>
      </div>

      <div className="rounded-box border border-base-content/15 bg-base-200/40 p-4">
        <p className="text-lg font-semibold leading-tight" data-testid="jargon-term">
          {card.term}
        </p>
        {card.aka.length > 0 && <p className="mt-0.5 text-xs opacity-50">{card.aka.join(" · ")}</p>}
        {card.tags.length > 0 && (
          <div className="mt-1 flex flex-wrap gap-1">
            {card.tags.map((t) => (
              <span key={t} className="badge badge-ghost badge-xs">
                {t}
              </span>
            ))}
          </div>
        )}

        {flipped ? (
          <div className="mt-3 border-t border-base-content/10 pt-3" data-testid="jargon-answer">
            {grade && (
              <div className="mb-2 flex items-start gap-2 text-xs" data-testid="jargon-grade">
                <span className={`badge badge-sm shrink-0 ${GRADE_CLASS[grade.score] ?? ""}`}>
                  {GRADE_LABEL[grade.score] ?? "Graded"}
                </span>
                <span className="opacity-80">{grade.feedback}</span>
              </div>
            )}
            <p className={`text-sm ${card.definition ? "" : "italic opacity-50"}`}>
              {card.definition || "No definition yet. Edit the card to add one."}
            </p>
          </div>
        ) : (
          <div className="mt-3 flex flex-col gap-2">
            <div className="flex flex-wrap gap-2">
              <button className="btn btn-sm" onClick={() => setFlipped(true)}>
                Flip <kbd className="kbd kbd-xs">Space</kbd>
              </button>
              <button
                className={`btn btn-sm ${listening ? "btn-primary" : ""}`}
                onClick={explainAloud}
                disabled={listening || grading}
              >
                {listening ? "Listening… stop with your shortcut" : grading ? "Grading…" : "Explain it aloud"}
              </button>
            </div>
            <textarea
              className="textarea textarea-sm w-full"
              rows={2}
              placeholder="Or type your explanation"
              aria-label="Your explanation"
              value={explanation}
              onChange={(e) => setExplanation(e.target.value)}
            />
            {explanation.trim() && !listening && (
              <button className="btn btn-xs self-start" onClick={() => gradeIt(explanation)} disabled={grading}>
                {grading ? "Grading…" : "Grade it"}
              </button>
            )}
            {error && (
              <p className="text-xs text-error" role="alert">
                {error}
              </p>
            )}
          </div>
        )}
      </div>

      {flipped && (
        <div className="mt-3 flex gap-2">
          <button className="btn btn-sm flex-1" onClick={() => answer(false)}>
            Again <kbd className="kbd kbd-xs">1</kbd>
          </button>
          <button className="btn btn-sm btn-primary flex-1" onClick={() => answer(true)}>
            Got it <kbd className="kbd kbd-xs">2</kbd>
          </button>
        </div>
      )}
    </div>
  );
}
