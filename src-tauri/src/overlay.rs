use crate::input;
use crate::settings;
use crate::settings::OverlayPosition;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize};

#[cfg(not(target_os = "macos"))]
use log::debug;

#[cfg(not(target_os = "macos"))]
use tauri::WebviewWindowBuilder;

#[cfg(target_os = "macos")]
use tauri::WebviewUrl;

#[cfg(target_os = "macos")]
use tauri_nspanel::{tauri_panel, CollectionBehavior, PanelBuilder, PanelLevel};

#[cfg(target_os = "linux")]
use gtk::prelude::GtkWindowExt;
#[cfg(target_os = "linux")]
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

#[cfg(target_os = "linux")]
use std::env;

#[cfg(target_os = "macos")]
tauri_panel! {
    panel!(RecordingOverlayPanel {
        config: {
            can_become_key_window: false,
            is_floating_panel: true
        }
    })
}

const OVERLAY_WIDTH: f64 = 172.0;
const OVERLAY_HEIGHT: f64 = 36.0;

// Enlarged overlay used while a live streaming transcript is showing: ~3x wider
// and tall enough for ~3 lines of text.
const STREAM_OVERLAY_WIDTH: f64 = 520.0;
const STREAM_OVERLAY_HEIGHT: f64 = 96.0;

#[cfg(target_os = "macos")]
const OVERLAY_TOP_OFFSET: f64 = 46.0;
#[cfg(any(target_os = "windows", target_os = "linux"))]
const OVERLAY_TOP_OFFSET: f64 = 4.0;

#[cfg(target_os = "macos")]
const OVERLAY_BOTTOM_OFFSET: f64 = 15.0;

#[cfg(any(target_os = "windows", target_os = "linux"))]
const OVERLAY_BOTTOM_OFFSET: f64 = 40.0;

#[cfg(target_os = "linux")]
fn update_gtk_layer_shell_anchors(overlay_window: &tauri::webview::WebviewWindow) {
    let window_clone = overlay_window.clone();
    let _ = overlay_window.run_on_main_thread(move || {
        // Try to get the GTK window from the Tauri webview
        if let Ok(gtk_window) = window_clone.gtk_window() {
            if !gtk_window.is_layer_window() {
                return;
            }
            let settings = settings::get_settings(window_clone.app_handle());
            match settings.overlay_position {
                OverlayPosition::Top => {
                    gtk_window.set_anchor(Edge::Top, true);
                    gtk_window.set_anchor(Edge::Bottom, false);
                }
                OverlayPosition::Bottom | OverlayPosition::None => {
                    gtk_window.set_anchor(Edge::Bottom, true);
                    gtk_window.set_anchor(Edge::Top, false);
                }
            }
        }
    });
}

/// Returns true when the environment variable is set to a truthy value
/// (e.g. "1", "true", "yes", "on").
/// "0", "false", "no", "off" and empty string are treated as falsy (case-insensitive).
/// Returns false when the variable is not set.
#[cfg(target_os = "linux")]
fn env_flag_enabled(name: &str) -> bool {
    match env::var(name) {
        Ok(v) => !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "" | "0" | "false" | "no" | "off"
        ),
        Err(_) => false,
    }
}

/// Initializes GTK layer shell for Linux overlay window
/// Returns true if layer shell was successfully initialized, false otherwise
#[cfg(target_os = "linux")]
fn init_gtk_layer_shell(overlay_window: &tauri::webview::WebviewWindow) -> bool {
    if env_flag_enabled("HANDY_NO_GTK_LAYER_SHELL") {
        debug!("Skipping GTK layer shell init (HANDY_NO_GTK_LAYER_SHELL is enabled)");
        return false;
    }

    if !gtk_layer_shell::is_supported() {
        return false;
    }

    // Try to get the GTK window from the Tauri webview
    if let Ok(gtk_window) = overlay_window.gtk_window() {
        // Initialize layer shell
        gtk_window.init_layer_shell();
        gtk_window.set_layer(Layer::Overlay);
        gtk_window.set_keyboard_mode(KeyboardMode::None);
        gtk_window.set_exclusive_zone(0);

        update_gtk_layer_shell_anchors(overlay_window);

        return true;
    }
    false
}

