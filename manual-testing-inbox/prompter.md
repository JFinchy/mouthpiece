# Prompter

Branch: `prompter`
Files changed: `src-tauri/src/prompter.rs`, `prompter_script.rs`,
`audio.rs` (a prompter tap), `stt.rs` (bounded pass), `cli.rs`,
`cli_server.rs`, `ambient.rs`, `src/PrompterView.tsx`,
`src/settings/sections/prompter.tsx`

## What to verify

A script panel under the notch that follows your voice. Automated tests
cover matching, windowing and the UI, and one audio test uses a synthetic
voice. Only a real Mac can show where the window lands, how it keeps up
with a real voice and mic, and that the rest of the app is unaffected.

## Steps

1. Settings → Prompter. Paste a few paragraphs, click **Show prompter**.
   The panel appears under the notch, paused, without taking the keyboard
   from the app in front.
2. Click **▶ Start** and read aloud at a normal pace.
3. Stop mid-sentence and say something unrelated, then carry on.
4. Skip a whole paragraph and keep reading.
5. Click the panel, then try Space, ← →, Esc.
6. With the cursor in a text field in another app, click **▶ Start** on
   the prompter and, without clicking back, hold the dictation shortcut,
   dictate a sentence, release. Repeat with "scratch that".
7. Try **Scroll while I talk**, **Fixed speed**, **Floating** (drag and
   resize it) and **Full screen**.
8. With a full-screen app in front, run `mouthpiece prompt some-file.md`.
9. Join a call (Zoom or Meet), read with the prompter open, and share
   (a) one window and (b) the whole screen.
10. With an enrolled voice, turn on **Only my voice** and have someone
    else read the script.
11. Close the prompter and check macOS's orange mic dot goes away.

## Pass criteria

- Text is fully visible below the notch.
- The highlight stays within about a sentence of your voice and doesn't
  run ahead or move during the aside; it catches up after the skip.
- The dictation pastes normally and doesn't move the script.
- Others on the call don't see the panel when you share one window. They
  may when you share the whole screen (expected on macOS 15+).
- The mic indicator is on only while the prompter is running (or another
  feature is using the mic).
