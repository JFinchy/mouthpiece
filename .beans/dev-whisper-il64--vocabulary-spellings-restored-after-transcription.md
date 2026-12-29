---
# dev-whisper-il64
title: Vocabulary spellings restored after transcription
status: completed
type: feature
created_at: 2026-12-28T18:42:55Z
updated_at: 2026-12-28T18:42:55Z
---

Branch clipboard-compression.

src-tauri/src/sounds_like.rs. Never rewrites a dictionary word, so real-word mishearings still need replacements. Dead end: stemming-based English check treated macos as a plural.

Verified 2026-12-28: cargo test --lib 698 passed, 0 failed, 17 ignored. bun run test: 186 e2e passed, 1 widget hover test timed out under load and then passed 6/6 alone. cargo clippy --all-targets clean, cargo audit exit 0. Not yet tried by hand: see manual-testing-inbox.
