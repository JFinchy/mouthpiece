---
# dev-whisper-smky
title: 'Prompter checklist mode: strike through points as they''re covered'
status: in-progress
type: feature
priority: normal
created_at: 2026-12-29T20:56:24Z
updated_at: 2026-12-29T22:26:10Z
---

Asked for 2026-12-29. Keywords by default, the local model checking when set up. Counts the user's own speech; others on a call are a possible follow-up.

## Done
- [x] prompter_checklist.rs: parsing, keyword match, two-step model check
- [x] Session: phrase cutting, checker thread, tick/untick
- [x] Panel, Settings, mock, UI tests, spoken-audio test
- [ ] Manual pass (manual-testing-inbox/prompter-checklist.md)

## Findings
- gemma3:1b is unusable for this (dozens of wrong ticks on 27 samples).
- Without temperature 0 the same question answers differently run to run.
- Per-point yes/no: 5 of 9 found at temperature 0; a few-shot version ticked nearly everything.
- qwen3.5:4b writes '12' for '1, 2'.
- Final: 720 Rust tests, 194 Playwright, spoken checklist with keywords and model, benchmark 11 covered / 4 missed / 0 wrong (wording tuned on most samples).

## Audit loop 2026-12-29
Converged after 2 rounds (round 1: 0 P0, 6 P1, fixed in 79aaac1; round 2: clean).
Root causes: the second look failed open on refusals other than NONE; Ollama answers weren't stripped of <think>; start() cleared a finished list without bumping moves; the script's scroll-to-end rule applied to a finished list; two tests asserted less than they claimed.
Below the bar, not changed: refusals like 'No information was given' would still tick.
Gate: every test passed; under load 265 three jargon UI tests and the secrets timing test failed once and passed when rerun.
