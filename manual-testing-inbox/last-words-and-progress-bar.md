# Last words kept; progress bar without the LLM

Branch: `fix-tail-words`
Files changed: `src-tauri/src/stt.rs`, `src-tauri/src/modes.rs`,
`src-tauri/src/recording.rs`, `src/WidgetView.tsx` (plus tests)

## What to verify

1. The last word or few words of a dictation are no longer dropped. Whisper
   often returned nothing for clips of about a second: a short dictation, or
   the last words after a pause (live transcription sends those on their
   own). Short clips now get a second of silence after them. Tested with
   synthetic speech; needs a real voice and mic.
2. With the LLM off for the current mode, the Transcribing bar fills the
   whole width instead of leaving an empty Refining half.

## Steps

1. Dictate a sentence, pause about a second, then say one or two short
   words ("thanks", "send it", "okay") and stop. Repeat 5 times, in the
   terminal and in Slack.
2. Dictate just one word ("okay") and stop.
3. Tap the hotkey on and off quickly without speaking, a few times, in a
   room with some background noise (fan, keyboard). Nothing should paste.
   (Whisper used to return nothing for any clip under a second; short
   clips are now padded, so this checks no phantom "Thank you." appears.)
4. Dictate normally a few times, short and long, and compare with before.
5. In Settings → Modes, set the mode for the app you're in to LLM
   refinement **Off** with structuring off. Dictate: watch the bar while
   transcribing.
6. Set it back to a model (or Global). Dictate: the bar shows the
   Transcribing part on the left and room for Refining on the right.
7. With LLM Off, say "generate boilerplate for a React component named
   User Profile": the Refining half appears when the LLM starts.

## Pass criteria

- Steps 1-2: the final words appear every time.
- Step 3: nothing pasted, or "No speech detected".
- Step 4: no new dropped or invented words; time to paste feels the same.
- Step 5: one full-width amber bar, no second segment, no grey second dot.
- Steps 6-7: the two-part bar, as before. Known limitation: with "Only when
  needed" on, a mode that can use the LLM keeps the Refining half even when
  that dictation turns out clean enough to skip it, since that's only
  known after transcribing.
