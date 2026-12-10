import { Fragment, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { VOCAB_BOOKS } from "../../vocabularyBooks";
import { notifyError } from "../../ui/toast";

export function VocabularyBooksSection({
  terms,
  onAdopt,
}: {
  terms: string[];
  onAdopt: (bookId: string, words: string[]) => void;
}) {
  const termSet = new Set(terms);

  return (
    <div className="mb-4 border-b border-base-content/10 pb-3">
      <label className="mb-1 block text-xs font-medium opacity-70">Vocabulary books</label>
      <p className="mb-2 text-xs opacity-50">
        Curated term bundles you can adopt in one click — each one merges into the list below,
        so you can prune anything you don't need afterward.
      </p>
      <div className="dw-book-grid">
        {VOCAB_BOOKS.map((book) => {
          const newWords = book.words.filter((w) => !termSet.has(w));
          const adopted = newWords.length === 0;
          return (
            <button
              key={book.id}
              type="button"
              className={`dw-book-card ${adopted ? "adopted" : ""}`}
              onClick={() => onAdopt(book.id, newWords)}
              disabled={adopted}
            >
              <span className="dw-book-title">
                <span className="dw-vlegend pointer-events-none !p-0" data-set={`book:${book.id}`} />
                {book.label}
              </span>
              <span className="dw-book-meta">
                {adopted ? `Adopted · ${book.words.length} words` : `${book.words.length} words — ${book.description}`}
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

type RepoFileStatus = {
  root: string;
  hash: string | null;
  vocabulary: string[];
  replacements: { from: string; to: string }[];
  trusted: boolean;
  error: string | null;
};
type ProjectStatus = { name: string; names: number; repo_file: RepoFileStatus | null } | null;

const REPO_FILE_EXAMPLE = `{
  "version": 1,
  "vocabulary": ["Tauri", "whisper.cpp"],
  "replacements": [{ "from": "post gress", "to": "Postgres" }]
}`;

// The repo's committed .mouthpiece.json: team vocabulary applies on its
// own; replacements change what's pasted, so they wait until you allow
// this exact version of the file.
function RepoFile({ status, onChange }: { status: RepoFileStatus; onChange: () => void }) {
  function setTrusted(trusted: boolean) {
    invoke("set_repo_config_trusted", { root: status.root, hash: status.hash ?? "", trusted })
      .then(onChange)
      .catch((err) => {
        notifyError("Couldn't change the repo file setting", err);
        // The file may have changed on disk; show its current contents.
        onChange();
      });
  }
  if (status.error) {
    return (
      <p className="mt-1 text-xs text-warning" data-testid="repo-file">
        {status.error}
      </p>
    );
  }
  const replacementCount = `${status.replacements.length} ${status.replacements.length === 1 ? "replacement" : "replacements"}`;
  return (
    <div className="mt-2 rounded border border-base-content/10 p-2 text-xs" data-testid="repo-file">
      <p className="font-medium">Team settings from .mouthpiece.json</p>
      <p className="opacity-60">
        {status.vocabulary.length} vocabulary {status.vocabulary.length === 1 ? "term" : "terms"}, used automatically.
        {status.replacements.length > 0 &&
          (status.trusted
            ? ` ${replacementCount}, allowed.`
            : ` ${replacementCount}, off until you allow them:`)}
      </p>
      {status.replacements.length > 0 && !status.trusted && (
        <ul className="my-1 list-disc pl-4 font-mono text-[11px]" data-testid="repo-replacements">
          {status.replacements.map((r) => (
            <li key={r.from}>
              “{r.from}” → {r.to}
            </li>
          ))}
        </ul>
      )}
      {status.replacements.length > 0 &&
        (status.trusted ? (
          <button className="btn btn-ghost btn-xs mt-1" onClick={() => setTrusted(false)}>
            Turn off its replacements
          </button>
        ) : (
          <button className="btn btn-xs mt-1" onClick={() => setTrusted(true)} data-testid="allow-repo-replacements">
            Allow these replacements
          </button>
        ))}
      <p className="mt-1 opacity-50">Your own vocabulary and replacements win over the repo's.</p>
    </div>
  );
}

type AiTermGroup = { label: string; names: string[] };

// Built-in AI names (see `ai_terms.rs`): spelled the way their makers write
// them, without taking room from the user's own list.
function AiTermsToggle() {
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [groups, setGroups] = useState<AiTermGroup[]>([]);

  useEffect(() => {
    invoke<boolean>("get_ai_terms_enabled")
      .then(setEnabled)
      .catch((err) => notifyError("get_ai_terms_enabled", err));
    invoke<AiTermGroup[]>("get_ai_terms")
      .then(setGroups)
      .catch((err) => notifyError("get_ai_terms", err));
  }, []);

  function toggle(next: boolean) {
    setEnabled(next);
    invoke("set_ai_terms_enabled", { enabled: next }).catch((err) => {
      setEnabled(!next);
      notifyError("set_ai_terms_enabled", err);
    });
  }

  if (enabled === null) return null;
  return (
    <div className="mb-4 border-b border-base-content/10 pb-3">
      <label className="flex items-center gap-1.5 text-xs">
        <input
          type="checkbox"
          className="checkbox checkbox-xs"
          checked={enabled}
          onChange={(e) => toggle(e.target.checked)}
        />
        Spell AI and Git terms correctly
      </label>
      <p className="mt-1 text-xs opacity-60">
        Models, companies and tools come out the way their makers write them: "cloud opus 5.5" becomes Claude Opus
        5.5, "GPT 6.2 soul" becomes GPT-6.2 Sol, "olama" becomes Ollama, "ghprcreate" becomes gh pr create. Your own
        vocabulary and replacements still win.
      </p>
      {groups.length > 0 && (
        <details className="mt-1 text-xs opacity-60" data-testid="ai-terms-list">
          <summary className="cursor-pointer">What's included</summary>
          <dl className="mt-1 space-y-1">
            {groups.map((g) => (
              <div key={g.label}>
                <dt className="font-medium">{g.label}</dt>
                <dd>{g.names.join(", ")}</dd>
              </div>
            ))}
          </dl>
        </details>
      )}
    </div>
  );
}

// Names from the repo open in the frontmost terminal or editor. Found and
// read on this Mac when you start dictating; kept in memory only.
function ProjectNamesToggle() {
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [status, setStatus] = useState<ProjectStatus>(null);

  useEffect(() => {
    invoke<boolean>("get_project_names_enabled")
      .then(setEnabled)
      .catch((err) => notifyError("get_project_names_enabled", err));
    loadStatus();
  }, []);

  function loadStatus() {
    invoke<ProjectStatus>("get_project_status")
      .then(setStatus)
      .catch((err) => notifyError("get_project_status", err));
  }

  function toggle(next: boolean) {
    setEnabled(next);
    invoke("set_project_names_enabled", { enabled: next }).catch((err) => {
      setEnabled(!next);
      notifyError("set_project_names_enabled", err);
    });
  }

  if (enabled === null) return null;
  return (
    <div className="mb-4 border-b border-base-content/10 pb-3">
      <label className="flex items-center gap-1.5 text-xs">
        <input
          type="checkbox"
          className="checkbox checkbox-xs"
          checked={enabled}
          onChange={(e) => toggle(e.target.checked)}
        />
        Use names from your project
      </label>
      <p className="mt-1 text-xs opacity-60">
        In a terminal or editor, Mouthpiece reads the file, function and package names of the project you're in, so
        "the paste text function in the paste file" comes out as <code>paste_text</code> and{" "}
        <code>@src-tauri/src/paste.rs</code>. It all stays on this Mac, in memory only.
      </p>
      {enabled && (
        <p className="mt-1 text-xs opacity-60" data-testid="project-status">
          {status
            ? `Last project: ${status.name} · ${status.names.toLocaleString("en-US")} names`
            : "No project yet. It's picked up the next time you dictate in a terminal or editor inside a project."}
        </p>
      )}
      {enabled && status?.repo_file && <RepoFile status={status.repo_file} onChange={loadStatus} />}
      {enabled && status && !status.repo_file && (
        <details className="mt-1 text-xs opacity-60">
          <summary className="cursor-pointer">Share vocabulary with your team</summary>
          <p className="mt-1">
            Commit a <code>.mouthpiece.json</code> to the repo's root and everyone using Mouthpiece there gets it:
          </p>
          <pre className="mt-1 overflow-auto rounded bg-base-300/50 p-2 text-[11px]">{REPO_FILE_EXAMPLE}</pre>
        </details>
      )}
    </div>
  );
}

type CorrectionSuggestion = { from: string; to: string; source: "edit" | "original"; count: number };
type Replacement = { from: string; to: string };

function suggestionText(s: CorrectionSuggestion): string {
  return s.source === "edit"
    ? `You've corrected '${s.from}' to '${s.to}' ${s.count} times. Add it?`
    : `Refinement changed '${s.to}' to '${s.from}' and you restored it ${s.count} times. Add it?`;
}

export type TermOrigin = { source: string; added_ms: number };

/// The sets a vocabulary term can come from, in legend and "By set"
/// order: your own words last, next to the box that adds them. Colours
/// are in App.css (`[data-set=…]`).
export const VOCAB_SETS: { id: string; label: string }[] = [
  { id: "starter", label: "Starter" },
  ...VOCAB_BOOKS.map((b) => ({ id: `book:${b.id}`, label: b.label })),
  { id: "learned", label: "Learned" },
  { id: "agent", label: "From agents" },
  { id: "earlier", label: "Added earlier" },
  { id: "custom", label: "Yours" },
];

const SET_LABEL = Object.fromEntries(VOCAB_SETS.map((s) => [s.id, s.label]));

/// The set `term` belongs to. Terms saved before origins were kept fall
/// back to the first book that has them, else "earlier".
export function setOf(term: string, origins: Record<string, TermOrigin>): string {
  const source = origins[term]?.source;
  if (source && source in SET_LABEL) return source;
  const book = VOCAB_BOOKS.find((b) => b.words.includes(term));
  return book ? `book:${book.id}` : "earlier";
}

export type VocabSort = "added" | "newest" | "az" | "set";
const SORTS: { id: VocabSort; label: string }[] = [
  { id: "added", label: "Order added (newest last)" },
  { id: "newest", label: "Newest first" },
  { id: "az", label: "A to Z" },
  { id: "set", label: "By set" },
];
const SORT_KEY = "dw.vocabularySort";

export function sortTerms(terms: string[], sort: VocabSort, origins: Record<string, TermOrigin>): string[] {
  switch (sort) {
    case "newest":
      return [...terms].reverse();
    case "az":
      return [...terms].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }));
    case "set": {
      const order = VOCAB_SETS.map((s) => s.id);
      // Stable: within a set, terms keep the order they were added.
      return [...terms].sort((a, b) => order.indexOf(setOf(a, origins)) - order.indexOf(setOf(b, origins)));
    }
    default:
      return terms;
  }
}

function addedLabel(origin: TermOrigin | undefined): string {
  if (!origin || origin.added_ms === 0) return "";
  return `, added ${new Date(origin.added_ms).toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" })}`;
}

function VocabularyList({
  terms,
  origins,
  highlight,
  onRemove,
}: {
  terms: string[];
  origins: Record<string, TermOrigin>;
  highlight: string | null;
  onRemove: (term: string) => void;
}) {
  const [sort, setSort] = useState<VocabSort>(() => {
    const saved = localStorage.getItem(SORT_KEY);
    return SORTS.some((s) => s.id === saved) ? (saved as VocabSort) : "added";
  });
  const [only, setOnly] = useState<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);

  const counts = new Map<string, number>();
  for (const term of terms) {
    const set = setOf(term, origins);
    counts.set(set, (counts.get(set) ?? 0) + 1);
  }
  const shown = sortTerms(terms, sort, origins).filter((t) => !only || setOf(t, origins) === only);
  // A filter on a set that's now empty would hide everything.
  useEffect(() => {
    if (only && !counts.has(only)) setOnly(null);
  });

  useEffect(() => {
    if (!highlight) return;
    if (only && setOf(highlight, origins) !== only) setOnly(null);
    listRef.current
      ?.querySelector<HTMLElement>(`[data-term="${CSS.escape(highlight)}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [highlight]);

  function chooseSort(next: VocabSort) {
    setSort(next);
    localStorage.setItem(SORT_KEY, next);
  }

  let lastSet: string | null = null;
  return (
    <>
      <div className="mb-2 flex flex-wrap items-center gap-1" role="group" aria-label="Show terms from">
        {VOCAB_SETS.filter((s) => counts.has(s.id)).map((s) => (
          <button
            key={s.id}
            type="button"
            className="dw-vlegend"
            data-set={s.id}
            aria-pressed={only === s.id}
            onClick={() => setOnly(only === s.id ? null : s.id)}
          >
            {s.label} <span className="opacity-60">{counts.get(s.id)}</span>
          </button>
        ))}
        <label className="ml-auto flex items-center gap-1 text-xs opacity-80">
          Sort
          <select
            className="select select-xs"
            value={sort}
            onChange={(e) => chooseSort(e.target.value as VocabSort)}
            aria-label="Sort vocabulary"
          >
            {SORTS.map((s) => (
              <option key={s.id} value={s.id}>
                {s.label}
              </option>
            ))}
          </select>
        </label>
      </div>
      <div ref={listRef} className="mb-1.5 flex flex-wrap gap-1" data-testid="vocabulary-terms">
        {shown.map((term) => {
          const set = setOf(term, origins);
          const heading = sort === "set" && set !== lastSet;
          lastSet = set;
          return (
            <Fragment key={term}>
              {heading && (
                <span className="mt-1 w-full text-[11px] font-medium opacity-60 first:mt-0">{SET_LABEL[set]}</span>
              )}
              <span
                className={`dw-vchip ${highlight === term ? "dw-vchip-new" : ""}`}
                data-set={set}
                data-term={term}
                title={`${SET_LABEL[set]}${addedLabel(origins[term])}`}
              >
                {term}
                <button className="opacity-60 hover:opacity-100" onClick={() => onRemove(term)} aria-label={`Remove ${term}`}>
                  ✕
                </button>
              </span>
            </Fragment>
          );
        })}
        {terms.length === 0 && <p className="text-xs opacity-60">No terms yet.</p>}
      </div>
    </>
  );
}

export function VocabularySection() {
  const [terms, setTerms] = useState<string[]>([]);
  const [origins, setOrigins] = useState<Record<string, TermOrigin>>({});
  const [highlight, setHighlight] = useState<string | null>(null);
  const [duplicateNote, setDuplicateNote] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [loading, setLoading] = useState(true);
  const [learn, setLearn] = useState(true);
  const [suggestions, setSuggestions] = useState<CorrectionSuggestion[]>([]);
  const [replacements, setReplacements] = useState<Replacement[]>([]);

  function refreshLearning() {
    Promise.all([
      invoke<CorrectionSuggestion[]>("get_correction_suggestions"),
      invoke<Replacement[]>("get_replacements"),
    ])
      .then(([found, rules]) => {
        setSuggestions(found);
        setReplacements(rules);
      })
      .catch((err) => notifyError("get_correction_suggestions", err));
  }

  function refreshOrigins() {
    invoke<Record<string, TermOrigin>>("get_vocabulary_origins")
      .then(setOrigins)
      .catch((err) => notifyError("get_vocabulary_origins", err));
  }

  // Outlines a term for a moment, e.g. the one just added.
  const highlightTimer = useRef<number | undefined>(undefined);
  function flash(term: string) {
    setHighlight(term);
    window.clearTimeout(highlightTimer.current);
    highlightTimer.current = window.setTimeout(() => setHighlight(null), 2500);
  }

  useEffect(() => {
    invoke<string[]>("get_vocabulary")
      .then(setTerms)
      .catch((err) => notifyError("get_vocabulary", err))
      .finally(() => setLoading(false));
    refreshOrigins();
    invoke<boolean>("get_learn_corrections")
      .then(setLearn)
      .catch((err) => notifyError("get_learn_corrections", err));
    refreshLearning();
    const unlisten = listen("corrections-updated", refreshLearning);
    // `mouthpiece vocab add` / MCP add_vocabulary change it from outside.
    const unlistenVocab = listen<string[]>("vocabulary-changed", (e) => {
      setTerms(e.payload);
      refreshOrigins();
    });
    return () => {
      unlisten.then((f) => f());
      unlistenVocab.then((f) => f());
    };
  }, []);

  function toggleLearn(enabled: boolean) {
    setLearn(enabled);
    invoke("set_learn_corrections", { enabled }).catch((err) => {
      notifyError("set_learn_corrections", err);
      setLearn(!enabled);
    });
  }

  function acceptSuggestion(s: CorrectionSuggestion) {
    setSuggestions((current) => current.filter((c) => c !== s));
    invoke("accept_correction_suggestion", { from: s.from, to: s.to, source: s.source })
      .then(() => invoke<string[]>("get_vocabulary"))
      .then(setTerms)
      .then(refreshOrigins)
      .then(refreshLearning)
      .catch((err) => notifyError("accept_correction_suggestion", err));
  }

  function dismissSuggestion(s: CorrectionSuggestion) {
    setSuggestions((current) => current.filter((c) => c !== s));
    invoke("dismiss_correction_suggestion", { from: s.from, to: s.to, source: s.source }).catch((err) =>
      notifyError("dismiss_correction_suggestion", err),
    );
  }

  function removeReplacement(rule: Replacement) {
    const next = replacements.filter((r) => r !== rule);
    setReplacements(next);
    invoke("set_replacements", { replacements: next }).catch((err) => notifyError("set_replacements", err));
  }

  /// Saves the list; `source` names the set of the terms being added.
  function save(next: string[], added: string[] = [], source = "custom") {
    setTerms(next);
    const addedOrigins = Object.fromEntries(added.map((t) => [t, source]));
    setOrigins((current) => {
      const kept = Object.fromEntries(Object.entries(current).filter(([t]) => next.includes(t)));
      for (const t of added) kept[t] ??= { source, added_ms: Date.now() };
      return kept;
    });
    invoke("set_vocabulary", { terms: next, origins: addedOrigins }).catch((err) => notifyError("set_vocabulary", err));
  }

  function addTerm() {
    const term = draft.trim();
    setDraft("");
    if (!term) return;
    const existing = terms.find((t) => t.toLowerCase() === term.toLowerCase());
    if (existing) {
      setDuplicateNote(`“${existing}” is already in the list (${SET_LABEL[setOf(existing, origins)]}).`);
      flash(existing);
      return;
    }
    setDuplicateNote(null);
    // New terms go at the end, the bottom of the "Order added" list.
    save([...terms, term], [term]);
    flash(term);
  }

  function removeTerm(term: string) {
    save(terms.filter((t) => t !== term));
  }

  function adoptBook(bookId: string, newWords: string[]) {
    if (newWords.length === 0) return;
    save([...terms, ...newWords], newWords, `book:${bookId}`);
  }

  return (
    <>
      <ProjectNamesToggle />
      <AiTermsToggle />
      {suggestions.length > 0 && (
        <div className="mb-3 flex flex-col gap-1" data-testid="correction-suggestions">
          {suggestions.map((s) => (
            <div
              key={`${s.source}:${s.from}:${s.to}`}
              className="flex items-center gap-2 rounded bg-base-100 px-2 py-1.5 text-xs"
            >
              <span className="flex-1">{suggestionText(s)}</span>
              <button className="btn btn-xs" onClick={() => acceptSuggestion(s)}>
                Add
              </button>
              <button className="btn btn-ghost btn-xs" onClick={() => dismissSuggestion(s)}>
                Dismiss
              </button>
            </div>
          ))}
        </div>
      )}
      {loading ? null : <VocabularyBooksSection terms={terms} onAdopt={adoptBook} />}
      <div className="mb-4 border-t border-base-content/10 pt-3">
        <label className="mb-1 block text-xs font-medium opacity-70">Vocabulary</label>
        {loading ? (
          <span className="loading loading-spinner loading-xs" />
        ) : (
          <>
            <VocabularyList terms={terms} origins={origins} highlight={highlight} onRemove={removeTerm} />
            <div className="flex gap-1.5">
              <input
                className="input input-sm flex-1"
                placeholder="Add a term (e.g. kubectl)"
                value={draft}
                onChange={(e) => {
                  setDraft(e.target.value);
                  setDuplicateNote(null);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") addTerm();
                }}
              />
              <button className="btn btn-sm" onClick={addTerm}>
                Add
              </button>
            </div>
            {duplicateNote && (
              <p className="mt-1 text-xs opacity-70" role="status">
                {duplicateNote}
              </p>
            )}
            <label className="mt-2 flex items-center gap-1.5 text-xs opacity-80">
              <input
                type="checkbox"
                className="checkbox checkbox-xs"
                checked={learn}
                onChange={(e) => toggleLearn(e.target.checked)}
              />
              Learn from my corrections
            </label>
            <p className="text-xs opacity-50">
              When you edit a History entry, repeated word fixes are suggested here. Only the changed words are kept, on this Mac.
            </p>
            {replacements.length > 0 && (
              <div className="mt-2 flex flex-wrap gap-1" data-testid="replacement-rules">
                {replacements.map((rule) => (
                  <span key={rule.from} className="badge badge-sm gap-1">
                    {rule.from} → {rule.to}
                    <button
                      className="opacity-60 hover:opacity-100"
                      onClick={() => removeReplacement(rule)}
                      aria-label={`Remove the ${rule.from} replacement`}
                    >
                      ✕
                    </button>
                  </span>
                ))}
              </div>
            )}
          </>
        )}
      </div>
    </>
  );
}

export type Snippet = { trigger: string; body: string };

export function SnippetsSection() {
  const [snippets, setSnippets] = useState<Snippet[]>([]);
  const [loading, setLoading] = useState(true);
  const [triggerDraft, setTriggerDraft] = useState("");
  const [bodyDraft, setBodyDraft] = useState("");
  const [editingIndex, setEditingIndex] = useState<number | null>(null);

  useEffect(() => {
    invoke<Snippet[]>("get_snippets")
      .then(setSnippets)
      .catch((err) => notifyError("get_snippets", err))
      .finally(() => setLoading(false));
  }, []);

  function save(next: Snippet[]) {
    setSnippets(next);
    invoke("set_snippets", { snippets: next }).catch((err) => notifyError("set_snippets", err));
  }

  function startEdit(index: number) {
    setEditingIndex(index);
    setTriggerDraft(snippets[index].trigger);
    setBodyDraft(snippets[index].body);
  }

  function cancelEdit() {
    setEditingIndex(null);
    setTriggerDraft("");
    setBodyDraft("");
  }

  function submit() {
    const trigger = triggerDraft.trim();
    const body = bodyDraft.trim();
    if (!trigger || !body) return;

    if (editingIndex !== null) {
      const next = snippets.slice();
      next[editingIndex] = { trigger, body };
      save(next);
    } else {
      if (snippets.some((s) => s.trigger.toLowerCase() === trigger.toLowerCase())) return;
      save([...snippets, { trigger, body }]);
    }
    cancelEdit();
  }

  function removeSnippet(index: number) {
    save(snippets.filter((_, i) => i !== index));
    if (editingIndex === index) cancelEdit();
  }

  return (
    <div className="mb-4 border-t border-base-content/10 pt-3">
      <label className="mb-1 block text-xs font-medium opacity-70">Snippets</label>
      <p className="mb-1.5 text-xs opacity-60">
        Say a trigger phrase by itself (e.g. "PR checklist") to paste its saved text instead.
      </p>
      {loading ? (
        <span className="loading loading-spinner loading-xs" />
      ) : (
        <>
          <div className="mb-2 flex flex-col gap-1.5">
            {snippets.map((s, i) => (
              <div key={i} className="flex items-start justify-between gap-2 rounded bg-base-100 px-2 py-1.5">
                <button className="flex-1 text-left" onClick={() => startEdit(i)}>
                  <div className="text-xs font-medium">{s.trigger}</div>
                  <div className="truncate text-xs opacity-60">{s.body.split("\n")[0]}</div>
                </button>
                <button
                  className="opacity-60 hover:opacity-100"
                  onClick={() => removeSnippet(i)}
                  aria-label={`Remove ${s.trigger}`}
                >
                  ✕
                </button>
              </div>
            ))}
            {snippets.length === 0 && <p className="text-xs opacity-60">No snippets yet.</p>}
          </div>
          <div className="flex flex-col gap-1.5">
            <input
              className="input input-sm"
              placeholder="Trigger phrase (e.g. standup update)"
              value={triggerDraft}
              onChange={(e) => setTriggerDraft(e.target.value)}
            />
            <textarea
              className="textarea textarea-sm"
              placeholder="Text to paste"
              rows={3}
              value={bodyDraft}
              onChange={(e) => setBodyDraft(e.target.value)}
            />
            <div className="flex gap-1.5">
              <button className="btn btn-sm flex-1" onClick={submit}>
                {editingIndex !== null ? "Save" : "Add"}
              </button>
              {editingIndex !== null && (
                <button className="btn btn-sm" onClick={cancelEdit}>
                  Cancel
                </button>
              )}
            </div>
          </div>
        </>
      )}
    </div>
  );
}
