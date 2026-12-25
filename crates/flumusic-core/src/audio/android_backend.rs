use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};

use crate::domain::PlaybackError;

use super::backend::{AudioOutputBackend, AudioStreamConfig};
use super::ring_buffer::RingConsumer;

type AAudioResult = i32;
type AAudioDirection = i32;
type AAudioFormat = i32;
type AAudioPerformanceMode = i32;
type AAudioSharingMode = i32;
type AAudioUsage = i32;
type AAudioContentType = i32;
type AAudioDataCallbackResult = i32;
type ClockId = i32;

const RTLD_NOW: c_int = 2;

const AAUDIO_OK: AAudioResult = 0;
const AAUDIO_DIRECTION_OUTPUT: AAudioDirection = 0;
const AAUDIO_FORMAT_PCM_FLOAT: AAudioFormat = 2;
const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: AAudioPerformanceMode = 12;
const AAUDIO_SHARING_MODE_SHARED: AAudioSharingMode = 1;
const AAUDIO_USAGE_MEDIA: AAudioUsage = 1;
const AAUDIO_CONTENT_TYPE_MUSIC: AAudioContentType = 2;
const AAUDIO_CALLBACK_RESULT_CONTINUE: AAudioDataCallbackResult = 0;
const CLOCK_MONOTONIC: ClockId = 1;

#[repr(C)]
struct AAudioStreamBuilder {
    _private: [u8; 0],
}

#[repr(C)]
struct AAudioStream {
    _private: [u8; 0],
}

type AAudioDataCallback = Option<
    unsafe extern "C" fn(
        stream: *mut AAudioStream,
        user_data: *mut c_void,
        audio_data: *mut c_void,
        num_frames: i32,
    ) -> AAudioDataCallbackResult,
>;

type AAudioErrorCallback = Option<
    unsafe extern "C" fn(stream: *mut AAudioStream, user_data: *mut c_void, error: AAudioResult),
>;

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

struct AAudioSymbols {
    handle: *mut c_void,
    create_stream_builder: unsafe extern "C" fn(*mut *mut AAudioStreamBuilder) -> AAudioResult,
    builder_delete: unsafe extern "C" fn(*mut AAudioStreamBuilder) -> AAudioResult,
    builder_set_direction: unsafe extern "C" fn(*mut AAudioStreamBuilder, AAudioDirection),
    builder_set_sample_rate: unsafe extern "C" fn(*mut AAudioStreamBuilder, i32),
    builder_set_channel_count: unsafe extern "C" fn(*mut AAudioStreamBuilder, i32),
    builder_set_format: unsafe extern "C" fn(*mut AAudioStreamBuilder, AAudioFormat),
    builder_set_performance_mode:
        unsafe extern "C" fn(*mut AAudioStreamBuilder, AAudioPerformanceMode),
    builder_set_sharing_mode: unsafe extern "C" fn(*mut AAudioStreamBuilder, AAudioSharingMode),
    builder_set_usage: unsafe extern "C" fn(*mut AAudioStreamBuilder, AAudioUsage),
    builder_set_content_type: unsafe extern "C" fn(*mut AAudioStreamBuilder, AAudioContentType),
    builder_set_data_callback:
        unsafe extern "C" fn(*mut AAudioStreamBuilder, AAudioDataCallback, *mut c_void),
    builder_set_error_callback:
        unsafe extern "C" fn(*mut AAudioStreamBuilder, AAudioErrorCallback, *mut c_void),
    builder_open_stream:
        unsafe extern "C" fn(*mut AAudioStreamBuilder, *mut *mut AAudioStream) -> AAudioResult,
    stream_close: unsafe extern "C" fn(*mut AAudioStream) -> AAudioResult,
    stream_request_start: unsafe extern "C" fn(*mut AAudioStream) -> AAudioResult,
    stream_request_stop: unsafe extern "C" fn(*mut AAudioStream) -> AAudioResult,
    stream_get_sample_rate: unsafe extern "C" fn(*mut AAudioStream) -> i32,
    stream_get_frames_per_burst: unsafe extern "C" fn(*mut AAudioStream) -> i32,
    stream_get_buffer_size_in_frames: unsafe extern "C" fn(*mut AAudioStream) -> i32,
    stream_get_timestamp:
        unsafe extern "C" fn(*mut AAudioStream, ClockId, *mut i64, *mut i64) -> AAudioResult,
    convert_result_to_text: unsafe extern "C" fn(AAudioResult) -> *const c_char,
}

