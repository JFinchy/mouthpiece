---
# dev-whisper-xcvx
title: 'Compare mode: only Mouthpiece pastes'
status: in-progress
type: bug
priority: normal
created_at: 2026-12-29T06:11:21Z
updated_at: 2026-12-29T06:18:40Z
---

Superwhisper and Wispr Flow each paste their own result during a compare run. Block keystrokes those two apps send while a run is active, and let Mouthpiece paste its own.

- [x] block their keystrokes while a run is active (incl. discarded runs)
- [x] Mouthpiece pastes its own result; old behaviour if the blocker can't start
- [x] clipboard ends with Mouthpiece's text
- [x] docs, inbox sheet, checks

Done on branch compare-paste-settings, uncommitted. Event tap drops the other apps' key presses (compare_block.rs); `cargo test --lib drops_a_posted_key -- --ignored` passes. Stays in progress until tried with the real apps: they may insert text without key presses. Known small gap: an app writing the clipboard in the few ms between our copy and our paste.
