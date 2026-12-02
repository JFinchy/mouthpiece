# Developing Mouthpiece

## Setup

Needs [Rust](https://rustup.rs), [Bun](https://bun.sh) and the Xcode
command line tools (`xcode-select --install`).

```sh
bun install
./scripts/download-model.sh   # Whisper base.en into src-tauri/models (checksum-verified)
bun run tauri dev             # the app, with hot reload
bun run dev:mock              # just the UI in a browser, on a fake backend
bun run test                  # typecheck + event check + Rust tests + UI e2e
bun run test:audio            # real speech through Whisper (slower)
```

`dev:mock` serves the React UI on http://localhost:1430 against the
in-memory backend in `src/testing/mockBackend.ts`, so UI work doesn't need
a Rust rebuild. Add `?window=widget` or `?window=settings` to pick the
window. How the test suites fit together is in
[`TESTING.md`](../TESTING.md).

## Stable dev signing

macOS ties Accessibility and Input Monitoring grants to an app's code
signature, and every `cargo` build is signed with a new ad-hoc one, so
each rebuild would lose those grants. `.cargo/config.toml` runs
`scripts/dev-sign-runner.sh`, which re-signs the dev binary with a fixed
local identity before launching it. One-time setup, in your own Terminal
(the trust step asks for your Mac password):

```sh
./scripts/setup-dev-signing.sh
```

Then run `bun run tauri dev`, click **Always Allow** if `codesign` asks to
use the key, and grant Accessibility to the dev app one last time.

Without the certificate the runner launches unsigned and says so. If
signing stalls on a keychain prompt, it gives up after 20 seconds and
launches unsigned rather than hanging.

## Project layout

| Path | What's there |
|---|---|
| `src-tauri/src/recording.rs` | The dictation flow: record → transcribe → format → deliver |
| `src-tauri/src/pipeline.rs` | Text formatting, pure and testable (lists, punctuation, backtrack, commands, modes, LLM) |
| `src-tauri/src/{audio,stt,llm,paste}.rs` | Mic capture, Whisper, LLM cleanup, paste |
| `src-tauri/src/meeting.rs`, `system_audio.rs` | Meeting recording, speaker split, call audio capture |
| `src-tauri/src/agents.rs`, `cli.rs`, `cli_server.rs` | Coding-agent hooks, the `mouthpiece` command and MCP server |
| `src-tauri/src/ambient.rs` | Hands-free "Mouthpiece, …" listening |
| `src-tauri/src/readiness.rs` | Setup checklist |
| `src/WidgetView.tsx` | The floating widget |
| `src/SettingsView.tsx`, `src/settings/` | Settings window, one file per page |
| `src/testing/mockBackend.ts` | In-memory backend for `dev:mock` and the e2e tests |
| `e2e/` | Playwright UI tests |
| `src-tauri/tests/fixtures/` | Golden dictation cases and real-audio cases |
| `site/` | The website (GitHub Pages) |

## Releasing

See [`RELEASING.md`](../RELEASING.md).

## Screenshots in this repo

The images in `docs/media/` are the real UI running on the mock backend
(`bun run dev:mock`), driven by Playwright with demo data; the terminal
behind the widget in the hero image is a staged backdrop.
