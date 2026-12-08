# Compare mode (Mouthpiece vs Superwhisper vs Wispr Flow)

Branch: `compare-mode`
Files changed: `src-tauri/src/compare.rs` (new), `recording.rs`, `config.rs`, `lib.rs`, `src/settings/sections/compare.tsx` (new), `layouts.tsx`, `mockBackend.ts`, `e2e/compare.spec.ts`

## What to verify

Turning on Compare mode makes each dictation also start and stop Superwhisper and Wispr Flow, and saves all three transcripts to one JSON line. The triggers are deep links and synthetic key presses into other apps, and the results come from those apps' own history files. Only a real run with both apps installed and signed in can show whether that works.

## Steps

1. Superwhisper and Wispr Flow running and signed in. In both, turn off auto-paste (or open a scratch note and click into it, so their pastes land somewhere harmless). In Wispr Flow, make sure history isn't turned off.
2. Settings → Advanced → Compare with other apps: both listed as installed. Tick "Also run Superwhisper and Wispr Flow on each dictation".
3. Hold the Mouthpiece hotkey and say: "Let's merge the PR into main after Claude Code reviews the diff." Release.
4. When you press, Superwhisper's recording indicator and Flow's hands-free bar should both appear. When you release, both should stop. Mouthpiece's widget says "Saved for comparison, not pasted" and nothing is pasted by Mouthpiece.
5. Within about a minute, the card's count goes up by one after reopening Settings ("1 run saved"). Click "Show in Finder": `runs.jsonl` and a `.wav` with the same id are there.
6. Open `runs.jsonl`: the last line has `mouthpiece.text`, `superwhisper.text` and `wispr_flow.text` all filled, and `notes` is empty.
7. If Superwhisper did not start in step 4 (its record links need a recent Superwhisper): switch "Start and stop Superwhisper with" to "its shortcut (⌥Space)" and repeat step 3. With the shortcut, also check that Mouthpiece's own recording doesn't stop early (both use Space).
8. Reply to a coding agent (or run `mouthpiece listen`) with Compare mode on: the answer is delivered as usual and no run is saved.
9. Press Esc to delete a dictation mid-recording: the other two stop and no run is saved.
10. Untick Compare mode: dictation pastes normally again and the other apps aren't started.

## Pass criteria

Steps 4-6 work with one of the two Superwhisper options (note which one in PRIORITIES.md). The saved line has all three texts. Agent replies and deleted dictations aren't compared, and turning the mode off restores normal pasting.
