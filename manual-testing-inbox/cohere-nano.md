# Cohere Nano (Cohere Transcribe 2 Nano as a speech model)

Branch: `cohere-nano` (worktree `dev-whisper-cohere`)
Files changed: `src-tauri/src/cohere.rs`, `stt.rs`, `models.rs`,
`backtrack.rs`, `build.rs`, `Cargo.toml`, `.cargo/config.toml`,
`src-tauri/transcribe-ggml/`, `scripts/gen-transcribe-rename.sh`,
`src/settings/sections/voice.tsx`

## What to verify

Cohere Nano can be downloaded, chosen and dictated with in the built app.
It's Critical rather than Important because it changes how the whole
binary links: transcribe.cpp brings a second copy of ggml, renamed at
compile time so it can't collide with whisper.cpp's. The tests proved
both engines work side by side in a test binary; the signed release app,
and Whisper still working in it, need a human.

## Steps

1. Settings → Voice. Under "Speech model" there's a row "Cohere Nano
   (English) — most accurate, fast", 528MB, with a note that it ignores
   your vocabulary list.
2. Click **Download**. The percentage climbs to 100 and the button becomes
   **Use** (about half a gigabyte; it's checksummed).
3. Click **Use**; it shows **Active**. Wait about 20 seconds (the first
   load compiles its shaders in the background), then dictate a sentence
   into a text editor. It pastes promptly.
4. Dictate "git commit update readme" into a terminal, "camel case user
   profile id", and "Hello comma world period": each comes out formatted
   (`git commit -m "update README"`, `userProfileId`, `Hello, world.`).
5. Dictate "Okay." and "Send it." on their own: both come through.
6. Dictate "Send the invite to Bob, actually Alice." It pastes "Send the
   invite to Alice."
7. With **Transcribe while you talk** on, dictate a few sentences with
   pauses: drafts appear and the full text pastes.
8. Switch back to **Base (English)** and dictate once: Whisper still works
   (this is the check that the two ggml copies stay apart in the release
   build). Then switch to Cohere Nano again and dictate once more.
9. Quit and relaunch with Cohere Nano active: the first dictation works.

## Pass criteria

Nano downloads, becomes active and pastes accurate text quickly; voice
commands and short replies work; Whisper still transcribes after switching
back, with no crash or garbage text from either engine.
