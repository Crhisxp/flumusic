use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};

use crate::domain::PlaybackError;
use crate::logging;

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
const AAUDIO_UNSPECIFIED: i32 = 0;
const AAUDIO_DIRECTION_OUTPUT: AAudioDirection = 0;
const AAUDIO_FORMAT_PCM_FLOAT: AAudioFormat = 2;
const AAUDIO_PERFORMANCE_MODE_NONE: AAudioPerformanceMode = 10;
const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: AAudioPerformanceMode = 12;
// Android NDK `<aaudio/AAudio.h>`: AAUDIO_SHARING_MODE_EXCLUSIVE = 0, AAUDIO_SHARING_MODE_SHARED = 1.
const AAUDIO_SHARING_MODE_SHARED: AAudioSharingMode = 1;
const AAUDIO_USAGE_MEDIA: AAudioUsage = 1;
const AAUDIO_CONTENT_TYPE_MUSIC: AAudioContentType = 2;
const AAUDIO_CALLBACK_RESULT_CONTINUE: AAudioDataCallbackResult = 0;
const CLOCK_MONOTONIC: ClockId = 1;

/// Minimum buffer capacity in frames (~170 ms @ 48 kHz) to prevent underruns on budget
/// SoCs such as Unisoc SC9863A.
const SAFE_MIN_BUFFER_CAPACITY_FRAMES: i32 = 8_192;
const RESAMPLE_SCRATCH_FRAMES: usize = 16_384;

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
    fn dlerror() -> *const c_char;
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
    builder_set_buffer_capacity_in_frames:
        Option<unsafe extern "C" fn(*mut AAudioStreamBuilder, i32)>,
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
    stream_get_buffer_capacity_in_frames: Option<unsafe extern "C" fn(*mut AAudioStream) -> i32>,
    stream_set_buffer_size_in_frames:
        Option<unsafe extern "C" fn(*mut AAudioStream, i32) -> AAudioResult>,
    stream_get_sharing_mode: Option<unsafe extern "C" fn(*mut AAudioStream) -> AAudioSharingMode>,
    stream_get_timestamp:
        unsafe extern "C" fn(*mut AAudioStream, ClockId, *mut i64, *mut i64) -> AAudioResult,
    convert_result_to_text: unsafe extern "C" fn(AAudioResult) -> *const c_char,
}

impl AAudioSymbols {
    fn load() -> Result<Self, PlaybackError> {
        // SAFETY: `c"libaaudio.so"` is a static null-terminated string.
        let handle = unsafe { dlopen(c"libaaudio.so".as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            // SAFETY: `dlerror()` returns either null or a static/thread-local NUL-terminated string.
            let dl_err = unsafe {
                let err_ptr = dlerror();
                if err_ptr.is_null() {
                    "unknown dlopen error".to_string()
                } else {
                    CStr::from_ptr(err_ptr).to_string_lossy().into_owned()
                }
            };
            logging::error(&format!("aaudio dlopen(\"libaaudio.so\") failed: {dl_err}"));
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: format!("failed to load libaaudio.so via dlopen: {dl_err}"),
                recoverable: false,
            });
        }
        logging::info("aaudio dlopen(\"libaaudio.so\") succeeded");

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
                builder_set_buffer_capacity_in_frames: load_optional_sym(
                    handle,
                    c"AAudioStreamBuilder_setBufferCapacityInFrames",
                ),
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
                stream_get_buffer_capacity_in_frames: load_optional_sym(
                    handle,
                    c"AAudioStream_getBufferCapacityInFrames",
                ),
                stream_set_buffer_size_in_frames: load_optional_sym(
                    handle,
                    c"AAudioStream_setBufferSizeInFrames",
                ),
                stream_get_sharing_mode: load_optional_sym(handle, c"AAudioStream_getSharingMode"),
                stream_get_timestamp: load_sym(handle, c"AAudioStream_getTimestamp")?,
                convert_result_to_text: load_sym(handle, c"AAudio_convertResultToText")?,
            })
        };

        let res = load_all();
        if let Err(ref err) = res {
            logging::error(&format!("aaudio dlsym failed: {err}"));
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

fn load_optional_sym<T>(handle: *mut c_void, name: &CStr) -> Option<T> {
    // SAFETY: `handle` is a valid `dlopen` handle and `name` is a null-terminated C string.
    let ptr = unsafe { dlsym(handle, name.as_ptr()) };
    if ptr.is_null() {
        None
    } else {
        // SAFETY: `T` is a `fn` pointer with the same representation as `*mut c_void` on Android.
        Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&ptr) })
    }
}

