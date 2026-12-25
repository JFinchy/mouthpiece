# Architecture Map (Load On Demand)

## Top-Level Directories (1 line each)
- `docs/`: Architecture, release, and testing docs.
- `e2e/`: Playwright UI end-to-end tests (`playwright.config.ts`).
- `manual-testing-inbox/`: Human click-through verification queue (`README.md`, `PRIORITIES.md`).
- `public/`: Static assets bundled into Vite.
- `scripts/`: Repo maintenance and release helper scripts.
- `site/`: Marketing/documentation site files.
- `src/`: React + TypeScript frontend; mock Tauri backend in `src/testing/mockBackend.ts`.
- `src-tauri/`: Rust Tauri backend, Whisper audio pipeline, and fixture tests (`tests/fixtures/pipeline_cases.json`).

## Load-Bearing Boundaries
- Any new Tauri command called by `src/` MUST have a mock handler in `src/testing/mockBackend.ts` (`bun run dev:mock` runs browser-only without Rust).
- Any dictation bug fix MUST add a regression case to `src-tauri/tests/fixtures/pipeline_cases.json`.
