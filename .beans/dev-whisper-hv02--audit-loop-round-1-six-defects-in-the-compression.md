---
# dev-whisper-hv02
title: 'Audit loop round 1: six defects in the compression branch'
status: completed
type: bug
priority: normal
created_at: 2026-12-28T23:38:34Z
updated_at: 2026-12-28T23:42:32Z
---

Branch clipboard-compression. Three read-only reviewers over the diff against origin/main at 336400d; clipboard/paste slice had none.

- P0: Settings showed "Active" before "downloaded", so a new install had no Download button for the default model.
- P1: the startup model was never saved, so downloading Whisper later switched away from Nano.
- P1: vocabulary terms like .env came out as ..env.
- P1: terminal dictation had capitals changed (cd api to cd API).
- P1: quitting mid-import left a partial copy of the audio in app data.
- P1: imported files had no length limit.
- P1, found by the new limit test: afconvert rejects --mix for a file already 16 kHz 16-bit mono, so those could not be imported.

Gate: cargo test --lib 703 passed, 18 ignored; playwright 190 passed; clippy and typecheck clean.

Round 2: one further P1, from round 1's own fix. Saving the startup model could overwrite a config.json that couldn't be read (non-UTF-8 or permission error) with defaults. Fixed: read as bytes so damaged files are moved aside, and only write when nothing was saved and the file is readable or absent. Gate: cargo test --lib 705 passed, 18 ignored; playwright 190 passed.