impl AAudioSymbols {
    fn load() -> Result<Self, PlaybackError> {
        // SAFETY: `c"libaaudio.so"` is a static null-terminated string.
        let handle = unsafe { dlopen(c"libaaudio.so".as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "failed to load libaaudio.so via dlopen".to_string(),
                recoverable: false,
            });
        }

        let load_all = || -> Result<Self, PlaybackError> {
            Ok(Self {
                handle,
                create_stream_builder: load_sym(handle, c"AAudio_createStreamBuilder")?,
                builder_delete: load_sym(handle, c"AAudioStreamBuilder_delete")?,
                builder_set_direction: load_sym(handle, c"AAudioStreamBuilder_setDirection")?,
                builder_set_sample_rate: load_sym(handle, c"AAudioStreamBuilder_setSampleRate")?,
                builder_set_channel_count: load_sym(
                    handle,
                    c"AAudioStreamBuilder_setChannelCount",
                )?,
                builder_set_format: load_sym(handle, c"AAudioStreamBuilder_setFormat")?,
                builder_set_performance_mode: load_sym(
                    handle,
                    c"AAudioStreamBuilder_setPerformanceMode",
                )?,
                builder_set_sharing_mode: load_sym(handle, c"AAudioStreamBuilder_setSharingMode")?,
                builder_set_usage: load_sym(handle, c"AAudioStreamBuilder_setUsage")?,
                builder_set_content_type: load_sym(handle, c"AAudioStreamBuilder_setContentType")?,
                builder_set_data_callback: load_sym(
                    handle,
                    c"AAudioStreamBuilder_setDataCallback",
                )?,
                builder_set_error_callback: load_sym(
                    handle,
                    c"AAudioStreamBuilder_setErrorCallback",
                )?,
                builder_open_stream: load_sym(handle, c"AAudioStreamBuilder_openStream")?,
                stream_close: load_sym(handle, c"AAudioStream_close")?,
                stream_request_start: load_sym(handle, c"AAudioStream_requestStart")?,
                stream_request_stop: load_sym(handle, c"AAudioStream_requestStop")?,
                stream_get_sample_rate: load_sym(handle, c"AAudioStream_getSampleRate")?,
                stream_get_frames_per_burst: load_sym(handle, c"AAudioStream_getFramesPerBurst")?,
                stream_get_buffer_size_in_frames: load_sym(
                    handle,
                    c"AAudioStream_getBufferSizeInFrames",
                )?,
                stream_get_timestamp: load_sym(handle, c"AAudioStream_getTimestamp")?,
                convert_result_to_text: load_sym(handle, c"AAudio_convertResultToText")?,
            })
        };

        let res = load_all();
        if res.is_err() {
            // SAFETY: `handle` was successfully opened by `dlopen` above and no `Self` is returned.
            unsafe {
                let _ = dlclose(handle);
            }
        }
        res
    }

    fn error_text(&self, code: AAudioResult) -> String {
        // SAFETY: `convert_result_to_text` returns a static null-terminated C string.
        unsafe {
            let ptr = (self.convert_result_to_text)(code);
            if ptr.is_null() {
                format!("AAudio error {code}")
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        }
    }
}

impl Drop for AAudioSymbols {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `handle` was opened by `dlopen` and `AndroidAAudioBackend::close` closes
            // any active AAudio stream before dropping `AAudioSymbols`.
            unsafe {
                let _ = dlclose(self.handle);
            }
            self.handle = ptr::null_mut();
        }
    }
}

