# Clipboard history in SQLite

Branch: `clipboard-workbench`
Files changed: `src-tauri/src/clipstore.rs`, `src-tauri/src/pockets.rs`, `src-tauri/Cargo.toml`

## What to verify

Clipboard history moved from `pockets.json` to `clips.db`, and the old file is
deleted after import. Tests cover this with made-up files; only a signed build
shows it works on real history.

## Steps

Folder: `~/Library/Application Support/dev.mouthpiece/clipboard/`

1. Before installing, keep history on in 0.6.8, copy a few clips, pin two, and
   back up the folder: `cp -Rp <folder> ~/clipboard-backup`.
2. While still on 0.6.8, copy `AWS_SECRET_ACCESS_KEY=canary-not-a-real-key`.
3. Run this branch and open **Settings -> Clipboard**.
4. Copy the same ordinary text twice with something else in between.
5. Search for part of a word, then for `#error` after copying a stack trace.
6. Press **Clear all**.

## Pass criteria

- Step 3: every old clip and pin is there, the canary (not pinned) shows as "not stored",
  `pockets.json` is gone, `clips.db` is `-rw-------`, and
  `grep -a canary-not clips.db` finds nothing.
- Step 4: one entry, moved to the top.
- Step 6: list empty, still empty after a restart.
- Delete `~/clipboard-backup` afterwards.
