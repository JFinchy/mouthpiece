# Apple Vision OCR + Clipboard Pockets

Status: adversarially reviewed and revised, 2026-12-14. The existing
"Append clipboard" voice command and "Fix paste" catalogue stay separate.

## Review outcome and scope decision

The first proposal was **not** implementation-ready. The adversarial review
found blockers around modern pasteboard consent, a Terminal shortcut
conflict, plaintext secret retention, renderer-side disclosure, self-copy
feedback loops, unbounded pinned storage, AppKit locking, local-model
privacy, and unbounded OCR images.

The implementation is therefore split into safer stages. The current slice
covers stages 1-4 below. Saved-screenshot clipboard handoff is stage 5, and
**local-AI tags are stage 6, not silently included in the first slice.**

1. Native pasteboard/shortcut/Vision foundations.
2. Explicit OCR only: no automatic image history.
3. Permission-aware text history with deterministic tags and no AI.
4. Bounded Pockets and chronological multi-clip copy.
5. Opt-in **Saved screenshot → clipboard**: preserve macOS's normal Cmd+
   Shift+4 file, watch the configured `com.apple.screencapture` folder, wait
   for a new screenshot to finish writing, then copy the actual image. Prime
   the folder at startup, never copy old files, and never overwrite a newer
   clipboard value if the user copies something while the file stabilizes;
   offer an explicit Copy latest screenshot fallback instead. If macOS's
   target is already Clipboard, report that no watcher is needed.
6. Later: local-AI tags with a hardened numeric-loopback transport, bounded
   responses, proxy bypass and no redirects; a bounded/cancellable queue;
   provenance for model-generated tags; and explicit disclosure that local
   servers may retain prompts and that secret detection can have false
   negatives.

## OCR (Apple Vision)

- Settings → Clipboard → **Read text from an image** has **Choose image…**
  and **Read clipboard image** actions. Cancel, no image, no recognized text,
  malformed input, and failure are distinct outcomes.
- `VNRecognizeTextRequest` runs at `.accurate` quality on a serial background
  worker. Vision processing is on-device; Mouthpiece starts no OCR network
  request or model download. No Screen Recording or Accessibility grant is
  needed for an existing file/clipboard image.
- ImageIO validates the encoded bytes, dimensions, checked pixel count, and
  orientation before recognition. Limits: 40 MiB encoded and 24 MP decoded.
  Only the first TIFF/animation frame is read. A copied file URL is not
  treated as image data; the user chooses that file explicitly instead.
- The current locale is used when Vision supports it at the selected
  revision, otherwise US English. Line ordering is explicitly **best
  effort**, using vertical rows and left-to-right order within each row;
  multi-column documents are not promised to read perfectly.
- One native request runs at a time. Starting another cancels the current
  `VNRequest`; request generations and UI sequencing make stale results
  latest-request-wins. Native worker operations use `autoreleasepool`.
- Image buffers exist only in memory during the request and are released
  afterward. Images are not written to disk or added to history.
- The C ABI uses pointer-plus-length buffers with matching free functions,
  not NUL-terminated text. Rust owns them through an RAII wrapper.
- Copy is a separate native action and rejects empty text. OCR output is not
  "cleaned up" because that can corrupt code and identifiers.

## Large images, region OCR and Auto-OCR (2026-12-23)

This supersedes the 40 MiB / 24 MP refusal limits and "no screen-region OCR,
no automatic OCR" above.

- An image whose longest side exceeds the setting (default 2560px, 1440 to
  3840) is downscaled and converted to grayscale on white. The short side isn't taken below 1440px, so long scrolling
  captures stay legible. Refused only if unreadable, over 100 MiB, or over
  200 MP.
- Region OCR (default ⇧⌘O, can be switched off) uses `screencapture -i`,
  needs Screen Recording, copies the text and, with history on, stores it
  tagged `ocr`. Text that looks like a secret is copied as concealed and not
  stored.
- Auto-OCR (off by default) reads copied images in a background queue that
  explicit OCR doesn't cancel. Only text is kept.
