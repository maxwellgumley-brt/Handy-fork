//! Windows power/session watcher.
//!
//! Windows silently drops low-level keyboard hooks (`WH_KEYBOARD_LL`, which the
//! handy-keys backend uses) across suspend/resume and around the lock screen /
//! secure desktop. When that happens the global shortcut goes dead until the app
//! is restarted.
//!
//! A poll-based wall-clock watchdog (see `lib.rs`) is unreliable for this: under
//! Modern Standby (S0 low-power idle) there's no wall-clock discontinuity to
//! detect, and even when there is, the poll is up to its interval late. Instead
//! we create a hidden top-level window and ask Windows to notify us the *instant*
//! the system resumes (`WM_POWERBROADCAST`) or the session unlocks
//! (`WM_WTSSESSION_CHANGE`), then re-arm the shortcut hook immediately — which is
//! exactly when the OS drops it.

use tauri::AppHandle;

/// Start the power/session watcher on its own thread. No-op off Windows.
#[cfg(target_os = "windows")]
pub fn start(app: AppHandle) {
    std::thread::spawn(move || unsafe { run(app) });
}

#[cfg(not(target_os = "windows"))]
pub fn start(_app: AppHandle) {}

#[cfg(target_os = "windows")]
unsafe fn run(app: AppHandle) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, HINSTANCE};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Power::RegisterSuspendResumeNotification;
    use windows::Win32::System::RemoteDesktop::{
        WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetMessageW, RegisterClassW, SetWindowLongPtrW,
        TranslateMessage, DEVICE_NOTIFY_WINDOW_HANDLE, GWLP_USERDATA, MSG, WINDOW_EX_STYLE,
        WINDOW_STYLE, WNDCLASSW,
    };

    let hinstance: HINSTANCE = match GetModuleHandleW(PCWSTR::null()) {
        Ok(h) => h.into(),
        Err(e) => {
            log::error!("power_watch: GetModuleHandleW failed: {e}");
            return;
        }
    };

    let class_name = w!("HandyPowerWatch");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: hinstance,
        lpszClassName: class_name,
        ..Default::default()
    };
    if RegisterClassW(&wc) == 0 {
        log::error!("power_watch: RegisterClassW failed");
        return;
    }

    // A normal (never-shown) top-level window — message-only (HWND_MESSAGE)
    // windows don't reliably receive WM_POWERBROADCAST / WM_WTSSESSION_CHANGE.
    let hwnd = match CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class_name,
        w!("Handy Power Watch"),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        None,
        None,
        Some(hinstance),
        None,
    ) {
        Ok(h) => h,
        Err(e) => {
            log::error!("power_watch: CreateWindowExW failed: {e}");
            return;
        }
    };

    // Stash the AppHandle for the wndproc. Leaked for the life of the process
    // (this window/thread lives until exit), so no cleanup is needed.
    let boxed = Box::into_raw(Box::new(app));
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, boxed as isize);

    if let Err(e) = RegisterSuspendResumeNotification(HANDLE(hwnd.0), DEVICE_NOTIFY_WINDOW_HANDLE) {
        log::warn!("power_watch: RegisterSuspendResumeNotification failed: {e}");
    }
    if let Err(e) = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) {
        log::warn!("power_watch: WTSRegisterSessionNotification failed: {e}");
    }

    log::info!("power_watch: listening for resume/unlock to re-arm shortcuts");

    // Pump messages; the notifications above are delivered as window messages.
    // GetMessageW returns >0 normally, 0 on WM_QUIT, -1 on error.
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn wndproc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, WM_POWERBROADCAST,
        WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK,
    };

    match msg {
        WM_POWERBROADCAST => {
            let event = wparam.0 as u32;
            if event == PBT_APMRESUMEAUTOMATIC || event == PBT_APMRESUMESUSPEND {
                // Real sleep/wake: re-arm shortcuts AND reload the model — its GPU
                // context may have been invalidated while suspended.
                on_wake(hwnd, "power resume", true);
            }
            LRESULT(1) // TRUE — grant/ack the broadcast
        }
        WM_WTSSESSION_CHANGE => {
            if wparam.0 as u32 == WTS_SESSION_UNLOCK {
                // Lock/unlock without sleep: the GPU is fine, so only re-arm the
                // shortcut hook (a 2.4 GB model reload on every unlock would be
                // wasteful, and lock/unlock is frequent).
                on_wake(hwnd, "session unlock", false);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(target_os = "windows")]
unsafe fn on_wake(hwnd: windows::Win32::Foundation::HWND, reason: &str, reload_model: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GWLP_USERDATA};

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const AppHandle;
    if ptr.is_null() {
        return;
    }
    let app = &*ptr;
    log::info!("power_watch: {reason} detected; re-arming global shortcuts");
    crate::shortcut::rearm_shortcuts(app);
    if reload_model {
        // Flag the model for reload on the next recording — do NOT reload now,
        // while the GPU is still unstable right after wake (rebuilding on it can
        // hang the GPU). The deferred reload happens in actions.rs at first use.
        crate::note_system_resume(app);
    }
}
