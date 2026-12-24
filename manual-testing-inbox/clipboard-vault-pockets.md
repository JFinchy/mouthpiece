# Vault, named Pockets, sequential paste, tag toast, drag and drop

Branch: `clipboard-workbench`
Files changed: `src-tauri/src/vault.rs`, `sequence.rs`, `toast.rs`,
`pockets.rs`, `popup.rs`, `swift/MacosClipboard.swift`, `src/PopupView.tsx`

## What to verify

Touch ID, the Keychain, watching for Cmd+V, the toast's focus behaviour and
native drags can't be checked by the automated tests.

## Steps

Use a signed build with clipboard history on and Accessibility allowed.

1. Copy the made-up value `vault-canary-123`. In the popup, choose
   Save to Vault > as #password.
2. Select the Vault clip, press Return, pass Touch ID, then paste into a note.
3. Copy `vault-canary-123` again from the note and open the popup.
4. Wait two minutes without using the Vault, then select the clip.
5. Quit and reopen Mouthpiece, unlock and paste the clip again.
6. Turn on History lock, open the popup and unlock it.
7. Make a Pocket with three text clips. Use Paste combined, then
   Paste one by one and press Cmd+V three times in a text editor.
8. Start Paste one by one again, copy something else, then press Cmd+V.
9. While typing in an editor, copy a word and press ctrl-opt-shift-cmd-C.
   Keep typing, then repeat and click a tag on the toast.
10. Drag a text clip, a file clip and an image clip from the popup into
    TextEdit, Finder and a chat app.

## Pass criteria

- Steps 1-2: the clip shows only dots; the pasted value is right.
- Step 3: history shows a "not stored" marker, not the value.
- Step 4: it asks for Touch ID again.
- Step 5: it still decrypts, with no Keychain error.
- Step 6: the popup stays open through Touch ID.
- Step 7: each Cmd+V pastes the next clip, in order, once.
- Step 8: the sequence ends and your own copy pastes.
- Step 9: typing is never interrupted; the tag is added.
- Step 10: each drop receives the text or the file itself.
