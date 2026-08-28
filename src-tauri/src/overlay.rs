use crate::input;
use crate::settings;
use crate::settings::OverlayPosition;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize};

/// Bumped on every show/hide of the recording overlay so a delayed hide
/// scheduled by an older call can detect it's been superseded (e.g. a new
/// recording started before the previous session's fade-out finished) and
/// skip hiding the window out from under the new, currently-active session.
static OVERLAY_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Set when the overlay is rendered as a monitor-sized transparent canvas.
///
/// Wayland has no client-side window positioning — `xdg_toplevel` has no
/// equivalent of `set_position`, so those calls are silently ignored and the
/// compositor parks the overlay wherever it likes (top-left on Mutter).
/// Layer-shell solves this with anchors, but GNOME doesn't implement it. The
/// remaining option is to make the surface cover the whole monitor and place
/// the pill within it using CSS: the surface is transparent and its input
/// region is empty, so it stays invisible and clicks pass through.
#[cfg(target_os = "linux")]
static OVERLAY_CANVAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "linux")]
fn overlay_canvas() -> bool {
    OVERLAY_CANVAS.load(Ordering::SeqCst)
}

/// Whether gtk-layer-shell can actually be used for the overlay. Checked before
/// the window exists (unlike `init_gtk_layer_shell`) so the initial window size
/// can be chosen correctly.
#[cfg(target_os = "linux")]
fn layer_shell_available() -> bool {
    !env_flag_enabled("HANDY_NO_GTK_LAYER_SHELL") && gtk_layer_shell::is_supported()
}

/// Logical size of the monitor the overlay should cover in canvas mode.
#[cfg(target_os = "linux")]
fn canvas_size(app_handle: &AppHandle) -> Option<(f64, f64)> {
    let monitor = get_target_monitor(app_handle)?;
    let scale = monitor.scale_factor();
    Some((
        monitor.size().width as f64 / scale,
        monitor.size().height as f64 / scale,
    ))
}

#[cfg(not(target_os = "macos"))]
use log::debug;

#[cfg(not(target_os = "macos"))]
use tauri::WebviewWindowBuilder;

#[cfg(target_os = "macos")]
use tauri::WebviewUrl;

#[cfg(target_os = "macos")]
use tauri_nspanel::{tauri_panel, CollectionBehavior, PanelBuilder, PanelLevel};

