# Keyboard control of the clipboard popup

Branch: `popup-keyboard`
Files changed: `src/PopupView.tsx`, `src/PopupPalette.tsx`, `pockets.rs`,
`clipstore.rs`

## What to verify

The tests drive a browser. The real panel may handle ⌘ shortcuts differently.

## Steps

1. Press ⌥V, then ⌘T. Type a tag, Enter, Enter.
2. Search for something, press ⌘A, then ⌘C, then paste into a note.
3. Press ⇧↓ twice, then ⌘P.
4. Press ⌘K, type "new pocket from", press Enter.
5. Press ⌘[ and ⌘] to switch Pockets, then ⌘↵ with a text editor behind.
6. Press ⌘K, then Esc.

## Pass criteria

Every step works without the mouse, no system shortcut takes over (print,
select all), and Esc in step 6 closes only the actions.