/// Forces a window to be topmost using Win32 API (Windows only)
/// This is more reliable than Tauri's set_always_on_top which can be overridden
#[cfg(target_os = "windows")]
fn force_overlay_topmost(overlay_window: &tauri::webview::WebviewWindow) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    };

    // Clone because run_on_main_thread takes 'static
    let overlay_clone = overlay_window.clone();

    // Make sure the Win32 call happens on the UI thread
    let _ = overlay_clone.clone().run_on_main_thread(move || {
        if let Ok(hwnd) = overlay_clone.hwnd() {
            unsafe {
                // Force Z-order: make this window topmost without changing size/pos or stealing focus
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    });
}

fn get_monitor_with_cursor(app_handle: &AppHandle) -> Option<tauri::Monitor> {
    if let Some(mouse_location) = input::get_cursor_position(app_handle) {
        if let Ok(monitors) = app_handle.available_monitors() {
            for monitor in monitors {
                // Tauri's monitor position/size are physical pixels, but enigo
                // may return logical coordinates (confirmed on macOS via
                // NSEvent::mouseLocation; on Windows, GetCursorPos behavior
                // depends on the process DPI-awareness context). Dividing by
                // scale_factor normalizes to logical, which is safe regardless:
                // if enigo returns logical it matches directly, and if it returns
                // physical on a scale=1 monitor the division is a no-op.
                let scale = monitor.scale_factor();
                let pos = PhysicalPosition::new(
                    (monitor.position().x as f64 / scale) as i32,
                    (monitor.position().y as f64 / scale) as i32,
                );
                let size = PhysicalSize::new(
                    (monitor.size().width as f64 / scale) as u32,
                    (monitor.size().height as f64 / scale) as u32,
                );
                if is_mouse_within_monitor(mouse_location, &pos, &size) {
                    return Some(monitor);
                }
            }
        }
    }

    app_handle.primary_monitor().ok().flatten()
}

/// On Windows, find the monitor containing the foreground (focused) window —
/// i.e. the monitor where transcribed text will be inserted. Returns None on
/// any failure so callers fall back to the cursor/primary monitor.
///
/// We use the focused window's center point (physical virtual-screen
/// coordinates, matching `available_monitors()`) rather than the mouse cursor,
/// because on a multi-monitor setup the cursor is often on a different display
/// than the app being typed into.
#[cfg(target_os = "windows")]
fn get_monitor_with_foreground_window(app_handle: &AppHandle) -> Option<tauri::Monitor> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};

    let (center_x, center_y) = unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return None;
        }
        (
            rect.left + (rect.right - rect.left) / 2,
            rect.top + (rect.bottom - rect.top) / 2,
        )
    };

    app_handle.available_monitors().ok()?.into_iter().find(|m| {
        let pos = m.position();
        let size = m.size();
        center_x >= pos.x
            && center_x < pos.x + size.width as i32
            && center_y >= pos.y
            && center_y < pos.y + size.height as i32
    })
}

/// The monitor the overlay should appear on. On Windows we prefer the monitor of
/// the focused window (where text is inserted); on failure, and on other
/// platforms, fall back to the monitor under the mouse cursor (which itself
/// falls back to the primary monitor).
fn get_target_monitor(app_handle: &AppHandle) -> Option<tauri::Monitor> {
    #[cfg(target_os = "windows")]
    if let Some(monitor) = get_monitor_with_foreground_window(app_handle) {
        return Some(monitor);
    }

    get_monitor_with_cursor(app_handle)
}

fn is_mouse_within_monitor(
    mouse_pos: (i32, i32),
    monitor_pos: &PhysicalPosition<i32>,
    monitor_size: &PhysicalSize<u32>,
) -> bool {
    let (mouse_x, mouse_y) = mouse_pos;
    let PhysicalPosition {
        x: monitor_x,
        y: monitor_y,
    } = *monitor_pos;
    let PhysicalSize {
        width: monitor_width,
        height: monitor_height,
    } = *monitor_size;

    mouse_x >= monitor_x
        && mouse_x < (monitor_x + monitor_width as i32)
        && mouse_y >= monitor_y
        && mouse_y < (monitor_y + monitor_height as i32)
}

