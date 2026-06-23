//! Tauri global-shortcut implementation
//!
//! This module provides shortcut functionality using Tauri's built-in
//! global-shortcut plugin.

use log::{error, warn};
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

#[cfg(not(target_os = "linux"))]
use crate::settings::get_settings;
use crate::settings::{self, ShortcutBinding};

use super::handler::handle_shortcut_event;

/// Initialize shortcuts using Tauri's global-shortcut plugin
pub fn init_shortcuts(app: &AppHandle) {
    let default_bindings = settings::get_default_settings().bindings;
    let user_settings = settings::load_or_create_app_settings(app);

    // Register all default shortcuts, applying user customizations
    for (id, default_binding) in default_bindings {
        if super::is_dynamic_binding(&id) {
            continue; // cancel/finish are registered dynamically while recording
        }
        // Skip post-processing shortcut when the feature is disabled
        if id == "transcribe_with_post_process" && !user_settings.post_process_enabled {
            continue;
        }
        let binding = user_settings
            .bindings
            .get(&id)
            .cloned()
            .unwrap_or(default_binding);

        // Skip unbound slots (e.g. the Toggle / Auto-stop modes are empty by default).
        if binding.current_binding.trim().is_empty() {
            continue;
        }

        if let Err(e) = register_shortcut(app, binding) {
            error!("Failed to register shortcut {} during init: {}", id, e);
        }
    }
}

/// Validate a shortcut string for the Tauri global-shortcut implementation.
/// Tauri requires at least one non-modifier key and doesn't support the fn key.
pub fn validate_shortcut(raw: &str) -> Result<(), String> {
    if raw.trim().is_empty() {
        return Err("Shortcut cannot be empty".into());
    }

    let modifiers = [
        "ctrl", "control", "shift", "alt", "option", "meta", "command", "cmd", "super", "win",
        "windows",
    ];

    // Check for fn key which Tauri doesn't support
    let parts: Vec<String> = raw.split('+').map(|p| p.trim().to_lowercase()).collect();
    for part in &parts {
        if part == "fn" || part == "function" {
            return Err("The 'fn' key is not supported by Tauri global shortcuts".into());
        }
    }

    // Check for at least one non-modifier key
    let has_non_modifier = parts.iter().any(|part| !modifiers.contains(&part.as_str()));

    if has_non_modifier {
        Ok(())
    } else {
        Err("Tauri shortcuts must include a main key (letter, number, F-key, etc.) in addition to modifiers".into())
    }
}

