# Manual testing priorities

Work top-down, Critical first. Tier = impact if it turned out to be
broken. On pass, move the line to Backlog (dated); on fail, leave it in
place with a one-line note.

## Critical

- [ ] Vault (Touch ID, Keychain), named Pockets, sequential paste, tag toast, drag and drop - see `clipboard-vault-pockets.md`
- [ ] Floating clipboard popup (option-V): focus, paste into the app in front, full screen, image and file clips - see `clipboard-popup.md`
- [ ] Region OCR (shift-cmd-O), Auto-OCR, large-image shrinking, Universal Clipboard skip - see `clipboard-ocr-region.md`
- [ ] Clipboard SQLite store: import of existing history, secrets scrubbed, dedup, Clear all - see `clipboard-sqlite-store.md`
- [ ] Apple Vision OCR, opt-in clipboard Pockets, pasteboard privacy, likely-secret non-storage, self-copy suppression, Compare pause, shortcut conflicts, and History-lock enforcement - see `ocr-clipboard-pockets.md`
- [ ] Cohere Nano speech model; Whisper still works beside it in the release build - see `cohere-nano.md`
- [ ] Last words no longer dropped; Transcribing bar full width when the LLM is off - see `last-words-and-progress-bar.md`
- [ ] Picking a mic (checklist, widget mid-recording, iPhone), hover menu in every style, error look, paused keys, Spaces - see `mic-picking-and-hover-menus.md`
- [ ] Rename to Mouthpiece: an updated Dev Whisper keeps its data, hook and login item - see `rename-to-mouthpiece.md`
- [ ] Microphone permission in the built app (prompt, denied, MDM-blocked states) - see `mic-permission.md`
- [ ] Production hardening: CSP in the built app, single instance, setup checklist, verified downloads - see `production-hardening.md`
- [ ] Double-tap Fn (listener rewritten 2026-10-14 after the old one crashed the app on paste) - see `double-tap-fn.md`
- [ ] Always-on listening + shared capture/device groundwork - see `always-on-listening.md` (steps 2-4 and 12 affect every dictation)
- [ ] Voice commands (punctuation, lists, press enter) - see `voice-commands.md`
- [ ] Modes: per-mode model and LLM refinement - see `modes-rework.md`
- [ ] Auto-update from a published release - see `auto-update.md`
- [ ] Dictation deep links require the install token; webhook URLs kept out of logs - see `deep-link-token.md`
- [ ] Hardened runtime on release builds (mic, models, taps, updater still work) - see `hardened-runtime.md`
- [ ] Paste never arrives as a bare "v" (Cmd flag on the V itself, also Cmd+Z) - see `paste-cmd-v-race.md`
- [ ] 0.6.1 audit fixes: Enter held at a bare shell, attach phrases out of prose, listen cancel - see `release-audit-fixes.md`

## Important

- [ ] Compare mode pastes only once - see `compare-single-paste.md`
- [ ] Esc: close an empty recording, pass-through setting - see `esc-key.md`
- [ ] Cohere Nano by default, on a real microphone - see `cohere-default.md`
- [ ] Vocabulary spelled right without a prompt - see `vocabulary-sounds-like.md`
- [ ] Hold to talk or tap to keep recording - see `hold-to-talk.md`
- [ ] Keep my clipboard - see `keep-clipboard.md`
- [ ] Transcribe an audio or video file - see `transcribe-file.md`
- [ ] Smaller screenshots - see `clipboard-compression.md`
- [ ] Prompter: notch placement, following a real voice, dictation and calls alongside it - see `prompter.md`
- [ ] Prompter checklist mode: ticks arrive when you cover a point, not when you mention it - see `prompter-checklist.md`
- [ ] Keyboard control of the clipboard popup - see `popup-keyboard.md`
- [ ] Suggested tags, voice commands on clips, context for agents - see `clipboard-ai-voice-mcp.md`
- [ ] Long dictations can't vanish: post-stop panic guard, raw transcript saved to History and copied on failure, stop-path log lines - see `long-dictation.md`
- [ ] Fix paste: edit the last paste by voice, and the Settings → Clipboard catalogue - see `fix-paste.md`
- [ ] Apple Speech: macOS's on-device model as a speech model choice - see `apple-speech.md`
- [ ] Drag the widget from anywhere, buttons included, without breaking clicks - see `widget-drag.md`
- [ ] Compare mode: Superwhisper and Wispr Flow run alongside, three results saved - see `compare-mode.md`
- [ ] Jargon flash cards (deck, quiz, explain aloud) - see `jargon.md`
- [ ] AI and Git terms spelled right - see `ai-names.md`
- [ ] Meeting meters: Them / You lanes, warning when the call can't be heard - see `meeting-call-audio.md`
- [ ] Studio redesign: waveform studio, widget polish, mic check (mic must turn off) - see `studio-redesign.md`
- [ ] Several agents at once: address by name, agent menu, Orca/iTerm/Terminal delivery - see `agent-fleet-addressing.md`
- [ ] The mouthpiece command and MCP server (ask_user) - see `agent-cli-mcp.md`
- [ ] Per-repo .mouthpiece.json (replacements only after you allow the file) - see `repo-config.md`
- [ ] Point at things: selection, diff, screenshot, file:line - see `point-at-context.md`
- [ ] Hooks for Codex, Gemini CLI, OpenCode and Aider - see `more-agent-hooks.md`

