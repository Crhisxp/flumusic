use std::panic::{catch_unwind, AssertUnwindSafe};

use flumusic_core::audio::AudioFocusEvent;
use flumusic_core::domain::PlaybackError;
use flumusic_core::logging;

use crate::runtime::{with_runtime, FfiRuntime};

/// C-ABI command succeeded.
pub const FFI_OK: i32 = 0;

/// C-ABI command code did not match a known [`BackgroundCommand`].
pub const FFI_ERR_INVALID_COMMAND: i32 = -1;

/// C-ABI command failed with a [`PlaybackError`] or unexpected boundary error.
pub const FFI_ERR_PLAYBACK: i32 = -2;

/// C-ABI command could not acquire the runtime mutex because it was poisoned.
pub const FFI_ERR_LOCK_POISONED: i32 = -3;

/// Minimal Kotlin -> Rust background command enum (`SPEC-CONTRACT-01` Section 5.1).
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundCommand {
    Play = 0,
    Pause = 1,
    Next = 2,
    Previous = 3,
    BecomingNoisy = 4,
    FocusLost = 5,
    FocusDuck = 6,
    FocusGain = 7,
}

impl TryFrom<u32> for BackgroundCommand {
    type Error = ();

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Play),
            1 => Ok(Self::Pause),
            2 => Ok(Self::Next),
            3 => Ok(Self::Previous),
            4 => Ok(Self::BecomingNoisy),
            5 => Ok(Self::FocusLost),
            6 => Ok(Self::FocusDuck),
            7 => Ok(Self::FocusGain),
            _ => Err(()),
        }
    }
}

/// Dispatches a [`BackgroundCommand`] against `runtime` at timestamp `now_ms`.
pub fn dispatch_command_on_runtime(
    runtime: &mut FfiRuntime,
    command: BackgroundCommand,
    now_ms: u64,
) -> Result<(), PlaybackError> {
    match command {
        BackgroundCommand::Play => {
            let _ = runtime.play(now_ms)?;
        }
        BackgroundCommand::Pause => {
            let _ = runtime.pause(now_ms)?;
        }
        BackgroundCommand::Next => {
            let _ = runtime.next(now_ms)?;
        }
        BackgroundCommand::Previous => {
            let _ = runtime.previous(now_ms)?;
        }
        BackgroundCommand::BecomingNoisy => {
            let _ = runtime.handle_becoming_noisy(now_ms)?;
        }
        BackgroundCommand::FocusLost => {
            let _ = runtime.handle_audio_focus(AudioFocusEvent::Loss, now_ms)?;
        }
        BackgroundCommand::FocusDuck => {
            let _ = runtime.handle_audio_focus(AudioFocusEvent::LossTransientCanDuck, now_ms)?;
        }
        BackgroundCommand::FocusGain => {
            let _ = runtime.handle_audio_focus(AudioFocusEvent::Gain, now_ms)?;
        }
    }
    Ok(())
}

/// Panic-free C-ABI entry point for M3-B Kotlin background service commands.
#[no_mangle]
pub extern "C" fn flumusic_dispatch_background_command(command: u32) -> i32 {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        crate::logger::ensure_initialized();
        let Ok(cmd) = BackgroundCommand::try_from(command) else {
            return FFI_ERR_INVALID_COMMAND;
        };

        let result = with_runtime(|rt| {
            let now_ms = rt.now_ms();
            dispatch_command_on_runtime(rt, cmd, now_ms)
        });

        match result {
            Err(_) => FFI_ERR_LOCK_POISONED,
            Ok(Err(err)) => {
                logging::error(&format!(
                    "c_abi PlaybackError variant={} detail={}",
                    logging::playback_error_variant(&err),
                    logging::redact_sensitive_text(&err.to_string()),
                ));
                FFI_ERR_PLAYBACK
            }
            Ok(Ok(())) => FFI_OK,
        }
    }));

    outcome.unwrap_or(FFI_ERR_PLAYBACK)
}

/// JNI entry point delegating to [`flumusic_dispatch_background_command`].
#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn Java_com_flumusic_app_NativeAudioBridge_nativeDispatchBackgroundCommand(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    command: i32,
) -> i32 {
    match u32::try_from(command) {
        Ok(cmd) => flumusic_dispatch_background_command(cmd),
        Err(_) => FFI_ERR_INVALID_COMMAND,
    }
}
