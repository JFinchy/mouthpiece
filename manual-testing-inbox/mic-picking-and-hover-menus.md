# Picking a mic, hover menus in every style, error look, paused keys, Spaces

Branch: `fix-mic-picker` (worktree `~/orca/projects/dev-whisper-release-062`)
Files changed: see `git log df6d841..fix-mic-picker`

## What to verify

Picking a microphone was broken in two places (the setup checklist's
"Choose microphone" did nothing; picking a mic in the widget mid-recording
didn't switch). The real switch only happens on real audio hardware, and
the new hover menu for Pill/Notch/Minimal changes the window's shape, which
the browser tests can't see.

## Steps

1. Plug in a second mic (or have an iPhone nearby for Continuity). Start a
   dictation, hover the widget, pick the other mic. The row highlights
   straight away; within a few seconds the widget says "Mic switched", and
   the words you say next come from the new mic.
2. Pick the iPhone microphone mid-recording. Nothing freezes while it
   connects. Unplug/walk away from it: the widget offers "Switch mic".
3. Unplug your preferred mic so Settings shows "… isn't connected" in the
   setup checklist. Click **Choose microphone**: the mic list opens. Pick
   one; the checklist item clears.
4. In Settings > Dictation, switch widget style to Minimal, then Pill, then
   Notch. In each, hover the widget for about half a second: it grows into
   the Compact layout with the menu; move away and it shrinks back to its
   own shape (Notch stays centered under the menu bar). Clicking the record
   button quickly doesn't open the menu first.
5. In each style, make an error (record a second of silence): it shows an
   icon, "No speech detected", and the detail, fully readable.
6. Talk normally while recording: the waveform sits around the middle and
   only reaches the top when you're loud.
7. Switch Voice Isolation in Settings > Voice: the widget's hover menu shows
   the same setting, and the other way round.

8. Paused keys: start a dictation, press Esc (paused). Each button shows
   its key. Press ⇧Esc: recording resumes. Esc again pauses; Esc once more
   deletes. While not paused, ⇧Esc still works normally in other apps
   (e.g. it's not swallowed in your editor).
9. Spaces: with two desktops, switch between them (Ctrl-←/→): the widget
   is on both. Put an app full-screen: the widget shows over it. Mission
   Control doesn't move it.

## Pass criteria

Every pick switches the mic (during a recording, immediately); the
checklist buttons act; each widget style opens the menu on hover and goes
back to its own shape; errors are readable in every style.
