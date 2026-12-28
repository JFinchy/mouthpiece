---
# dev-whisper-x0cc
title: 'Prompter: voice-paced script overlay (Textream-inspired)'
status: in-progress
type: feature
priority: normal
created_at: 2026-12-28T18:03:42Z
updated_at: 2026-12-28T23:35:07Z
---

Assessment of https://github.com/f/textream (MIT, Swift), 2026-12-28. Draft: not agreed yet. Run grill-me and log the choice in DECISIONS.md before slicing.

## Approach
Port the idea and the alignment logic into Rust/React; don't vendor the Swift app. Credit in THIRD_PARTY_NOTICES.md.

## Plan
- [x] Spike: align live drafts against a known script (Textream SpeechTextAlignment.swift + SpeechRecognizer.swift matchCharacters; read both in full). Never put the script in Whisper's prompt. Measure highlight lag.
- [x] v1: passive panel under the notch; word tracking, voice-activated (Silero) and constant speed; paste or open .md/.txt
- [x] v2: floating/fullscreen, pages, `mouthpiece prompt <file>` + MCP tool, advance only on the enrolled voice

## Out of scope
Director mode, remote browser viewer, PPTX import, external-display mirroring, iOS.

## Touch points
New prompter.rs + PrompterView.tsx; audio.rs sinks, capture.rs state, lib.rs, App.tsx window routing, capabilities, config, mockBackend.ts.

## Constraints
- macOS 15+ can capture the window in screen shares (see popup.rs header), so no "hidden from screen share" promise.
- Live-draft timings in the local app.log: 1249 drafts, median 191 ms, p90 569 ms, plus the 700 ms PREVIEW_EVERY interval in live.rs.
- A deep link must not start the mic without confirmation.

## Status 2026-12-28
Built on branch `prompter` (worktree ../dev-whisper-prompter), uncommitted. Audio test (synthetic voice, Base model): 16/16 clean runs, each sentence reached within 0.8 s of ending. Playwright: 190 pass, 1 widget test failed under load and passed 3/3 alone. Rust: 704/704 passed earlier; later runs under load average 40-60 failed 3 timing tests in untouched files (names, meeting, secrets; the first two pass alone).
Dead ends: unbounded Whisper retries stalled a pass 11.6 s; short audio_ctx loops; an aligner that bridged long gaps jumped a sentence ahead on 'you're'.
Open: manual pass (manual-testing-inbox/prompter.md). The app itself has not been launched.

## Audit loop 2026-12-28
Converged after 2 rounds (round 1: 0 P0, 4 P1, fixed in 532d2a8; round 2: clean).
Root causes: a key panel receives synthesized keystrokes (release it via paste::set_before_typing); recover() must require uniqueness across the whole script because the rolling window re-hears read words; page_position clamping rewound on the last page; an absolute controls bar covered in-flow error text.
Gate: build, 709 Rust tests, 191 Playwright, 4 audio runs all pass.
Unverified: that orderOut + orderFrontRegardless hands the keyboard back on a real Mac (manual step 6).
Below the bar, not changed: forwarded Esc after cancelling a dictation closes a focused prompter; a recognition failure on every pass is only logged.
