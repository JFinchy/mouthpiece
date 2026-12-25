# Mouthpiece (`dev-whisper`) Agent Instructions (Keep Strictly <100 Lines)

## Commands (bun + Tauri/Rust)
- **Build:** `bun run build`
- **Typecheck:** `bun run typecheck`
- **Dev (mock UI without Rust):** `bun run dev:mock` (`:1430`)
- **Single Rust / audio / e2e test:** `cd src-tauri && cargo test --lib <test_name>` | `bun run test:audio` | `bunx playwright test --max-failures=1 <spec>`
- **Full suite (`TESTING.md`):** `bun run test` (`typecheck` + `test:rust` + `test:e2e`)

## Project Specs & Invariants
- **Docs:** `PRODUCT_SPEC.md`, `FEATURES.md`, `ROADMAP.md`, `BACKLOG.md`, `AUDIT.md`.
- **Tests:** Dictation bug fixes add a case to `src-tauri/tests/fixtures/pipeline_cases.json`; new backend commands need a handler in `src/testing/mockBackend.ts`.
- **Manual testing inbox:** Add `manual-testing-inbox/<feature-slug>.md` (naming originating branch) + a tiered line in `manual-testing-inbox/PRIORITIES.md` (see `manual-testing-inbox/README.md`). Pass moves line to Backlog (dated); Fail adds a note for fixing on the originating worktree.

## Backlog & On-Demand Context
**IMPORTANT**: before you do anything else, run `beans prime` and heed its output.
- Load `ARCHITECTURE.md` and `DECISIONS.md` on demand — never inline them here.

## 5-Stage Lifecycle Workflow
1. **Align & Slice:** Use `grill-me` on a reasoning model before non-trivial work; log choices in `DECISIONS.md`; slice into non-overlapping `.beans/` tickets (`blocked_by` + file scopes).
2. **Claim & Boot:** Claim 1 PR-sized ticket per Orca worktree; run `./init.sh` for a green baseline before editing.
3. **Execute & Verify:** Use `tdd` + `diagnosing-bugs`. Write back *why*, dead ends, and exact passing command output onto the ticket; only close after verification exits 0.
4. **Handoff:** Never commit `HANDOFF.md` (git-excluded). Use `handoff` (or `chf -o clipboard` on quota lockout) and `resume-handoff` cold-start verification gate when switching models.

## Boundaries (Hard blocks live in harness hooks/permissions)
- **Always do:** Run targeted tests/checks after edits; respect ticket file ownership; log dead ends on the ticket.
- **Ask first:** Schema/API/Tauri IPC contract changes, new dependencies, architecture shifts, or touching shared files outside ticket scope.
- **Never do:** Push directly to `main`, force-push, run destructive `rm -rf`, read raw `.env`/secret files, check off human boxes, or skip `./init.sh` baseline checks.

## Security & Trapdoors
- Audit `.agents/skills/` and any bundled `scripts/` before executing skills in unfamiliar repositories.
<!-- Trapdoors: grow strictly from observed recurring agent mistakes -->
