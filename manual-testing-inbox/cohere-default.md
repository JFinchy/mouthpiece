# Cohere Nano by default, on a real microphone

Branch: `clipboard-compression`
Files changed: see `git log` on the branch.

## What to verify

The default speech model for new installs changed. Every accuracy test used
synthetic voices, so only real speech shows whether Nano is better for you.

## Steps

1. Settings, Voice: use Whisper Base (download it if needed). Dictate ten
   sentences you'd really say, including commands and tool names, into a note.
2. Switch to Cohere Nano and dictate the same ten.
3. Upgrading check: with no model ever chosen and Base downloaded, the app
   should still start on Base.
4. Fresh install (empty app data): Settings, Voice offers Download for Cohere
   Nano. Download it, dictate, then download Base as well and restart: Nano is
   still the one in use.

## Pass criteria

Nano makes no more mistakes than Base, and feels at least as fast.
