use crate::actions::ACTION_MAP;
use crate::managers::audio::AudioRecordingManager;
use crate::settings::{get_settings, RecordingMode};
use log::{debug, error, warn};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

const DEBOUNCE: Duration = Duration::from_millis(30);
/// Push-to-talk press shorter than this is treated as a "tap" → hands-free
/// auto-finish (record until silence). Longer is classic hold-to-talk.
const QUICK_TAP_MAX: Duration = Duration::from_secs(1);

/// Commands processed sequentially by the coordinator thread.
enum Command {
    Input {
        binding_id: String,
        hotkey_string: String,
        is_pressed: bool,
        mode: RecordingMode,
    },
    /// Posted by the recorder's VAD worker when a gap of silence elapses in
    /// AutoStop mode. Honored only if still recording the same binding.
    AutoStop {
        binding_id: String,
    },
    /// Posted by an external trigger that has no key-release to observe: the
    /// `--toggle-transcription` CLI flag, SIGUSR1/SIGUSR2, or a desktop-level
    /// keybinding that shells out to the CLI. Starts hands-free recording
    /// (silence auto-finish armed, as if the user had quick-tapped
    /// push-to-talk); a second trigger stops early.
    ExternalToggle {
        binding_id: String,
        source: String,
    },
    /// Posted by the Finish key (default Enter). While recording: end now and
    /// transcribe. While processing (a double-tap): also auto-submit afterwards.
    Finish,
    Cancel {
        recording_was_active: bool,
    },
    ProcessingFinished,
}

/// Pipeline lifecycle, owned exclusively by the coordinator thread.
enum Stage {
    Idle,
    Recording(String), // binding_id
    Processing,
}

/// Serialises all transcription lifecycle events through a single thread
/// to eliminate race conditions between keyboard shortcuts, signals, and
/// the async transcribe-paste pipeline.
pub struct TranscriptionCoordinator {
    tx: Sender<Command>,
}

pub fn is_transcribe_binding(id: &str) -> bool {
    // All transcribe slots (push-to-talk, toggle, auto-stop, post-process) share
    // the "transcribe" id prefix and route through the coordinator.
    id.starts_with("transcribe")
}

