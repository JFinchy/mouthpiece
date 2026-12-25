---
# dev-whisper-r1jd
title: 'Clipboard workbench Phase 2: OCR compression, region OCR, Auto-OCR'
status: completed
type: feature
priority: normal
created_at: 2026-12-24T02:10:05Z
updated_at: 2026-12-24T02:15:21Z
---

Worktree clipboard-workbench. Also from Phase 1 gate: skip Universal Clipboard in automatic history.
- [x] Skip remote-clipboard text in automatic capture
- [x] Downscale/grayscale large images before Vision; refuse only corrupt or >100 MB
- [x] Region OCR hotkey (default shift-cmd-O, configurable)
- [x] Opt-in Auto-OCR copied images
- [x] Settings, mockBackend, e2e, manual-testing entry

## Summary of Changes
Uncommitted in the clipboard-workbench worktree. bun run test: typecheck ok, 658 Rust passed / 17 ignored, 170 e2e passed; clippy clean. Added a 200 MP decode bound and a 1440px short-side floor. Capture, hotkey and Auto-OCR monitor paths need the manual pass.