struct CallbackContext {
    consumer: RingConsumer,
    channels: u16,
    src_sample_rate_hz: u32,
    actual_sample_rate_hz: u32,
    resample_scratch: Vec<f32>,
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
    let ch_u16 = ctx.channels.max(1);
    let ch = usize::from(ch_u16);
    let out_frames = num_frames as usize;
    let total_samples = out_frames.saturating_mul(ch);
    // SAFETY: AAudio guarantees `audio_data` holds `num_frames * channels` `f32` samples
    // because the stream format is configured as `AAUDIO_FORMAT_PCM_FLOAT`.
    let out_slice =
        unsafe { std::slice::from_raw_parts_mut(audio_data as *mut f32, total_samples) };

    if ctx.actual_sample_rate_hz == 0
        || ctx.src_sample_rate_hz == 0
        || ctx.actual_sample_rate_hz == ctx.src_sample_rate_hz
        || ctx.resample_scratch.is_empty()
    {
        let read = ctx.consumer.read_into_callback(out_slice, ch_u16);
        ctx.callback_samples_read
            .fetch_add(read as u64, Ordering::Relaxed);
        return AAUDIO_CALLBACK_RESULT_CONTINUE;
    }

    let ratio = f64::from(ctx.src_sample_rate_hz) / f64::from(ctx.actual_sample_rate_hz);
    let src_frames_needed = (((out_frames as f64) * ratio).ceil() as usize)
        .saturating_add(1)
        .max(1);
    let max_scratch_frames = ctx.resample_scratch.len() / ch;
    let bounded_src_frames = src_frames_needed.min(max_scratch_frames);
    let needed_samples = bounded_src_frames.saturating_mul(ch);

    let read = match ctx.resample_scratch.get_mut(..needed_samples) {
        Some(scratch) => ctx.consumer.read_into_callback(scratch, ch_u16),
        None => 0,
    };
    ctx.callback_samples_read
        .fetch_add(read as u64, Ordering::Relaxed);

    if bounded_src_frames == 0 || read == 0 {
        out_slice.fill(0.0);
        return AAUDIO_CALLBACK_RESULT_CONTINUE;
    }