impl TranscriptionCoordinator {
    pub fn new(app: AppHandle) -> Self {
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut stage = Stage::Idle;
                let mut last_press: Option<Instant> = None;
                // Combined push-to-talk / auto-finish state (PushToTalk mode):
                let mut press_start: Option<Instant> = None; // when the current PTT press began
                let mut auto_finish = false; // true once a quick tap armed silence-stop

                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        Command::Input {
                            binding_id,
                            hotkey_string,
                            is_pressed,
                            mode,
                        } => {
                            // Debounce rapid-fire press events (key repeat / double-tap).
                            // Releases always pass through for push-to-talk.
                            if is_pressed {
                                let now = Instant::now();
                                if last_press.map_or(false, |t| now.duration_since(t) < DEBOUNCE) {
                                    debug!("Debounced press for '{binding_id}'");
                                    continue;
                                }
                                last_press = Some(now);
                            }

                            match mode {
                                // Combined push-to-talk / auto-finish.
                                // - press starts recording
                                // - release after >= QUICK_TAP_MAX: stop (classic PTT)
                                // - release before QUICK_TAP_MAX (a tap): keep recording and
                                //   arm silence auto-finish; a later press stops immediately
                                // AutoStop is a retired alias that behaves the same.
                                RecordingMode::PushToTalk | RecordingMode::AutoStop => {
                                    if is_pressed {
                                        match &stage {
                                            Stage::Idle => {
                                                start(
                                                    &app,
                                                    &mut stage,
                                                    &binding_id,
                                                    &hotkey_string,
                                                );
                                                if matches!(stage, Stage::Recording(_)) {
                                                    press_start = Some(Instant::now());
                                                    auto_finish = false;
                                                }
                                            }
                                            // Press during the auto-finish wait => stop now.
                                            Stage::Recording(id)
                                                if id == &binding_id && auto_finish =>
                                            {
                                                stop(&app, &mut stage, &binding_id, &hotkey_string);
                                                auto_finish = false;
                                                press_start = None;
                                            }
                                            _ => {}
                                        }
                                    } else if matches!(&stage, Stage::Recording(id) if id == &binding_id)
                                        && !auto_finish
                                    {
                                        let held = press_start
                                            .map(|t| t.elapsed())
                                            .unwrap_or(QUICK_TAP_MAX);
                                        if held >= QUICK_TAP_MAX {
                                            // Held: classic push-to-talk, stop on release.
                                            stop(&app, &mut stage, &binding_id, &hotkey_string);
                                            press_start = None;
                                        } else {
                                            // Tap: go hands-free, finish on silence.
                                            enable_auto_finish(&app);
                                            auto_finish = true;
                                            debug!(
                                                "Quick tap on '{binding_id}': auto-finish armed"
                                            );
                                        }
                                    }
                                }
                                RecordingMode::Toggle => {
                                    if is_pressed {
                                        match &stage {
                                            Stage::Idle => {
                                                start(
                                                    &app,
                                                    &mut stage,
                                                    &binding_id,
                                                    &hotkey_string,
                                                );
                                            }
                                            Stage::Recording(id) if id == &binding_id => {
                                                stop(&app, &mut stage, &binding_id, &hotkey_string);
                                            }
                                            _ => {
                                                debug!(
                                                    "Ignoring press for '{binding_id}': pipeline busy"
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        Command::AutoStop { binding_id } => {
                            // Honor only if still recording this binding. Any prior manual
                            // stop/cancel already moved `stage`, so a late or duplicate
                            // signal is a harmless no-op (single-threaded channel makes the
                            // guard + transition atomic w.r.t. other commands).
                            if matches!(&stage, Stage::Recording(id) if id == &binding_id) {
                                debug!("Auto-stop firing for '{binding_id}'");
                                let bid = binding_id.clone();
                                stop(&app, &mut stage, &bid, &bid);
                            } else {
                                debug!("Ignoring stale auto-stop for '{binding_id}'");
                            }
                            auto_finish = false;
                            press_start = None;
                        }
                        Command::ExternalToggle { binding_id, source } => match &stage {
                            Stage::Idle => {
                                start(&app, &mut stage, &binding_id, &source);
                                if matches!(stage, Stage::Recording(_)) {
                                    // No key to release, so treat it exactly like a
                                    // quick tap: record hands-free and finish on
                                    // silence. Without this an external trigger could
                                    // only ever be stopped by a second trigger.
                                    enable_auto_finish(&app);
                                    auto_finish = true;
                                    press_start = None;
                                    debug!("External toggle '{binding_id}': auto-finish armed");
                                }
                            }
                            Stage::Recording(id) if id == &binding_id => {
                                stop(&app, &mut stage, &binding_id, &source);
                                auto_finish = false;
                                press_start = None;
                            }
                            _ => debug!("Ignoring external toggle for '{binding_id}': busy"),
                        },
                        Command::Finish => match &stage {
                            // First press while recording: end now and transcribe.
                            Stage::Recording(id) => {
                                let bid = id.clone();
                                debug!("Finish key: ending recording '{bid}' now");
                                stop(&app, &mut stage, &bid, &bid);
                                auto_finish = false;
                                press_start = None;
                            }
                            // Second press during processing (double-tap): also send.
                            Stage::Processing => {
                                if get_settings(&app).double_tap_enter_to_send {
                                    if let Some(o) = app.try_state::<crate::AutoSubmitOverride>() {
                                        o.0.store(true, std::sync::atomic::Ordering::SeqCst);
                                        debug!("Finish double-tap: will auto-submit after paste");
                                    }
                                }
                            }
                            Stage::Idle => {}
                        },
                        Command::Cancel {
                            recording_was_active,
                        } => {
                            // Don't reset during processing — wait for the pipeline to finish.
                            if !matches!(stage, Stage::Processing)
                                && (recording_was_active || matches!(stage, Stage::Recording(_)))
                            {
                                stage = Stage::Idle;
                            }
                            auto_finish = false;
                            press_start = None;
                            crate::shortcut::unregister_cancel_shortcut(&app);
                            crate::shortcut::unregister_finish_shortcut(&app);
                        }
                        Command::ProcessingFinished => {
                            stage = Stage::Idle;
                            auto_finish = false;
                            press_start = None;
                            crate::shortcut::unregister_finish_shortcut(&app);
                            // If the post-resume GPU probe has cleared the cooldown
                            // but the model is still on CPU, upgrade it to GPU now —
                            // between recordings — so the next one streams on GPU
                            // without a mid-recording reload (no batch-only gap).
                            if !crate::managers::streaming::in_resume_cooldown() {
                                if let Some(tm) = app.try_state::<Arc<
                                    crate::managers::transcription::TranscriptionManager,
                                >>() {
                                    // `is_model_loaded()` guards against re-triggering
                                    // while a previous upgrade reload is still in flight.
                                    if tm.loaded_on_cpu() && tm.is_model_loaded() {
                                        crate::reinitialize_after_resume(&app);
                                    }
                                }
                            }
                        }
                    }
                }
                debug!("Transcription coordinator exited");
            }));
            if let Err(e) = result {
                error!("Transcription coordinator panicked: {e:?}");
            }
        });

        Self { tx }
    }

