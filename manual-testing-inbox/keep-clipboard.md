# Keep my clipboard

Branch: `clipboard-compression`
Files changed: see `git log` on the branch.

## What to verify

Restoring happens on the real clipboard, 1.5 s after a real paste.

## Steps

1. Settings, Integrations: turn on "Keep my clipboard". Clipboard access for
   Mouthpiece must be Always Allow (Settings, Clipboard).
2. Copy text, dictate, wait two seconds, press ⌘V.
3. Do the same after copying a screenshot, and after copying a file in Finder.
4. Dictate twice quickly, then press ⌘V.
5. Dictate into a slow app (a large document in a browser).

## Pass criteria

The dictation pastes, then ⌘V gives back what you had copied. The slow app
never receives the old clipboard instead of your words.
