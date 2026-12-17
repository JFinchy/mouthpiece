# Long dictations can't vanish

Branch: `fix-long-dictation`
Files changed: see `git log` on the branch (`src-tauri/src/stop_guard.rs`, `recording.rs`, `history.rs`)

## What to verify

Dictations over 20 minutes were reported to end with the widget closing and nothing pasted or copied. The cause was never reproduced, so this adds a safety net: the raw transcript goes to History as soon as speech-to-text finishes, a failure or crash afterwards copies it to the clipboard and shows an error, and `app.log` records the stop path. A human has to run a real long dictation to see whether it now pastes or fails visibly.

## Steps

1. Quit and relaunch Mouthpiece with a Whisper model (base.en or small.en).
2. Dictate for 20+ minutes (read a long text aloud), then stop.
3. Either the text pastes, or the widget shows an error. If it errors, check the message says the raw transcript was copied to the clipboard and saved in History, then paste (Cmd+V) and open History to confirm the text is there.
4. On success, open History: the dictation appears once (not as both a "Raw transcript" and a final entry), and your clipboard still behaves as before.
5. Run `grep "stop:" ~/Library/Application\ Support/*/app.log | tail -20` (adjust to where app.log lives, or open it from Settings > Logs). Expect a line like `stop: recording 1260s, live chunking on`, a line with `audio=...s, N live chunks, tail=..., plan=...`, `stop: raw transcript kept (N chars...)`, and `stop: done`. If it crashed, expect `stop: PANIC after stop` with the message.
6. Confirm no dictated text appears in the `stop:` lines (lengths and counts only).
7. Short dictation sanity check: say "scratch that" after a dictation and confirm no stray "Raw transcript" entry stays in History.

## Pass criteria

A 20+ minute dictation either pastes or shows an error, never a silent vanish; on error the raw transcript is on the clipboard and in History; History shows one entry per successful dictation; app.log has the `stop:` lines without transcript text.
