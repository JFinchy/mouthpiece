# Apple Vision OCR, clipboard Pockets & pasteboard privacy

Branch: `ocr-clipboard-pockets`
Files changed: `src-tauri/swift/VisionOCR.swift`, `src-tauri/swift/MacosClipboard.swift`, `src-tauri/src/ocr.rs`, `src-tauri/src/pasteboard.rs`, `src-tauri/src/pockets.rs`, `src-tauri/src/paste.rs`, `src-tauri/src/shortcut.rs`, `src-tauri/src/compare.rs`, `src-tauri/src/config.rs`, `src-tauri/src/lib.rs`, `src/settings/sections/clipboard.tsx`, `src/testing/mockBackend.ts`, `e2e/clipboard.spec.ts`, `docs/ocr-clipboard-plan.md`, `FEATURES.md`

## What to verify

This is implementation-complete and automated tests pass, but it needs a
real signed macOS app pass. The risky behavior is OS-level: Vision quality
and memory, pasteboard consent, exclusion markers, Accessibility-driven
self writes, focus/source races, sleep/wake, another clipboard manager, and
foreground-app shortcut conflicts cannot be proven by Playwright mocks.
Treat clipboard privacy, secret handling, and shortcuts as Critical.

## OCR steps

1. Build/run the app, open **Settings → Clipboard**, and choose
   `docs/media/hero.png`. Confirm clear text appears and the clipboard did
   not change until you click **Copy text**.
2. Copy a screenshot (Cmd+Shift+4), return to **Read clipboard image**, and
   confirm it reads the selected area. Cancel the file picker once and
   confirm nothing changes.
3. Try a blank image, a non-image renamed `.png`, a rotated EXIF image,
   HEIC/WebP/TIFF where available, a copied Finder file (should tell you to
   use Choose image), and an image over the documented limits.
4. Click **Read clipboard image**, then immediately click **Choose image…**
   (or the clipboard button again) while the first read is running.
   Confirm the newer request cancels the older one and the stale result
   cannot replace the latest result.
5. Repeat OCR 20 times while watching Activity Monitor/Instruments for
   steadily growing memory. Confirm there is no model download or network
   OCR request initiated by Mouthpiece.

## Clipboard history and Pocket steps

1. With history off, copy several items. Enable **Keep clipboard history**:
   none of those older items should appear.
2. On macOS 15.4+, test Default/Ask, Always Allow, and Always Deny in
   **Privacy & Security → Paste from Other Apps**. Ask/Deny must show the
   permission state, not a silent empty history or repeated prompts.
3. Copy text rapidly from Terminal, an editor, a browser, and Finder.
   Confirm only the latest generation per poll is promised, rapid
   intermediates may be missed, and labels say “frontmost when detected”
   unless an app declares a source.
4. Copy from 1Password/Bitwarden/a password field that uses concealed or
   transient markers. Confirm nothing is stored. Repeat during sleep/wake
   and with Universal Clipboard where available.
5. Copy a private key and an `api_key = ...` assignment. Confirm only a
   “not stored” marker appears, with no Copy/Pin/Combine action, and the
   canary is absent from `~/Library/Application Support/dev.mouthpiece/clipboard/pockets.json`,
   `app.log`, DOM attributes/tooltips, and events.
6. Dictate normally, use copy-only, copy a meeting, restore a Pocket clip,
   and combine clips. Confirm Mouthpiece’s own writes do not re-enter or
   reorder history and an external copy in between is not dropped.
7. Run Compare mode with history on. Confirm captures pause through the
   full collection and resume afterward.
8. Pin/unpin, delete, search/tag-filter, combine multiple clips, exceed the
   25-pin and size limits, and clear all. Confirm exact text/order, clear
   confirmation, and that Clear cannot resurrect an in-flight snapshot.
9. Corrupt `~/Library/Application Support/dev.mouthpiece/clipboard/pockets.json`
   in a test profile and restart. Confirm a visible storage error, that the
   file is not silently overwritten, and that **Clear all** recovers an
   empty store. While capturing, change retention days and clear history
   mid-copy; confirm no lost-but-written clips or cleared-clip resurrection.
10. Confirm the store directory/file are owner-only (0700/0600).

## Shortcut and lock steps

1. Try the default Hyper-C while Settings and Terminal are frontmost.
   Terminal’s Option-Shift-Command-C Copy plain text must remain untouched.
2. Record each other shortcut (push-to-talk, paste-as-is variant, agent
   reply, Pocket) over the others. Every clash should be refused.
3. Hold a Pocket chord to generate key repeat; confirm one idempotent add
   and no focus theft. Test the tray and Settings button fallbacks, including
   with history off (explicit actions still work) and while a Compare run
   is active.
4. Enable the History lock. OCR and paste edits should remain usable;
   clipboard list/copy/pin/combine/delete/clear and Add-to-Pocket (button,
   tray, and shortcut) should lock in both UI and backend responses, clear
   on-screen clips and OCR results, zero the counts, and require Touch ID/password.
5. Copy a clip, then copy it back from Pocket. Confirm the restored write
   claims Mouthpiece as its source — re-adding it explicitly must not
   attribute it to the original app.

## Saved screenshot follow-up (not in this slice)

The planned next stage is opt-in **Saved screenshot → clipboard**: normal
Cmd+Shift+4 still saves a file, Mouthpiece watches macOS's configured
screenshot folder, waits for the write to finish, copies the image, and
does not overwrite a newer clipboard value. Verify it has shipped before
testing that behavior.

## Pass criteria

- OCR is accurate enough on real screenshots/code, bounded, cancellable,
  and never copies until requested.
- No concealed/transient secret is retained or exposed; likely secrets are
  not stored as plaintext.
- Permission, storage, Compare, lock, and shortcut states are explicit.
- Dictation, paste verification, meeting copy, and Pocket copy have no
  feedback-loop corruption or lost external clipboard generations beyond
  the documented rapid-copy polling limitation.
