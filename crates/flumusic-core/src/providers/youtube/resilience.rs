use std::sync::{Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::domain::{PlaybackError, ProviderId, StreamSource};
use crate::providers::http::{HttpClient, HttpRequest, HttpResponse};

/// Minimum remaining validity (5 minutes) required before reusing a cached `StreamSource`.
pub const STREAM_EXPIRY_MARGIN_MS: u64 = 300_000;

/// Maximum number of retry attempts for transient failures after the initial request.
pub const MAX_RETRY_ATTEMPTS: usize = 3;

/// Base exponential backoff delays in milliseconds for retry attempts 1..=3.
pub const BACKOFF_BASE_MS: [u64; MAX_RETRY_ATTEMPTS] = [500, 1_500, 3_500];

/// Maximum symmetric jitter percentage (+/- 20%) applied to backoff delays.
pub const JITTER_PERCENT: u64 = 20;

/// Maximum number of concurrent stream resolutions allowed at once.
pub const MAX_CONCURRENT_RESOLUTIONS: usize = 2;

/// Clock abstraction enabling deterministic expiry tests.
pub trait Clock: Send + Sync {
    fn now_epoch_ms(&self) -> u64;
}

/// System clock backed by `std::time::SystemTime`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock {}

impl Clock for SystemClock {
    fn now_epoch_ms(&self) -> u64 {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        u64::try_from(millis).unwrap_or(u64::MAX)
    }
}

/// Sleep abstraction enabling deterministic backoff tests.
pub trait Sleeper: Send + Sync {
    fn sleep_ms(&self, duration_ms: u64);
}

/// Blocking sleeper backed by `std::thread::sleep`.
#[derive(Debug, Default, Clone, Copy)]
pub struct StdSleeper {}

impl Sleeper for StdSleeper {
    fn sleep_ms(&self, duration_ms: u64) {
        std::thread::sleep(Duration::from_millis(duration_ms));
    }
}

/// Jitter strategy applied to exponential backoff delays.
pub trait JitterStrategy: Send + Sync {
    fn apply(&self, base_ms: u64, attempt_index: usize) -> u64;
}

/// Default deterministic jitter strategy bounded within +/- 20% of `base_ms`.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultJitter {}

impl JitterStrategy for DefaultJitter {
    fn apply(&self, base_ms: u64, attempt_index: usize) -> u64 {
        let factor = match attempt_index % 3 {
            0 => 100,
            1 => 110,
            _ => 90,
        };
        base_ms.saturating_mul(factor) / 100
    }
}

/// Clamps `candidate_ms` into `[base_ms * 80 / 100, base_ms * 120 / 100]`.
pub fn clamp_jitter(base_ms: u64, candidate_ms: u64) -> u64 {
    let min_factor = 100_u64.saturating_sub(JITTER_PERCENT);
    let max_factor = 100_u64.saturating_add(JITTER_PERCENT);
    let min_ms = base_ms.saturating_mul(min_factor) / 100;
    let max_ms = base_ms.saturating_mul(max_factor) / 100;
    candidate_ms.clamp(min_ms, max_ms)
}

/// Computes the bounded backoff delay for zero-based retry `attempt_index`.
pub fn backoff_delay_ms(attempt_index: usize, jitter: &dyn JitterStrategy) -> u64 {
    let base_ms = BACKOFF_BASE_MS.get(attempt_index).copied().unwrap_or(3_500);
    let candidate = jitter.apply(base_ms, attempt_index);
    clamp_jitter(base_ms, candidate)
}

/// Returns `true` when `source` has strictly more than `STREAM_EXPIRY_MARGIN_MS` remaining.
///
/// Sources without an expiration timestamp are considered usable.
pub fn is_stream_usable(source: &StreamSource, now_epoch_ms: u64) -> bool {
    match source.expires_at_epoch_ms {
        Some(expires_at) => expires_at.saturating_sub(now_epoch_ms) > STREAM_EXPIRY_MARGIN_MS,
        None => true,
    }
}

/// Parses an HTTP `Retry-After` header (seconds) into milliseconds.
pub fn parse_retry_after_ms(response: &HttpResponse) -> Option<u64> {
    let raw = response.header("Retry-After")?.trim();
    raw.parse::<u64>().ok()?.checked_mul(1_000)
}

/// Returns `true` for transient server HTTP status codes eligible for retry.
pub fn is_transient_status(status: u16) -> bool {
    matches!(status, 500 | 502 | 503 | 504)
}

/// Builds a canonical `PlaybackError::RateLimited` from an HTTP 429 response.
pub fn rate_limited_error(provider: ProviderId, response: &HttpResponse) -> PlaybackError {
    PlaybackError::RateLimited {
        provider,
        retry_after_ms: parse_retry_after_ms(response),
        recoverable: true,
    }
}

/// Continues backoff retries starting from `start_retry_index` after an initial failure.
pub fn retry_with_backoff(
    http: &dyn HttpClient,
    request: &HttpRequest,
    provider: &ProviderId,
    sleeper: &dyn Sleeper,
    jitter: &dyn JitterStrategy,
    start_retry_index: usize,
    mut last_outcome: Result<HttpResponse, PlaybackError>,
) -> Result<HttpResponse, PlaybackError> {
    for retry_index in start_retry_index..MAX_RETRY_ATTEMPTS {
        let should_retry = match &last_outcome {
            Ok(resp) => is_transient_status(resp.status),
            Err(PlaybackError::NetworkUnavailable {
                recoverable: true, ..
            }) => true,
            _ => false,
        };
        if !should_retry {
            return last_outcome;
        }

        let delay = backoff_delay_ms(retry_index, jitter);
        sleeper.sleep_ms(delay);
        last_outcome = http.send(request);
        if let Ok(ref resp) = last_outcome {
            if resp.status == 429 {
                return Err(rate_limited_error(provider.clone(), resp));
            }
        }
    }

    last_outcome
}

/// Sends an HTTP request with exponential backoff and bounded jitter for transient errors.
///
/// - HTTP `429` immediately returns `PlaybackError::RateLimited` without retrying.
/// - Transient HTTP statuses (`500`, `502`, `503`, `504`) and recoverable
///   `PlaybackError::NetworkUnavailable` retry up to `MAX_RETRY_ATTEMPTS` times.
/// - All other responses and non-recoverable errors return immediately.
pub fn send_with_backoff(
    http: &dyn HttpClient,
    request: &HttpRequest,
    provider: &ProviderId,
    sleeper: &dyn Sleeper,
    jitter: &dyn JitterStrategy,
) -> Result<HttpResponse, PlaybackError> {
    let first = http.send(request);
    if let Ok(ref resp) = first {
        if resp.status == 429 {
            return Err(rate_limited_error(provider.clone(), resp));
        }
    }
    retry_with_backoff(http, request, provider, sleeper, jitter, 0, first)
}

/// Bounded concurrency limiter implemented with `Mutex` + `Condvar` and RAII permits.
pub struct ResolutionLimiter {
    max_concurrent: usize,
    active: Mutex<usize>,
    condvar: Condvar,
}

/// RAII guard holding a resolution slot; releases the slot on drop.
pub struct ResolutionPermit<'a> {
    limiter: &'a ResolutionLimiter,
}

