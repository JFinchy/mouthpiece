# Floating clipboard popup, tags, transforms, image and file clips

Branch: `clipboard-workbench`
Files changed: `src-tauri/src/popup.rs`, `media.rs`, `transforms.rs`,
`pockets.rs`, `swift/MacosClipboard.swift`, `src/PopupView.tsx`

## What to verify

The panel, the global shortcut, keyboard focus, pasting into another app,
Quick Look and real Finder copies can't be checked by the automated tests.

## Steps

Use a signed build with clipboard history on and Accessibility allowed.

1. In a text editor, place the cursor and press option-V.
2. Type to search, press Down, press Return.
3. Make a terminal full screen, then repeat steps 1 and 2 there.
4. Open the popup, click another app, then press option-V again.
5. Open the popup and press command-D, command-T (add a tag), Space, Esc.
6. Copy a file in Finder. Open the popup, select it, press command-Y, then
   paste it into another Finder folder.
7. In Settings > Clipboard, turn on "Keep copied images". Press
   ctrl-shift-cmd-4, select some text on screen, open the popup.
8. Select the picture, press command-O, then command-Y.
9. Paste the picture into Preview or a chat app.
10. Start a dictation, then press option-V while it records.
11. Share your screen (or record it) with the popup open.

## Pass criteria

- Steps 1-3: the popup appears over the app, typing goes into its search box,
  and the clip lands at the original cursor. The editor or terminal never
  looks deactivated.
- Step 4: clicking away hides it, and it reopens with an empty search.
- Step 6: Quick Look opens and Finder gets a copy of the file.
- Steps 7-9: the picture shows, its text is added as an OCR clip, and the
  original picture pastes.
- Step 10: the dictation keeps recording and lands where the cursor is.
- Step 11: note whether the popup is visible. macOS 15+ is expected to show
  it; the app does not promise otherwise.