- Automatic capture skips Universal Clipboard values. Add to Pocket still
  takes them.

## Permission-aware clipboard history

- **Keep clipboard history** is off by default. Enabling or launching primes
  `changeCount`, so an older clipboard value is not silently ingested.
- Unattended capture requires `.alwaysAllow` on macOS 15.4+. `.default` and
  `.ask` show **Permission needed**, `.alwaysDeny` shows **Capture denied**;
  neither case repeatedly reads content or generates alerts. A Settings fix
  opens Privacy & Security → Paste from Other Apps. Earlier macOS versions
  use availability guards and retain the existing behavior.
- The UI distinguishes disabled, capturing, permission needed/denied,
  paused for Compare mode, and storage failure. Disabling stops snapshots
  and unregisters the Pocket shortcut but retains existing entries.
- AppKit pasteboard work is serialized through the main-thread native path
  with bounded waits. Vision, file I/O, JSON persistence, and any model work
  stay off that thread. No store lock is held across a main-thread hop.
- A native snapshot records start/end change counts, every item's types,
  one selected item's text, declared source, and remote-clipboard state.
  It commits only when the counts match, with a bounded retry for the newest
  generation. Every item is checked for exclusions **before any text read**.
  Mixed/ambiguous multi-item text is skipped rather than concatenated.
- Skip concealed, transient, auto-generated, and known legacy password/
  clipping markers. Also honor `org.nspasteboard.source` as spoofable
  declared provenance and `com.apple.is-remote-clipboard` as another-device/
  unknown provenance. Rapid intermediate copies can be missed; the UI does
  not promise a lossless history.
- Frontmost metadata is labelled **Frontmost when detected**, never "Copied
  from." It is omitted when focus changes during capture, for Mouthpiece,
  and for remote clipboards. Polling has no perfect source-app guarantee.
- Compare-mode collection suppresses automatic capture, preventing the
  other dictation apps' paste/restore transitions from becoming clips.

## Safe Mouthpiece writes and exact generations

- One native writer handles Rust and former webview copy actions. It returns
  the exact pasteboard generation and records that generation as self-
  authored; only those exact generations are skipped, never "the next
  change" (which could belong to another app). Paste verification retries
  each register their own generation.
- Generated/restored writes carry `org.nspasteboard.AutoGeneratedType` and a
  declared `org.nspasteboard.source`. Automatic capture ignores them. An
  explicit Add to Pocket action may still save a generated value when it is
  otherwise safe.
- Ordinary text equality never inherits a pin or overwrites provenance.
  Identity is a random UUID plus a persisted monotonic sequence; chronology
  ties use that sequence rather than timestamp alone.
- A shared clipboard I/O mutex prevents the history reader from contending
  with append-clipboard reads and paste verification. A failure to capture
  history must never fail dictation delivery.

## Sensitive-data policy

- Detection is deterministic and best effort: private keys, common token
  forms, bearer/JWT shapes, and password/secret/token assignments.
- **Likely secrets are never written as plaintext to disk or Pockets in this
  slice.** Only a metadata-only "Likely sensitive content · not stored"
  marker may remain. It has no raw preview, Copy, Reveal, Pin, Combine, AI,
  log, or event payload containing the value.
- The explicit Pocket action refuses a likely secret with non-content
  feedback. There is no silent sensitive pin. Secret storage, if ever added,
  requires a separate informed opt-in and a new threat model.
- If a future sensitive-copy action is added, Copy must not require Reveal,
  needs explicit confirmation, and must write `ConcealedType`. This slice
  avoids that exposure by not storing sensitive values at all.
- Clear all removes the active store only. It cannot retract the current
  system clipboard, other managers, backups/APFS snapshots, or local-model
  logs, and it is not claimed as secure erasure.

## Store, retention, and combine semantics

- SQLite store `clipboard/clips.db` (`clipstore.rs`, schema v1): clips with
  one Type each, many-to-many tags, Pockets, an empty ciphertext-only Vault
  table, and a trigram FTS5 index. Directory is 0700, file 0600,
  `secure_delete` on. Transcript History retention/Insights/webhooks do not
  apply.