/// Normalize key names from handy-keys format to global-hotkey format.
/// The handy-keys crate uses names like "keypadenter" while Tauri's
/// global-hotkey backend expects "NumpadEnter".
fn normalize_key_for_tauri(raw: &str) -> String {
    let parts: Vec<&str> = raw.split('+').map(|p| p.trim()).collect();
    parts
        .into_iter()
        .map(|p| {
            match p.to_lowercase().as_str() {
                "keypadenter" => "NumpadEnter",
                "keypad0" | "kp0" => "Numpad0",
                "keypad1" | "kp1" => "Numpad1",
                "keypad2" | "kp2" => "Numpad2",
                "keypad3" | "kp3" => "Numpad3",
                "keypad4" | "kp4" => "Numpad4",
                "keypad5" | "kp5" => "Numpad5",
                "keypad6" | "kp6" => "Numpad6",
                "keypad7" | "kp7" => "Numpad7",
                "keypad8" | "kp8" => "Numpad8",
                "keypad9" | "kp9" => "Numpad9",
                "keypadadd" | "kpadd" => "NumpadAdd",
                "keypadsubtract" | "kpsubtract" => "NumpadSubtract",
                "keypadmultiply" | "kpmultiply" => "NumpadMultiply",
                "keypaddivide" | "kpdivide" => "NumpadDivide",
                "keypaddecimal" | "kpdecimal" => "NumpadDecimal",
                _ => p, // pass through unchanged
            }
            .to_string()
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Register a shortcut using Tauri's global-shortcut plugin
pub fn register_shortcut(app: &AppHandle, mut binding: ShortcutBinding) -> Result<(), String> {
    // Normalize key names from handy-keys format to global-hotkey format
    binding.current_binding = normalize_key_for_tauri(&binding.current_binding);

    // Validate for Tauri requirements
    if let Err(e) = validate_shortcut(&binding.current_binding) {
        warn!(
            "register_tauri_shortcut validation error for binding '{}': {}",
            binding.current_binding, e
        );
        return Err(e);
    }

    // Parse shortcut and return error if it fails
    let shortcut = match binding.current_binding.parse::<Shortcut>() {
        Ok(s) => s,
        Err(e) => {
            let error_msg = format!(
                "Failed to parse shortcut '{}': {}",
                binding.current_binding, e
            );
            error!("register_tauri_shortcut parse error: {}", error_msg);
            return Err(error_msg);
        }
    };

    // Prevent duplicate registrations that would silently shadow one another
    if app.global_shortcut().is_registered(shortcut) {
        let error_msg = format!("Shortcut '{}' is already in use", binding.current_binding);
        warn!("register_tauri_shortcut duplicate error: {}", error_msg);
        return Err(error_msg);
    }

    // Clone binding.id for use in the closure
    let binding_id_for_closure = binding.id.clone();

    app.global_shortcut()
        .on_shortcut(shortcut, move |app_handle, scut, event| {
            if scut == &shortcut {
                let shortcut_string = scut.into_string();
                let is_pressed = event.state == ShortcutState::Pressed;
                handle_shortcut_event(
                    app_handle,
                    &binding_id_for_closure,
                    &shortcut_string,
                    is_pressed,
                );
            }
        })
        .map_err(|e| {
            let error_msg = format!(
                "Couldn't register shortcut '{}': {}",
                binding.current_binding, e
            );
            error!("register_tauri_shortcut registration error: {}", error_msg);
            error_msg
        })?;

    Ok(())
}

/// Unregister a shortcut from Tauri's global-shortcut plugin
pub fn unregister_shortcut(app: &AppHandle, binding: ShortcutBinding) -> Result<(), String> {
    let normalized = normalize_key_for_tauri(&binding.current_binding);
    let shortcut = match normalized.parse::<Shortcut>() {
        Ok(s) => s,
        Err(e) => {
            let error_msg = format!(
                "Failed to parse shortcut '{}' for unregistration: {}",
                binding.current_binding, e
            );
            error!("unregister_tauri_shortcut parse error: {}", error_msg);
            return Err(error_msg);
        }
    };

    app.global_shortcut().unregister(shortcut).map_err(|e| {
        let error_msg = format!(
            "Failed to unregister shortcut '{}': {}",
            binding.current_binding, e
        );
        error!("unregister_tauri_shortcut error: {}", error_msg);
        error_msg
    })?;

    Ok(())
}

/// Register the cancel shortcut (called when recording starts)
pub fn register_cancel_shortcut(app: &AppHandle) {
    // On Linux, cancel is registered at startup (not dynamically) to avoid
    // deadlocking the global-shortcut plugin when (un)registering from a callback.
    #[cfg(target_os = "linux")]
    { let _ = app; }
    #[cfg(not(target_os = "linux"))]
    {
        let app_clone = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(cancel_binding) = get_settings(&app_clone).bindings.get("cancel").cloned() {
                if let Err(e) = register_shortcut(&app_clone, cancel_binding) {
                    error!("Failed to register cancel shortcut: {}", e);
                }
            }
        });
    }
}

/// Unregister the cancel shortcut (called when recording stops)
pub fn unregister_cancel_shortcut(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    { let _ = app; }
    #[cfg(not(target_os = "linux"))]
    {
        let app_clone = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(cancel_binding) = get_settings(&app_clone).bindings.get("cancel").cloned() {
                // We ignore errors here as it might already be unregistered
                let _ = unregister_shortcut(&app_clone, cancel_binding);
            }
        });
    }
}

/// Register the finish shortcut (called when recording starts)
pub fn register_finish_shortcut(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    { let _ = app; }
    #[cfg(not(target_os = "linux"))]
    {
        let app_clone = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(b) = get_settings(&app_clone).bindings.get("finish").cloned() {
                if b.current_binding.trim().is_empty() {
                    return;
                }
                if let Err(e) = register_shortcut(&app_clone, b) {
                    error!("Failed to register finish shortcut: {}", e);
                }
            }
        });
    }
}

/// Unregister the finish shortcut (called when processing finishes/cancels)
pub fn unregister_finish_shortcut(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    { let _ = app; }
    #[cfg(not(target_os = "linux"))]
    {
        let app_clone = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(b) = get_settings(&app_clone).bindings.get("finish").cloned() {
                let _ = unregister_shortcut(&app_clone, b);
            }
        });
    }
}
