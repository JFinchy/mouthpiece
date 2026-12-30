//! End-to-end dictation tests with real audio: macOS `say` speaks each
//! phrase in `tests/fixtures/audio_cases.json` to a 16kHz WAV, the real
//! Whisper model transcribes it, and the real pipeline formats it, exactly
//! as a push-to-talk recording would go (minus the mic and the paste).
//!
//! Ignored by default (needs macOS `say` and the downloaded model, and
//! takes ~30s). Run with `bun run test:audio`, which also prints a word
//! error rate and latency report usable for comparing models.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use crate::config::AppConfig;
use crate::modes::{Behavior, LlmRefinement, ResolvedSettings};
use crate::pipeline::{self, Refiner};
use crate::stt::WhisperEngine;

#[derive(serde::Deserialize)]
struct AudioCase {
    name: String,
    say: String,
    mode: String,
    expect: String,
    /// Allowed word error rate against `expect` (case and punctuation
    /// ignored). 0 means the words must match exactly.
    #[serde(default)]
    max_wer: f64,
    #[serde(default)]
    press_enter_enabled: bool,
    expect_press_enter: Option<bool>,
    /// Why a tolerance is set, when it isn't 0. Documentation only.
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

struct NoLlm;

impl Refiner for NoLlm {
    fn refine(
        &self,
        _: Behavior,
        _: &str,
        _: &str,
        _: Option<&str>,
        _: &[String],
    ) -> Result<String, String> {
        Err("LLM disabled in audio e2e".into())
    }
    fn boilerplate(&self, _: &str, _: &str) -> Result<String, String> {
        Err("LLM disabled in audio e2e".into())
    }
}

/// Lowercased words with surrounding punctuation stripped, keeping the
/// characters that carry meaning inside developer tokens (`_`, `@`, `.`).
fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '@')
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Word error rate: word-level edit distance over the reference length.
fn wer(reference: &str, hypothesis: &str) -> f64 {
    let (r, h) = (words(reference), words(hypothesis));
    if r.is_empty() {
        return if h.is_empty() { 0.0 } else { 1.0 };
    }
    let mut prev: Vec<usize> = (0..=h.len()).collect();
    for i in 1..=r.len() {
        let mut cur = vec![i; h.len() + 1];
        for j in 1..=h.len() {
            let substitution = prev[j - 1] + usize::from(r[i - 1] != h[j - 1]);
            cur[j] = substitution.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        prev = cur;
    }
    prev[h.len()] as f64 / r.len() as f64
}

fn speak(text: &str, out: &Path) -> Result<(), String> {
    speak_as("Samantha", text, out)
}

fn speak_as(voice: &str, text: &str, out: &Path) -> Result<(), String> {
    let status = Command::new("say")
        .args(["-v", voice, "--data-format=LEI16@16000", "-o"])
        .arg(out)
        .arg(text)
        .status()
        .map_err(|e| format!("couldn't run `say`: {e}"))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| format!("`say` exited with {status}"))
}

fn model_path() -> PathBuf {
    std::env::var_os("DW_E2E_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models/ggml-base.en-q5_1.bin")
        })
}