impl ResolutionLimiter {
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            max_concurrent: max_concurrent.max(1),
            active: Mutex::new(0),
            condvar: Condvar::new(),
        }
    }

    /// Blocks until a resolution slot is available and returns its RAII permit.
    pub fn acquire(&self) -> ResolutionPermit<'_> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        while *guard >= self.max_concurrent {
            guard = self.condvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        *guard = guard.saturating_add(1);
        ResolutionPermit { limiter: self }
    }
}

impl Drop for ResolutionPermit<'_> {
    fn drop(&mut self) {
        let mut guard = self
            .limiter
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = guard.saturating_sub(1);
        self.limiter.condvar.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::thread;

    use crate::domain::{AudioCodec, AudioQuality, TrackId};

    use super::*;

    struct RecordingSleeper {
        sleeps: Mutex<Vec<u64>>,
    }

    impl RecordingSleeper {
        fn new() -> Self {
            Self {
                sleeps: Mutex::new(Vec::new()),
            }
        }

        fn recorded(&self) -> Vec<u64> {
            self.sleeps.lock().unwrap().clone()
        }
    }

    impl Sleeper for RecordingSleeper {
        fn sleep_ms(&self, duration_ms: u64) {
            self.sleeps.lock().unwrap().push(duration_ms);
        }
    }

    struct ExtremeJitter(u64);

    impl JitterStrategy for ExtremeJitter {
        fn apply(&self, _base_ms: u64, _attempt_index: usize) -> u64 {
            self.0
        }
    }

    struct SequenceHttp {
        responses: Mutex<VecDeque<Result<HttpResponse, PlaybackError>>>,
        calls: AtomicUsize,
    }

    impl SequenceHttp {
        fn new(responses: Vec<Result<HttpResponse, PlaybackError>>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(responses)),
                calls: AtomicUsize::new(0),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl HttpClient for SequenceHttp {
        fn get(&self, _request: &HttpRequest) -> Result<HttpResponse, PlaybackError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra call")
        }
    }

    fn status_resp(status: u16, headers: Vec<(&str, &str)>) -> Result<HttpResponse, PlaybackError> {
        Ok(HttpResponse {
            status,
            headers: headers
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: String::new(),
        })
    }

    fn sample_stream(expires_at_epoch_ms: Option<u64>) -> StreamSource {
        StreamSource {
            track_id: TrackId {
                provider: ProviderId::YouTube,
                external_id: "vid-1".to_string(),
            },
            uri: "https://example.com/audio".to_string(),
            codec: AudioCodec::Opus,
            quality: AudioQuality::High,
            bitrate_kbps: 160,
            sample_rate_hz: 48_000,
            channels: 2,
            headers: Vec::new(),
            expires_at_epoch_ms,
            is_local: false,
        }
    }

    #[test]
    fn system_clock_and_std_sleeper_work() {
        let clock = SystemClock {};
        assert!(clock.now_epoch_ms() > 0);
        StdSleeper {}.sleep_ms(0);
    }

    #[test]
    fn stream_usability_enforces_five_minute_margin() {
        let now = 1_000_000;
        assert!(is_stream_usable(&sample_stream(None), now));
        assert!(!is_stream_usable(&sample_stream(Some(now)), now));
        assert!(!is_stream_usable(
            &sample_stream(Some(now + STREAM_EXPIRY_MARGIN_MS)),
            now
        ));
        assert!(is_stream_usable(
            &sample_stream(Some(now + STREAM_EXPIRY_MARGIN_MS + 1)),
            now
        ));
    }

    #[test]
    fn backoff_jitter_is_clamped_to_twenty_percent() {
        assert_eq!(clamp_jitter(500, 0), 400);
        assert_eq!(clamp_jitter(500, 10_000), 600);
        assert_eq!(clamp_jitter(1_500, 1_500), 1_500);
        assert_eq!(backoff_delay_ms(0, &ExtremeJitter(0)), 400);
        assert_eq!(backoff_delay_ms(1, &ExtremeJitter(9_999)), 1_800);
        assert_eq!(backoff_delay_ms(2, &ExtremeJitter(0)), 2_800);
        assert_eq!(backoff_delay_ms(99, &DefaultJitter {}), 3_500);
        assert_eq!(backoff_delay_ms(0, &DefaultJitter {}), 500);
        assert_eq!(backoff_delay_ms(1, &DefaultJitter {}), 1_650);
        assert_eq!(backoff_delay_ms(2, &DefaultJitter {}), 3_150);
    }

    #[test]
    fn send_with_backoff_retries_503_with_expected_delays() {
        let http = SequenceHttp::new(vec![
            status_resp(503, vec![]),
            status_resp(503, vec![]),
            status_resp(503, vec![]),
            status_resp(503, vec![]),
        ]);
        let sleeper = RecordingSleeper::new();
        let req = HttpRequest::get("https://example.com");

        let resp = send_with_backoff(
            &http,
            &req,
            &ProviderId::YouTube,
            &sleeper,
            &DefaultJitter {},
        )
        .unwrap();
        assert_eq!(resp.status, 503);
        assert_eq!(http.call_count(), 4);

        let sleeps = sleeper.recorded();
        assert_eq!(sleeps.len(), 3);
        assert!((400..=600).contains(&sleeps[0]));
        assert!((1_200..=1_800).contains(&sleeps[1]));
        assert!((2_800..=4_200).contains(&sleeps[2]));
    }

    #[test]
    fn send_with_backoff_retries_recoverable_network_error_and_stops_on_non_recoverable() {
        let http = SequenceHttp::new(vec![
            Err(PlaybackError::NetworkUnavailable {
                detail: "socket timeout".to_string(),
                recoverable: true,
            }),
            status_resp(200, vec![]),
        ]);
        let sleeper = RecordingSleeper::new();
        let req = HttpRequest::get("https://example.com");

        let resp = send_with_backoff(
            &http,
            &req,
            &ProviderId::YouTube,
            &sleeper,
            &DefaultJitter {},
        )
        .unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(sleeper.recorded().len(), 1);

        let fatal_http = SequenceHttp::new(vec![Err(PlaybackError::NetworkUnavailable {
            detail: "unsupported".to_string(),
            recoverable: false,
        })]);
        let fatal_sleeper = RecordingSleeper::new();
        let err = send_with_backoff(
            &fatal_http,
            &req,
            &ProviderId::YouTube,
            &fatal_sleeper,
            &DefaultJitter {},
        )
        .unwrap_err();
        assert!(matches!(
            err,
            PlaybackError::NetworkUnavailable {
                recoverable: false,
                ..
            }
        ));
        assert_eq!(fatal_http.call_count(), 1);
        assert!(fatal_sleeper.recorded().is_empty());
    }

    #[test]
    fn send_with_backoff_returns_rate_limited_on_initial_and_retry_429() {
        let http_initial = SequenceHttp::new(vec![status_resp(429, vec![("Retry-After", "30")])]);
        let sleeper = RecordingSleeper::new();
        let req = HttpRequest::get("https://example.com");
        let err = send_with_backoff(
            &http_initial,
            &req,
            &ProviderId::YouTube,
            &sleeper,
            &DefaultJitter {},
        )
        .unwrap_err();
        assert_eq!(
            err,
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(30_000),
                recoverable: true,
            }
        );
        assert!(sleeper.recorded().is_empty());

        let http_retry = SequenceHttp::new(vec![
            status_resp(502, vec![]),
            status_resp(429, vec![("retry-after", "7")]),
        ]);
        let sleeper_retry = RecordingSleeper::new();
        let err = send_with_backoff(
            &http_retry,
            &req,
            &ProviderId::YouTube,
            &sleeper_retry,
            &DefaultJitter {},
        )
        .unwrap_err();
        assert_eq!(
            err,
            PlaybackError::RateLimited {
                provider: ProviderId::YouTube,
                retry_after_ms: Some(7_000),
                recoverable: true,
            }
        );
        assert_eq!(sleeper_retry.recorded().len(), 1);
    }

    #[test]
    fn resolution_limiter_bounds_concurrency_to_two() {
        let limiter = Arc::new(ResolutionLimiter::new(MAX_CONCURRENT_RESOLUTIONS));
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let handles: Vec<_> = (0..8)
            .map(|_| {
                let limiter = Arc::clone(&limiter);
                let active = Arc::clone(&active);
                let peak = Arc::clone(&peak);
                thread::spawn(move || {
                    let _permit = limiter.acquire();
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(current, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(15));
                    active.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();

        for handle in handles {
            handle.join().unwrap();
        }

        assert!(peak.load(Ordering::SeqCst) <= MAX_CONCURRENT_RESOLUTIONS);
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }
}
