//! Incremental (streaming) speech-to-text using parakeet-rs's cache-aware
//! Nemotron model. Unlike the batch engines in `transcription.rs` (which
//! transcribe a whole clip on stop), this feeds 16 kHz audio in small chunks
//! during recording and returns newly-decoded words immediately, so a live
//! partial transcript can be shown while the user is still speaking.
//!
//! The expensive ONNX session is loaded once into a `NemotronHandle`; each
//! recording reuses it and just calls `reset()` to clear per-utterance state.

use anyhow::{anyhow, Result};
use log::{debug, info, warn};
use parakeet_rs::{ExecutionConfig, Nemotron, NemotronHandle};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// 560 ms of 16 kHz audio — the natural chunk the Nemotron streaming model
/// consumes. Used to flush trailing audio on finish.
pub const STREAM_CHUNK_SAMPLES: usize = 8960;

/// Event name carrying the running partial transcript to the frontend overlay.
pub const PARTIAL_EVENT: &str = "transcription-partial";

/// A loaded streaming Parakeet model plus a single decode stream.
pub struct StreamingTranscriber {
    /// Shared, ref-counted ONNX session. Cloned to spawn live streams.
    handle: NemotronHandle,
    stream: Nemotron,
}

impl StreamingTranscriber {
    /// Load the streaming model from a directory containing `encoder.onnx`
    /// (+ `encoder.onnx.data`), `decoder_joint.onnx`, and `tokenizer.model`.
    pub fn load(model_dir: &Path) -> Result<Self> {
        let ep = exec_config();
        info!(
            "[streaming] loading model with execution provider: {}",
            if ep.is_some() { "CUDA" } else { "CPU" }
        );
        let handle = NemotronHandle::load(model_dir, ep)
            .map_err(|e| anyhow!("failed to load streaming Nemotron model: {e}"))?;
        info!("[streaming] model loaded successfully");
        let stream = Nemotron::from_shared(&handle);
        Ok(Self { handle, stream })
    }

    /// Clone the shared session handle so a live session can spawn its own
    /// independent decode stream without reloading the model.
    pub fn handle(&self) -> NemotronHandle {
        self.handle.clone()
    }

    /// Batch-transcribe a complete clip (used when the streaming model is the
    /// selected transcription model and there's no live session — the model
    /// still runs incrementally internally, we just want the final text).
    pub fn transcribe_full(&mut self, audio: &[f32]) -> Result<String> {
        // transcribe_audio resets internally and RETURNS the transcript directly
        // — it does NOT populate get_transcript()'s accumulator — so return it.
        self.stream
            .transcribe_audio(audio)
            .map_err(|e| anyhow!("streaming transcribe_audio failed: {e}"))
    }
}

/// After the system resumes from sleep the GPU/driver is unstable for a window,
/// and DirectML inference can hard-crash the NVIDIA driver (access violation in
/// nvwgf2umx.dll) — which we cannot catch. While this flag is set the model runs
/// on CPU instead. It's set on resume and cleared once an out-of-process GPU
/// readiness probe confirms the driver has recovered (see `gpu_probe`).
static RESUME_COOLDOWN_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Enter the post-resume CPU cooldown (called on the power-resume event).
pub fn begin_resume_cooldown() {
    RESUME_COOLDOWN_ACTIVE.store(true, Ordering::SeqCst);
    log::info!(
        "[streaming] post-resume cooldown active; model runs on CPU until the GPU probe passes"
    );
}

/// Leave the cooldown — the GPU readiness probe has confirmed the driver is back.
pub fn end_resume_cooldown() {
    RESUME_COOLDOWN_ACTIVE.store(false, Ordering::SeqCst);
}

/// True while within the post-resume cooldown — the model should run on CPU.
pub fn in_resume_cooldown() -> bool {
    RESUME_COOLDOWN_ACTIVE.load(Ordering::SeqCst)
}

/// Execution provider for the streaming model: DirectML on Windows (matching
/// Handy's GPU path), CPU elsewhere. parakeet-rs auto-falls back to CPU.
fn exec_config() -> Option<ExecutionConfig> {
    #[cfg(target_os = "windows")]
    {
        // In the post-resume cooldown, run on CPU — DirectML inference can crash
        // the GPU driver in the unstable window right after wake.
        if in_resume_cooldown() {
            log::warn!("[streaming] post-resume cooldown active — loading model on CPU");
            return None;
        }

        use ort::ep::directml::{DeviceFilter, PerformancePreference};
        use ort::ep::{DirectML, CPU};
        use parakeet_rs::ExecutionProvider;

        // parakeet-rs's built-in DirectML path uses the *default* adapter, which
        // on a hybrid machine (e.g. a weak iGPU + a discrete GPU) can land on the
        // wrong, low-VRAM GPU and is a prime cause of GPU hangs (TDR). Instead we
        // set the provider to Cpu (so parakeet registers no GPU EP) and register
        // DirectML ourselves, explicitly asking for the high-performance discrete
        // GPU — the same mechanism games use (DXGI high-performance preference).
        Some(
            ExecutionConfig::new()
                .with_execution_provider(ExecutionProvider::Cpu)
                .with_custom_configure(|builder| {
                    // with_execution_providers returns Result<_, Error<SessionBuilder>>
                    // (the error carries the builder for recovery); map it to the
                    // plain ort::Result the configure hook expects.
                    builder
                        .with_execution_providers([
                            DirectML::default()
                                .with_device_filter(DeviceFilter::Gpu)
                                .with_performance_preference(PerformancePreference::HighPerformance)
                                .build(),
                            CPU::default().build().error_on_failure(),
                        ])
                        .map_err(ort::Error::from)
                }),
        )
    }
    #[cfg(target_os = "linux")]
    {
        use ort::ep::{CPU, CUDA};
        use parakeet_rs::ExecutionProvider;

        Some(
            ExecutionConfig::new()
                .with_execution_provider(ExecutionProvider::Cpu)
                .with_custom_configure(|builder| {
                    builder
                        .with_execution_providers([
                            CUDA::default().build(),
                            CPU::default().build().error_on_failure(),
                        ])
                        .map_err(ort::Error::from)
                }),
        )
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        None
    }
}