fn load_sym<T>(handle: *mut c_void, name: &CStr) -> Result<T, PlaybackError> {
    // SAFETY: `handle` is a valid `dlopen` handle and `name` is a null-terminated C string.
    let ptr = unsafe { dlsym(handle, name.as_ptr()) };
    if ptr.is_null() {
        return Err(PlaybackError::AudioOutputUnavailable {
            detail: format!("missing AAudio symbol {}", name.to_string_lossy()),
            recoverable: false,
        });
    }
    // SAFETY: `T` is a `fn` pointer with the same representation as `*mut c_void` on Android,
    // and `ptr` is non-null.
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&ptr) })
}

struct CallbackContext {
    consumer: RingConsumer,
    channels: u16,
    callback_samples_read: AtomicU64,
    disconnected: AtomicBool,
    last_error_code: AtomicI32,
}

unsafe extern "C" fn aaudio_data_callback(
    _stream: *mut AAudioStream,
    user_data: *mut c_void,
    audio_data: *mut c_void,
    num_frames: i32,
) -> AAudioDataCallbackResult {
    if user_data.is_null() || audio_data.is_null() || num_frames <= 0 {
        return AAUDIO_CALLBACK_RESULT_CONTINUE;
    }

    // SAFETY: `user_data` points to the heap-allocated `CallbackContext` owned by
    // `AndroidAAudioBackend` for the lifetime of the opened AAudio stream, and AAudio
    // guarantees sequential invocation of the data callback.
    let ctx = unsafe { &mut *(user_data as *mut CallbackContext) };
    let total_samples = (num_frames as usize).saturating_mul(usize::from(ctx.channels.max(1)));
    // SAFETY: AAudio guarantees `audio_data` holds `num_frames * channels` `f32` samples
    // because the stream format is configured as `AAUDIO_FORMAT_PCM_FLOAT`.
    let out_slice =
        unsafe { std::slice::from_raw_parts_mut(audio_data as *mut f32, total_samples) };

    let read = ctx.consumer.read_into_callback(out_slice, ctx.channels);
    ctx.callback_samples_read
        .fetch_add(read as u64, Ordering::Relaxed);
    AAUDIO_CALLBACK_RESULT_CONTINUE
}

unsafe extern "C" fn aaudio_error_callback(
    _stream: *mut AAudioStream,
    user_data: *mut c_void,
    error: AAudioResult,
) {
    if user_data.is_null() {
        return;
    }
    // SAFETY: `user_data` points to `CallbackContext` while the stream is open; only atomic
    // fields are touched here with zero allocations or locks.
    let ctx = unsafe { &*(user_data as *const CallbackContext) };
    ctx.last_error_code.store(error, Ordering::Release);
    ctx.disconnected.store(true, Ordering::Release);
}

/// Real-time Android AAudio [`AudioOutputBackend`] loading `libaaudio.so` dynamically via `dlopen`/`dlsym`.
pub struct AndroidAAudioBackend {
    symbols: Option<AAudioSymbols>,
    stream: *mut AAudioStream,
    callback_ctx: *mut CallbackContext,
    attached_consumer: Option<RingConsumer>,
    config: AudioStreamConfig,
    open: bool,
    running: bool,
    latency_ms: u32,
}

// SAFETY: `AndroidAAudioBackend` owns `symbols`, `stream`, and `callback_ctx`, only mutating them
// from `&mut self` methods and stopping/closing the stream before freeing `callback_ctx` or
// unloading `libaaudio.so`.
unsafe impl Send for AndroidAAudioBackend {}

impl Default for AndroidAAudioBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl AndroidAAudioBackend {
    /// Creates a new [`AndroidAAudioBackend`] in the closed state.
    pub fn new() -> Self {
        Self {
            symbols: None,
            stream: ptr::null_mut(),
            callback_ctx: ptr::null_mut(),
            attached_consumer: None,
            config: AudioStreamConfig::default(),
            open: false,
            running: false,
            latency_ms: 0,
        }
    }

