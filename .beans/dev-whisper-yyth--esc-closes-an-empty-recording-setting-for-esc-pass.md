---
# dev-whisper-yyth
title: Esc closes an empty recording; setting for Esc pass-through
status: completed
type: feature
priority: normal
created_at: 2026-12-28T19:42:55Z
updated_at: 2026-12-28T23:26:00Z
---

Branch clipboard-compression.

Quiet close: recording under 1.5 s, or up to 30 s with no speech (Silero at 0.3, more sensitive than live chunking). Also speeds up the vocabulary pass and preloads its dictionary (2.2 s on first use in a debug build).

Verified 2026-12-28: bunx playwright test 189 passed; clippy clean; typecheck clean; ignored detector test passed. cargo test --lib: 697 passed, 2 timing tests over limit under load and Low Power Mode; the grouping one then passed alone, secrets::tests::long_single_lines_stay_fast did not (secrets.rs unchanged from main; passed earlier the same day).

Close once cargo test --lib exits 0.

2026-12-28 15:25: cargo test --lib 699 passed, 0 failed, 18 ignored (load back down), confirming the earlier secrets timing failure was load.