/// Returns overlay position in logical coordinates (points on macOS).
///
/// Uses monitor position/size directly rather than work_area(), which can
/// return incorrect coordinates on macOS for monitors with negative positions.
/// The per-platform OVERLAY_TOP_OFFSET / OVERLAY_BOTTOM_OFFSET constants
/// already account for system chrome (menu bar, taskbar).
///
/// We must use LogicalPosition (not PhysicalPosition) because Tauri/tao
/// converts PhysicalPosition using the scale factor of the monitor the window
/// is *currently* on, which is wrong when moving cross-monitor.
fn calculate_overlay_position(app_handle: &AppHandle) -> Option<(f64, f64)> {
    calculate_overlay_position_sized(app_handle, OVERLAY_WIDTH, OVERLAY_HEIGHT)
}

/// Position the overlay (centered horizontally, anchored top/bottom) for a given
/// window size. Used so the enlarged streaming overlay stays centered and keeps
/// its bottom edge in place as it grows.
fn calculate_overlay_position_sized(
    app_handle: &AppHandle,
    width: f64,
    height: f64,
) -> Option<(f64, f64)> {
    let monitor = get_target_monitor(app_handle)?;
    let scale = monitor.scale_factor();
    let monitor_x = monitor.position().x as f64 / scale;
    let monitor_y = monitor.position().y as f64 / scale;
    let monitor_width = monitor.size().width as f64 / scale;
    let monitor_height = monitor.size().height as f64 / scale;

    let settings = settings::get_settings(app_handle);

    let x = monitor_x + (monitor_width - width) / 2.0;
    let y = match settings.overlay_position {
        OverlayPosition::Top => monitor_y + OVERLAY_TOP_OFFSET,
        OverlayPosition::Bottom | OverlayPosition::None => {
            monitor_y + monitor_height - height - OVERLAY_BOTTOM_OFFSET
        }
    };

    Some((x, y))
}

/// Resize the recording overlay between its normal pill size and the enlarged
/// streaming size (wider + taller for a multi-line live transcript), keeping it
/// centered and anchored. Called from the overlay frontend.
#[tauri::command]
#[specta::specta]
pub fn set_overlay_streaming(#[allow(unused_variables)] app: AppHandle, streaming: bool) {
    let (width, height) = if streaming {
        (STREAM_OVERLAY_WIDTH, STREAM_OVERLAY_HEIGHT)
    } else {
        (OVERLAY_WIDTH, OVERLAY_HEIGHT)
    };

    log::debug!("[overlay] set_overlay_streaming({streaming}) → {width}x{height}");

    // On Linux, WebKit2GTK enforces a minimum window size (~200×200 logical) so
    // set_size can't shrink the window to pill size. Instead we keep the window at
    // the streaming (max) size and let CSS control the visible content. On other
    // platforms the window resize works correctly.
    #[cfg(not(target_os = "linux"))]
    if let Some(window) = app.get_webview_window("recording_overlay") {
        let _ = window.set_size(tauri::Size::Logical(tauri::LogicalSize { width, height }));
        if let Some((x, y)) = calculate_overlay_position_sized(&app, width, height) {
            let _ = window.set_position(tauri::Position::Logical(tauri::LogicalPosition { x, y }));
        }
    }
}

