# Jargon flash cards

Branch: `jargon-master`
Files changed: `src-tauri/src/jargon.rs` (new),
`src-tauri/resources/jargon_starter.json` (new), `cli_server.rs`
(`listen_with`), `llm.rs`, `stt.rs`, `lib.rs`,
`src/settings/sections/jargon.tsx` (new), `layouts.tsx`, `icons.tsx`,
`src/testing/mockBackend.ts`

## What to verify

A Settings page to learn terms with flip cards and spoken explanations
graded by the local LLM. The UI is tested against a mock backend; the real
deck file, a real dictation into "Explain it aloud", and real grading
need a human.

## Steps

1. Settings → Jargon. The deck shows 124 cards, all due. Try the tag
   buttons (AI, Engineering…) and the search box.
2. Add "defined process" with no definition. It appears with "No
   definition yet". Add "crdt": refused as already in your deck.
3. Paste a list → paste two lines, `Bikeshedding — arguing over trivia`
   and `Strangler fig — replacing a system piece by piece`. Import says
   "Added 1 card, skipped 1…".
4. Quiz: press Space to flip, 1 for Again, 2 for Got it. A missed card
   returns at the end. Finish: the summary shows the tally, and the
   reviewed cards are no longer due.
5. Quit and reopen the app: the deck, your new cards and their progress
   are still there.
6. With a local model set up (Settings → LLM), start a quiz, click
   "Explain it aloud", explain the term, stop with your shortcut. The
   widget shows "Explain: <term>"; nothing is pasted anywhere; a grade
   and a line of feedback appear. Try a wrong explanation too.
7. With no local model (or Ollama stopped), grading shows "Grading needs
   a local model…" and the card can still be flipped.
8. Dictate "we use a CRDT with PagedAttention" in a text field: both
   spelled as written.

## Pass criteria

- Steps 1-5 behave as described; progress survives a restart.
- Step 6: the explanation never gets pasted into another app; the grade
  is sensible (a correct explanation gets Nailed it or Partly).
- Step 7: a clear message, no hang.
- Step 8: CRDT and PagedAttention spelled right.