    fn refresh_latency_ms(&mut self) {
        let Some(symbols) = &self.symbols else {
            return;
        };
        if self.stream.is_null() {
            return;
        }
        // SAFETY: `self.stream` is a valid opened `AAudioStream` pointer.
        unsafe {
            let sample_rate = (symbols.stream_get_sample_rate)(self.stream);
            if sample_rate <= 0 {
                return;
            }
            let buffer_frames = (symbols.stream_get_buffer_size_in_frames)(self.stream);
            let burst_frames = (symbols.stream_get_frames_per_burst)(self.stream);
            let mut frame_pos: i64 = 0;
            let mut time_ns: i64 = 0;
            let _ = (symbols.stream_get_timestamp)(
                self.stream,
                CLOCK_MONOTONIC,
                &mut frame_pos,
                &mut time_ns,
            );

            let frames = if buffer_frames > 0 {
                buffer_frames
            } else if burst_frames > 0 {
                burst_frames
            } else {
                0
            };

            let base_ms = ((i64::from(frames) * 1_000) / i64::from(sample_rate)).max(0) as u32;
            self.latency_ms = base_ms;
        }
    }
}

impl AudioOutputBackend for AndroidAAudioBackend {
    fn attach_consumer(&mut self, consumer: &RingConsumer) {
        self.attached_consumer = Some(consumer.share_for_realtime_callback());
    }

