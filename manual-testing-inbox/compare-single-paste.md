# Compare mode pastes only once

Branch: `compare-paste-settings`
Files changed: `src-tauri/src/compare.rs`, `compare_block.rs`

## What to verify

While comparing, only Mouthpiece's text should land, although Superwhisper
and Wispr Flow still transcribe. Tests show the block works on a posted key
press; only the real apps can show they paste that way.

## Steps

1. Settings → Advanced → Compare with other apps: on. Superwhisper and
   Wispr Flow running, with their usual auto-paste settings.
2. Click into an empty note. Dictate a sentence and stop.
3. Wait 10 seconds. Repeat twice, once in a terminal.
4. Dictate, then delete it (Esc, then delete). Wait 10 seconds.
5. Press ⌘V in the note.
6. Settings → Advanced → Logs: search for "stopped a keystroke".

## Pass criteria

- Each dictation lands once, and it's Mouthpiece's text.
- Nothing lands after deleting a dictation.
- ⌘V gives Mouthpiece's last text, not the other apps'.
- Each run is saved with all three transcripts (Show in Finder →
  runs.jsonl).
