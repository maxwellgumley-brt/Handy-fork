// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use clap::Parser;
use handy_app_lib::CliArgs;

fn main() {
    let cli_args = CliArgs::parse();

    // GPU readiness probe: run a trivial DirectML inference and exit with the
    // result. Must happen before any Tauri / single-instance setup so it runs
    // standalone instead of forwarding to a running instance.
    if cli_args.gpu_probe {
        handy_app_lib::run_gpu_probe();
    }

    #[cfg(target_os = "linux")]
    {
        // Multiple threads (enigo, WebKit, overlay) access the X display
        // connection. Without XInitThreads the XCB layer aborts with
        // "Unknown sequence number while processing queue".
        extern "C" {
            fn XInitThreads() -> std::ffi::c_int;
        }
        unsafe {
            XInitThreads();
        }

        // DMABUF renderer causes crashes on various GPU/display server configurations
        // See: https://github.com/tauri-apps/tauri/issues/9394
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    handy_app_lib::run(cli_args)
}
