# Hold to talk or tap to keep recording

Branch: `clipboard-compression`
Files changed: see `git log` on the branch.

## What to verify

Release events come from macOS's global hotkey, which no test can press.

## Steps

1. Tap the hotkey, talk, tap again.
2. Hold the hotkey, talk, let go. Do it again, letting go of ⌘ before the letter.
3. Hold it, press Esc while still holding, let go.
4. Turn the setting off in Settings, Dictation, and hold again.

## Pass criteria

1 and 2 paste your words; 3 stays paused after you let go; with the setting off,
letting go does nothing.
