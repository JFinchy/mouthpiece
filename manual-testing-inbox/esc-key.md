# Esc: closing an empty recording, and passing it through

Branch: `clipboard-compression`
Files changed: see `git log` on the branch.

## What to verify

Esc closes a recording with nothing in it, pauses one with words, and reaches
the app in front only when the setting is on. Needs a real mic and keyboard.

## Steps

1. Start dictating and press Esc straight away.
2. Start, stay quiet for five seconds, press Esc. Do it again with your usual
   background noise (music, typing).
3. Start, say a sentence, press Esc. Then whisper a sentence and press Esc.
4. Turn off "Pass Esc on" (Settings, Dictation). With Claude Code working in a
   terminal, dictate into it and press Esc.
5. Turn it back on and repeat step 4.

## Pass criteria

1 and 2 close with no paused screen. 3 pauses both times. In 4 the agent keeps
working; in 5 it is interrupted.