    /// Send a keyboard input event for a transcribe binding. Triggers that have
    /// no key-release to report (CLI flags, signals) should use
    /// `send_external_toggle` instead.
    pub fn send_input(
        &self,
        binding_id: &str,
        hotkey_string: &str,
        is_pressed: bool,
        mode: RecordingMode,
    ) {
        if self
            .tx
            .send(Command::Input {
                binding_id: binding_id.to_string(),
                hotkey_string: hotkey_string.to_string(),
                is_pressed,
                mode,
            })
            .is_err()
        {
            warn!("Transcription coordinator channel closed");
        }
    }

    /// Toggle recording from an external trigger that has no key-release to
    /// observe (CLI flag, signal, desktop keybinding). Starting this way arms
    /// silence auto-finish; triggering again stops early.
    pub fn send_external_toggle(&self, binding_id: &str, source: &str) {
        if self
            .tx
            .send(Command::ExternalToggle {
                binding_id: binding_id.to_string(),
                source: source.to_string(),
            })
            .is_err()
        {
            warn!("Transcription coordinator channel closed");
        }
    }

    /// Request that the currently-recording AutoStop binding stop now (posted by
    /// the recorder's silence detector). No-op unless still recording `binding_id`.
    pub fn notify_auto_stop(&self, binding_id: &str) {
        if self
            .tx
            .send(Command::AutoStop {
                binding_id: binding_id.to_string(),
            })
            .is_err()
        {
            warn!("Transcription coordinator channel closed");
        }
    }

    /// Request that the current recording finish now (Finish key pressed), or —
    /// if already processing — that this transcription also auto-submit.
    pub fn notify_finish(&self) {
        if self.tx.send(Command::Finish).is_err() {
            warn!("Transcription coordinator channel closed");
        }
    }

    pub fn notify_cancel(&self, recording_was_active: bool) {
        if self
            .tx
            .send(Command::Cancel {
                recording_was_active,
            })
            .is_err()
        {
            warn!("Transcription coordinator channel closed");
        }
    }

    pub fn notify_processing_finished(&self) {
        if self.tx.send(Command::ProcessingFinished).is_err() {
            warn!("Transcription coordinator channel closed");
        }
    }
}

fn start(app: &AppHandle, stage: &mut Stage, binding_id: &str, hotkey_string: &str) {
    let Some(action) = ACTION_MAP.get(binding_id) else {
        warn!("No action in ACTION_MAP for '{binding_id}'");
        return;
    };
    action.start(app, binding_id, hotkey_string);
    if app
        .try_state::<Arc<AudioRecordingManager>>()
        .map_or(false, |a| a.is_recording())
    {
        *stage = Stage::Recording(binding_id.to_string());
    } else {
        debug!("Start for '{binding_id}' did not begin recording; staying idle");
    }
}

fn stop(app: &AppHandle, stage: &mut Stage, binding_id: &str, hotkey_string: &str) {
    let Some(action) = ACTION_MAP.get(binding_id) else {
        warn!("No action in ACTION_MAP for '{binding_id}'");
        return;
    };
    action.stop(app, binding_id, hotkey_string);
    *stage = Stage::Processing;
}

/// Arm silence-based auto-finish on the in-progress recording (used when a
/// push-to-talk press was a quick tap). The recorder's VAD then posts an
/// auto-stop once the configured silence gap elapses after speech.
fn enable_auto_finish(app: &AppHandle) {
    if let Some(rm) = app.try_state::<Arc<AudioRecordingManager>>() {
        rm.enable_auto_finish();
    }
}
