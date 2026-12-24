# Region OCR, Auto-OCR and large images

Branch: `clipboard-workbench`
Files changed: `src-tauri/src/screen_ocr.rs`, `ocr.rs`, `pockets.rs`,
`swift/VisionOCR.swift`, `swift/MacosClipboard.swift`, `clipboard.tsx`

## What to verify

Screen capture, the global shortcut, the pasteboard and Vision's quality on
real screenshots can't be checked by the automated tests.

## Steps

Use a signed build. Turn clipboard history on.

1. Press shift-cmd-O, drag over some code, then paste into an editor.
2. Press shift-cmd-O and then Esc.
3. Do step 1 without Screen Recording permission.
4. Press shift-cmd-O over a fake `DB_PASSWORD=canary-not-real` line.
5. Turn on Auto-OCR. Take a full-screen screenshot with ctrl-shift-cmd-3.
6. While Auto-OCR is still reading, choose a file in Settings -> Clipboard.
7. Read a 5K screenshot and a very tall scrolling capture.
8. Copy text on an iPhone, then check history on the Mac.
9. Switch the Region OCR shortcut off and press shift-cmd-O in VS Code.

## Pass criteria

- 1: the text pastes, the widget says it was added, history shows it under
  the `ocr` tag.
- 2: nothing happens. 3: a message asks for permission.
- 4: the widget says it isn't stored, and history shows only a marker.
- 5 and 6: both results arrive; neither cancels the other.
- 7: both are readable and report how much they were compressed.
- 8: the iPhone text isn't in history.
- 9: VS Code gets the shortcut back.
