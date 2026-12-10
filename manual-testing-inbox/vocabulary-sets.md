# Colour-coded, sortable vocabulary list

Branch: `vocab-list` (worktree `dev-whisper-vocab`)
Files changed: `src/settings/sections/vocabulary.tsx`, `src/App.css`,
`src-tauri/src/config.rs` (`vocabulary_origins`), `recording.rs`,
`corrections.rs`, `cli_server.rs`

## What to verify

The vocabulary chips are coloured by where each term came from, and
can be filtered and sorted. Existing installs have terms saved before
origins were recorded, so how those get labelled can only be checked on
your real config.

## Steps

1. Open Settings → Vocabulary with your existing list. Starter words
   (kubectl, JSON…) are grey-blue, words from an adopted book have that
   book's colour, and anything else is "Added earlier" (dashed outline).
   The legend above the chips shows each set with a count.
2. Click a set in the legend: only its words show. Click it again to
   show everything.
3. Type a new word and press Enter: it appears last, just above the box,
   outlined for a moment, in the "Yours" colour.
4. Type a word that's already there, in different case: the existing
   chip is outlined and a line says which set it's in.
5. Try each Sort option: Order added, Newest first (your new word is
   first), A to Z, By set (headings, Yours last). Close and reopen
   Settings: the sort is kept.
6. Adopt a vocabulary book: its words take that book's colour.
7. Accept a correction suggestion (edit a History entry the same way
   twice): the word shows as Learned.
8. Run `mouthpiece vocab add Grafana` in a terminal: it shows as From
   agents.
9. Switch the app to the light theme: chips and legend stay readable.

## Pass criteria

Every chip's colour matches its set in the legend, filters and sorts
behave as above, and a new word is always findable at the bottom in the
default order.