- An existing `pockets.json` is imported once, re-scanned by the current
  secret detector, and removed after the import commits. Pinned entries lose
  their text only to unmistakable credentials (`secrets::is_secret`), never
  to a contextual guess. An older Mouthpiece
  therefore sees an empty history after a downgrade.
- Identical text is one clip (SHA-256): copying it again moves it to the top
  and keeps its id, tags and Pocket membership. This replaces the earlier
  rule that equal text stays separate. Secret markers are never hashed.
- Search needs every word to match; `#word` matches a tag prefix. Types are
  filtered by the list, not by the search box.
- Corruption/read/write failures are visible and never converted into an
  empty store that the next write overwrites. Clear/disable/snapshot
  operations use a store epoch so an in-flight snapshot cannot append after
  Clear all. No work is allowed to resurrect a deleted entry.
- Defaults and hard bounds: 7-day ordinary retention, 100 ordinary entries,
  25 pinned entries, 64 KiB UTF-8 bytes per clip, 4 MiB total retained text,
  and 1 MiB combined output. Oversized capture/combine is rejected, never
  truncated. The UI shows pinned/storage counts and says **Pinned items are
  kept until deleted**.
- Retention runs at startup, on capture, on settings changes, periodically,
  and after the worker observes wake-like scheduling gaps. Ordinary age/
  count/byte pressure evicts oldest ordinary entries first. Pinned entries
  are capped and an action that cannot fit is refused rather than silently
  deleting another pin.
- Exact Unicode, line endings, trailing whitespace, and embedded NUL are
  preserved. Multi-item pasteboard ambiguity is skipped; embedded NUL uses
  length-based native buffers and JSON safely.
- Multi-select + **Copy N as one** resolves IDs in Rust, orders by timestamp
  and sequence, rejects missing IDs and oversized output, and joins exact
  values with two newlines. It never auto-pastes, steals focus, trims a
  value, or accepts renderer-supplied clip text.
- The backend History lock gates list, copy, pin, combine, delete, and Clear
  all. Locking controls disclosure/user mutation; disabling capture is the
  separate pause control. OCR and the paste-edit catalogue remain usable.

## Pocket shortcut and fallback actions

- The proposed `⌘⌥⇧C` is rejected: Terminal uses it for **Copy plain text**.
  The initial saved chord is Hyper-C (`⌃⌥⇧⌘C`), and v1 includes a shortcut
  recorder so users can replace any foreground-app conflict. Registration
  success alone is not treated as proof that a chord is safe.
- One registry checks push-to-talk, paste-as-is, agent reply, Pocket, and
  temporary Escape reservations. Registration changes are transactional
  with rollback. Key repeat is idempotent and feedback contains no clip text
  and steals no focus.
- **Add current clipboard to Pocket** in Settings and an **Add to Pocket**
  tray action work without a shortcut. The shortcut is registered only
  while history is enabled. Ordinary Cmd+C/Cmd+V and Cmd+Shift+V are never
  intercepted.

## Implementation boundaries

1. `swift/MacosClipboard.swift`, `swift/VisionOCR.swift`, `pasteboard.rs`,
   `ocr.rs`, and `build.rs`: native snapshots/writer, private-pasteboard test
   hooks, bounded Vision requests, cancellation, and RAII ownership.
2. `pockets.rs`: epochs, identity, private atomic store, retention/caps,
   deterministic tags, likely-secret dropping, capture lifecycle, commands,
   and deterministic race/unit tests.
3. `config.rs`, `shortcut.rs`, `agents.rs`, `discard.rs`, `compare.rs`, and
   `lib.rs`: transactional new setters, unified shortcut collisions,
   lifecycle, Compare suppression, and command registration.
4. `paste.rs` plus former frontend clipboard writes: exact self-generations
   and generated markers without changing dictation paste behavior.
5. `settings/sections/clipboard.tsx`: OCR, capture status/fix, history and
   Pocket manager, configurable shortcut, and existing paste edits. Both
   Sidebar and Chain layouts use the same wrapper.
