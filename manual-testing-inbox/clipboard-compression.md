# Smaller screenshots

Branch: `clipboard-compression`
Files changed: see `git log` on the branch.

## What to verify

Copied screenshots are swapped for a smaller PNG. Only a real clipboard shows
whether apps paste it correctly, at the same size and in the same colors.

## Steps

1. Settings, Clipboard: turn on Clipboard history and "Shrink copied screenshots".
2. Press ⌃⇧⌘4, drag over a window with text and color, wait a second (about five in a `tauri dev` build, which is much slower than a release).
3. In Preview press ⌘N, then ⌘I. Note the file size and look at the text.
4. Repeat with ⌃⇧⌘4, Space, click a window (a transparent shadow).
5. Paste into Slack or Mail.
6. Copy text while history is on, and "Copy Image" from a web page.

## Pass criteria

- `compress:` lines in the app log show the size going down.
- The pasted image is as sharp, the same color and the same size on screen as
  with the setting off; the window shadow is still transparent.
- Text and web images paste as before.
