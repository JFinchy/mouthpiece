# Transcribe an audio or video file

Branch: `clipboard-compression`
Files changed: see `git log` on the branch.

## What to verify

The file dialog and real recordings only exist in the app.

## Steps

1. Settings, Meetings, "Transcribe a file…". Pick a voice memo (m4a).
2. Do the same with a screen recording (mov) with two people talking.

3. Pick a file longer than 2.5 hours.
4. Start on a long file and quit while it says it is transcribing or just
   after picking it, then reopen.

## Pass criteria

Each appears in the list under its file name, shows progress, and ends with a
transcript split by speaker. The original file is untouched. The long file is refused with the limit, and after a restart there is
no empty, untranscribable entry.