    let last_src = bounded_src_frames.saturating_sub(1);
    for dst_frame in 0..out_frames {
        let src_pos = (dst_frame as f64) * ratio;
        let idx0 = (src_pos.floor() as usize).min(last_src);
        let idx1 = idx0.saturating_add(1).min(last_src);
        let frac = (src_pos - (idx0 as f64)) as f32;

        for c in 0..ch {
            let s0 = ctx
                .resample_scratch
                .get(idx0.saturating_mul(ch).saturating_add(c))
                .copied()
                .unwrap_or(0.0);
            let s1 = ctx
                .resample_scratch
                .get(idx1.saturating_mul(ch).saturating_add(c))
                .copied()
                .unwrap_or(s0);
            if let Some(dst_slot) =
                out_slice.get_mut(dst_frame.saturating_mul(ch).saturating_add(c))
            {
                *dst_slot = s0 + (s1 - s0) * frac;
            }
        }
    }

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

fn open_attempt_plan(
    requested_sample_rate_hz: u32,
) -> Vec<(i32, AAudioPerformanceMode, &'static str)> {
    let req_rate = i32::try_from(requested_sample_rate_hz).unwrap_or(48_000);
    let mut attempts = vec![
        (req_rate, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY, "LOW_LATENCY"),
        (req_rate, AAUDIO_PERFORMANCE_MODE_NONE, "NONE"),
        (AAUDIO_UNSPECIFIED, AAUDIO_PERFORMANCE_MODE_NONE, "NONE"),
    ];
    if req_rate != 48_000 {
        attempts.push((48_000, AAUDIO_PERFORMANCE_MODE_NONE, "NONE"));
    }
    if req_rate != 44_100 {
        attempts.push((44_100, AAUDIO_PERFORMANCE_MODE_NONE, "NONE"));
    }
    attempts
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
        let Some(consumer) = self
            .attached_consumer
            .as_ref()
            .map(RingConsumer::share_for_realtime_callback)
        else {
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: "cannot open AAudio stream without an attached ring consumer".to_string(),
                recoverable: true,
            });
        };

        let channels = config.channels.max(1);
        let ctx_ptr = Box::into_raw(Box::new(CallbackContext {
            consumer,
            channels,
            src_sample_rate_hz: config.sample_rate_hz,
            actual_sample_rate_hz: config.sample_rate_hz,
            resample_scratch: Vec::new(),
            callback_samples_read: AtomicU64::new(0),
            disconnected: AtomicBool::new(false),
            last_error_code: AtomicI32::new(AAUDIO_OK),
        }));

        let attempts = open_attempt_plan(config.sample_rate_hz);
        let mut opened_stream: *mut AAudioStream = ptr::null_mut();
        let mut last_error_code: AAudioResult = AAUDIO_OK;
        let mut last_error_stage = "AAudioStreamBuilder_openStream";

        for (attempt_rate, perf_mode, perf_label) in attempts {
            let mut builder: *mut AAudioStreamBuilder = ptr::null_mut();
            // SAFETY: `create_stream_builder` initializes `builder` on success.
            let create_res = unsafe { (symbols.create_stream_builder)(&mut builder) };
            if create_res != AAUDIO_OK || builder.is_null() {
                last_error_code = create_res;
                last_error_stage = "AAudio_createStreamBuilder";
                logging::error(&format!(
                    "aaudio AAudio_createStreamBuilder failed code={} text={}",
                    create_res,
                    symbols.error_text(create_res)
                ));
                break;
            }

            let effective_rate = if attempt_rate > 0 {
                attempt_rate
            } else {
                48_000
            };
            let buffer_capacity_frames = (effective_rate / 5).max(SAFE_MIN_BUFFER_CAPACITY_FRAMES);

            let mut candidate_stream: *mut AAudioStream = ptr::null_mut();
            // SAFETY: `builder` is valid and `ctx_ptr` remains valid until `close`/`Drop`.
            let open_res = unsafe {
                (symbols.builder_set_direction)(builder, AAUDIO_DIRECTION_OUTPUT);
                (symbols.builder_set_sample_rate)(builder, attempt_rate);
                (symbols.builder_set_channel_count)(builder, i32::from(channels));
                (symbols.builder_set_format)(builder, AAUDIO_FORMAT_PCM_FLOAT);
                (symbols.builder_set_performance_mode)(builder, perf_mode);
                (symbols.builder_set_sharing_mode)(builder, AAUDIO_SHARING_MODE_SHARED);
                (symbols.builder_set_usage)(builder, AAUDIO_USAGE_MEDIA);
                (symbols.builder_set_content_type)(builder, AAUDIO_CONTENT_TYPE_MUSIC);
                if let Some(set_cap) = symbols.builder_set_buffer_capacity_in_frames {
                    set_cap(builder, buffer_capacity_frames);
                }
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
                let res = (symbols.builder_open_stream)(builder, &mut candidate_stream);
                let _ = (symbols.builder_delete)(builder);
                res
            };

            if open_res == AAUDIO_OK && !candidate_stream.is_null() {
                opened_stream = candidate_stream;
                // SAFETY: `opened_stream` is valid and not yet started.
                unsafe {
                    let actual_rate = (symbols.stream_get_sample_rate)(opened_stream);
                    let burst = (symbols.stream_get_frames_per_burst)(opened_stream);
                    let capacity = symbols
                        .stream_get_buffer_capacity_in_frames
                        .map_or(0, |f| f(opened_stream));
                    let actual_sharing = symbols
                        .stream_get_sharing_mode
                        .map_or(AAUDIO_SHARING_MODE_SHARED, |f| f(opened_stream));

                    if let Some(set_buf_size) = symbols.stream_set_buffer_size_in_frames {
                        if burst > 0 {
                            let target_frames = burst.saturating_mul(4);
                            let clamped = if capacity > 0 {
                                target_frames.min(capacity).max(burst)
                            } else {
                                target_frames
                            };
                            let _ = set_buf_size(opened_stream, clamped);
                        }
                    }

                    let actual_buf_size = (symbols.stream_get_buffer_size_in_frames)(opened_stream);

                    let ctx = &mut *ctx_ptr;
                    if actual_rate > 0 {
                        ctx.actual_sample_rate_hz = actual_rate as u32;
                        if ctx.actual_sample_rate_hz != ctx.src_sample_rate_hz {
                            ctx.resample_scratch = vec![
                                0.0_f32;
                                RESAMPLE_SCRATCH_FRAMES
                                    .saturating_mul(usize::from(channels))
                            ];
                        }
                    }

                    logging::info(&format!(
                        "aaudio openStream succeeded requested_rate={} attempt_rate={} actual_rate={} sharing_mode={} (SHARED=1) perf_mode={} burst={} buf_size={} buf_cap={}",
                        config.sample_rate_hz,
                        attempt_rate,
                        actual_rate,
                        actual_sharing,
                        perf_label,
                        burst,
                        actual_buf_size,
                        capacity
                    ));
                }
                break;
            }

            last_error_code = open_res;
            last_error_stage = "AAudioStreamBuilder_openStream";
            logging::warn(&format!(
                "aaudio openStream failed attempt_rate={} sharing_mode=SHARED(1) perf_mode={} code={} text={}",
                attempt_rate,
                perf_label,
                open_res,
                symbols.error_text(open_res)
            ));
        }

        if opened_stream.is_null() {
            // SAFETY: `open_stream` failed on all attempts, so AAudio does not hold `ctx_ptr`.
            unsafe {
                drop(Box::from_raw(ctx_ptr));
            }
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: format!(
                    "{last_error_stage} failed (code {last_error_code}): {}",
                    symbols.error_text(last_error_code)
                ),
                recoverable: true,
            });
        }

        self.attached_consumer = None;
        self.symbols = Some(symbols);
        self.stream = opened_stream;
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
            let err_text = symbols.error_text(res);
            logging::error(&format!(
                "aaudio AAudioStream_requestStart failed code={res} text={err_text}"
            ));
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: format!("AAudioStream_requestStart failed (code {res}): {err_text}"),
                recoverable: true,
            });
        }
        logging::info(&format!(
            "aaudio AAudioStream_requestStart succeeded sample_rate={} sharing_mode=SHARED(1)",
            self.config.sample_rate_hz
        ));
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
                let err_text = symbols.error_text(res);
                logging::warn(&format!(
                    "aaudio AAudioStream_requestStop failed code={res} text={err_text}"
                ));
                return Err(PlaybackError::AudioOutputUnavailable {
                    detail: format!("AAudioStream_requestStop failed (code {res}): {err_text}"),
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
            logging::error(&format!(
                "aaudio stream disconnected code={err_code} text={detail_msg}"
            ));
            return Err(PlaybackError::AudioOutputUnavailable {
                detail: format!("AAudio stream disconnected (code {err_code}): {detail_msg}"),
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