#[cfg(target_os = "linux")]
use gtk::prelude::{GtkWindowExt, WidgetExt};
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

    // Decide canvas mode before building: on Wayland without layer-shell the
    // window cannot be positioned, so it has to be created at monitor size and
    // rely on CSS for placement. HANDY_NO_OVERLAY_CANVAS is an escape hatch in
    // case a compositor mishandles a monitor-sized click-through surface.
    #[cfg(target_os = "linux")]
    let canvas = crate::utils::is_wayland()
        && !layer_shell_available()
        && !env_flag_enabled("HANDY_NO_OVERLAY_CANVAS");
    #[cfg(target_os = "linux")]
    let canvas_dims = if canvas {
        canvas_size(app_handle)
    } else {
        None
    };
    #[cfg(target_os = "linux")]
    let (init_width, init_height) = match canvas_dims {
        Some((w, h)) => {
            debug!("Overlay canvas mode: sizing surface to monitor ({w}x{h} logical)");
            (w, h)
        }
        None => {
            if canvas {
                // Monitor enumeration is unreliable on Wayland this early in
                // startup; show_overlay_state() retries before each show.
                debug!(
                    "Overlay canvas mode: monitor size unavailable at startup, \
                     deferring sizing to first show"
                );
            }
            (STREAM_OVERLAY_WIDTH, STREAM_OVERLAY_HEIGHT)
        }
    };
    #[cfg(not(target_os = "linux"))]
    let (init_width, init_height) = (OVERLAY_WIDTH, OVERLAY_HEIGHT);

    // Position starts unset — update_overlay_position() sets the correct
    // LogicalPosition before the overlay is shown.
    let mut builder = WebviewWindowBuilder::new(
        app_handle,
        "recording_overlay",
        tauri::WebviewUrl::App("src/overlay/index.html".into()),
    )
    .title("Recording")
    .resizable(false)
    .inner_size(init_width, init_height)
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
                let layer_shell = init_gtk_layer_shell(&window);
                if layer_shell {
                    debug!("GTK layer shell initialized for overlay window");
                } else {
                    debug!("GTK layer shell not available, falling back to regular window");
                }

                // Without layer shell a Wayland overlay is an ordinary xdg
                // toplevel, which cannot be positioned — so it is sized to the
                // whole monitor and the pill is placed with CSS instead.
                if !layer_shell && crate::utils::is_wayland() {
                    OVERLAY_CANVAS.store(canvas, Ordering::SeqCst);
                    // Empty input region: the surface covers a large transparent
                    // area (the entire monitor in canvas mode), so without this
                    // it would swallow every click inside it.
                    //
                    // set_ignore_cursor_events() reaches into the GdkWindow, which
                    // only exists once the widget is realized, and tao unwraps it
                    // unconditionally. show() does not guarantee synchronous
                    // realization on every Wayland compositor (observed panic on
                    // GNOME/Mutter without layer-shell), so defer the call to the
                    // "realize" signal, which only fires once the GdkWindow exists.
                    if let Ok(gtk_window) = window.gtk_window() {
                        let window_clone = window.clone();
                        gtk_window.connect_realize(move |_| {
                            let _ = window_clone.set_ignore_cursor_events(true);
                        });
                    }
                }

                // On X11 (no layer shell), the window has no protocol-level
                // guarantee against stealing input focus when shown, unlike the
                // layer-shell path which sets KeyboardMode::None above. Setting
                // accept_focus(false) sets the WM_HINTS "input" flag to false,
                // which tells X11 window managers to never give this window
                // keyboard focus. Without this, the overlay could intermittently
                // grab focus and swallow the paste keystroke meant for the
                // previously focused application.
                //
                // NOTE: gdk_window_set_override_redirect(true) was also tried
                // here as a more protocol-level fix (WM can't ignore it like a
                // hint), but it broke overlay visibility entirely — the window's
                // ARGB transparency/compositing apparently isn't handled the same
                // way for override-redirect windows on this compositor. Reverted.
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

    // Cancel any pending delayed hide from a previous session — otherwise it
    // can fire after this show and hide the new, currently-active overlay.
    OVERLAY_GENERATION.fetch_add(1, Ordering::SeqCst);

    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        let cur_size = overlay_window.outer_size().ok();
        let was_visible = overlay_window.is_visible().unwrap_or(false);
        log::debug!(
            "[overlay] show_overlay_state('{state}') cur_size={cur_size:?}, was_visible={was_visible}"
        );
        // Reset to pill size before showing so the previous streaming
        // session's enlarged window doesn't flash.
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
        // On Linux the window stays at stream size (CSS handles pill/stream),
        // but if it's still mapped from a rapid previous session, re-showing
        // it is a no-op at the X11/Wayland level and WebKit never gets the
        // unmap/remap signal that forces a full repaint — leaving stale content
        // from the last session visible until something else forces a redraw
        // (e.g. the first partial transcript arriving). Force a real hide/show
        // cycle when a *new* recording starts (but not for the
        // transcribing/processing sub-transitions within the same session,
        // which should stay seamless) so every fresh session starts from a
        // clean paint.
        //
        // This also applies in canvas mode: the window is normally only mapped
        // while the overlay is on screen, but the previous session's delayed
        // hide (see `hide_recording_overlay`) runs 300ms after the fade-out is
        // triggered, so a new recording started quickly after the last one
        // finishes can still find the window mapped with the old session's
        // content painted.
        //
        // hide() only *queues* the unmap on the GTK main loop; it doesn't put
        // it on the wire. Without an explicit flush, the queued unmap and the
        // re-show a few lines below can be coalesced by the compositor into a
        // no-op, so the window never actually disappears — defeating the
        // whole point of this hide/show cycle and leaving the previous
        // session's frame visible (cross-faded with the new one via the CSS
        // fade-in) instead of a clean repaint. Run the hide + flush on the
        // main thread (required to touch GDK) and give the compositor a brief
        // moment to actually process it before continuing.
        #[cfg(target_os = "linux")]
        {
            if was_visible && state == "recording" {
                let window_clone = overlay_window.clone();
                let _ = overlay_window.run_on_main_thread(move || {
                    let _ = window_clone.hide();
                    if let Some(display) = gtk::gdk::Display::default() {
                        display.flush();
                    }
                });
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }

    // On Linux the window stays at stream size (CSS handles pill/stream); position
    // for the larger size so the centered pill sits in the right spot.
    #[cfg(target_os = "linux")]
    let mut canvas_active = false;
    #[cfg(target_os = "linux")]
    {
        if let Some(w) = app_handle.get_webview_window("recording_overlay") {
            if overlay_canvas() {
                // The surface spans the monitor and CSS places the pill, so
                // there is nothing to position. The monitor (or its scale) can
                // change between sessions though, so keep the surface matched
                // to whichever monitor the overlay should appear on.
                match canvas_size(app_handle) {
                    Some((width, height)) => {
                        log::debug!("[overlay] canvas mode: sizing to {width}x{height} logical");
                        let _ =
                            w.set_size(tauri::Size::Logical(tauri::LogicalSize { width, height }));
                        canvas_active = true;
                    }
                    None => {
                        // Without a monitor size the surface can't cover the
                        // screen, and the window can't be positioned either, so
                        // the compositor's placement is all we get.
                        log::warn!(
                            "[overlay] canvas mode: no monitor size available, \
                             overlay will appear wherever the compositor puts it"
                        );
                    }
                }
            } else if let Some((x, y)) = calculate_overlay_position_sized(
                app_handle,
                STREAM_OVERLAY_WIDTH,
                STREAM_OVERLAY_HEIGHT,
            ) {
                let _ = w.set_position(tauri::Position::Logical(tauri::LogicalPosition { x, y }));
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    update_overlay_position(app_handle);

    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        // Emit state-resetting events *before* mapping the window. The webview
        // keeps running its JS even while the native window is hidden, so
        // sending "show-overlay" (which clears the frontend's stale `partial`
        // transcript and switches to the new state) before show() lets React
        // repaint to the fresh state first — otherwise show() maps the window
        // with whatever the frontend last rendered (the previous session's
        // final frame) still on screen, and the reset only becomes visible a
        // frame or two later once the event round-trips through the webview.
        //
        // Tell the page how to place itself. In canvas mode the surface covers
        // the whole monitor, so anchoring the pill is CSS's job — the window
        // cannot be positioned on Wayland.
        #[cfg(target_os = "linux")]
        {
            let _ = overlay_window.emit(
                "overlay-layout",
                serde_json::json!({
                    "canvas": canvas_active,
                    "anchor": match settings.overlay_position {
                        OverlayPosition::Top => "top",
                        _ => "bottom",
                    },
                }),
            );
        }

        log::debug!("[overlay] emitting show-overlay before show(), state='{state}'");
        let _ = overlay_window.emit("show-overlay", state);

        log::debug!("[overlay] showing window, state='{state}'");
        let _ = overlay_window.show();

        // On Windows, aggressively re-assert "topmost" in the native Z-order after showing
        #[cfg(target_os = "windows")]
        force_overlay_topmost(&overlay_window);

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

/// Starts the overlay's fade-out without unmapping it.
///
/// The compositor plays a close animation when a window unmaps, and it animates
/// whatever the surface last painted. Unmapping while the pill is still opaque
/// therefore makes it visibly fly off the screen. Fading the content out first
/// means that animation runs on an already-transparent surface, so nothing is
/// seen. The caller must return to the main loop afterwards, or the webview
/// never gets to paint the fade.
///
/// Must be called on the main thread (it touches GTK).
#[cfg(target_os = "linux")]
pub fn begin_overlay_fade_out(app_handle: &AppHandle) {
    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        let _ = overlay_window.emit("hide-overlay", ());
    }
}

/// Unmaps the overlay immediately, skipping the fade-out.
///
/// Required before pasting on Wayland. Without layer-shell the overlay is an
/// ordinary xdg toplevel, and the compositor hands a toplevel keyboard focus
/// when it maps — there is no protocol way to refuse it (`accept_focus` and
/// `focus_on_map` are X11-only hints). So while the overlay is on screen it
/// holds focus, and the paste keystroke would be delivered to the overlay
/// instead of the text field the user was typing in. Unmapping it returns
/// focus to the previously focused window.
///
/// Must be called on the main thread (it touches GTK).
#[cfg(target_os = "linux")]
pub fn hide_overlay_before_paste(app_handle: &AppHandle) {
    let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") else {
        return;
    };
    if !overlay_window.is_visible().unwrap_or(false) {
        return;
    }

    log::debug!("[overlay] unmapping before paste so focus returns to the target window");
    // Supersede any in-flight delayed hide so it can't unmap a later session.
    OVERLAY_GENERATION.fetch_add(1, Ordering::SeqCst);
    let _ = overlay_window.emit("hide-overlay", ());
    let _ = overlay_window.hide();

    // hide() only queues the unmap; the caller then waits for the compositor to
    // move focus, which it can't do until the request is actually on the wire.
    // The GTK main loop would normally flush it, but the caller is blocking that
    // loop, so flush explicitly here.
    if let Some(display) = gtk::gdk::Display::default() {
        display.flush();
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
        // Capture the generation so this delayed hide can detect if a newer
        // show/hide call has superseded it (e.g. a new recording started
        // before this fade-out finished) and skip hiding the now-active window.
        let my_generation = OVERLAY_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        let window_clone = overlay_window.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if OVERLAY_GENERATION.load(Ordering::SeqCst) != my_generation {
                log::debug!("[overlay] delayed hide skipped (superseded by newer show/hide)");
                return;
            }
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
