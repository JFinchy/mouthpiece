# Apple Speech (macOS's on-device speech model)

Branch: `apple-speech` (worktree `dev-whisper-apple`)
Files changed: `src-tauri/swift/AppleSpeech.swift`, `src-tauri/build.rs`,
`src-tauri/src/apple_speech.rs`, `stt.rs`, `models.rs`, `Info.plist`,
`src/settings/sections/voice.tsx`

## What to verify

Apple Speech can be chosen as the speech model on macOS 26. The automated
tests ran it from a test binary in Terminal, where macOS asked for no
permission. Still unchecked: whether the signed, hardened app gets a
Speech Recognition prompt, or fails without one, and how the download and
dictation feel in real use.

## Steps

1. On macOS 26, open Settings → Voice. Under "Speech model" there's a row
   "Apple Speech — built into macOS, fastest" with "Managed by macOS" and
   a note that it ignores the vocabulary list.
2. Click **Download** (if it says Use, macOS already has the model). The
   percentage climbs, then the button becomes **Use**.
3. Click **Use**; it shows **Active**. The setup checklist has no
   "Download a speech model" item.
4. Dictate a sentence into a text editor. Note any permission prompt
   macOS shows (say which one) and whether the text pastes.
5. Dictate "Okay." and "Send it." on their own: both come through.
6. Dictate with **Transcribe while you talk** on, pausing between
   sentences: drafts appear and the full text pastes.
7. Settings → Modes: pick Apple Speech for one mode only, keep Base as the
   global model, and dictate in that mode's app and in another app.
8. Quit and relaunch with Apple Speech active: the first dictation works
   with no error.
9. Switch back to Base (English) and dictate once to confirm Whisper still
   works.

## Pass criteria

Text pastes with Apple Speech active, either with no prompt or after one
Speech Recognition prompt that you allow. Short replies aren't dropped,
per-mode selection uses the right engine (the log shows
`stt_model_override` resolved to `apple` in that mode), and switching back
to Whisper works.
