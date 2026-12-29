# Architectural Decisions (Append-Only)

| Date | Decision | Rationale | Rejected Alternatives |
| :--- | :--- | :--- | :--- |
| 2026-12-28 | Prompter rewritten in Rust/React from Textream's idea | Reuses our mic, VAD, Whisper and panel code on every supported macOS | Vendoring the Swift app (SwiftUI/AppKit app, not a library) |
| 2026-12-28 | Follow mode aligns a rolling 4 s window with the Whisper preview pass, decoding bounded (no temperature retries) | Measured 150-300 ms per pass on Base; unbounded retries stalled one pass 11.6 s | One growing transcript (Textream's way), Apple streaming recognition (macOS 26 only), a new streaming model |
| 2026-12-28 | The script is never put in Whisper's prompt | The recognizer would "hear" lines not yet said | Prompting with upcoming words |
| 2026-12-28 | Scripts from the CLI or MCP load paused and never replace one being read | Nothing outside the app may start the mic | A `mouthpiece://` link that starts reading |
| 2026-12-28 | No "hidden from screen share" option | macOS 15+ ignores window content protection for ScreenCaptureKit | A toggle that would not work |
| 2026-12-29 | Checklist: the local model decides, keywords only when there is none | A keyword can't tell covering a point from naming it, and a tick is never undone automatically | Ticking on keywords at once and letting the model add to it |
| 2026-12-29 | One question for all open points, then a second look at each pick ("what fact did they state?") | On sample talk with qwen3.5:4b: per-point yes/no missed too much or ticked too much; the single question found points but ticked mentions; the second look removed nearly all of those | One yes/no per point; one question alone |
| 2026-12-29 | Questions and put-off sentences are dropped before either judge | Plain rules catch them reliably and save a model call | Leaving it to the model's instructions |
