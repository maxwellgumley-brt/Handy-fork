use clap::Parser;

#[derive(Parser, Debug, Clone, Default)]
#[command(name = "handy", about = "Handy - Speech to Text")]
pub struct CliArgs {
    /// Start with the main window hidden
    #[arg(long)]
    pub start_hidden: bool,

    /// Disable the system tray icon
    #[arg(long)]
    pub no_tray: bool,

    /// Toggle transcription on/off (sent to running instance)
    #[arg(long)]
    pub toggle_transcription: bool,

    /// Toggle transcription with post-processing on/off (sent to running instance)
    #[arg(long)]
    pub toggle_post_process: bool,

    /// Cancel the current operation (sent to running instance)
    #[arg(long)]
    pub cancel: bool,

    /// End the current recording now and transcribe, instead of waiting for
    /// silence; if a transcription is already being processed, also submit it
    /// (sent to running instance). Equivalent to the Finish/send key, which
    /// cannot be registered globally under Wayland.
    #[arg(long)]
    pub finish: bool,

    /// Enable debug mode with verbose logging
    #[arg(long)]
    pub debug: bool,

    /// Internal: run a one-shot GPU readiness probe (DirectML inference) and exit
    /// 0 if it succeeds. Used by the parent process to detect when the GPU has
    /// recovered after sleep. Not for normal use.
    #[arg(long, hide = true)]
    pub gpu_probe: bool,
}