/// Creates the recording overlay window and keeps it hidden by default
#[cfg(not(target_os = "macos"))]
pub fn create_recording_overlay(app_handle: &AppHandle) {
    // On Linux (Wayland), monitor detection often fails, but we don't need exact coordinates
    // for Layer Shell as we use anchors. On other platforms, we require a monitor.
    #[cfg(not(target_os = "linux"))]
    {
        let position = calculate_overlay_position(app_handle);
        if position.is_none() {
            debug!("Failed to determine overlay position, not creating overlay window");
            return;
        }
    }

    // On X11 without a compositor, transparent windows trigger a fatal X error.
    // Only enable transparency when a compositor is active (always true on Wayland).
    #[cfg(target_os = "linux")]
    let use_transparency = {
        let wayland = crate::utils::is_wayland();
        let composited = gtk::gdk::Screen::default()
            .map(|s| s.is_composited())
            .unwrap_or(false);
        debug!("Overlay transparency check: wayland={wayland}, composited={composited}");
        wayland || composited
    };
    #[cfg(not(target_os = "linux"))]
    let use_transparency = true;
    debug!("Creating overlay window with transparent={use_transparency}");

    // Position starts unset — update_overlay_position() sets the correct
    // LogicalPosition before the overlay is shown.
    let mut builder = WebviewWindowBuilder::new(
        app_handle,
        "recording_overlay",
        tauri::WebviewUrl::App("src/overlay/index.html".into()),
    )
    .title("Recording")
    .resizable(false)
    .inner_size(
        if cfg!(target_os = "linux") { STREAM_OVERLAY_WIDTH } else { OVERLAY_WIDTH },
        if cfg!(target_os = "linux") { STREAM_OVERLAY_HEIGHT } else { OVERLAY_HEIGHT },
    )
    .shadow(false)
    .maximizable(false)
    .minimizable(false)
    .closable(false)
    .accept_first_mouse(true)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .transparent(use_transparency)
    .focused(false)
    .visible(false);

    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }

    #[allow(unused_variables)]
    match builder.build() {
        Ok(window) => {
            #[cfg(target_os = "linux")]
            {
                // Try to initialize GTK layer shell, ignore errors if compositor doesn't support it
                if init_gtk_layer_shell(&window) {
                    debug!("GTK layer shell initialized for overlay window");
                } else {
                    debug!("GTK layer shell not available, falling back to regular window");
                }

                // On X11 (no layer shell), the window has no protocol-level
                // guarantee against stealing input focus when shown, unlike the
                // layer-shell path which sets KeyboardMode::None above. Setting
                // accept_focus(false) sets the WM_HINTS "input" flag to false,
                // which tells X11 window managers to never give this window
                // keyboard focus. Without this, the overlay could intermittently
                // grab focus and swallow the paste keystroke meant for the
                // previously focused application.
                if let Ok(gtk_window) = window.gtk_window() {
                    gtk_window.set_accept_focus(false);
                }
            }

            debug!("Recording overlay window created successfully (hidden)");
        }
        Err(e) => {
            debug!("Failed to create recording overlay window: {}", e);
        }
    }
}

/// Creates the recording overlay panel and keeps it hidden by default (macOS)
#[cfg(target_os = "macos")]
pub fn create_recording_overlay(app_handle: &AppHandle) {
    if let Some((x, y)) = calculate_overlay_position(app_handle) {
        // PanelBuilder creates a Tauri window then converts it to NSPanel.
        // The window remains registered, so get_webview_window() still works.
        match PanelBuilder::<_, RecordingOverlayPanel>::new(app_handle, "recording_overlay")
            .url(WebviewUrl::App("src/overlay/index.html".into()))
            .title("Recording")
            .position(tauri::Position::Logical(tauri::LogicalPosition { x, y }))
            .level(PanelLevel::Status)
            .size(tauri::Size::Logical(tauri::LogicalSize {
                width: OVERLAY_WIDTH,
                height: OVERLAY_HEIGHT,
            }))
            .has_shadow(false)
            .transparent(true)
            .no_activate(true)
            .corner_radius(0.0)
            .with_window(|w| w.decorations(false).transparent(true))
            .collection_behavior(
                CollectionBehavior::new()
                    .can_join_all_spaces()
                    .full_screen_auxiliary(),
            )
            .build()
        {
            Ok(panel) => {
                let _ = panel.hide();
            }
            Err(e) => {
                log::error!("Failed to create recording overlay panel: {}", e);
            }
        }
    }
}