6. `testing/mockBackend.ts` and `e2e/clipboard.spec.ts`: all new commands and
   states, including lock gating and no write before Copy.
7. Documentation and a **Critical** manual-testing entry for pasteboard
   permission, secret handling, and shortcuts; OCR UX remains covered in the
   same checklist.

## Verification and release gates

- Unit tests cover exact-generation self-writes, stable identity/dedupe,
  epochs, Unicode/NUL, oversize rejection, finite pinned/total-byte caps,
  secret canary absence, chronological combine, corrupt storage, and atomic
  permissions. Native tests use private named pasteboards, never the
  developer's real General pasteboard in parallel.
- Race behavior that can be unit-tested cheaply is covered (epoch abort
  outcomes, generation-scoped dedupe, secret non-storage, finite caps);
  the remaining races (Clear during a snapshot, focus changes, out-of-order
  OCR completion, persistence failure) are covered by design review plus the
  Critical signed-app manual pass below, not claimed as automated tests.
- Playwright covers every new command and enabled/disabled/locked/
  permission/storage states. Mock tests are not cited as proof of real OS
  privacy or clipboard behavior.
- Run the complete `bun run test` suite. Real fixtures/manual checks cover
  orientation, columns, code, HEIC/WebP/TIFF where supported, empty and
  malformed images, repeated OCR memory behavior, and huge images.
- Signed-app manual checks cover macOS 12 and 15.4+ where available,
  `.default`/`.ask`/`.alwaysAllow`/`.alwaysDeny`, Settings open/closed,
  accessory focus, sleep/wake, Universal Clipboard, password managers,
  lazy providers, rapid copies, all self-copy sources, and Terminal's Copy
  plain text. No claim of verification is made on unavailable OS versions.

## Deliberately later

- Saved-screenshot clipboard handoff (stage 5), then local-AI tags (stage 6),
  custom tag vocabularies, and editable separators.
- Automatic OCR history/thumbnails, screen-region OCR, and voice triggers.
- Rich text, files, arbitrary image restoration, and a floating paste picker.
- Sensitive plaintext storage/copy, end-to-end encryption, or Keychain-backed
  storage. Each needs an explicit threat model and migration design.

## Phase 3: floating popup

- The popup is a Tauri window converted to a non-activating `NSPanel`
  (`popup.rs`), built on first use. No new dependency.
- Clips are copied and pasted by id; the webview never supplies the text.
- Files are stored as paths. Images are opt-in (`keep_images`), because a
  picture can't be checked for secrets before it is written; they live
  unencrypted in `clipboard/images/`, at most 30 unpinned, 25 MiB each.
- The window asks to be excluded from capture, but macOS 15 and later ignore
  that for ScreenCaptureKit, so the UI says it can appear in screen shares.


## Phase 4: Pockets, Vault, Settings

- Vault (`vault.rs`): AES-256-GCM through `ring`, key in the login Keychain,
  bound to the clip id. Touch ID is enforced by the app; a biometric Keychain
  item would need entitlements. Locks after 2 idle minutes. Vault clips have
  no stored text, survive retention and Clear all, and can't be combined.
  A keyed fingerprint stops a vaulted value being captured again in the clear.
- Named Pockets; Paste Combined with a separator; Paste Sequential
  (`sequence.rs`) watches for Cmd+V rather than taking it over, so a paste
  chosen from a menu doesn't advance it.
- Settings keeps configuration only; history is browsed in the popup.
- Tag toast (`toast.rs`) and drag-out (`mp_window_start_drag`).

## Phase 5: tags, voice, agents

- `ai_tags.rs` (off by default) asks the configured local model for at most
  three tags from the existing vocabulary plus a starter list; only exact
  JSON is accepted. Waits until no dictation is running. Suggested tags show
  a sparkle until kept or removed.
- `voice.rs`: "tag dev, auth", or a "fix paste" edit applied to the clip and
  saved as a new one. Uses the same listen path as `mouthpiece listen`.
- `context.rs`: a Markdown bundle, also an MCP tool `clipboard_context`
  (off by default). Vault, sensitive, image and secret-looking clips are
  left out.
