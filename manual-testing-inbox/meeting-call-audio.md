# Meeting meters: Them / You lanes, warning when the call can't be heard

Branch: `fix-mic-picker` (worktree `~/orca/projects/dev-whisper-release-062`)
Files changed: `src-tauri/src/meeting.rs` (`CallAudioWatch`), `src/WidgetView.tsx`

## What to verify

During a meeting the widget shows the call ("Them") and you on separate
lanes, and warns when the call's audio isn't reaching Mouthpiece. Only a
real call shows whether the levels and timings feel right.

## Steps

1. Join a real call (Zoom/Meet) on this Mac and start a meeting recording.
   Both lanes move: Them when others talk, You when you talk.
2. Start a meeting with no call playing (or the call on your phone). After
   about 30 s the widget says "No call audio yet" in amber; Detailed and
   Caption say what to check. Play the call on the Mac: it clears.
3. On a call, stay silent with everyone muted for over 2 minutes: "Call
   quiet for 2 min". Someone speaks: it clears.
4. While a meeting records, open Settings > Dictation > Test mic: the meter
   follows your voice only, not the call.

## Pass criteria

Lanes are labelled and move with the right side; the warning appears only
when the call really can't be heard, and clears by itself.
