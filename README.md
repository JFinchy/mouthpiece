# Mouthpiece

Private dictation for developers on Apple Silicon Macs. Hold a hotkey and talk
(or tap it, talk, and tap again), and the text lands at your cursor, formatted
for the app you're in. Speech recognition runs on your Mac, so nothing you say
leaves it.

![The Mouthpiece widget transcribing speech live, then pasting it into a terminal coding agent](docs/media/demo.gif)

[Download for Mac](https://github.com/JFinchy/mouthpiece/releases/latest/download/Mouthpiece.dmg) ·
[Website](https://jfinchy.github.io/mouthpiece/) ·
[All features](FEATURES.md)

## What it does

- **Formats for where you're typing.** Sentences in Slack and email;
  `@file` tags, line breaks and commands in Claude Code, Cursor and the
  terminal. "Snake case error response handler" becomes
  `error_response_handler`, and "meet at two, actually three" becomes
  "meet at three".
- **Knows your vocabulary.** An editable list of dev terms (`kubectl`,
  `JSON`, your project's own names) steers Whisper, and fixes near-misses
  from other speech models. A `.mouthpiece.json` in a repo shares terms with
  your team.
- **Works with coding agents.** Claude Code, Codex, Gemini CLI, OpenCode
  and Aider tell Mouthpiece when they're waiting; a reply shortcut sends
  your spoken answer to that agent's terminal. Agents can also ask *you*
  through an MCP server (`mouthpiece mcp`) and get a spoken answer back.
- **Stays on your Mac.** [Cohere Transcribe 2
  Nano](https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf)
  (Apache 2.0) does the transcription on Metal; Whisper and Apple's speech
  model are there to choose instead. Optional cleanup runs in a local LLM
  (Ollama, LM Studio). The only network traffic is update checks and model
  downloads.
- **Records meetings.** Captures your mic and the call's audio, then
  writes a transcript split by speaker, made on your Mac. It transcribes
  audio and video files the same way.
- **Keeps a clipboard history.** A popup to search, tag and paste what you
  copied, grouped Pockets, an encrypted Vault, text read from images, and
  screenshots shrunk before you paste them. Off until you turn it on.
- **Hands-free when you want it.** Say "Mouthpiece, …" and only your
  enrolled voice triggers it; Isolated Voice filters out people talking
  nearby.

| | |
|---|---|
| ![Widget styles: compact with a waiting coding agent, detailed with live words, pill, notch, two-line and minimal](docs/media/widget-styles.png) | ![A meeting transcript split by speaker, with each person's share of the talking](docs/media/meetings.png) |
| Seven widget styles, from a single dot to a live caption | Meeting transcripts split by speaker |

![Insights: words dictated, words per minute, time to paste, app usage and a daily streak](docs/media/insights.png)

## How it works

A Rust backend (Tauri 2) owns everything that touches the system: the
global hotkey, mic capture, transcription, formatting and pasting. The
floating widget and the Settings window are React views that talk to it
over Tauri's IPC. Formatting is a pure pipeline (punctuation, lists,
backtracking, casing, per-app modes) checked against golden test cases, so
most dictation behaviour is tested without audio. The LLM step only runs
when a transcript needs it, which keeps short dictations fast.

```mermaid
flowchart LR
  K[Hotkey] --> A[Mic capture<br/>cpal]
  A --> W[Speech model<br/>on Metal]
  W --> P[Formatting pipeline<br/>per-app modes, vocabulary]
  P -->|only if needed| L[Local LLM<br/>Ollama / LM Studio]
  P --> D[Paste at cursor]
  L --> D
  H[Coding agent hooks<br/>MCP server] <--> P
  A -. levels, live words .-> UI[Widget + Settings<br/>React]
  D -. status .-> UI
```

## Tech stack

Rust · Tauri 2 · transcribe.cpp and whisper.cpp (Metal) · sherpa-onnx ·
React 19 · TypeScript · Tailwind CSS · Playwright

## Getting started

To use it, [download the DMG](https://github.com/JFinchy/mouthpiece/releases/latest/download/Mouthpiece.dmg)
and drag Mouthpiece into Applications. The app isn't notarized yet, so the
first launch needs **Open Anyway** in System Settings → Privacy & Security.
Other ways to install, the first-launch checklist and known limitations
are in [docs/install.md](docs/install.md).

To work on it, you need [Rust](https://rustup.rs), [Bun](https://bun.sh)
and the Xcode command line tools:

```sh
git clone https://github.com/JFinchy/mouthpiece && cd mouthpiece
bun install
./scripts/download-model.sh   # a small Whisper model for development and tests
bun run tauri dev             # the app, with hot reload
bun run dev:mock              # just the UI in a browser, on a fake backend
bun run test                  # typecheck, Rust tests and Playwright UI tests
```

There are no environment variables to set. Dev signing, the project
layout and the mock backend are covered in
[docs/development.md](docs/development.md), and the test suites in
[TESTING.md](TESTING.md).

## Status

In active development, shipping signed auto-updates through
[GitHub Releases](https://github.com/JFinchy/mouthpiece/releases). What's
built is in [FEATURES.md](FEATURES.md); what's next, including
notarization and running several coding agents by voice, is in
[ROADMAP.md](ROADMAP.md).

## License

[MIT](LICENSE)
