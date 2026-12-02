//! The speaker embedding model: 3D-Speaker's CAM++ trained on VoxCeleb
//! (`iic/speech_campplus_sv_en_voxceleb_16k`, Apache-2.0), as exported to
//! ONNX by sherpa-onnx. Input `x`: `[1, frames, 80]` mean-normalised fbank
//! features ([`super::fbank`]); output `embedding`: `[1, 512]`, not
//! normalised. Runs on the CPU through the same ONNX Runtime (`ort`) that
//! transcription and VAD use.

use super::cluster::MAX_VOICE_SAMPLES;
use super::fbank::{Fbank, NUM_MEL_BINS};
use anyhow::{anyhow, Result};
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;

/// Id of the model in the [`crate::managers::model::ModelManager`].
pub const VOICE_MODEL_ID: &str = "voice-campplus-en";
/// Length of the embeddings it produces.
pub const EMBEDDING_DIM: usize = 512;

const INPUT_NAME: &str = "x";
const OUTPUT_NAME: &str = "embedding";

fn build_session(path: &Path) -> std::result::Result<Session, ort::Error> {
    // One intra-op thread: voices are worked out beside live transcription
    // and must not compete with it for every core.
    Session::builder()?
        .with_optimization_level(GraphOptimizationLevel::Level3)?
        .with_intra_threads(1)?
        .commit_from_file(path)
}

/// A loaded embedding model.
pub struct SpeakerEmbedder {
    session: Session,
    fbank: Fbank,
}

impl SpeakerEmbedder {
    pub fn load(path: &Path) -> Result<Self> {
        let session = build_session(path)
            .map_err(|e| anyhow!("Could not load the voice model {}: {e}", path.display()))?;
        Ok(Self {
            session,
            fbank: Fbank::new(),
        })
    }

    /// The embedding of 16 kHz mono `samples` (the first
    /// [`MAX_VOICE_SAMPLES`] of them).
    pub fn embed(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
        let samples = &samples[..samples.len().min(MAX_VOICE_SAMPLES)];
        let features = self.fbank.compute_normalised(samples);
        let frames = features.len() / NUM_MEL_BINS;
        if frames == 0 {
            return Err(anyhow!("Too little audio to embed"));
        }
        let input = Tensor::from_array((
            vec![1i64, i64::try_from(frames)?, NUM_MEL_BINS as i64],
            features,
        ))
        .map_err(|e| anyhow!("Could not build the voice model input: {e}"))?;
        let outputs = self
            .session
            .run(ort::inputs![INPUT_NAME => input])
            .map_err(|e| anyhow!("The voice model failed: {e}"))?;
        let (_, data) = outputs[OUTPUT_NAME]
            .try_extract_tensor::<f32>()
            .map_err(|e| anyhow!("Unexpected voice model output: {e}"))?;
        if data.len() != EMBEDDING_DIM {
            return Err(anyhow!(
                "The voice model gave {} values, expected {}",
                data.len(),
                EMBEDDING_DIM
            ));
        }
        Ok(data.to_vec())
    }
}
