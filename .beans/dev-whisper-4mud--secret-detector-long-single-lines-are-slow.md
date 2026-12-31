---
# dev-whisper-4mud
title: 'Secret detector: long single lines are slow'
status: completed
type: bug
created_at: 2026-12-30T21:44:58Z
updated_at: 2026-12-30T21:44:58Z
---

`secrets::tests::long_single_lines_stay_fast` kept failing on GitHub's macOS runners (`"x="` took 9.2 s, limit 8 s).

Cause: not the runner. `assigned` captured up to 256 characters of value after every name in a line, before asking whether the name was a secret's. 64 KB of `x=` took 0.54 s even in release.

Fix: find name and separator (plus one value character) without captures; capture only for secret names. The limit is unchanged.

Verification: `cargo test --lib` 747 passed, 0 failed; `cargo clippy --all-targets -- -D warnings` clean; `cargo fmt --check` clean. A throwaway harness compared old and new on 2,000,000 random strings: 0 disagreements; slow inputs went from 0.2-0.5 s to 2-11 ms (release).

Left alone: secret-named names with a long rejected value (`token=f(),` repeated) cost the same as before (0.13 s release per 64 KB).
