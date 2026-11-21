# Test gaps

User-facing flows with no test that would catch them breaking, from an
audit on 2026-11-21 (after "Choose microphone" and picking a mic in the
widget turned out to be broken with every test green). Work top-down;
delete a line once a test covers it. How the tests work: `TESTING.md`.

Fixed in the same pass, with regression tests: picking a mic (Settings
picker, widget menu mid-recording, slow mic switch), "Choose microphone"
and "Change hotkey" in the setup checklist, hotkey capture and its error,
Voice Isolation syncing between Settings and the widget, the hover menu in
every widget style, and `scripts/check-events.sh` (every UI listener has a
backend sender).

## Critical

- [ ] Download and use a speech model (`voice.tsx`): click Download,
  play `model-download-progress` / `model-download-complete`, click Use →
  `set_active_model`; `model-download-error` shows its text.
- [ ] Recording fails to start (`recording-error`, `WidgetView.tsx`):
  message shows, widget back to idle, record button usable.
- [ ] A checklist item clears once fixed. Needs the mock's `get_readiness`
  to be computed from state (see Harness below).
- [ ] Every checklist fix does something visible, from every page (loop
  over `ReadinessFix`); "Download model" has no `data-fix-target` yet.

## Important

- [ ] Widget hover: next-mode pills (click → `set_next_mode_override`,
  click again → `null`, cleared after a dictation); "System default" mic
  row (`name: null`).
- [ ] Minimal style: the dot starts a detected meeting / opens a saved one.
- [ ] `meeting-failed`; Summarize a meeting.
- [ ] Test mic: `start_mic_check` / `stop_mic_check`, meter moves (the mock
  emits no levels yet).
- [ ] Open at login, double-tap Fn toggles.
- [ ] Integrations: Copy only, Press Enter, webhook URL + Send test.
- [ ] Vocabulary: add a term, replacements, snippets (only the failing save
  is tested).
- [ ] History: search, delete, clear, retention, journal.
- [ ] Wake word, voice enrollment.

## Minor

- [ ] Appearance controls and the ⌘1–⌘4 theme keys (only "renders").
- [ ] Widget hover: waveform engine and colourway.
- [ ] Widget follows Settings: `theme-changed`, `waveform-config-changed`,
  `shortcut-changed`, `modes-changed`.
- [ ] Update-available dot on the gear button.
- [ ] `clear_logs`, mode preview, `pull_llm_model`.

## Backend (Rust unit tests)

- [ ] What a mic pick does (`pick_mic_now` → `audio::switch_now`): not
  recording / ambient tap / same device → no switch; fallback choice.
  Pull the decision into a pure function; building streams needs cpal.
- [ ] `recording.rs` has no unit tests: start / stop / pause / delete /
  cancel-paste, the one-shot mode override. Needs logic split from
  `AppHandle`.
- [ ] `widget_menu.rs::handle`: parse menu ids into an enum and test it
  (Playwright can't reach native menus).
- [ ] Commands that must emit an event (like `mic-mode-changed`): needs
  tauri's `test` feature (`tauri::test::mock_app`).

## Harness

- [ ] Make the mock behave like the backend: a recording state,
  `toggle_recording_command` emits `recording-started`, readiness computed
  from state. The mock being more helpful than the app is how the mic bug
  passed.
- [ ] Two windows in one test (Settings + widget, events relayed), for
  "changed in Settings, the widget never heard".
- [ ] Coverage gate: fail when a mock command is never called by any test
  (with an allowlist), and make unhandled mock commands `console.error` so
  the fixture fails on them.
