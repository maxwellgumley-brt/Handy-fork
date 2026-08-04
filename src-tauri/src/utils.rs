use crate::managers::audio::AudioRecordingManager;
use crate::managers::transcription::TranscriptionManager;
use crate::TranscriptionCoordinator;
use log::info;
use std::sync::Arc;
use tauri::{AppHandle, Manager};

// Re-export all utility modules for easy access
// pub use crate::audio_feedback::*;
pub use crate::clipboard::*;
pub use crate::overlay::*;
pub use crate::tray::*;

/// Centralized cancellation function that can be called from anywhere in the app.
/// Handles cancelling both recording and transcription operations and updates UI state.
pub fn cancel_current_operation(app: &AppHandle) {
    info!("Initiating operation cancellation...");

    // NOTE: unregister_cancel_shortcut is called by the coordinator thread
    // (in Command::Cancel) to avoid deadlocking the main thread — the shortcut
    // callback runs on the main thread and Tauri's run_main_thread! would block.

    // Cancel any ongoing recording
    let audio_manager = app.state::<Arc<AudioRecordingManager>>();
    let recording_was_active = audio_manager.is_recording();
    audio_manager.cancel_recording();

    // Tear down any live streaming session, discarding its partial transcript.
    if let Some(session) = app.try_state::<crate::managers::streaming::StreamingSession>() {
        let _ = session.finish();
    }

    // Update tray icon and hide overlay
    change_tray_icon(app, crate::tray::TrayIconState::Idle);
    hide_recording_overlay(app);

    // Unload model if immediate unload is enabled
    let tm = app.state::<Arc<TranscriptionManager>>();
    tm.maybe_unload_immediately("cancellation");

    // Notify coordinator so it can keep lifecycle state coherent.
    if let Some(coordinator) = app.try_state::<TranscriptionCoordinator>() {
        coordinator.notify_cancel(recording_was_active);
    }

    info!("Operation cancellation completed - returned to idle state");
}

/// Check if using the Wayland display server protocol
#[cfg(target_os = "linux")]
pub fn is_wayland() -> bool {
    std::env::var("WAYLAND_DISPLAY").is_ok()
        || std::env::var("XDG_SESSION_TYPE")
            .map(|v| v.to_lowercase() == "wayland")
            .unwrap_or(false)
}

/// Check if running on KDE Plasma desktop environment
#[cfg(target_os = "linux")]
pub fn is_kde_plasma() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .map(|v| v.to_uppercase().contains("KDE"))
        .unwrap_or(false)
        || std::env::var("KDE_SESSION_VERSION").is_ok()
}

/// Check if running on KDE Plasma with Wayland
#[cfg(target_os = "linux")]
pub fn is_kde_wayland() -> bool {
    is_wayland() && is_kde_plasma()
}

/// Check if running on GNOME (Mutter) under Wayland.
///
/// Mutter implements neither `zwp_virtual_keyboard_manager_v1` (so `wtype`
/// fails) nor XTEST forwarding from XWayland into the compositor (so enigo's
/// X11 fake input is silently swallowed and never reaches a Wayland-native
/// client). Synthetic input therefore has to go through uinput.
#[cfg(target_os = "linux")]
pub fn is_gnome_wayland() -> bool {
    is_wayland()
        && std::env::var("XDG_CURRENT_DESKTOP")
            .map(|v| v.to_uppercase().contains("GNOME"))
            .unwrap_or(false)
}

/// Best-effort: name of the currently focused window (X11 only, via `xdotool`).
/// Returns `None` on Wayland or if `xdotool` is unavailable/fails. Used purely
/// for diagnostic logging around intermittent paste failures — if the focused
/// window changes between recording stop and the paste keystroke, the paste
/// will silently land in the wrong place (or nowhere) even though the
/// underlying `xdotool key` call reports success.
#[cfg(target_os = "linux")]
pub fn active_window_name() -> Option<String> {
    if is_wayland() {
        return None;
    }
    let output = std::process::Command::new("xdotool")
        .args(["getactivewindow", "getwindowname"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
