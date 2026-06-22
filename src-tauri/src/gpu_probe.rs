//! Out-of-process GPU readiness probe.
//!
//! After the system resumes from sleep, the NVIDIA driver can hard-crash
//! (access violation in nvwgf2umx.dll) when DirectML compute is submitted while
//! it's still recovering — an uncatchable fault. We can't recover from that
//! in-process, so following the industry pattern (run risky GPU work in a
//! separate process — e.g. Modal/vLLM), we verify the GPU is ready by launching
//! a child `handy.exe --gpu-probe` that runs a trivial DirectML inference:
//!
//! - exit 0  → GPU did real compute successfully, it's ready
//! - non-zero / crash → still recovering; the *parent* is unaffected and retries
//!
//! While unready, the model stays on CPU (see `streaming::in_resume_cooldown`).
//! This makes the wait adaptive (usually seconds) instead of a blind timer.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Run the GPU probe and exit the process with the result. Called very early in
/// `main` (before any Tauri/single-instance setup) when `--gpu-probe` is passed.
pub fn run_gpu_probe() -> ! {
    std::process::exit(probe_exit_code());
}

#[cfg(target_os = "windows")]
fn probe_exit_code() -> i32 {
    match run_directml_probe() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("gpu-probe failed: {e}");
            1
        }
    }
}

/// A tiny MatMul model (input X[1,8] · W[8,8] → Y[1,8]). Feeding a real input
/// forces an actual GPU matmul at run time — the same kind of compute that
/// faults while the driver is recovering — rather than something const-folded.
#[cfg(target_os = "windows")]
const PROBE_MODEL: &[u8] = include_bytes!("../resources/models/gpu_probe.onnx");

#[cfg(target_os = "windows")]
fn run_directml_probe() -> ort::Result<()> {
    use ort::ep::directml::{DeviceFilter, PerformancePreference};
    use ort::ep::DirectML;
    use ort::session::Session;
    use ort::value::Tensor;

    // DirectML on the high-performance GPU, with NO CPU fallback — a GPU failure
    // must surface as an error/crash, not a silent CPU success.
    let mut session = Session::builder()?
        .with_execution_providers([DirectML::default()
            .with_device_filter(DeviceFilter::Gpu)
            .with_performance_preference(PerformancePreference::HighPerformance)
            .build()])?
        .commit_from_memory(PROBE_MODEL)?;

    let input = Tensor::from_array(([1_usize, 8_usize], vec![1.0_f32; 8]))?;
    let _ = session.run(ort::inputs!["X" => input])?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn probe_exit_code() -> i32 {
    // No DirectML elsewhere; nothing to probe.
    0
}

/// Ensures only one probe runs at a time.
static PROBE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// Run a single GPU readiness probe in the background (unless one is already
/// running). On success, clears the resume cooldown so the next recording uses
/// the GPU. This is called when a recording *starts* while in the cooldown — so
/// we only probe when the user actually uses voice-to-text, at most once per
/// recording, and never in a background loop.
pub fn spawn_probe_if_idle() {
    if PROBE_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return; // a probe is already running
    }

    std::thread::spawn(|| {
        if let Ok(exe) = std::env::current_exe() {
            if probe_once(&exe) {
                log::info!("gpu-probe: GPU ready — leaving CPU cooldown");
                crate::managers::streaming::end_resume_cooldown();
            } else {
                log::info!("gpu-probe: GPU not ready yet — staying on CPU for now");
            }
        }
        PROBE_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}

/// Run one probe subprocess; true if it confirmed the GPU did compute (exit 0).
fn probe_once(exe: &Path) -> bool {
    std::process::Command::new(exe)
        .arg("--gpu-probe")
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}
