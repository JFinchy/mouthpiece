# Prompter checklist mode

Branch: `prompter`
Files changed: `src-tauri/src/prompter_checklist.rs`, `prompter.rs`,
`llm.rs`, `src/PrompterView.tsx`, `src/settings/sections/prompter.tsx`

## What to verify

Points are struck through as you cover them. Tests use typed sentences and
a synthetic voice; only you can tell whether it keeps up with how you talk.

## Steps

1. Start Ollama. Settings → Prompter → Mode "Checklist: tick off what I
   cover", with "Check with my local AI model" on.
2. Enter a few real points from a talk you'd give, one per line. Click
   **Show prompter**, then **▶ Start**. The top left says
   "checking with <your model>".
3. Say "we'll come back to <first point> later". Nothing should tick.
4. Talk about the points as you normally would, out of order and without
   using their exact words. Note how long each tick takes and any that are
   wrong or missed.
5. Click a ticked item to untick it, keep talking about something else:
   it should stay unticked.
6. Quit Ollama and Start again. The top left should change to
   "keywords (model not answering)" after your first sentence, and saying
   a point's words should tick it.
7. Turn the model toggle off, repeat step 4, and compare.

## Pass criteria

Ticks arrive within a few seconds, mentions and put-offs don't tick, and
wrong ticks are rare enough that you'd trust it in a meeting.
