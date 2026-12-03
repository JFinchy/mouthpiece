# AI names spelled right

Branch: `fix-tail-words`
Files changed: `src-tauri/src/ai_terms.rs` (new), `names.rs`, `stt.rs`,
`pipeline.rs`, `file_tagging.rs`, `config.rs`, `lib.rs`,
`src/settings/sections/vocabulary.tsx`, `src/testing/mockBackend.ts`

## What to verify

AI model, company and tool names come out spelled the way their makers
write them, without breaking everyday words that share a spelling. Tests
use macOS `say`; a real voice and mic need a human.

## Steps

1. Settings → Vocabulary: "Spell AI and Git terms correctly" is ticked. Open
   "What's included" and skim the list.
2. In any text field, dictate:
   - "Switch the agent to Claude Opus 5.5 and compare it with GPT 6.2 Sol."
   - "Gemini 4 Argon is deprecated, move to Gemini 4 Carbon."
   - "We run Qwen and DeepSeek through Ollama and LM Studio."
   - "Fine-tune with LoRA on Hugging Face, then serve it with vLLM."
   - "Run it in Claude Code, then ask Codex and ChatGPT."
   - "Open a PR against main, leave a nit, then cherry-pick it into a new worktree."
   - "Use gh pr create, then LGTM, merge it into main."
3. In a terminal (CLI mode), dictate "quantize it with llama.cpp in a
   Next.js app and look at main.rs".
4. Dictate everyday sentences: "Move the cursor to the end of the line",
   "She wrote a sonnet and a haiku", "Deploy the code to the cloud".
5. Untick the toggle and repeat one sentence from step 2.

## Pass criteria

- Step 2: every name spelled exactly as written above (GPT-6.2 with the
  hyphen, Gemini 4 Argon with spaces, Ollama, vLLM, LoRA).
- Step 3: `llama.cpp` and `Next.js` without an `@`; `@main.rs` with one.
- Step 4: unchanged: lowercase "cursor", "sonnet", "haiku", "cloud".
  Also try "we moved to Maine" and "I like to knit": unchanged.
- Step 5: back to Whisper's raw spellings (e.g. "Cloud Code", "Olima").
