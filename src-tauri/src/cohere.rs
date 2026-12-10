//! Cohere Transcribe 2 Nano, run locally through transcribe.cpp (ggml with
//! Metal, like whisper.cpp). A downloadable model next to Whisper's: about
//! half Whisper's word errors on everyday dictation and voice commands, and
//! roughly four times faster than base.en (`e2e_audio::cohere_nano_versus_whisper`).
//!
//! It takes no prompt, so the vocabulary, Jargon and project names that
//! steer Whisper don't reach it; the pipeline's rules still run on its text.

use std::path::Path;
use std::sync::Once;

use transcribe_cpp::{Model, RunOptions, Session, TranscriptStyle};

pub const ID: &str = "cohere-nano";

/// transcribe.cpp rejects anything shorter than two frame hops (20 ms).
const MIN_SAMPLES: usize = 320;

/// A loaded model and its one session (sessions serialize their runs, and
/// transcriptions here are already serialized by the engine's lock).
pub struct Loaded {
    session: Session,
    _model: Model,
}

pub fn load(path: &Path) -> Result<Loaded, String> {
    static BACKENDS: Once = Once::new();
    BACKENDS.call_once(|| {
        if let Err(err) = transcribe_cpp::init_backends_default() {
            crate::applog!("cohere: backend init failed: {err}");
        }
    });
    let model = Model::load(path)
        .map_err(|e| format!("failed to load Cohere model at {}: {e}", path.display()))?;
    let session = model.session().map_err(|e| e.to_string())?;
    Ok(Loaded {
        session,
        _model: model,
    })
}

impl Loaded {
    /// English, verbatim: fillers, repeats and spoken commands ("scratch
    /// that", "actually") reach the pipeline as said, the way Whisper's do.
    pub fn transcribe(&mut self, samples: &[f32]) -> Result<String, String> {
        if samples.len() < MIN_SAMPLES {
            return Ok(String::new());
        }
        let options = RunOptions {
            language: Some("en".into()),
            transcript_style: TranscriptStyle::Verbatim,
            ..Default::default()
        };
        let result = self
            .session
            .run(samples, &options)
            .map_err(|e| format!("Cohere transcription failed: {e}"))?;
        Ok(result.text.trim().to_string())
    }
}
