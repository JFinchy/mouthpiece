# Suggested tags, voice commands on clips, context for agents

Branch: `clipboard-workbench`
Files changed: `src-tauri/src/ai_tags.rs`, `voice.rs`, `context.rs`,
`pockets.rs`, `cli.rs`, `cli_server.rs`, `src/PopupView.tsx`

## What to verify

The real local model, real speech and a real MCP client aren't covered by the
automated tests.

## Steps

1. In Settings > Clipboard, turn on suggested tags. With Ollama running,
   copy a SQL query and then a stack trace. Open the popup.
2. Keep one suggested tag and remove another.
3. Dictate while several clips are copied.
4. Select a clip, press Voice, say "tag dev, auth", press the dictation
   shortcut.
5. Select a clip containing "staging", press Voice, say "replace staging with
   production".
6. Put two clips and one Vault clip in play, then use Copy as context on a
   Pocket and paste into a note.
7. From a coding agent with the `mouthpiece mcp` server, ask for the
   clipboard context with the setting off, then on.

## Pass criteria

- Step 1: sparkle tags appear within a few seconds, only sensible ones.
- Step 3: dictation is no slower than before.
- Steps 4-5: the popup stays open while you speak; tags are added; an edited copy appears and the original stays.
- Step 6: the Markdown holds the Pocket's clips and nothing from the Vault.
- Step 7: refused when off; returns the Pocket when on.