    fn open(&mut self, config: AudioStreamConfig) -> Result<(), PlaybackError> {
        if self.open {
            self.close();
        }

        let symbols = AAudioSymbols::load()?;
        let consumer = match self.attached_consumer.take() {
            Some(c) => c,
            None => {
                return Err(PlaybackError::AudioOutputUnavailable {
                    detail: "cannot open AAudio stream without an attached ring consumer"
                        .to_string(),
                    recoverable: true,
                });
            }
        };

        let ctx_ptr = Box::into_raw(Box::new(CallbackContext {
            consumer,
            channels: config.channels.max(1),
            callback_samples_read: AtomicU64::new(0),
            disconnected: AtomicBool::new(false),
            last_error_code: AtomicI32::new(AAUDIO_OK),
        }));

        let mut builder: *mut AAudioStreamBuilder = ptr::null_mut();
        // SAFETY: `create_stream_builder` initializes `builder` on success.
        let create_res = unsafe { (symbols.create_stream_builder)(&mut builder) };
        if create_res != AAUDIO_OK || builder.is_null() {
            // SAFETY: `ctx_ptr` has not been shared with AAudio yet.
            unsafe {
                drop(Box::from_raw(ctx_ptr));
            }
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: format!(
                    "AAudio_createStreamBuilder failed: {}",
                    symbols.error_text(create_res)
                ),
                recoverable: true,
            });
        }

        let mut stream: *mut AAudioStream = ptr::null_mut();
        // SAFETY: `builder` is valid and `ctx_ptr` remains valid until `close`/`Drop`.
        let open_res = unsafe {
            (symbols.builder_set_direction)(builder, AAUDIO_DIRECTION_OUTPUT);
            (symbols.builder_set_sample_rate)(builder, config.sample_rate_hz as i32);
            (symbols.builder_set_channel_count)(builder, i32::from(config.channels));
            (symbols.builder_set_format)(builder, AAUDIO_FORMAT_PCM_FLOAT);
            (symbols.builder_set_performance_mode)(builder, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY);
            (symbols.builder_set_sharing_mode)(builder, AAUDIO_SHARING_MODE_SHARED);
            (symbols.builder_set_usage)(builder, AAUDIO_USAGE_MEDIA);
            (symbols.builder_set_content_type)(builder, AAUDIO_CONTENT_TYPE_MUSIC);
            (symbols.builder_set_data_callback)(
                builder,
                Some(aaudio_data_callback),
                ctx_ptr as *mut c_void,
            );
            (symbols.builder_set_error_callback)(
                builder,
                Some(aaudio_error_callback),
                ctx_ptr as *mut c_void,
            );
            let res = (symbols.builder_open_stream)(builder, &mut stream);
            let _ = (symbols.builder_delete)(builder);
            res
        };

        if open_res != AAUDIO_OK || stream.is_null() {
            // SAFETY: `open_stream` failed, so AAudio does not hold `ctx_ptr`.
            unsafe {
                drop(Box::from_raw(ctx_ptr));
            }
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: format!(
                    "AAudioStreamBuilder_openStream failed: {}",
                    symbols.error_text(open_res)
                ),
                recoverable: true,
            });
        }

        self.symbols = Some(symbols);
        self.stream = stream;
        self.callback_ctx = ctx_ptr;
        self.config = config;
        self.open = true;
        self.running = false;
        self.refresh_latency_ms();
        Ok(())
    }

    fn start(&mut self) -> Result<(), PlaybackError> {
        let Some(symbols) = &self.symbols else {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "AAudio symbols are not loaded".to_string(),
                recoverable: true,
            });
        };
        if !self.open || self.stream.is_null() {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "cannot start closed AAudio stream".to_string(),
                recoverable: true,
            });
        }
        // SAFETY: `self.stream` is a valid opened `AAudioStream`.
        let res = unsafe { (symbols.stream_request_start)(self.stream) };
        if res != AAUDIO_OK {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: format!(
                    "AAudioStream_requestStart failed: {}",
                    symbols.error_text(res)
                ),
                recoverable: true,
            });
        }
        self.running = true;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), PlaybackError> {
        let Some(symbols) = &self.symbols else {
            self.running = false;
            return Ok(());
        };
        if self.open && !self.stream.is_null() && self.running {
            // SAFETY: `self.stream` is a valid opened `AAudioStream`.
            let res = unsafe { (symbols.stream_request_stop)(self.stream) };
            if res != AAUDIO_OK {
                return Err(PlaybackError::AudioOutputUnavailable {
                    detail: format!(
                        "AAudioStream_requestStop failed: {}",
                        symbols.error_text(res)
                    ),
                    recoverable: true,
                });
            }
            self.running = false;
        }
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.open
    }

    fn is_running(&self) -> bool {
        self.running
    }

    fn output_latency_ms(&self) -> u32 {
        self.latency_ms
    }

    fn set_output_latency_ms(&mut self, latency_ms: u32) {
        self.latency_ms = latency_ms;
    }

    fn render_callback(&mut self, _consumer: &mut RingConsumer) -> Result<usize, PlaybackError> {
        if !self.open || !self.running || self.callback_ctx.is_null() {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "AAudio output is not open and running".to_string(),
                recoverable: true,
            });
        }

        // SAFETY: `self.callback_ctx` is valid while `self.open` is true, and we only read
        // atomic fields here (never touching `ctx.consumer`).
        let (disconnected, err_code, samples_read) = unsafe {
            let ctx = &*self.callback_ctx;
            (
                ctx.disconnected.load(Ordering::Acquire),
                ctx.last_error_code.load(Ordering::Acquire),
                ctx.callback_samples_read.swap(0, Ordering::AcqRel),
            )
        };

        if disconnected {
            let detail_msg = match &self.symbols {
                Some(symbols) => symbols.error_text(err_code),
                None => format!("AAudio error {err_code}"),
            };
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: format!("AAudio stream disconnected: {detail_msg}"),
                recoverable: true,
            });
        }

        self.refresh_latency_ms();
        Ok(usize::try_from(samples_read).unwrap_or(usize::MAX))
    }

    fn close(&mut self) {
        if !self.stream.is_null() {
            if let Some(symbols) = &self.symbols {
                // SAFETY: `self.stream` is closed before `callback_ctx` is freed or `symbols` is
                // dropped (`dlclose`), so no AAudio callbacks can access freed state.
                unsafe {
                    if self.running {
                        let _ = (symbols.stream_request_stop)(self.stream);
                    }
                    let _ = (symbols.stream_close)(self.stream);
                }
            }
            self.stream = ptr::null_mut();
        }
        if !self.callback_ctx.is_null() {
            // SAFETY: Stream is closed; `callback_ctx` is exclusively owned here.
            unsafe {
                drop(Box::from_raw(self.callback_ctx));
            }
            self.callback_ctx = ptr::null_mut();
        }
        self.symbols = None;
        self.running = false;
        self.open = false;
    }
}

impl Drop for AndroidAAudioBackend {
    fn drop(&mut self) {
        self.close();
    }
}
