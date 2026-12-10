# Fix paste (edit the last paste by voice)

Branch: `paste-edits` (worktree `dev-whisper-paste`)
Files changed: `src-tauri/src/paste_edit.rs`, `undo.rs`, `recording.rs`,
`pipeline.rs`, `config.rs`, `src/settings/sections/clipboard.tsx`,
`src/settings/layouts.tsx`

## What to verify

"Fix paste, …" changes text that's already been pasted, by sending real
keystrokes (Cmd+Z, backspaces, a new paste) into whatever app is in
front. Unit tests cover the text edits; only a real Mac shows whether the
keystrokes land correctly in editors, chat apps and terminals.

## Steps

1. Open Settings → Clipboard. There are 10 edits, each with a switch,
   "Say" and "Get" lines. Turn **Replace a word or phrase** off.
2. In TextEdit or Notes, dictate "Deploy the staging build and run the
   tests, then ping the team." Then, within 30 seconds:
   - "Fix paste, delete all after the tests" → "Deploy the staging build
     and run the tests"
   - "Fix paste, delete all before run" → "Run the tests"
   - "Fix paste, wrap it in backticks" → `` `Run the tests` ``
3. Say "Scratch that": only the last version is removed.
4. Dictate "Restart staging now." then "Fix paste, replace staging with
   production". Replace is off, so this pastes as ordinary text. Turn it
   back on in Settings and retry: it becomes "Restart production now."
5. In Terminal (or iTerm), dictate "git push origin staging" without
   sending it, then "Fix paste, delete from origin on". The line becomes
   "git push" with nothing pasted again (watch it backspace).
6. Still in Terminal, dictate "run the tests" then "Fix paste, make it a
   code block". The widget says "Can't add new lines in a terminal" and
   nothing changes.
7. "Fix paste, delete all after banana" → the widget says it couldn't
   find "banana", and nothing changes.
8. Wait 35 seconds after a paste in TextEdit, then "Fix paste, delete
   staging" → "Couldn't fix the paste safely here", and nothing changes.
9. Switch to a different app after a paste, then fix it → refused the
   same way.
10. In Claude Code's input (a terminal), try step 5 with a short prompt.

## Pass criteria

Each edit leaves exactly the "Get" text, with no stray characters. Text
you typed before the paste is never touched. Refusals change nothing,
and turned-off edits paste as ordinary words.
