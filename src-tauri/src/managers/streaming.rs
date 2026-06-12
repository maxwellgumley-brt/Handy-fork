//! Incremental (streaming) speech-to-text using parakeet-rs's cache-aware
//! Nemotron model. Unlike the batch engines in `transcription.rs` (which
//! transcribe a whole clip on stop), this feeds 16 kHz audio in small chunks
//! during recording and returns newly-decoded words immediately, so a live
//! partial transcript can be shown while the user is still speaking.
//!
//! The expensive ONNX session is loaded once into a `NemotronHandle`; each
//! recording reuses it and just calls `reset()` to clear per-utterance state.

use anyhow::{anyhow, Result};
use parakeet_rs::{ExecutionConfig, Nemotron, NemotronHandle};
use std::path::Path;

/// 560 ms of 16 kHz audio — the natural chunk the Nemotron streaming model
/// consumes. Used to flush trailing audio on finish.
pub const STREAM_CHUNK_SAMPLES: usize = 8960;

/// A loaded streaming Parakeet model plus a single decode stream.
pub struct StreamingTranscriber {
    // Kept so the shared ONNX session stays alive for the stream below.
    _handle: NemotronHandle,
    stream: Nemotron,
}

impl StreamingTranscriber {
    /// Load the streaming model from a directory containing `encoder.onnx`
    /// (+ `encoder.onnx.data`), `decoder_joint.onnx`, and `tokenizer.model`.
    pub fn load(model_dir: &Path) -> Result<Self> {
        let handle = NemotronHandle::load(model_dir, exec_config())
            .map_err(|e| anyhow!("failed to load streaming Nemotron model: {e}"))?;
        let stream = Nemotron::from_shared(&handle);
        Ok(Self {
            _handle: handle,
            stream,
        })
    }

    /// Begin a fresh utterance, clearing all streaming state.
    pub fn begin_utterance(&mut self) {
        self.stream.reset();
    }

    /// Feed a chunk of 16 kHz mono audio. Returns any newly-decoded text
    /// (empty when the model hasn't committed new words yet). The model
    /// buffers internally, so chunk size does not need to be exact.
    pub fn push_audio(&mut self, audio: &[f32]) -> Result<String> {
        self.stream
            .transcribe_chunk(audio)
            .map_err(|e| anyhow!("streaming transcribe_chunk failed: {e}"))
    }

    /// Flush trailing buffered audio and return the full final transcript.
    pub fn finish(&mut self) -> Result<String> {
        // A few silent chunks push the last words out of the model's buffer.
        let pad = vec![0.0f32; STREAM_CHUNK_SAMPLES];
        for _ in 0..3 {
            let _ = self.stream.transcribe_chunk(&pad);
        }
        Ok(self.stream.get_transcript())
    }

    /// Batch-transcribe a complete clip (used when the streaming model is the
    /// selected transcription model and there's no live session — the model
    /// still runs incrementally internally, we just want the final text).
    pub fn transcribe_full(&mut self, audio: &[f32]) -> Result<String> {
        self.stream.reset();
        self.stream
            .transcribe_audio(audio)
            .map_err(|e| anyhow!("streaming transcribe_audio failed: {e}"))?;
        Ok(self.stream.get_transcript())
    }
}

/// Execution provider for the streaming model: DirectML on Windows (matching
/// Handy's GPU path), CPU elsewhere. parakeet-rs auto-falls back to CPU.
fn exec_config() -> Option<ExecutionConfig> {
    #[cfg(target_os = "windows")]
    {
        use parakeet_rs::ExecutionProvider;
        Some(ExecutionConfig::new().with_execution_provider(ExecutionProvider::DirectML))
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}