- [ ] Esc pauses a dictation (Resume / Transcribe / Delete) and passes Esc on to other apps - see `esc-pause.md`
- [ ] Show the widget only while dictating (appears on the shortcut, hides after the paste) - see `widget-only-while-dictating.md`
- [ ] Dictation sounds (start, stop, pasted, failed) - see `dictation-sounds.md`
- [ ] Mic fallback skips Bluetooth, dead mic swapped mid-recording, Switch mic menu, decibel level meter, widget menu in every style - see `mic-fallback-and-switch.md`
- [ ] Dictation accuracy fixes (casing, lists, backtrack, capitalization) - see `dictation-accuracy.md`
- [ ] Pauses to think don't leave "..." or "--"; "Open at login" setting - see `pause-marks.md`
- [ ] Mic visibility, quick switching, "no sound" warnings - see `mic-visibility-and-silence.md`
- [ ] Isolated Voice + voice enrollment (required before always-on) - see `isolated-voice.md`
- [ ] Names from your project (terminal/editor repo names in dictation) - see `project-names.md`
- [ ] Snippet library - see `snippets.md`
- [ ] Backtrack self-correction - see `backtrack.md`
- [ ] History search + reprocessing - see `history-search-reprocess.md`
- [ ] History keeps the original + learning from corrections - see `history-original-and-corrections.md`
- [ ] Output webhook - see `output-webhook.md`
- [ ] LLMs from LM Studio / llama.cpp / Jan, and adding a .gguf file to Ollama - see `local-llm-servers-and-model-files.md`
- [ ] Agent prompt voice commands (send it, attach the error, scratch that) - see `agent-prompt-voice-commands.md`
- [ ] Transcribe while you talk (chunked transcription, silence skipping) - see `transcribe-while-talking.md`
- [ ] Reply to a waiting coding agent by voice (hook, pill, reply shortcut, focus hop) - see `agent-reply.md`
- [ ] Privacy: History lock (Touch ID), transcript-free logs, no Ollama cloud models - see `privacy-lock.md`
- [ ] Discard with Esc (and ⇧Esc undo), seven widget styles incl. Notch - see `discard-and-styles.md`
- [ ] Meeting mode: record a meeting, transcript split by speaker - see `meeting-mode.md`
- [ ] Meeting mode Phase 2: dual-channel system audio (`CATapDescription`), speakerphone echo gate, push-to-talk coexistence, local call auto-detect/auto-stop, and offline active-speaker naming via Accessibility - see `meeting-phase2.md`
- [ ] Meetings: stand-up speakers, saved-meeting View/Copy, rename and summary - see `meeting-notes-handoff.md`

## Minor

- [ ] Website brought up to date with the app (wording, guide steps, roadmap) - see `website-refresh.md`
- [ ] Settings sidebar groups and tabs - see `settings-sidebar-groups.md`
- [ ] Vocabulary list: colours by set, filter, sort, new words at the bottom - see `vocabulary-sets.md`
- [ ] Structure long prompts (Goal / Context / Constraints / Done when) - see `structured-prompts.md`
- [ ] Spoken code symbols and commit messages - see `code-symbols-commit-messages.md`
- [ ] Compact widget: 280px, contained flyout with thin scroll bar, full error text - see `compact-widget-polish.md`
- [ ] New app icon and menu bar icon (incl. recording dot on dark menu bars) - see `new-icons.md`
- [ ] Live input level meter - see `live-level-meter.md`
- [ ] Insights page - see `insights.md`
- [ ] Signal sidebar Settings, theme picker, widget flyout - see `signal-sidebar-settings.md`
- [ ] Settings layout toggle, About page, vocabulary books - see `settings-layout-toggle-about-vocab-books.md`
- [ ] Settings visual cleanup - see `settings-dictation-cleanup.md`
- [ ] Dictation page order + model speed/accuracy bars - see `dictation-reorder-model-bars.md`
- [ ] Website: Features, Guides and Roadmap pages - see `website-feature-pages.md`

## Backlog (passed)

- [x] 2026-10-28 - Allow pasting: words copied when Accessibility is missing, one-click fix in the widget (personal and corporate Mac; an update from an ad-hoc build needed `tccutil reset Accessibility dev.mouthpiece` once) - see `allow-pasting.md`
- [x] 2026-10-14 - Stable dev signing + crash-proof logging - see `dev-signing-crash-logging.md`
- [x] 2026-09-08 - Append clipboard - see `clipboard-append.md`
