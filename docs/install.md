# Installing Mouthpiece

Mouthpiece runs on Apple Silicon Macs (macOS 12 or later; recording a
call's audio in meetings needs macOS 14.4 or later).

## Download

**[Download Mouthpiece for Mac (Apple Silicon)](https://github.com/JFinchy/mouthpiece/releases/latest/download/Mouthpiece.dmg)**:
open it and drag Mouthpiece into Applications. That link is always the
newest version; older ones are on the
[Releases](https://github.com/JFinchy/mouthpiece/releases) page.

The app isn't notarized yet, so macOS blocks the first launch.
Open it once, then go to **System Settings → Privacy & Security**, scroll
down and click **Open Anyway** (on macOS 14 and earlier, right-click the
app → **Open** instead).

## One-line install

Downloads the same DMG from GitHub, checks the app's signature and copies
it into Applications. Files downloaded with `curl` aren't flagged, so
macOS doesn't prompt. The script is [`site/install.sh`](../site/install.sh).

```sh
curl -fsSL https://jfinchy.github.io/mouthpiece/install.sh | sh
```

## Build from source

Needs [Rust](https://rustup.rs), [Bun](https://bun.sh) and the Xcode
command line tools (`xcode-select --install`):

```sh
git clone https://github.com/JFinchy/mouthpiece && cd mouthpiece
bun install
bun run tauri build --bundles app --config '{"bundle":{"createUpdaterArtifacts":false}}'
ditto "src-tauri/target/release/bundle/macos/Mouthpiece.app" "/Applications/Mouthpiece.app"
```

The config flag skips the signed update package, which needs the
project's private key.

## First launch

Settings shows a setup checklist until everything's in place:

1. **Speech model**: download one under Voice. Cohere Nano (~528 MB) is the
   default and makes the fewest mistakes; Whisper Base (~57 MB) is there if
   space or download size matters.
2. **Pasting**: allow Mouthpiece under System Settings → Privacy &
   Security → Accessibility (the checklist's button opens that page). Not
   needed if you turn on copy-only delivery.
3. **Microphone**: macOS asks on the first recording.
4. **Optional, LLM cleanup**: install [Ollama](https://ollama.com) and
   download a small model from Settings → Modes & LLM. Models already in LM Studio
   or another OpenAI-compatible local server show up there too.

## Updates

The app checks GitHub on launch, shows a dot on the widget's gear when a
new version is out, and Settings → About installs it. Update packages are
signature-checked.

## Known limitations

- **iPhone (Continuity) microphone** is unreliable: the stream sometimes
  opens but delivers no audio. The widget flags this as "No sound from
  mic" within about 2 seconds; use a built-in, USB or Bluetooth mic for
  anything important.
- **Not notarized**, so Gatekeeper needs the **Open Anyway** step on first
  install. Releases before 0.3.1 weren't signed as a whole bundle, which
  macOS reports as "damaged"; for those, run
  `xattr -dr com.apple.quarantine "/Applications/Mouthpiece.app"` or
  install 0.3.1 or later.

Logs are in `~/Library/Application Support/dev.mouthpiece/app.log` (also
Settings → Advanced → Logs).