fn show_overlay_state(app_handle: &AppHandle, state: &str) {
    // Check if overlay should be shown based on position setting
    let settings = settings::get_settings(app_handle);
    if settings.overlay_position == OverlayPosition::None {
        return;
    }

    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        let cur_size = overlay_window.outer_size().ok();
        let was_visible = overlay_window.is_visible().unwrap_or(false);
        log::debug!(
            "[overlay] show_overlay_state('{state}') cur_size={cur_size:?}, was_visible={was_visible}"
        );
        // On non-Linux platforms, reset to pill size before showing so the
        // previous streaming session's enlarged window doesn't flash.
        #[cfg(not(target_os = "linux"))]
        {
            if was_visible {
                let _ = overlay_window.hide();
            }
            let _ = overlay_window.set_size(tauri::Size::Logical(tauri::LogicalSize {
                width: OVERLAY_WIDTH,
                height: OVERLAY_HEIGHT,
            }));
        }
    }

    // On Linux the window stays at stream size (CSS handles pill/stream); position
    // for the larger size so the centered pill sits in the right spot.
    #[cfg(target_os = "linux")]
    {
        if let Some((x, y)) = calculate_overlay_position_sized(
            app_handle,
            STREAM_OVERLAY_WIDTH,
            STREAM_OVERLAY_HEIGHT,
        ) {
            if let Some(w) = app_handle.get_webview_window("recording_overlay") {
                let _ =
                    w.set_position(tauri::Position::Logical(tauri::LogicalPosition { x, y }));
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    update_overlay_position(app_handle);

    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        log::debug!("[overlay] showing window, state='{state}'");
        let _ = overlay_window.show();

        // On Windows, aggressively re-assert "topmost" in the native Z-order after showing
        #[cfg(target_os = "windows")]
        force_overlay_topmost(&overlay_window);

        let _ = overlay_window.emit("show-overlay", state);
        // Tell the overlay which accelerator the streaming model is on, so it can
        // show a GPU/CPU badge (CPU during the post-resume cooldown).
        let _ = overlay_window.emit("streaming-accel", streaming_accel_label(app_handle));
    }
}

/// "gpu" or "cpu" — which accelerator the streaming model is currently using.
/// CPU during the post-resume cooldown (and always on non-Windows); GPU
/// (DirectML) otherwise on Windows.
fn streaming_accel_label(app_handle: &AppHandle) -> &'static str {
    // In the post-resume cooldown the model runs on CPU (and is being reloaded as
    // such), so report CPU even before that reload finishes.
    if crate::managers::streaming::in_resume_cooldown() {
        return "cpu";
    }
    let on_cpu = app_handle
        .try_state::<std::sync::Arc<crate::managers::transcription::TranscriptionManager>>()
        .map(|tm| tm.loaded_on_cpu())
        .unwrap_or(false);
    if on_cpu {
        return "cpu";
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        "gpu"
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        "cpu"
    }
}

/// Shows the recording overlay window with fade-in animation
pub fn show_recording_overlay(app_handle: &AppHandle) {
    show_overlay_state(app_handle, "recording");
}

/// Shows the transcribing overlay window
pub fn show_transcribing_overlay(app_handle: &AppHandle) {
    show_overlay_state(app_handle, "transcribing");
}

/// Shows the processing overlay window
pub fn show_processing_overlay(app_handle: &AppHandle) {
    show_overlay_state(app_handle, "processing");
}

/// Updates the overlay window position based on current settings
pub fn update_overlay_position(app_handle: &AppHandle) {
    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        #[cfg(target_os = "linux")]
        {
            update_gtk_layer_shell_anchors(&overlay_window);
        }

        if let Some((x, y)) = calculate_overlay_position(app_handle) {
            let _ = overlay_window
                .set_position(tauri::Position::Logical(tauri::LogicalPosition { x, y }));
        }
    }
}

/// Hides the recording overlay window with fade-out animation
pub fn hide_recording_overlay(app_handle: &AppHandle) {
    // Always hide the overlay regardless of settings - if setting was changed while recording,
    // we still want to hide it properly
    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        let cur_size = overlay_window.outer_size().ok();
        log::debug!("[overlay] hide_recording_overlay, cur_size={cur_size:?}");
        // Emit event to trigger fade-out animation
        let _ = overlay_window.emit("hide-overlay", ());
        // Hide the window after a short delay to allow animation to complete.
        let window_clone = overlay_window.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            log::debug!("[overlay] delayed hide");
            let _ = window_clone.hide();
            // On non-Linux, reset to pill size so the next show starts clean.
            // On Linux the window stays at stream size (CSS handles pill/stream).
            #[cfg(not(target_os = "linux"))]
            {
                let _ = window_clone.set_size(tauri::Size::Logical(tauri::LogicalSize {
                    width: OVERLAY_WIDTH,
                    height: OVERLAY_HEIGHT,
                }));
            }
        });
    }
}

pub fn emit_levels(app_handle: &AppHandle, levels: &Vec<f32>) {
    // emit levels to main app
    let _ = app_handle.emit("mic-level", levels);

    // also emit to the recording overlay if it's open
    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        let _ = overlay_window.emit("mic-level", levels);
    }
}