#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn dictation_from_real_audio() {
    let model = model_path();
    assert!(
        model.exists(),
        "no Whisper model at {} (run ./scripts/download-model.sh)",
        model.display()
    );
    let cases: Vec<AudioCase> =
        serde_json::from_str(include_str!("../tests/fixtures/audio_cases.json")).unwrap();

    let dir = std::env::temp_dir().join(format!("dw-audio-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = WhisperEngine::new("e2e".into(), model.clone());
    engine.ensure_loaded().expect("model failed to load");
    // The prompt a fresh install uses: the AI and Git pack plus the Jargon
    // starter deck's terms. DW_E2E_BARE=1 measures Whisper without them.
    let bare = std::env::var_os("DW_E2E_BARE").is_some();
    if !bare {
        engine.set_pack_terms(crate::ai_terms::prompt_terms(true));
        engine.set_jargon_terms(crate::jargon::starter_prompt_terms());
    }
    println!(
        "prompt: {}",
        if bare {
            "bare"
        } else {
            "AI pack + Jargon starter terms"
        }
    );

    let mut failures = Vec::new();
    let mut total_wer = 0.0;
    let mut stt_ms_total = 0u128;
    println!("\n{:<28} {:>6} {:>7}  output", "case", "WER", "stt ms");
    for case in &cases {
        let wav = dir.join(format!("{}.wav", case.name.replace(' ', "_")));
        speak(&case.say, &wav).unwrap();

        let started = Instant::now();
        let samples = crate::stt::load_samples_16k_mono(&wav).unwrap();
        let ticks = std::sync::Mutex::new(Vec::new());
        let raw = engine
            .transcribe_samples_with_progress(&samples, None, &|p| ticks.lock().unwrap().push(p))
            .unwrap();
        let ticks = ticks.into_inner().unwrap();
        assert!(
            ticks.windows(2).all(|w| w[0] < w[1]) && ticks.last().is_some_and(|&p| p < 100),
            "progress must rise monotonically and stay below 100 until done: {ticks:?}"
        );
        let stt_ms = started.elapsed().as_millis();
        stt_ms_total += stt_ms;

        let cleaned = crate::stt::strip_non_speech(&raw);
        let cfg = AppConfig {
            press_enter_enabled: case.press_enter_enabled,
            ..AppConfig::default()
        };
        let settings = ResolvedSettings {
            mode: match case.mode.as_str() {
                "cli" => Behavior::Cli,
                "casual" => Behavior::Casual,
                _ => Behavior::Plain,
            },
            stt_model: None,
            llm_refinement: LlmRefinement::Off,
            custom_instructions: None,
            structure_long_prompts: false,
        };
        let out = pipeline::format(cleaned, &cfg, &settings, &NoLlm, &mut |_| {});

        let error_rate = wer(&case.expect, &out.text);
        total_wer += error_rate;
        println!(
            "{:<28} {:>6.3} {:>7}  {:?}  ({} progress updates, last {}%)",
            case.name,
            error_rate,
            stt_ms,
            out.text,
            ticks.len(),
            ticks.last().copied().unwrap_or(0)
        );

        let mut problems = Vec::new();
        if error_rate > case.max_wer {
            problems.push(format!(
                "WER {error_rate:.3} > {} (whisper heard {raw:?}, delivered {:?}, expected {:?})",
                case.max_wer, out.text, case.expect
            ));
        }
        if case.max_wer == 0.0 && out.text.contains('\n') != case.expect.contains('\n') {
            problems.push(format!(
                "line structure differs: {:?} vs {:?}",
                out.text, case.expect
            ));
        }
        if let Some(enter) = case.expect_press_enter {
            if out.press_enter != enter {
                problems.push(format!("press_enter {} expected {enter}", out.press_enter));
            }
        }
        if !problems.is_empty() {
            failures.push(format!("{}: {}", case.name, problems.join("; ")));
        }
    }
    println!(
        "\nmodel {}: mean WER {:.3}, mean stt {}ms over {} cases\n",
        model.file_name().unwrap().to_string_lossy(),
        total_wer / cases.len() as f64,
        stt_ms_total / cases.len() as u128,
        cases.len()
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        failures.is_empty(),
        "{} case(s) failed:\n  {}",
        failures.len(),
        failures.join("\n  ")
    );
}

/// Live chunking against real speech: three phrases separated by long
/// pauses go through the real Silero VAD and the chunker exactly as a
/// push-to-talk recording would, are transcribed chunk by chunk with the
/// previous text as context, and the joined result is compared with
/// transcribing the whole buffer. Prints both WERs and the work left at
/// stop.
#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn chunked_dictation_with_long_pauses_matches_whole_buffer() {
    let model = model_path();
    assert!(model.exists(), "no Whisper model at {}", model.display());
    let vad_model = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/silero_vad.onnx");
    let phrases = [
        "I want to refactor the authentication middleware so that it validates tokens before hitting the database.",
        "Then run the migration script and check that the users table has the new column.",
        "Finally open a pull request and ask Alice to review it.",
    ];
    let pauses = [6.0f32, 20.0];

    let dir = std::env::temp_dir().join(format!("dw-audio-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut recording: Vec<f32> = Vec::new();
    for (i, phrase) in phrases.iter().enumerate() {
        let wav = dir.join(format!("phrase{i}.wav"));
        speak(phrase, &wav).unwrap();
        recording.extend(crate::stt::load_samples_16k_mono(&wav).unwrap());
        if let Some(pause) = pauses.get(i) {
            recording.extend(std::iter::repeat_n(0.0f32, (pause * 16_000.0) as usize));
        }
    }
    let expected = phrases.join(" ");
    let audio_s = recording.len() as f32 / 16_000.0;

    let engine = WhisperEngine::new("e2e".into(), model);
    engine.ensure_loaded().expect("model failed to load");

    let started = Instant::now();
    let whole = engine.transcribe_samples(&recording, None).unwrap();
    let whole_ms = started.elapsed().as_millis();

    let vad = crate::live::vad_from_model(&vad_model).expect("VAD failed to load");
    let mut is_speech = |window: &[f32]| {
        vad.accept_waveform(window);
        let speech = vad.detected();
        vad.clear();
        speech
    };
    let mut segmenter = crate::live::Segmenter::new();
    let mut texts: Vec<String> = Vec::new();
    for piece in recording.chunks(1600) {
        for chunk in segmenter.push(piece, &mut is_speech) {
            let context = crate::live::join_texts(&texts);
            let text = engine
                .transcribe_samples_in_context(&chunk, None, &context, &|_| {})
                .unwrap();
            texts.push(crate::stt::strip_non_speech(&text));
        }
    }
    let chunks = texts.len();
    let tail = segmenter.finish();
    let tail_started = Instant::now();
    if let Some(tail) = &tail {
        let context = crate::live::join_texts(&texts);
        let text = engine
            .transcribe_samples_in_context(tail, None, &context, &|_| {})
            .unwrap();
        texts.push(crate::stt::strip_non_speech(&text));
    }
    let tail_ms = tail_started.elapsed().as_millis();
    let chunked = crate::live::join_texts(&texts);
    let kept_s = segmenter.emitted_samples() as f32 / 16_000.0;

    let whole_wer = wer(&expected, &crate::stt::strip_non_speech(&whole));
    let chunked_wer = wer(&expected, &chunked);
    println!(
        "\nlive chunking: {audio_s:.1}s recording, {chunks} chunks + tail, {kept_s:.1}s transcribed\n  whole buffer: WER {whole_wer:.3}, {whole_ms}ms to text after stop\n  chunked:      WER {chunked_wer:.3}, {tail_ms}ms to text after stop\n  whole   {whole:?}\n  chunked {chunked:?}\n"
    );
    let _ = std::fs::remove_dir_all(&dir);

    assert!(chunks >= 1, "expected the long pauses to cut chunks");
    assert!(
        kept_s < audio_s * 0.6,
        "silence should have been skipped ({kept_s:.1}s of {audio_s:.1}s)"
    );
    assert!(
        chunked_wer <= whole_wer + 0.05,
        "chunked WER {chunked_wer:.3} is worse than whole-buffer {whole_wer:.3}"
    );
    assert!(chunked_wer <= 0.2, "chunked WER {chunked_wer:.3}");
}

/// Last words said after a pause are cut off as their own tiny chunk, and
/// Whisper used to return nothing for most of them ("thanks", "okay", "send
/// it" vanished from the end of a dictation).
#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn short_last_words_after_a_pause_are_kept() {
    let model = model_path();
    assert!(model.exists(), "no Whisper model at {}", model.display());
    let vad_model = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/silero_vad.onnx");
    let dir = std::env::temp_dir().join(format!("dw-audio-tail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = WhisperEngine::new("e2e".into(), model);
    engine.ensure_loaded().expect("model failed to load");

    let mut lost = Vec::new();
    let mut cases = 0;
    for voice in ["Samantha", "Daniel"] {
        let wav = dir.join(format!("{voice}-main.wav"));
        speak_as(
            voice,
            "Look at the payment handler and add a retry with exponential backoff.",
            &wav,
        )
        .unwrap();
        let main = segmenter_clip(&crate::stt::load_samples_16k_mono(&wav).unwrap());
        for last in ["thanks", "okay", "send it", "done"] {
            let wav = dir.join(format!("{voice}-{}.wav", last.replace(' ', "_")));
            speak_as(voice, last, &wav).unwrap();
            let mut recording = main.clone();
            recording.extend(std::iter::repeat_n(0.0f32, 16_000));
            recording.extend(segmenter_clip(
                &crate::stt::load_samples_16k_mono(&wav).unwrap(),
            ));
            recording.extend(std::iter::repeat_n(0.0f32, 3_200));

            let vad = crate::live::vad_from_model(&vad_model).expect("VAD failed to load");
            let mut is_speech = |window: &[f32]| {
                vad.accept_waveform(window);
                let speech = vad.detected();
                vad.clear();
                speech
            };
            let mut segmenter = crate::live::Segmenter::new();
            let mut texts: Vec<String> = Vec::new();
            for piece in recording.chunks(1600) {
                for chunk in segmenter.push(piece, &mut is_speech) {
                    let context = crate::live::join_texts(&texts);
                    let text = engine
                        .transcribe_samples_in_context(&chunk, None, &context, &|_| {})
                        .unwrap();
                    texts.push(crate::stt::strip_non_speech(&text));
                }
            }
            assert!(!texts.is_empty(), "the pause should have cut a chunk");
            let tail = segmenter.finish().expect("the last words should be a tail");
            let context = crate::live::join_texts(&texts);
            let text = engine
                .transcribe_samples_in_context(&tail, None, &context, &|_| {})
                .unwrap();
            texts.push(crate::stt::strip_non_speech(&text));
            let joined = crate::live::join_texts(&texts);
            cases += 1;
            if !words(&joined).ends_with(&words(last)) {
                lost.push(format!("{voice} {last:?}: {joined:?}"));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    println!(
        "\nshort last words kept in {} of {cases} dictations",
        cases - lost.len()
    );
    assert!(lost.is_empty(), "last words lost:\n{}", lost.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wer_ignores_case_and_punctuation() {
        assert_eq!(wer("Hello, world.", "hello world"), 0.0);
        assert_eq!(wer("a b c d", "a x c d"), 0.25);
        assert_eq!(wer("a b", ""), 1.0);
        assert_eq!(
            wer("look at @recording.rs", "look at recording.rs"),
            1.0 / 3.0
        );
    }
}

/// Live drafts: a long sentence spoken without a pause is only cut into a
/// chunk at its end, so without drafts nothing shows until then. Streams
/// the audio as if live (wall-clock time is simulated from audio time plus
/// measured inference time) and reports when text first appears, how fast
/// the quick draft pass is against a full pass, and the drafts' accuracy.
#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn live_drafts_show_words_before_the_phrase_ends() {
    let model = model_path();
    assert!(model.exists(), "no Whisper model at {}", model.display());
    let vad_model = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/silero_vad.onnx");
    let sentence = "So what I'd like to do next is split the recording module into two parts, \
                    one that only captures audio and one that decides when to stop, \
                    and then add tests for both of them before we touch the widget again.";
    let dir = std::env::temp_dir().join(format!("dw-audio-draft-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("sentence.wav");
    speak(sentence, &wav).unwrap();
    let mut recording = crate::stt::load_samples_16k_mono(&wav).unwrap();
    recording.extend(std::iter::repeat_n(0.0f32, 16_000)); // a second of silence after
    let audio_s = recording.len() as f32 / 16_000.0;

    let engine = WhisperEngine::new("e2e".into(), model);
    engine.ensure_loaded().expect("model failed to load");
    let vad = crate::live::vad_from_model(&vad_model).expect("VAD failed to load");
    let mut is_speech = |window: &[f32]| {
        vad.accept_waveform(window);
        let speech = vad.detected();
        vad.clear();
        speech
    };

    let mut segmenter = crate::live::Segmenter::new();
    let mut first_final_at: Option<f32> = None;
    let mut first_draft_at: Option<f32> = None;
    let mut busy_until = 0.0f32; // simulated time the transcriber is free
    let mut last_draft = -10.0f32;
    let mut drafted_speech = 0usize;
    let mut drafts = 0;
    let (mut quick_ms, mut quick_audio) = (0u128, 0.0f32);
    let mut last_draft_text = String::new();
    for (i, piece) in recording.chunks(1600).enumerate() {
        let now = (i + 1) as f32 * 0.1;
        for chunk in segmenter.push(piece, &mut is_speech) {
            let started = Instant::now();
            let text = engine
                .transcribe_samples_in_context(&chunk, None, "", &|_| {})
                .unwrap();
            let done = now.max(busy_until) + started.elapsed().as_secs_f32();
            busy_until = done;
            if !crate::stt::strip_non_speech(&text).is_empty() {
                first_final_at.get_or_insert(done);
            }
        }
        let pending = segmenter.pending_speech();
        if now - last_draft >= 0.7
            && pending >= 9_600
            && pending >= drafted_speech + 6_400
            && now >= busy_until
        {
            if let Some(audio) = segmenter.pending_audio() {
                let started = Instant::now();
                let text = engine.transcribe_preview(&audio, None, "").unwrap();
                let elapsed = started.elapsed();
                quick_ms += elapsed.as_millis();
                quick_audio += audio.len() as f32 / 16_000.0;
                busy_until = now + elapsed.as_secs_f32();
                last_draft = now;
                drafted_speech = pending;
                drafts += 1;
                let text = crate::stt::strip_non_speech(&text);
                if !text.is_empty() {
                    first_draft_at.get_or_insert(busy_until);
                    last_draft_text = text;
                }
            }
        }
    }
    if let Some(tail) = segmenter.finish() {
        let started = Instant::now();
        let text = engine
            .transcribe_samples_in_context(&tail, None, "", &|_| {})
            .unwrap();
        if !crate::stt::strip_non_speech(&text).is_empty() {
            first_final_at.get_or_insert(audio_s + started.elapsed().as_secs_f32());
        }
    }

    // Full pass vs quick pass on the same clip (the last draft's audio).
    let clip = segmenter_clip(&recording);
    let started = Instant::now();
    let full_text = engine.transcribe_samples(&clip, None).unwrap();
    let full_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let quick_text = engine.transcribe_preview(&clip, None, "").unwrap();
    let quick_clip_ms = started.elapsed().as_millis();
    let draft_wer = wer(sentence, &crate::stt::strip_non_speech(&quick_text));
    let full_wer = wer(sentence, &crate::stt::strip_non_speech(&full_text));

    println!(
        "\nlive drafts: {audio_s:.1}s of continuous speech, {drafts} drafts ({:.0} ms per audio second)\n  first text without drafts: {:.1}s\n  first text with drafts:    {:.1}s\n  same {:.1}s clip: full pass {full_ms}ms (WER {full_wer:.3}), quick pass {quick_clip_ms}ms (WER {draft_wer:.3})\n  last draft {last_draft_text:?}\n",
        quick_ms as f32 / quick_audio.max(0.1),
        first_final_at.unwrap_or(f32::NAN),
        first_draft_at.unwrap_or(f32::NAN),
        clip.len() as f32 / 16_000.0,
    );
    let _ = std::fs::remove_dir_all(&dir);

    let first_draft = first_draft_at.expect("drafts should show text during the sentence");
    let first_final = first_final_at.expect("the sentence should be transcribed");
    assert!(
        first_draft < first_final - 2.0,
        "drafts should show words well before the phrase is cut ({first_draft:.1}s vs {first_final:.1}s)"
    );
    assert!(
        draft_wer <= 0.25,
        "draft WER {draft_wer:.3} is too high for a preview"
    );
}

/// The speech part of a recording (trailing silence dropped), for timing
/// one clip both ways.
fn segmenter_clip(recording: &[f32]) -> Vec<f32> {
    let end = recording
        .iter()
        .rposition(|s| s.abs() > 0.001)
        .map_or(recording.len(), |i| i + 1);
    recording[..end].to_vec()
}

/// Times the full and quick passes fairly: alternating, several times, at
/// several clip lengths (the first call on a model is slower). Drafts are
/// short clips, where the quick pass has to win.
#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn quick_pass_is_faster_on_short_clips() {
    let model = model_path();
    let dir = std::env::temp_dir().join(format!("dw-audio-quick-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("s.wav");
    speak("So what I'd like to do next is split the recording module into two parts, one that only captures audio and one that decides when to stop, and then add tests for both of them.", &wav).unwrap();
    let audio = crate::stt::load_samples_16k_mono(&wav).unwrap();
    let engine = WhisperEngine::new("e2e".into(), model);
    engine.ensure_loaded().unwrap();
    let _ = engine.transcribe_samples(&audio[..32_000], None); // warm up
    for secs in [1.5f32, 3.0, 5.0, 8.0] {
        let clip = &audio[..((secs * 16_000.0) as usize).min(audio.len())];
        let (mut full, mut quick) = (Vec::new(), Vec::new());
        for _ in 0..4 {
            let t = Instant::now();
            let _ = engine.transcribe_samples(clip, None).unwrap();
            full.push(t.elapsed().as_millis());
            let t = Instant::now();
            let _ = engine.transcribe_preview(clip, None, "").unwrap();
            quick.push(t.elapsed().as_millis());
        }
        full.sort();
        quick.sort();
        println!(
            "clip {secs:>4.1}s: full median {}ms, quick median {}ms",
            full[2], quick[2]
        );
        if secs <= 5.0 {
            assert!(
                quick[2] < full[2],
                "quick pass not faster on a {secs}s clip"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs a scripted meeting (macOS voices taking turns) through meeting
/// mode's speaker separation and transcription. Each voice has to come out
/// as one speaker, different from the others, and the words have to match.
fn check_meeting(name: &str, script: &[(&str, &str)], speakers: u32) {
    let dir = std::env::temp_dir().join(format!("dw-meeting-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut samples = Vec::new();
    let mut truth = Vec::new(); // (start, end, voice)
    for (i, (voice, text)) in script.iter().enumerate() {
        let wav = dir.join(format!("{i}.wav"));
        speak_as(voice, text, &wav).unwrap();
        let start = samples.len() as f32 / 16_000.0;
        samples.extend(crate::stt::load_samples_16k_mono(&wav).unwrap());
        truth.push((start, samples.len() as f32 / 16_000.0, *voice));
        samples.extend(std::iter::repeat_n(0.0, 16_000 * 7 / 10));
    }

    let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources");
    let models = crate::meeting::DiarizationModels {
        segmentation: resources.join("pyannote_segmentation_3_0.onnx"),
        embedding: resources.join("wespeaker_en_voxceleb_resnet34_LM.onnx"),
    };
    let started = Instant::now();
    let turns = crate::meeting::diarize(&samples, &models, speakers).unwrap();
    println!(
        "\n{name}: separated {:.0}s of audio in {}ms ({} turns)",
        samples.len() as f32 / 16_000.0,
        started.elapsed().as_millis(),
        turns.len()
    );

    // Which separated speaker covers most of each scripted line.
    let mut voice_to_speaker: std::collections::HashMap<&str, Vec<i32>> = Default::default();
    for &(start, end, voice) in &truth {
        let mut overlap: std::collections::HashMap<i32, f32> = Default::default();
        for t in &turns {
            let o = end.min(t.end) - start.max(t.start);
            if o > 0.0 {
                *overlap.entry(t.speaker).or_default() += o;
            }
        }
        let best = overlap
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(s, _)| s)
            .unwrap_or(-1);
        println!("  {voice:<9} {start:>5.1}-{end:>5.1}s -> speaker {best}");
        voice_to_speaker.entry(voice).or_default().push(best);
    }
    let mut assigned = Vec::new();
    for (voice, speakers) in &voice_to_speaker {
        assert!(
            speakers.iter().all(|s| *s == speakers[0] && *s >= 0),
            "{name}: {voice}'s lines went to different speakers: {speakers:?}"
        );
        assigned.push(speakers[0]);
    }
    assigned.sort();
    assigned.dedup();
    assert_eq!(
        assigned.len(),
        voice_to_speaker.len(),
        "{name}: voices weren't kept apart"
    );

    let engine = WhisperEngine::new("e2e".into(), model_path());
    engine.ensure_loaded().unwrap();
    let names = crate::meeting::speaker_names(&turns, None);
    let mut lines = Vec::new();
    for t in &turns {
        let a = (t.start * 16_000.0) as usize;
        let b = ((t.end * 16_000.0) as usize).min(samples.len());
        let text = engine.transcribe_samples(&samples[a..b], None).unwrap();
        lines.push(crate::meeting::Line {
            start: t.start,
            speaker: names[&t.speaker].clone(),
            text: crate::stt::strip_non_speech(&text).trim().to_string(),
        });
    }
    let detail = crate::meeting::meeting_detail(samples.len() as f32 / 16_000.0, &lines);
    println!("{}", crate::meeting::render_markdown(name, &detail, &lines));
    let heard: String = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let said: String = script.iter().map(|(_, t)| *t).collect::<Vec<_>>().join(" ");
    let error = wer(&said, &heard);
    println!("transcript WER {error:.3}");
    assert!(error < 0.15, "{name}: transcript WER {error:.3}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Auto speaker count, two clearly different voices.
#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn meeting_finds_two_speakers_on_its_own() {
    check_meeting(
        "two speakers, auto",
        &[
            ("Samantha", "Okay, let's get started. The main thing today is the release on Friday."),
            ("Daniel", "Right. The build is green, but the installer still needs a final check on a clean machine."),
            ("Samantha", "Can you do that check this afternoon?"),
            ("Daniel", "Yes, I have a spare laptop with nothing installed on it. I will post the results in the channel."),
            ("Samantha", "Perfect. Let's meet again on Thursday to make the final call."),
        ],
        0,
    );
}

/// Three voices, two of them close (macOS's US and Australian female
/// voices score 0.78 alike, more than different people usually do): with
/// the speaker count given, all three are kept apart.
#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn meeting_separates_three_speakers_when_told_how_many() {
    check_meeting(
        "three speakers, count given",
        &[
            ("Samantha", "Okay, let's get started. The main thing today is the release on Friday."),
            ("Daniel", "Right. The build is green, but the installer still needs a final check on a clean machine."),
            ("Karen", "I can do that this afternoon. I have a spare laptop with nothing installed on it."),
            ("Samantha", "Great, thanks. Daniel, is the migration ready as well?"),
            ("Daniel", "Yes, it moves the old settings over and leaves a link behind, and the tests pass."),
            ("Karen", "Then I think we are in good shape. I will post the results in the channel."),
            ("Samantha", "Perfect. Let's meet again on Thursday to make the final call."),
        ],
        3,
    );
}

/// Stand-up diarization with `speakers = 0` ("Work it out"): verifies that
/// compressed WebRTC-like call audio with rapid 150ms handoffs separates a
/// 6-person mixed stand-up, a 5-person all-male stand-up, and a 5-person
/// all-female stand-up without over-splitting a 1-person multi-turn monologue.
#[test]
#[ignore = "needs macOS `say` and bundled diarization models; run with `bun run test:audio`"]
fn meeting_separates_standup_voices_on_its_own() {
    let dir = std::env::temp_dir().join(format!("dw-standup-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources");
    let models = crate::meeting::DiarizationModels {
        segmentation: resources.join("pyannote_segmentation_3_0.onnx"),
        embedding: resources.join("wespeaker_en_voxceleb_resnet34_LM.onnx"),
    };

    let build_audio = |name: &str,
                       lines: &[(&str, &str)],
                       gap_ms: usize,
                       call_codec: bool|
     -> (Vec<f32>, Vec<(f32, f32, String)>) {
        let mut samples = Vec::new();
        let mut truth = Vec::new();
        for (i, (voice, text)) in lines.iter().enumerate() {
            let wav = dir.join(format!("{name}_{i}.wav"));
            speak_as(voice, text, &wav).unwrap();
            let start = samples.len() as f32 / 16_000.0;
            let clip = crate::stt::load_samples_16k_mono(&wav).unwrap();
            samples.extend(&clip);
            let end = samples.len() as f32 / 16_000.0;
            truth.push((start, end, (*voice).to_string()));
            samples.extend(std::iter::repeat_n(0.0f32, 16 * gap_ms));
        }
        if call_codec {
            let (mut hp_y, mut hp_x, mut lp_y) = (0.0f32, 0.0f32, 0.0f32);
            for x in &mut samples {
                let raw = *x;
                hp_y = 0.91 * (hp_y + raw - hp_x);
                hp_x = raw;
                lp_y += 0.55 * (hp_y - lp_y);
                *x = (lp_y * 2.2).tanh() * 0.4;
            }
        }
        (samples, truth)
    };

    let solo: &[(&str, &str)] = &[
        ("Daniel", "Okay, let me walk through the architecture changes from yesterday and what still needs review."),
        ("Daniel", "First, we moved the stereo writer onto a single frame counter so clock drift never shifts echo phase."),
        ("Daniel", "Second, the accessibility poller now caches participant tile handles and only refreshes every five seconds."),
        ("Daniel", "Finally, I will run the full regression suite this afternoon and tag the release candidate."),
    ];
    let standup6: &[(&str, &str)] = &[
        ("Samantha", "Morning everyone. Yesterday I finished the database migration and fixed the flaky login test. Today I am reviewing pull requests, no blockers."),
        ("Daniel", "Hey team. Yesterday I worked on the payment webhook retry queue and deployed it to staging. Today I will load test it before the Friday release."),
        ("Tessa", "Hi all. I wrapped up the accessibility audit on the settings screen yesterday. Today I am pairing with Rishi on the onboarding flow."),
        ("Rishi", "Thanks Tessa. Yesterday I refactored the audio capture buffer so device switches do not drop frames. Today we are finishing onboarding."),
        ("Moira", "Good morning. I spent yesterday investigating the memory spike on long recordings and found the leak. Today I am writing regression tests."),
        ("Reed (English (US))", "Morning! Yesterday I updated the release notes and notarization scripts. Today I am cutting the release candidate build, no blockers from me."),
    ];
    let male5: &[(&str, &str)] = &[
        ("Daniel", "Yesterday I deployed the webhook retry queue to staging and verified metrics. Today I am running load tests."),
        ("Rishi", "Yesterday I fixed the CoreAudio device switch race condition. Today I am pairing on the onboarding UI."),
        ("Reed (English (US))", "Yesterday I updated notarization scripts and CI caches. Today I am cutting the release candidate."),
        ("Ralph", "Yesterday I migrated the billing table indexes in staging. Today I am checking query plans in production."),
        ("Aman", "Yesterday I finished the dark mode contrast fixes on all dialogs. Today I am adding keyboard navigation tests."),
    ];
    let female5: &[(&str, &str)] = &[
        ("Samantha", "Yesterday I finished the database migration and fixed the flaky login test. Today I am reviewing pull requests."),
        ("Karen", "Yesterday I wrapped up the accessibility audit on settings. Today I am working on onboarding."),
        ("Moira", "Yesterday I found the memory leak on long recordings. Today I am adding regression tests."),
        ("Tessa", "Yesterday I tuned the echo cancellation threshold on speakerphone calls. Today I am testing room reverb."),
        ("Flo (English (US))", "Yesterday I wrote documentation for the local API hooks. Today I am triaging user feedback."),
    ];

    let scenarios = [
        ("solo_daniel_codec", solo, 2500usize, true, 1usize),
        ("standup6_codec_150ms", standup6, 150, true, 6),
        ("male5_codec_150ms", male5, 150, true, 5),
        ("female5_codec_150ms", female5, 150, true, 5),
    ];

    for (name, script, gap_ms, codec, expected_speakers) in scenarios {
        let (samples, truth) = build_audio(name, script, gap_ms, codec);
        let turns = crate::meeting::diarize(&samples, &models, 0).unwrap();
        let mut voice_to_clusters: std::collections::HashMap<String, Vec<i32>> = Default::default();
        for (start, end, voice) in &truth {
            let mut overlap: std::collections::HashMap<i32, f32> = Default::default();
            for t in &turns {
                let o = end.min(t.end) - start.max(t.start);
                if o > 0.0 {
                    *overlap.entry(t.speaker).or_default() += o;
                }
            }
            let best = overlap
                .into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(s, _)| s)
                .unwrap_or(-1);
            println!("  [{name}] {voice:<20} {start:>5.1}-{end:>5.1}s -> speaker {best}");
            voice_to_clusters
                .entry(voice.clone())
                .or_default()
                .push(best);
        }
        let mut distinct = Vec::new();
        for (voice, assigned) in &voice_to_clusters {
            assert!(
                assigned.iter().all(|&s| s == assigned[0] && s >= 0),
                "{name}: {voice}'s turns split across multiple clusters: {assigned:?}"
            );
            distinct.push(assigned[0]);
        }
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            expected_speakers,
            "{name}: expected {expected_speakers} distinct speakers with speakers=0, got {} ({voice_to_clusters:?})",
            distinct.len()
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Whisper returns nothing for clips under a second, which hid the last
/// words of a dictation but also kept short noise out. Now that short clips
/// are padded (see `stt::pad_short_clip`), noise, breaths and key clicks
/// must still come back empty, not as a phantom "Thank you."
#[test]
#[ignore = "needs a Whisper model; run with `bun run test:audio`"]
fn short_noise_stays_silent() {
    let engine = WhisperEngine::new("e2e".into(), model_path());
    engine.ensure_loaded().unwrap();
    let mut seed = 7u32;
    let mut rnd = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / 16777216.0 - 0.5
    };
    let mut clips: Vec<(String, Vec<f32>)> = Vec::new();
    for &len in &[0.3f32, 0.5, 0.7, 0.9, 1.2, 1.8] {
        let n = (len * 16000.0) as usize;
        for &amp in &[0.002f32, 0.01, 0.03] {
            clips.push((
                format!("noise {len}s amp {amp}"),
                (0..n).map(|_| rnd() * amp).collect(),
            ));
        }
        // breath: noise burst with an envelope
        clips.push((
            format!("breath {len}s"),
            (0..n)
                .map(|i| {
                    let t = i as f32 / n as f32;
                    rnd() * 0.08 * (std::f32::consts::PI * t).sin()
                })
                .collect(),
        ));
        // clicks: keyboard-like impulses on low noise
        clips.push((
            format!("clicks {len}s"),
            (0..n)
                .map(|i| {
                    if i % 2400 < 40 {
                        rnd() * 0.6
                    } else {
                        rnd() * 0.003
                    }
                })
                .collect(),
        ));
    }
    let mut bad = 0;
    for (name, c) in &clips {
        let t = crate::stt::strip_non_speech(
            &engine
                .transcribe_samples_in_context(c, None, "Look at the payment handler.", &|_| {})
                .unwrap(),
        );
        if !t.trim().is_empty() {
            bad += 1;
        }
        if !t.trim().is_empty() {
            println!("  {name:<24} -> {t:?}");
        }
    }
    println!(
        "\nshort noise: {bad} of {} clips produced words",
        clips.len()
    );
    assert_eq!(bad, 0, "noise was transcribed as words");
}

/// AI names spoken aloud come out the way their makers write them, with
/// the built-in pack in Whisper's prompt and its spelling fixes applied
/// (see `ai_terms.rs`). Also prints the before/after for each sentence.
#[test]
#[ignore = "needs a Whisper model; run with `bun run test:audio`"]
fn ai_names_come_out_right() {
    let engine = WhisperEngine::new("e2e".into(), model_path());
    engine.ensure_loaded().unwrap();
    engine.set_vocabulary(crate::stt::default_vocabulary());
    let dir = std::env::temp_dir().join(format!("dw-ai-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // (spoken, names that must appear exactly)
    let cases: &[(&str, &[&str])] = &[
        (
            "Switch the agent to Claude Opus 5.5 and use Sonnet for the cheap calls.",
            &["Claude Opus 5.5"],
        ),
        (
            "Run it in Claude Code and then ask Codex to review the diff.",
            &["Claude Code", "Codex"],
        ),
        (
            "Compare GPT-6.2 Sol against Gemini 4 Neon on the eval set.",
            &["GPT-6.2 Sol", "Gemini 4 Neon"],
        ),
        (
            "Gemini 4 Argon is deprecated, move to Gemini 4 Carbon.",
            &["Gemini 4 Argon", "Gemini 4 Carbon"],
        ),
        (
            "We run Qwen and DeepSeek locally through Ollama and LM Studio.",
            &["Qwen", "DeepSeek", "Ollama", "LM Studio"],
        ),
        (
            "Download the GGUF and quantize it with llama.cpp.",
            &["GGUF", "llama.cpp"],
        ),
        (
            "OpenRouter routes to Anthropic, OpenAI and Mistral.",
            &["OpenRouter", "Anthropic", "OpenAI"],
        ),
        (
            "Fine-tune with LoRA on Hugging Face, then serve it with vLLM.",
            &["LoRA", "Hugging Face", "vLLM"],
        ),
        (
            "Ask ChatGPT, then check Perplexity and Grok.",
            &["ChatGPT", "Perplexity"],
        ),
    ];
    let mut missed = Vec::new();
    for (i, (spoken, names)) in cases.iter().enumerate() {
        let wav = dir.join(format!("ai{i}.wav"));
        speak_as("Samantha", spoken, &wav).unwrap();
        let samples = crate::stt::load_samples_16k_mono(&wav).unwrap();
        engine.set_pack_terms(Vec::new());
        let before = engine.transcribe_samples(&samples, None).unwrap();
        engine.set_pack_terms(crate::ai_terms::prompt_terms(true));
        let after = crate::ai_terms::apply(&engine.transcribe_samples(&samples, None).unwrap());
        println!(
            "said   {spoken}\nbefore {}\nafter  {}\n",
            before.trim(),
            after.trim()
        );
        for name in names.iter() {
            if !after.contains(name) {
                missed.push(format!("{name} in {after:?}"));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(missed.is_empty(), "missed: {missed:#?}");
}

/// Apple Speech (macOS's on-device model, `apple_speech.rs`) against
/// Whisper on the same recordings, both through `WhisperEngine` and the
/// pipeline, with the production prompt. Prints a side-by-side table; fails
/// only if Apple errors, drops a short phrase, or is far off overall.
/// Skipped (passes) on a Mac without it; downloads the model if needed.
#[test]
#[ignore = "needs macOS 26 with Apple's speech model; run with `bun run test:audio`"]
fn apple_speech_versus_whisper() {
    use crate::apple_speech::{self, Status};
    match apple_speech::status() {
        Status::Ready => {}
        Status::NotDownloaded | Status::Downloading => {
            println!("downloading Apple's speech model…");
            apple_speech::install(|_| {}).expect("Apple Speech install failed");
        }
        status => {
            println!("skipped: Apple Speech is {status:?} on this Mac");
            return;
        }
    }
    let model = model_path();
    assert!(model.exists(), "no Whisper model at {}", model.display());
    let engine = WhisperEngine::new("whisper".into(), model);
    engine.ensure_loaded().unwrap();
    engine.set_pack_terms(crate::ai_terms::prompt_terms(true));
    engine.set_jargon_terms(crate::jargon::starter_prompt_terms());
    let apple = Some((apple_speech::ID.to_string(), PathBuf::new()));

    let audio_cases: Vec<AudioCase> =
        serde_json::from_str(include_str!("../tests/fixtures/audio_cases.json")).unwrap();
    // (name, spoken, expected delivered text, mode)
    let mut cases: Vec<(String, String, String, String)> = audio_cases
        .into_iter()
        .map(|c| (c.name, c.say, c.expect, c.mode))
        .collect();
    for (i, s) in [
        "We moved from Claude Opus to Claude Sonnet and then tried Gemini.",
        "We run Qwen and DeepSeek locally through Ollama and LM Studio.",
        "OpenRouter routes to Anthropic, OpenAI and Mistral.",
        "Fine-tune with LoRA on Hugging Face, then serve it with vLLM.",
    ]
    .iter()
    .enumerate()
    {
        cases.push((
            format!("ai names {i}"),
            s.to_string(),
            s.to_string(),
            "plain".into(),
        ));
    }
    let short = ["Thanks.", "Send it.", "Okay."];
    for s in short {
        cases.push((format!("short {s}"), s.into(), s.into(), "plain".into()));
    }

    let dir = std::env::temp_dir().join(format!("dw-apple-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deliver = |raw: &str, mode: &str| {
        let settings = ResolvedSettings {
            mode: match mode {
                "cli" => Behavior::Cli,
                "casual" => Behavior::Casual,
                _ => Behavior::Plain,
            },
            stt_model: None,
            llm_refinement: LlmRefinement::Off,
            custom_instructions: None,
            structure_long_prompts: false,
        };
        let cleaned = crate::stt::strip_non_speech(raw);
        pipeline::format(
            cleaned,
            &AppConfig::default(),
            &settings,
            &NoLlm,
            &mut |_| {},
        )
        .text
    };

    let mut problems = Vec::new();
    let (mut whisper_wer, mut apple_wer) = (0.0, 0.0);
    let (mut whisper_ms, mut apple_ms) = (0u128, 0u128);
    println!(
        "\n{:<26} {:>7} {:>7} {:>6} {:>6}",
        "case", "whisper", "apple", "w ms", "a ms"
    );
    for (name, say, expect, mode) in &cases {
        let wav = dir.join(format!("{}.wav", name.replace([' ', '.'], "_")));
        speak(say, &wav).unwrap();
        let samples = crate::stt::load_samples_16k_mono(&wav).unwrap();

        let started = Instant::now();
        let w_raw = engine.transcribe_samples(&samples, None).unwrap();
        let w_ms = started.elapsed().as_millis();

        let ticks = std::sync::Mutex::new(Vec::new());
        let started = Instant::now();
        let a_raw = match engine.transcribe_samples_with_progress(&samples, apple.clone(), &|p| {
            ticks.lock().unwrap().push(p)
        }) {
            Ok(text) => text,
            Err(err) => {
                problems.push(format!("{name}: {err}"));
                continue;
            }
        };
        let a_ms = started.elapsed().as_millis();
        let ticks = ticks.into_inner().unwrap();
        if !ticks.windows(2).all(|w| w[0] < w[1]) || ticks.last().is_some_and(|&p| p >= 100) {
            problems.push(format!("{name}: progress {ticks:?}"));
        }

        let (w_out, a_out) = (deliver(&w_raw, mode), deliver(&a_raw, mode));
        let (w, a) = (wer(expect, &w_out), wer(expect, &a_out));
        whisper_wer += w;
        apple_wer += a;
        whisper_ms += w_ms;
        apple_ms += a_ms;
        println!("{name:<26} {w:>7.3} {a:>7.3} {w_ms:>6} {a_ms:>6}");
        println!("    whisper {w_out:?}\n    apple   {a_out:?}");
        if name.starts_with("short") && a_out.trim().is_empty() {
            problems.push(format!("{name}: Apple heard nothing"));
        }
    }
    let n = cases.len() as f64;
    println!(
        "\nmean WER whisper {:.3}, apple {:.3}; mean ms whisper {}, apple {} over {} cases\n",
        whisper_wer / n,
        apple_wer / n,
        whisper_ms / cases.len() as u128,
        apple_ms / cases.len() as u128,
        cases.len()
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(problems.is_empty(), "{problems:#?}");
    assert!(
        apple_wer / n < 0.3,
        "Apple's mean WER {:.3} is far off",
        apple_wer / n
    );
}

/// Cohere Transcribe 2 Nano (`cohere.rs`) against Whisper on the same
/// recordings, both through one `WhisperEngine` in one process, clip by
/// clip — which also proves their two ggml copies stay apart (see
/// `transcribe-ggml/`). Both outputs go through the pipeline. Whisper gets
/// the production prompt (starter vocabulary included) plus, for the jargon
/// set, those words added to the user's vocabulary; Nano takes no prompt.
/// Prints tables; fails if Nano errors, drops a short phrase, or is far off.
/// Skipped (passes) without the model (`DW_COHERE_MODEL`, or
/// `models/cohere-transcribe-2.0-nano-Q8_0.gguf`).
#[test]
#[ignore = "needs macOS `say`, a Whisper model and Cohere Nano; run with `bun run test:audio`"]
fn cohere_nano_versus_whisper() {
    let nano_path = std::env::var_os("DW_COHERE_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("models/cohere-transcribe-2.0-nano-Q8_0.gguf")
        });
    if !nano_path.exists() {
        println!("skipped: no Cohere Nano at {}", nano_path.display());
        return;
    }
    let nano = Some((crate::cohere::ID.to_string(), nano_path));
    let model = model_path();
    assert!(model.exists(), "no Whisper model at {}", model.display());
    let engine = WhisperEngine::new("whisper".into(), model);
    engine.ensure_loaded().unwrap();
    engine.set_pack_terms(crate::ai_terms::prompt_terms(true));
    engine.set_jargon_terms(crate::jargon::starter_prompt_terms());

    // (set, name, spoken, expected delivered text, mode)
    let mut cases: Vec<(&str, String, String, String, String)> = Vec::new();
    let audio_cases: Vec<AudioCase> =
        serde_json::from_str(include_str!("../tests/fixtures/audio_cases.json")).unwrap();
    for c in audio_cases {
        cases.push(("base", c.name, c.say, c.expect, c.mode));
    }
    for (i, s) in [
        "We moved from Claude Opus to Claude Sonnet and then tried Gemini.",
        "We run Qwen and DeepSeek locally through Ollama and LM Studio.",
        "OpenRouter routes to Anthropic, OpenAI and Mistral.",
        "Fine-tune with LoRA on Hugging Face, then serve it with vLLM.",
    ]
    .iter()
    .enumerate()
    {
        cases.push((
            "base",
            format!("ai names {i}"),
            s.to_string(),
            s.to_string(),
            "plain".into(),
        ));
    }
    for s in ["Thanks.", "Send it.", "Okay."] {
        cases.push((
            "base",
            format!("short {s}"),
            s.into(),
            s.into(),
            "plain".into(),
        ));
    }
    let jargon = [
        "Store the embeddings in pgvector and query them from Supabase.",
        "The Tauri app calls a Rust command through invoke.",
        "Validate the tRPC input with Zod before it reaches Prisma.",
        "Deploy to Vercel, then check the traces in Grafana.",
        "Run cargo clippy and fix the lints in the Axum handlers.",
        "Wrap the component in Suspense and move the fetch into TanStack Query.",
        "Point the Kubernetes ingress at the Nginx sidecar.",
        "Bump the tsconfig target and rerun Vitest with Playwright.",
    ];
    let vocab: Vec<String> = [
        "pgvector",
        "Supabase",
        "Tauri",
        "tRPC",
        "Zod",
        "Prisma",
        "Vercel",
        "Grafana",
        "clippy",
        "Axum",
        "Suspense",
        "TanStack Query",
        "Kubernetes",
        "Nginx",
        "tsconfig",
        "Vitest",
        "Playwright",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for (i, s) in jargon.iter().enumerate() {
        cases.push((
            "jargon",
            format!("jargon {i}"),
            s.to_string(),
            s.to_string(),
            "plain".into(),
        ));
    }

    let deliver = |raw: &str, mode: &str| {
        let settings = ResolvedSettings {
            mode: match mode {
                "cli" => Behavior::Cli,
                "casual" => Behavior::Casual,
                _ => Behavior::Plain,
            },
            stt_model: None,
            llm_refinement: LlmRefinement::Off,
            custom_instructions: None,
            structure_long_prompts: false,
        };
        let cleaned = crate::stt::strip_non_speech(raw);
        pipeline::format(
            cleaned,
            &AppConfig::default(),
            &settings,
            &NoLlm,
            &mut |_| {},
        )
        .text
    };

    let dir = std::env::temp_dir().join(format!("dw-cohere-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut problems = Vec::new();
    // totals[(set, voice)] = [n, whisper WER, nano WER, whisper ms, nano ms]
    let mut totals: std::collections::BTreeMap<(String, String), [f64; 5]> = Default::default();
    println!(
        "\n{:<9} {:<28} {:>7} {:>7} {:>5} {:>5}",
        "voice", "case", "whisper", "nano", "w ms", "n ms"
    );
    for voice in ["Samantha", "Daniel"] {
        for (set, name, say, expect, mode) in &cases {
            let wav = dir.join(format!("{voice}__{}.wav", name.replace([' ', '.'], "_")));
            speak_as(voice, say, &wav).unwrap();
            let samples = crate::stt::load_samples_16k_mono(&wav).unwrap();
            // A fresh install's starter vocabulary, plus the jargon words as
            // the user would have added them.
            let mut words = crate::stt::default_vocabulary();
            if *set == "jargon" {
                words.extend(vocab.iter().cloned());
            }
            engine.set_vocabulary(words);

            let started = Instant::now();
            let w_raw = engine.transcribe_samples(&samples, None).unwrap();
            let w_ms = started.elapsed().as_millis();
            let started = Instant::now();
            let n_raw = match engine.transcribe_samples(&samples, nano.clone()) {
                Ok(text) => text,
                Err(err) => {
                    problems.push(format!("{voice} {name}: {err}"));
                    continue;
                }
            };
            let n_ms = started.elapsed().as_millis();

            let (w_out, n_out) = (deliver(&w_raw, mode), deliver(&n_raw, mode));
            let (w, n) = (wer(expect, &w_out), wer(expect, &n_out));
            let t = totals
                .entry((set.to_string(), voice.to_string()))
                .or_default();
            for (slot, x) in [1.0, w, n, w_ms as f64, n_ms as f64]
                .into_iter()
                .enumerate()
            {
                t[slot] += x;
            }
            println!("{voice:<9} {name:<28} {w:>7.3} {n:>7.3} {w_ms:>5} {n_ms:>5}");
            if w > 0.0 || n > 0.0 {
                println!("    expect  {expect:?}\n    whisper {w_out:?}\n    nano    {n_out:?}");
            }
            if name.starts_with("short") && n_out.trim().is_empty() {
                problems.push(format!("{voice} {name}: Nano heard nothing"));
            }
        }
    }
    println!(
        "\n{:<7} {:<9} {:>3} {:>7} {:>7} {:>5} {:>5}",
        "set", "voice", "n", "whisper", "nano", "w ms", "n ms"
    );
    let mut nano_base = (0.0, 0.0);
    for ((set, voice), t) in &totals {
        let n = t[0];
        println!(
            "{set:<7} {voice:<9} {:>3} {:>7.3} {:>7.3} {:>5.0} {:>5.0}",
            n,
            t[1] / n,
            t[2] / n,
            t[3] / n,
            t[4] / n
        );
        if set == "base" {
            nano_base.0 += t[2];
            nano_base.1 += n;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(problems.is_empty(), "{problems:#?}");
    // Measured 0.066 / 0.078 on the two voices.
    assert!(
        nano_base.0 / nano_base.1 < 0.15,
        "Nano's mean WER {:.3} on everyday dictation is far off",
        nano_base.0 / nano_base.1
    );
}

/// A 25-minute dictation through the live path: every chunk, then the tail,
/// must transcribe, and the joined text must hold the whole recording.
#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn long_dictation_chunks_all_transcribe() {
    let model = model_path();
    assert!(model.exists(), "no Whisper model at {}", model.display());
    let vad_model = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/silero_vad.onnx");
    let dir = std::env::temp_dir().join(format!("dw-audio-long-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let para = "I want to refactor the authentication middleware so that it validates tokens before hitting the database. Then run the migration script and check that the users table has the new column. Finally open a pull request and ask Alice to review it. After that we should update the documentation and tell the team about the new release process.";
    let wav = dir.join("p.wav");
    speak(para, &wav).unwrap();
    let one = crate::stt::load_samples_16k_mono(&wav).unwrap();
    let minutes: f32 = std::env::var("DW_LONG_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(25.0);
    let mut recording = Vec::new();
    while (recording.len() as f32) < minutes * 60.0 * 16_000.0 {
        recording.extend_from_slice(&one);
        recording.extend(std::iter::repeat_n(0.0f32, 16_000));
    }
    let engine = WhisperEngine::new("e2e".into(), model);
    engine.ensure_loaded().expect("model failed to load");
    let vad = crate::live::vad_from_model(&vad_model).expect("VAD failed to load");
    let mut is_speech = |window: &[f32]| {
        vad.accept_waveform(window);
        let speech = vad.detected();
        vad.clear();
        speech
    };
    let mut segmenter = crate::live::Segmenter::new();
    let mut texts: Vec<String> = Vec::new();
    let mut failures = Vec::new();
    for piece in recording.chunks(1600) {
        for chunk in segmenter.push(piece, &mut is_speech) {
            let context = crate::live::join_texts(&texts);
            match engine.transcribe_samples_in_context(&chunk, None, &context, &|_| {}) {
                Ok(text) => texts.push(crate::stt::strip_non_speech(&text)),
                Err(err) => failures.push(format!("chunk {}: {err}", texts.len())),
            }
        }
    }
    if let Some(tail) = segmenter.finish() {
        let context = crate::live::join_texts(&texts);
        if let Err(err) = engine.transcribe_samples_in_context(&tail, None, &context, &|_| {}) {
            failures.push(format!("tail: {err}"));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    println!("{} chunks, failures: {failures:?}", texts.len());
    assert!(failures.is_empty(), "{failures:?}");
}

/// The prompter's follow mode end to end: spoken audio through Silero, the
/// rolling speech window, the quick Whisper pass and the script aligner,
/// with recognition time accounted for. Sentences are synthesized one at a
/// time, so it's known when each ended and how far the highlight trails.
#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn prompter_follows_a_script_read_aloud() {
    let model = model_path();
    assert!(model.exists(), "no Whisper model at {}", model.display());
    let vad_model = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/silero_vad.onnx");
    let sentences = [
        "Thanks for joining, today I want to show you the new prompter.",
        "It sits just under the camera, so you keep looking at the people you are talking to.",
        "As you read, it listens and moves the highlight along with your words.",
        "Nothing you say leaves your Mac, because the speech model runs locally.",
        "If you stop to answer a question, it waits for you.",
        "Then you carry on reading from exactly where you left off.",
    ];
    let dir = std::env::temp_dir().join(format!("dw-audio-prompter-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut recording = Vec::new();
    let mut ends = Vec::new();
    for (i, sentence) in sentences.iter().enumerate() {
        let wav = dir.join(format!("{i}.wav"));
        speak(sentence, &wav).unwrap();
        recording.extend(crate::stt::load_samples_16k_mono(&wav).unwrap());
        ends.push(recording.len() as f32 / 16_000.0);
        // An unscripted pause after the fifth sentence.
        let pause = if i == 4 { 4 * 16_000 } else { 8_000 };
        recording.extend(std::iter::repeat_n(0.0f32, pause));
    }
    let script = crate::prompter_script::Script::parse(&sentences.join(" ")).unwrap();

    let engine = WhisperEngine::new("e2e".into(), model);
    engine.ensure_loaded().expect("model failed to load");
    let vad = crate::live::vad_from_model(&vad_model).expect("VAD failed to load");
    let mut window = crate::prompter::SpeechWindow::default();
    let mut position = 0;
    let mut waiting: Vec<(Vec<f32>, bool)> = Vec::new();
    // Simulated time the recognizer is free, and the move it will deliver.
    let mut busy_until = 0.0f32;
    let mut reached: Vec<Option<f32>> = vec![None; sentences.len()];
    let sentence_end: Vec<usize> = sentences
        .iter()
        .scan(0, |total, s| {
            *total += s.split_whitespace().count();
            Some(*total)
        })
        .collect();
    let mut passes = Vec::new();
    const NOMINAL_PASS: f32 = 0.25;
    let on_ci = std::env::var_os("CI").is_some();
    for (i, frame) in recording.chunks_exact(512).enumerate() {
        let now = (i + 1) as f32 * 0.032;
        vad.accept_waveform(frame);
        waiting.push((frame.to_vec(), vad.detected()));
        vad.clear();
        if now < busy_until {
            continue;
        }
        for (frame, speech) in waiting.drain(..) {
            window.push(&frame, speech);
        }
        let Some(clip) = window.take() else { continue };
        let started = Instant::now();
        let heard = engine.transcribe_for_prompter(clip, None).unwrap();
        let took = started.elapsed().as_secs_f32();
        passes.push(took);
        // A CI runner's virtual GPU is about ten times slower than a Mac's,
        // so there the lag below is judged at a nominal pass time: it checks
        // that the highlight follows, and real hardware checks the speed.
        busy_until = now + if on_ci { NOMINAL_PASS } else { took };
        if let Some(next) = script.follow(position, &crate::stt::strip_non_speech(&heard)) {
            position = next;
            for (at, &end) in reached.iter_mut().zip(&sentence_end) {
                // Within a word of the end counts: the last word is
                // often still being recognized when the next begins.
                if at.is_none() && position + 1 >= end {
                    *at = Some(busy_until);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);

    passes.sort_by(f32::total_cmp);
    println!(
        "\nprompter: {} passes, median {:.0}ms, slowest {:.0}ms; reached {position} of {} words",
        passes.len(),
        passes[passes.len() / 2] * 1000.0,
        passes[passes.len() - 1] * 1000.0,
        script.tokens.len()
    );
    for (i, (at, end)) in reached.iter().zip(&ends).enumerate() {
        match at {
            Some(at) => println!(
                "  sentence {}: highlight {:+.1}s after it ended",
                i + 1,
                at - end
            ),
            None => println!("  sentence {}: never reached", i + 1),
        }
    }
    assert_eq!(position, script.tokens.len(), "should finish the script");
    for (at, end) in reached.iter().zip(&ends) {
        let lag = at.expect("every sentence should be reached") - end;
        assert!(lag < 2.0, "highlight trailed by {lag:.1}s");
    }
}

/// The prompter's checklist end to end: spoken audio through Silero, phrase
/// cutting, the quick Whisper pass and the judge. A point put off at the
/// start must not be ticked until it's actually made. DW_E2E_LLM names a
/// local model to judge instead of keywords.
#[test]
#[ignore = "needs macOS `say` and a Whisper model; run with `bun run test:audio`"]
fn prompter_ticks_off_a_checklist_read_aloud() {
    let model = model_path();
    assert!(model.exists(), "no Whisper model at {}", model.display());
    let vad_model = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/silero_vad.onnx");
    // What's said, and which items should be ticked once it has been.
    let sentences: [(&str, &[usize]); 5] = [
        ("We will come back to pricing later.", &[]),
        ("Thanks for joining, it is good to see everyone.", &[]),
        (
            "We built it because nothing else worked without the internet.",
            &[1],
        ),
        (
            "The pricing is ten dollars a month for each person.",
            &[1, 0],
        ),
        (
            "On the roadmap for next quarter is support for Windows.",
            &[1, 0, 2],
        ),
    ];
    let items =
        crate::prompter_checklist::parse("Pricing\nWhy we built it\nRoadmap for next quarter")
            .unwrap();
    let dir = std::env::temp_dir().join(format!("dw-audio-checklist-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = WhisperEngine::new("e2e".into(), model);
    engine.ensure_loaded().expect("model failed to load");
    let vad = crate::live::vad_from_model(&vad_model).expect("VAD failed to load");
    let mut phrases = crate::prompter::Phrases::default();
    let llm = std::env::var("DW_E2E_LLM").ok();
    let ask = |prompt: &str| {
        let answer = crate::llm::judge_text(prompt, llm.as_deref().unwrap_or_default(), 120);
        println!("  model: {answer:?}");
        answer
    };

    let mut ticked: Vec<usize> = Vec::new();
    let mut before = String::new();
    for (i, (sentence, expected)) in sentences.iter().enumerate() {
        let wav = dir.join(format!("{i}.wav"));
        speak(sentence, &wav).unwrap();
        let mut audio = crate::stt::load_samples_16k_mono(&wav).unwrap();
        audio.extend(std::iter::repeat_n(0.0f32, 2 * 16_000));
        let mut heard = false;
        for frame in audio.chunks_exact(512) {
            vad.accept_waveform(frame);
            let phrase = phrases.push(frame, vad.detected());
            vad.clear();
            let Some(clip) = phrase else { continue };
            let text = engine.transcribe_for_prompter(&clip, None).unwrap();
            let text = crate::stt::strip_non_speech(&text);
            println!("  heard: {text}");
            heard |= !text.trim().is_empty();
            let open: Vec<usize> = (0..items.len()).filter(|i| !ticked.contains(i)).collect();
            crate::prompter_checklist::judge(
                &items,
                &open,
                &format!("{before} {text}"),
                llm.as_ref().map(|_| &ask as crate::prompter_checklist::Ask),
                &mut |item| ticked.push(item),
            )
            .unwrap();
            before = text;
        }
        println!("  after sentence {}: ticked {ticked:?}", i + 1);
        assert!(heard, "nothing recognized for “{sentence}”");
        assert_eq!(ticked, *expected, "after “{sentence}”");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
