# Architectural Decisions (Append-Only)

| Date | Decision | Rationale | Rejected Alternatives |
| :--- | :--- | :--- | :--- |
| 2026-12-28 | Cohere Nano is the default speech model for new installs; installs already on Whisper keep it | About half Whisper Base's errors and faster in our tests (synthetic voices only; a real-microphone pass is still pending) | Keep Base (57 MB against 528 MB); add Parakeet |
| 2026-12-28 | Vocabulary correction after transcription never rewrites a word in the system dictionary | A wrong rewrite is worse than a missed one; real-word mishearings use explicit replacements | Handy's Levenshtein plus Soundex threshold, which can rewrite real words |
| 2026-12-28 | "Keep my clipboard" is off by default and restores after a fixed 1.5 s | On changes what ⌘V gives after a dictation; a read receipt is still beta in Handy | Restore by default; lazy clipboard provider with read receipts |
| 2026-12-28 | Holding the hotkey is on by default | A tap behaves as before, and the docs already said "hold" | Opt-in |
| 2026-12-28 | Imported audio files go through the meeting pipeline | Speaker labels, progress, saved transcripts and crash safety already exist | A separate plain transcription path |
| 2026-12-28 | Esc closes a recording outright only if it is under 1.5 s old, or up to 30 s with no speech detected | Nothing worth asking about; anything with words in it still pauses first | Close on a duration rule alone; always pause |
| 2026-12-28 | Esc still passes through to the front app by default, with a setting to stop that | Keeps current behaviour; the setting covers apps where Esc interrupts something | Consume Esc by default, as dedicated recorders do |
| 2026-12-28 | In terminal modes, vocabulary correction never changes capitals alone | `cd api` must not become `cd API`; spacing and spelling fixes still apply | Same rule everywhere (breaks commands); no casing fixes at all |
