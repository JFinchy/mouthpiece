# Architectural Decisions (Append-Only)

| Date | Decision | Rationale | Rejected Alternatives |
| :--- | :--- | :--- | :--- |
| 2026-12-28 | Cohere Nano is the default speech model for new installs; installs already on Whisper keep it | About half Whisper Base's errors and faster in our tests (synthetic voices only; a real-microphone pass is still pending) | Keep Base (57 MB against 528 MB); add Parakeet |
| 2026-12-28 | Vocabulary correction after transcription never rewrites a word in the system dictionary | A wrong rewrite is worse than a missed one; real-word mishearings use explicit replacements | Handy's Levenshtein plus Soundex threshold, which can rewrite real words |
| 2026-12-28 | "Keep my clipboard" is off by default and restores after a fixed 1.5 s | On changes what ⌘V gives after a dictation; a read receipt is still beta in Handy | Restore by default; lazy clipboard provider with read receipts |
| 2026-12-28 | Holding the hotkey is on by default | A tap behaves as before, and the docs already said "hold" | Opt-in |
| 2026-12-28 | Imported audio files go through the meeting pipeline | Speaker labels, progress, saved transcripts and crash safety already exist | A separate plain transcription path |
| 2026-12-28 | Esc closes a recording outright only if it is under 1.5 s old, or up to 30 s with no speech detected | Nothing worth asking about; anything with words in it still pauses first | Close on a duration rule alone; always pause |
| 2026-12-28 | Esc still passes through to the front app by default, with a setting to stop that | Keeps current behaviour; the setting covers apps where Esc interrupts something | Consume Esc by default, as dedicated recorders do |
| 2026-12-28 | In terminal modes, vocabulary correction never changes capitals alone | `cd api` must not become `cd API`; spacing and spelling fixes still apply | Same rule everywhere (breaks commands); no casing fixes at all |
| 2026-12-28 | Prompter rewritten in Rust/React from Textream's idea | Reuses our mic, VAD, Whisper and panel code on every supported macOS | Vendoring the Swift app (SwiftUI/AppKit app, not a library) |
| 2026-12-28 | Follow mode aligns a rolling 4 s window with the Whisper preview pass, decoding bounded (no temperature retries) | Measured 150-300 ms per pass on Base; unbounded retries stalled one pass 11.6 s | One growing transcript (Textream's way), Apple streaming recognition (macOS 26 only), a new streaming model |
| 2026-12-28 | The script is never put in Whisper's prompt | The recognizer would "hear" lines not yet said | Prompting with upcoming words |
| 2026-12-28 | Scripts from the CLI or MCP load paused and never replace one being read | Nothing outside the app may start the mic | A `mouthpiece://` link that starts reading |
| 2026-12-28 | No "hidden from screen share" option | macOS 15+ ignores window content protection for ScreenCaptureKit | A toggle that would not work |
| 2026-12-29 | Checklist: the local model decides, keywords only when there is none | A keyword can't tell covering a point from naming it, and a tick is never undone automatically | Ticking on keywords at once and letting the model add to it |
| 2026-12-29 | One question for all open points, then a second look at each pick ("what fact did they state?") | On sample talk with qwen3.5:4b: per-point yes/no missed too much or ticked too much; the single question found points but ticked mentions; the second look removed nearly all of those | One yes/no per point; one question alone |
| 2026-12-29 | Questions and put-off sentences are dropped before either judge | Plain rules catch them reliably and save a model call | Leaving it to the model's instructions |

## Compare mode: block the other apps' keys rather than hold back ours (2026-12-28)

With Compare on, Superwhisper and Wispr Flow each pasted their own result.
While a run is active an event tap now drops key presses whose sending
process lives in either app's bundle, and Mouthpiece pastes as usual. Real
key presses have no sending process and pass through. Rejected: asking the
user to turn off auto-paste in both apps (Flow is used for real dictation
too); pasting only after they finish (adds seconds). If the tap can't be
created, the old behaviour stays (ours is held back).

## Settings sidebar: three groups, three tabbed pages (2026-12-28)

Dictate / Tools / App. Modes+LLM, History+Insights and Integrations+Coding
agents share a page with tabs; "Voice" is now "Speech model". The
signal-chain layout is unchanged.