enum StreamCmd {
    Audio(Vec<f32>),
    Finish(Sender<String>),
}

/// A live streaming-transcription session. Spawns a worker thread that owns an
/// independent decode stream (sharing the loaded ONNX session via the handle),
/// runs inference off the audio thread, and emits `PARTIAL_EVENT` with the
/// running transcript as words are committed. Managed as Tauri state.
pub struct StreamingSession {
    app: AppHandle,
    active: Arc<AtomicBool>,
    tx: Mutex<Option<Sender<StreamCmd>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl StreamingSession {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            active: Arc::new(AtomicBool::new(false)),
            tx: Mutex::new(None),
            worker: Mutex::new(None),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Start a live session, spawning a decode stream from the shared handle.
    pub fn start(&self, handle: NemotronHandle) {
        self.stop_worker();
        let (tx, rx) = mpsc::channel::<StreamCmd>();
        let app = self.app.clone();
        self.active.store(true, Ordering::Relaxed);

        info!("[streaming] live session worker started");
        let worker = std::thread::spawn(move || {
            let mut stream = Nemotron::from_shared(&handle);
            stream.reset();
            let mut chunks = 0usize;
            let mut logged_first = false;
            while let Ok(cmd) = rx.recv() {
                match cmd {
                    StreamCmd::Audio(samples) => {
                        chunks += 1;
                        match stream.transcribe_chunk(&samples) {
                            Ok(new_text) if !new_text.is_empty() => {
                                let full = stream.get_transcript();
                                if !logged_first {
                                    info!("[streaming] first words decoded after {chunks} chunks: '{full}'");
                                    logged_first = true;
                                }
                                debug!(
                                    "[overlay] emitting {PARTIAL_EVENT} ({} chars): '{full}'",
                                    full.len()
                                );
                                // The overlay only receives events emitted to its window
                                // (an app-wide emit doesn't reach it), so target it directly.
                                if let Some(w) = app.get_webview_window("recording_overlay") {
                                    let _ = w.emit(PARTIAL_EVENT, &full);
                                }
                                let _ = app.emit(PARTIAL_EVENT, full);
                            }
                            Ok(_) => {}
                            Err(e) => warn!("[streaming] chunk error: {e}"),
                        }
                    }
                    StreamCmd::Finish(reply) => {
                        let pad = vec![0.0f32; STREAM_CHUNK_SAMPLES];
                        for _ in 0..3 {
                            let _ = stream.transcribe_chunk(&pad);
                        }
                        let transcript = stream.get_transcript();
                        info!(
                            "[streaming] session finished after {chunks} chunks, transcript len={}",
                            transcript.len()
                        );
                        let _ = reply.send(transcript);
                        break;
                    }
                }
            }
        });

        *self.tx.lock().unwrap() = Some(tx);
        *self.worker.lock().unwrap() = Some(worker);
    }

    /// Feed 16 kHz mono audio to the live stream. No-op when inactive.
    pub fn feed(&self, samples: Vec<f32>) {
        if !self.is_active() {
            return;
        }
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(StreamCmd::Audio(samples));
        }
    }

    /// Finish the session and return the final transcript (waits for the worker
    /// to flush). Returns None if no session was active.
    pub fn finish(&self) -> Option<String> {
        if !self.active.swap(false, Ordering::Relaxed) {
            return None;
        }
        let tx = self.tx.lock().unwrap().take();
        let (reply_tx, reply_rx) = mpsc::channel();
        if let Some(tx) = tx {
            let _ = tx.send(StreamCmd::Finish(reply_tx));
        }
        let text = reply_rx.recv_timeout(Duration::from_secs(10)).ok();
        if let Some(w) = self.worker.lock().unwrap().take() {
            let _ = w.join();
        }
        text
    }

    fn stop_worker(&self) {
        self.active.store(false, Ordering::Relaxed);
        *self.tx.lock().unwrap() = None; // drop sender → worker loop ends
        if let Some(w) = self.worker.lock().unwrap().take() {
            let _ = w.join();
        }
    }
}
