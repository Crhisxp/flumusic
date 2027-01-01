use std::f64::consts::PI;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::audio::DEFAULT_SAMPLE_RATE_HZ;

/// Maximum number of cascaded parametric EQ bands processed in real time.
pub const MAX_EQ_BANDS: usize = 16;

/// Minimum supported EQ center/corner frequency in Hz.
pub const EQ_MIN_FREQ_HZ: f32 = 20.0;

/// Maximum supported EQ center/corner frequency in Hz.
pub const EQ_MAX_FREQ_HZ: f32 = 20_000.0;

/// Minimum supported per-band gain in dB.
pub const EQ_MIN_GAIN_DB: f32 = -24.0;

/// Maximum supported per-band gain in dB.
pub const EQ_MAX_GAIN_DB: f32 = 24.0;

/// Minimum supported filter quality factor (Q).
pub const EQ_MIN_Q: f32 = 0.1;

/// Maximum supported filter quality factor (Q).
pub const EQ_MAX_Q: f32 = 20.0;

/// Minimum supported preamp gain in dB.
pub const EQ_MIN_PREAMP_DB: f32 = -24.0;

/// Maximum supported preamp gain in dB.
pub const EQ_MAX_PREAMP_DB: f32 = 12.0;

/// Soft limiter activation threshold in dBFS.
pub const LIMITER_THRESHOLD_DB: f32 = -0.5;

/// Trait for real-time PCM digital signal processing stages.
///
/// Implementations must avoid blocking or allocating on the audio thread.
pub trait DspProcessor: Send {
    /// Processes `interleaved_pcm` in place for the given stream format.
    fn process(&mut self, interleaved_pcm: &mut [f32], sample_rate_hz: u32, channels: u16);

    /// Resets any internal filter or delay-line state (for example on seek or track change).
    fn reset(&mut self);
}

/// Zero-cost pass-through [`DspProcessor`] that leaves PCM samples unmodified.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoOpDspProcessor {}

impl DspProcessor for NoOpDspProcessor {
    fn process(&mut self, _interleaved_pcm: &mut [f32], _sample_rate_hz: u32, _channels: u16) {}

    fn reset(&mut self) {}
}

/// Supported 2nd-order biquad filter types for the parametric equalizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EqFilterType {
    /// Bell / peaking filter (`PK`).
    Peaking,
    /// Low-shelf filter (`LS` / `LSC`).
    LowShelf,
    /// High-shelf filter (`HS` / `HSC`).
    HighShelf,
    /// 2nd-order low-pass filter (`LP` / `LPQ`).
    LowPass,
    /// 2nd-order high-pass filter (`HP` / `HPQ`).
    HighPass,
}

impl EqFilterType {
    fn topology_tag(self) -> u64 {
        match self {
            Self::Peaking => 1,
            Self::LowShelf => 2,
            Self::HighShelf => 3,
            Self::LowPass => 4,
            Self::HighPass => 5,
        }
    }
}

/// A single parametric EQ band definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqBand {
    pub enabled: bool,
    pub filter_type: EqFilterType,
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl EqBand {
    /// Returns a sanitized copy with finite values clamped to safe DSP bounds.
    pub fn sanitized(&self) -> Self {
        Self {
            enabled: self.enabled,
            filter_type: self.filter_type,
            freq_hz: sanitize_f32(self.freq_hz, 1_000.0, EQ_MIN_FREQ_HZ, EQ_MAX_FREQ_HZ),
            gain_db: sanitize_f32(self.gain_db, 0.0, EQ_MIN_GAIN_DB, EQ_MAX_GAIN_DB),
            q: sanitize_f32(self.q, 0.707, EQ_MIN_Q, EQ_MAX_Q),
        }
    }
}

/// Complete parametric equalizer profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqProfile {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub preamp_db: f32,
    pub bands: Vec<EqBand>,
    pub limiter_enabled: bool,
}

impl Default for EqProfile {
    fn default() -> Self {
        Self::flat()
    }
}

impl EqProfile {
    /// Returns the default flat (bypassed) EQ profile.
    pub fn flat() -> Self {
        Self {
            id: "preset-flat".to_string(),
            name: "Flat".to_string(),
            enabled: false,
            preamp_db: 0.0,
            bands: Vec::new(),
            limiter_enabled: true,
        }
    }

    /// Returns a sanitized copy clamped to safe bounds and truncated to [`MAX_EQ_BANDS`].
    pub fn sanitized(&self) -> Self {
        let id = if self.id.trim().is_empty() {
            "custom".to_string()
        } else {
            self.id.trim().to_string()
        };
        let name = if self.name.trim().is_empty() {
            "Custom".to_string()
        } else {
            self.name.trim().to_string()
        };
        let bands = self
            .bands
            .iter()
            .take(MAX_EQ_BANDS)
            .map(EqBand::sanitized)
            .collect();

        Self {
            id,
            name,
            enabled: self.enabled,
            preamp_db: sanitize_f32(self.preamp_db, 0.0, EQ_MIN_PREAMP_DB, EQ_MAX_PREAMP_DB),
            bands,
            limiter_enabled: self.limiter_enabled,
        }
    }
}

fn sanitize_f32(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// Normalized 2nd-order biquad filter coefficients in `f64`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Default for BiquadCoeffs {
    fn default() -> Self {
        Self::identity()
    }
}

impl BiquadCoeffs {
    const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    /// Computes normalized RBJ Audio EQ Cookbook coefficients for the given band and sample rate.
    fn from_band(band: &EqBandParams, sample_rate_hz: f64) -> Self {
        if !sample_rate_hz.is_finite() || sample_rate_hz <= 0.0 {
            return Self::identity();
        }

        let max_freq = (sample_rate_hz * 0.495).max(EQ_MIN_FREQ_HZ as f64);
        let freq = f64::from(band.freq_hz).clamp(EQ_MIN_FREQ_HZ as f64, max_freq);
        let q = f64::from(band.q).clamp(EQ_MIN_Q as f64, EQ_MAX_Q as f64);
        let gain_db = f64::from(band.gain_db).clamp(EQ_MIN_GAIN_DB as f64, EQ_MAX_GAIN_DB as f64);

        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq / sample_rate_hz;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);

        let (b0, b1, b2, a0, a1, a2) = match band.filter_type {
            EqFilterType::Peaking => (
                1.0 + alpha * a,
                -2.0 * cos_w0,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos_w0,
                1.0 - alpha / a,
            ),
            EqFilterType::LowShelf => {
                let beta = 2.0 * a.sqrt() * alpha;
                let a_plus = a + 1.0;
                let a_minus = a - 1.0;
                (
                    a * (a_plus - a_minus * cos_w0 + beta),
                    2.0 * a * (a_minus - a_plus * cos_w0),
                    a * (a_plus - a_minus * cos_w0 - beta),
                    a_plus + a_minus * cos_w0 + beta,
                    -2.0 * (a_minus + a_plus * cos_w0),
                    a_plus + a_minus * cos_w0 - beta,
                )
            }
            EqFilterType::HighShelf => {
                let beta = 2.0 * a.sqrt() * alpha;
                let a_plus = a + 1.0;
                let a_minus = a - 1.0;
                (
                    a * (a_plus + a_minus * cos_w0 + beta),
                    -2.0 * a * (a_minus + a_plus * cos_w0),
                    a * (a_plus + a_minus * cos_w0 - beta),
                    a_plus - a_minus * cos_w0 + beta,
                    2.0 * (a_minus - a_plus * cos_w0),
                    a_plus - a_minus * cos_w0 - beta,
                )
            }
            EqFilterType::LowPass => {
                let one_minus_cos = 1.0 - cos_w0;
                (
                    one_minus_cos * 0.5,
                    one_minus_cos,
                    one_minus_cos * 0.5,
                    1.0 + alpha,
                    -2.0 * cos_w0,
                    1.0 - alpha,
                )
            }
            EqFilterType::HighPass => {
                let one_plus_cos = 1.0 + cos_w0;
                (
                    one_plus_cos * 0.5,
                    -one_plus_cos,
                    one_plus_cos * 0.5,
                    1.0 + alpha,
                    -2.0 * cos_w0,
                    1.0 - alpha,
                )
            }
        };

        if !a0.is_finite() || a0.abs() < 1e-12 {
            return Self::identity();
        }

        let inv_a0 = 1.0 / a0;
        let coeffs = Self {
            b0: b0 * inv_a0,
            b1: b1 * inv_a0,
            b2: b2 * inv_a0,
            a1: a1 * inv_a0,
            a2: a2 * inv_a0,
        };

        if coeffs.b0.is_finite()
            && coeffs.b1.is_finite()
            && coeffs.b2.is_finite()
            && coeffs.a1.is_finite()
            && coeffs.a2.is_finite()
        {
            coeffs
        } else {
            Self::identity()
        }
    }

    /// Evaluates the magnitude response in dB at angular frequency `w` (radians/sample).
    fn magnitude_db(&self, w: f64) -> f64 {
        let cos_w = w.cos();
        let sin_w = w.sin();
        let cos_2w = (2.0 * w).cos();
        let sin_2w = (2.0 * w).sin();

        let num_re = self.b0 + self.b1 * cos_w + self.b2 * cos_2w;
        let num_im = -(self.b1 * sin_w + self.b2 * sin_2w);
        let den_re = 1.0 + self.a1 * cos_w + self.a2 * cos_2w;
        let den_im = -(self.a1 * sin_w + self.a2 * sin_2w);

        let num_sq = num_re * num_re + num_im * num_im;
        let den_sq = den_re * den_re + den_im * den_im;
        if den_sq <= 1e-24 || num_sq <= 1e-24 {
            return -120.0;
        }
        10.0 * (num_sq / den_sq).log10()
    }
}

/// Direct Form II Transposed biquad state in `f64` for numerical stability at low frequencies.
#[derive(Debug, Default, Clone, Copy)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadState {
    #[inline]
    fn process_sample(&mut self, x: f64, coeffs: &BiquadCoeffs) -> f64 {
        let y = coeffs.b0 * x + self.z1;
        let mut z1 = coeffs.b1 * x - coeffs.a1 * y + self.z2;
        let mut z2 = coeffs.b2 * x - coeffs.a2 * y;

        // Suppress subnormal/denormal drift on silent passages.
        if z1.abs() < 1e-15 {
            z1 = 0.0;
        }
        if z2.abs() < 1e-15 {
            z2 = 0.0;
        }
        self.z1 = z1;
        self.z2 = z2;
        y
    }

    #[inline]
    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Fixed-size `Copy` representation of an EQ band for zero-allocation hot-path updates.
#[derive(Debug, Clone, Copy, PartialEq)]
struct EqBandParams {
    filter_type: EqFilterType,
    freq_hz: f32,
    gain_db: f32,
    q: f32,
}

impl Default for EqBandParams {
    fn default() -> Self {
        Self {
            filter_type: EqFilterType::Peaking,
            freq_hz: 1_000.0,
            gain_db: 0.0,
            q: 0.707,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct StagedEqConfig {
    enabled: bool,
    limiter_enabled: bool,
    preamp_db: f32,
    active_count: usize,
    bands: [EqBandParams; 16],
}

impl Default for StagedEqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            limiter_enabled: true,
            preamp_db: 0.0,
            active_count: 0,
            bands: [EqBandParams::default(); MAX_EQ_BANDS],
        }
    }
}

impl StagedEqConfig {
    fn from_profile(profile: &EqProfile) -> Self {
        let sanitized = profile.sanitized();
        let mut config = Self {
            enabled: sanitized.enabled,
            limiter_enabled: sanitized.limiter_enabled,
            preamp_db: sanitized.preamp_db,
            active_count: 0,
            bands: [EqBandParams::default(); MAX_EQ_BANDS],
        };

        for band in sanitized.bands.iter().filter(|b| b.enabled) {
            if let Some(slot) = config.bands.get_mut(config.active_count) {
                *slot = EqBandParams {
                    filter_type: band.filter_type,
                    freq_hz: band.freq_hz,
                    gain_db: band.gain_db,
                    q: band.q,
                };
                config.active_count += 1;
            } else {
                break;
            }
        }
        config
    }

    fn topology_signature(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        hash ^= self.active_count as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        for band in self.bands.iter().take(self.active_count) {
            hash ^= band.filter_type.topology_tag();
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }
}

struct EqSharedState {
    version: AtomicU64,
    staging: Mutex<StagedEqConfig>,
}

/// Lock-free producer handle used by the control thread to push live EQ updates
/// to a running [`ParametricEqDsp`] without allocating or blocking the audio thread.
#[derive(Clone)]
pub struct ParametricEqHandle {
    shared: Arc<EqSharedState>,
}

impl ParametricEqHandle {
    /// Stages a new [`EqProfile`] for the audio thread to pick up on its next `process` call.
    pub fn apply_profile(&self, profile: &EqProfile) {
        let staged = StagedEqConfig::from_profile(profile);
        let mut guard = self
            .shared
            .staging
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = staged;
        self.shared.version.fetch_add(1, Ordering::Release);
    }
}

/// Real-time, zero-allocation parametric equalizer supporting up to [`MAX_EQ_BANDS`]
/// cascaded `f64` Direct Form II Transposed biquad filters per channel, preamp gain,
/// and an optional smooth `tanh` soft limiter starting at [`LIMITER_THRESHOLD_DB`] (`-0.5 dBFS`).
pub struct ParametricEqDsp {
    shared: Arc<EqSharedState>,
    seen_version: u64,
    enabled: bool,
    limiter_enabled: bool,
    preamp_linear: f64,
    active_count: usize,
    topology_sig: u64,
    sample_rate_hz: u32,
    bands: [EqBandParams; 16],
    coeffs: [BiquadCoeffs; 16],
    left_state: [BiquadState; 16],
    right_state: [BiquadState; 16],
}

impl Default for ParametricEqDsp {
    fn default() -> Self {
        Self::new()
    }
}

impl ParametricEqDsp {
    /// Creates a new bypassed [`ParametricEqDsp`] configured for [`DEFAULT_SAMPLE_RATE_HZ`].
    pub fn new() -> Self {
        let shared = Arc::new(EqSharedState {
            version: AtomicU64::new(0),
            staging: Mutex::new(StagedEqConfig::default()),
        });
        Self {
            shared,
            seen_version: 0,
            enabled: false,
            limiter_enabled: true,
            preamp_linear: 1.0,
            active_count: 0,
            topology_sig: StagedEqConfig::default().topology_signature(),
            sample_rate_hz: DEFAULT_SAMPLE_RATE_HZ,
            bands: [EqBandParams::default(); MAX_EQ_BANDS],
            coeffs: [BiquadCoeffs::identity(); MAX_EQ_BANDS],
            left_state: [BiquadState::default(); MAX_EQ_BANDS],
            right_state: [BiquadState::default(); MAX_EQ_BANDS],
        }
    }

    /// Creates a [`ParametricEqDsp`] initialized from `profile`.
    pub fn from_profile(profile: &EqProfile, sample_rate_hz: u32) -> Self {
        let mut dsp = Self::new();
        dsp.sample_rate_hz = if sample_rate_hz > 0 {
            sample_rate_hz
        } else {
            DEFAULT_SAMPLE_RATE_HZ
        };
        dsp.apply_staged(StagedEqConfig::from_profile(profile));
        dsp
    }

    /// Returns a cloneable [`ParametricEqHandle`] for lock-free live profile updates.
    pub fn handle(&self) -> ParametricEqHandle {
        ParametricEqHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Immediately updates this processor's profile without going through the shared handle.
    pub fn apply_profile(&mut self, profile: &EqProfile) {
        self.apply_staged(StagedEqConfig::from_profile(profile));
        self.handle().apply_profile(profile);
        self.seen_version = self.shared.version.load(Ordering::Acquire);
    }

    #[inline]
    fn poll_updates(&mut self, sample_rate_hz: u32) {
        let latest_version = self.shared.version.load(Ordering::Acquire);
        if latest_version != self.seen_version {
            let staged = self.shared.staging.try_lock().ok().map(|guard| *guard);
            if let Some(config) = staged {
                self.seen_version = latest_version;
                self.sample_rate_hz = if sample_rate_hz > 0 {
                    sample_rate_hz
                } else {
                    DEFAULT_SAMPLE_RATE_HZ
                };
                self.apply_staged(config);
                return;
            }
        }

        if sample_rate_hz > 0 && sample_rate_hz != self.sample_rate_hz {
            self.sample_rate_hz = sample_rate_hz;
            self.recompute_coeffs();
        }
    }

    fn apply_staged(&mut self, config: StagedEqConfig) {
        let new_sig = config.topology_signature();
        let topology_changed = new_sig != self.topology_sig;

        self.enabled = config.enabled;
        self.limiter_enabled = config.limiter_enabled;
        self.preamp_linear = db_to_linear(f64::from(config.preamp_db));
        self.active_count = config.active_count.min(MAX_EQ_BANDS);
        self.bands = config.bands;
        self.topology_sig = new_sig;

        self.recompute_coeffs();
        if topology_changed {
            self.reset();
        }
    }

    fn recompute_coeffs(&mut self) {
        let sr = f64::from(self.sample_rate_hz);
        for (idx, band) in self.bands.iter().take(self.active_count).enumerate() {
            if let Some(slot) = self.coeffs.get_mut(idx) {
                *slot = BiquadCoeffs::from_band(band, sr);
            }
        }
    }

    #[inline]
    fn process_channel_sample(
        mut x: f64,
        coeffs: &[BiquadCoeffs],
        states: &mut [BiquadState],
        preamp_linear: f64,
        limiter_enabled: bool,
    ) -> f32 {
        x *= preamp_linear;
        for (c, s) in coeffs.iter().zip(states.iter_mut()) {
            x = s.process_sample(x, c);
        }
        if limiter_enabled {
            x = soft_limit(x);
        }
        if x.is_finite() {
            x as f32
        } else {
            0.0
        }
    }
}

impl DspProcessor for ParametricEqDsp {
    fn process(&mut self, interleaved_pcm: &mut [f32], sample_rate_hz: u32, channels: u16) {
        self.poll_updates(sample_rate_hz);
        if !self.enabled || interleaved_pcm.is_empty() || channels == 0 {
            return;
        }

        let count = self.active_count.min(MAX_EQ_BANDS);
        let preamp = self.preamp_linear;
        let limiter = self.limiter_enabled;

        let active_coeffs = match self.coeffs.get(..count) {
            Some(slice) => slice,
            None => return,
        };

        if channels == 2 {
            let (Some(left_states), Some(right_states)) = (
                self.left_state.get_mut(..count),
                self.right_state.get_mut(..count),
            ) else {
                return;
            };
            for [left, right] in interleaved_pcm.as_chunks_mut::<2>().0 {
                *left = Self::process_channel_sample(
                    f64::from(*left),
                    active_coeffs,
                    left_states,
                    preamp,
                    limiter,
                );
                *right = Self::process_channel_sample(
                    f64::from(*right),
                    active_coeffs,
                    right_states,
                    preamp,
                    limiter,
                );
            }
        } else if channels == 1 {
            let Some(left_states) = self.left_state.get_mut(..count) else {
                return;
            };
            for sample in interleaved_pcm.iter_mut() {
                *sample = Self::process_channel_sample(
                    f64::from(*sample),
                    active_coeffs,
                    left_states,
                    preamp,
                    limiter,
                );
            }
        } else {
            let ch = usize::from(channels);
            let (Some(left_states), Some(right_states)) = (
                self.left_state.get_mut(..count),
                self.right_state.get_mut(..count),
            ) else {
                return;
            };
            for frame in interleaved_pcm.chunks_exact_mut(ch) {
                for (ch_idx, sample) in frame.iter_mut().enumerate() {
                    let states = if ch_idx % 2 == 0 {
                        &mut *left_states
                    } else {
                        &mut *right_states
                    };
                    *sample = Self::process_channel_sample(
                        f64::from(*sample),
                        active_coeffs,
                        states,
                        preamp,
                        limiter,
                    );
                }
            }
        }
    }

    fn reset(&mut self) {
        for state in &mut self.left_state {
            state.reset();
        }
        for state in &mut self.right_state {
            state.reset();
        }
    }
}

/// Converts decibels to linear amplitude multiplier.
#[inline]
fn db_to_linear(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

/// Smooth C1-continuous `tanh` soft limiter starting at [`LIMITER_THRESHOLD_DB`] (`-0.5 dBFS`).
#[inline]
pub fn soft_limit(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    let threshold = 10.0_f64.powf(f64::from(LIMITER_THRESHOLD_DB) / 20.0);
    let abs_x = x.abs();
    if abs_x <= threshold {
        return x;
    }
    let ceiling = 0.999_999_f64;
    let headroom = ceiling - threshold;
    let compressed = threshold + headroom * ((abs_x - threshold) / headroom).tanh();
    compressed.copysign(x)
}

/// Pure function evaluating the exact combined magnitude response in dB of `profile`
/// at each frequency in `freqs_hz` for `sample_rate_hz`.
///
/// Returns `0.0` dB for all frequencies when `profile.enabled == false`.
pub fn evaluate_response_db(
    profile: &EqProfile,
    sample_rate_hz: f32,
    freqs_hz: &[f32],
) -> Vec<f32> {
    if !profile.enabled || !sample_rate_hz.is_finite() || sample_rate_hz <= 0.0 {
        return vec![0.0_f32; freqs_hz.len()];
    }

    let sanitized = profile.sanitized();
    let sr = f64::from(sample_rate_hz);
    let coeffs: Vec<BiquadCoeffs> = sanitized
        .bands
        .iter()
        .filter(|b| b.enabled)
        .take(MAX_EQ_BANDS)
        .map(|b| {
            let params = EqBandParams {
                filter_type: b.filter_type,
                freq_hz: b.freq_hz,
                gain_db: b.gain_db,
                q: b.q,
            };
            BiquadCoeffs::from_band(&params, sr)
        })
        .collect();

    let preamp = f64::from(sanitized.preamp_db);
    let mut out = Vec::with_capacity(freqs_hz.len());
    for &freq in freqs_hz {
        if !freq.is_finite() || freq <= 0.0 {
            out.push(0.0);
            continue;
        }
        let clamped = f64::from(freq).clamp(1.0, sr * 0.499);
        let w = 2.0 * PI * clamped / sr;
        let mut total_db = preamp;
        for c in &coeffs {
            total_db += c.magnitude_db(w);
        }
        out.push(if total_db.is_finite() {
            total_db as f32
        } else {
            0.0
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct GainMockDsp {
        gain: f32,
        process_calls: usize,
        reset_calls: usize,
    }

    impl GainMockDsp {
        fn new(gain: f32) -> Self {
            Self {
                gain,
                process_calls: 0,
                reset_calls: 0,
            }
        }
    }

    impl DspProcessor for GainMockDsp {
        fn process(&mut self, interleaved_pcm: &mut [f32], _sample_rate_hz: u32, _channels: u16) {
            self.process_calls += 1;
            for sample in interleaved_pcm.iter_mut() {
                *sample *= self.gain;
            }
        }

        fn reset(&mut self) {
            self.reset_calls += 1;
        }
    }

    fn rms_db(samples: &[f32]) -> f64 {
        let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        let mean = sum_sq / (samples.len().max(1) as f64);
        10.0 * mean.max(1e-24).log10()
    }

    fn measure_sine_gain_db(profile: &EqProfile, freq_hz: f64, amplitude: f32) -> f64 {
        let sr = 48_000_usize;
        let total_frames = 24_000_usize; // 500 ms settle + measurement
        let mut dsp = ParametricEqDsp::from_profile(profile, sr as u32);
        let mut buf = Vec::with_capacity(total_frames * 2);
        for i in 0..total_frames {
            let s = (2.0 * PI * freq_hz * (i as f64) / (sr as f64)).sin() as f32 * amplitude;
            buf.push(s);
            buf.push(s);
        }
        let ref_db = rms_db(&buf[total_frames..]);
        dsp.process(&mut buf, sr as u32, 2);
        let out_db = rms_db(&buf[total_frames..]);
        out_db - ref_db
    }

    #[test]
    fn noop_dsp_leaves_pcm_unchanged() {
        let mut dsp = NoOpDspProcessor {};
        let original = [0.25_f32, -0.5, 0.75, -1.0];
        let mut buffer = original;

        dsp.process(&mut buffer, 48_000, 2);
        assert_eq!(buffer, original);

        dsp.reset();
        dsp.process(&mut buffer, 44_100, 1);
        assert_eq!(buffer, original);
    }

    #[test]
    fn mock_dsp_processes_and_resets() {
        let mut dsp = GainMockDsp::new(0.5);
        let mut buffer = [0.4_f32, -0.8, 1.0, -0.2];

        dsp.process(&mut buffer, 48_000, 2);
        assert_eq!(dsp.process_calls, 1);
        assert_eq!(buffer, [0.2_f32, -0.4, 0.5, -0.1]);

        dsp.reset();
        assert_eq!(dsp.reset_calls, 1);
    }

    #[test]
    fn bypass_is_bit_exact() {
        let profile = EqProfile {
            id: "test".to_string(),
            name: "Bypassed".to_string(),
            enabled: false,
            preamp_db: -6.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz: 1_000.0,
                gain_db: 12.0,
                q: 1.0,
            }],
            limiter_enabled: true,
        };
        let mut dsp = ParametricEqDsp::from_profile(&profile, 48_000);
        let original = [0.123_456_f32, -0.987_654, 1.25, -1.5, 0.0, 0.5];
        let mut buf = original;

        dsp.process(&mut buf, 48_000, 2);
        assert_eq!(
            buf.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
            original.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn peaking_lowshelf_highshelf_match_target_gain_on_sine_waves() {
        let peaking = EqProfile {
            id: "pk".to_string(),
            name: "PK +6".to_string(),
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz: 1_000.0,
                gain_db: 6.0,
                q: 1.4,
            }],
            limiter_enabled: false,
        };
        let measured_pk = measure_sine_gain_db(&peaking, 1_000.0, 0.1);
        assert!(
            (measured_pk - 6.0).abs() < 0.25,
            "peaking gain was {measured_pk}"
        );

        let low_shelf = EqProfile {
            id: "ls".to_string(),
            name: "LS +6".to_string(),
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::LowShelf,
                freq_hz: 200.0,
                gain_db: 6.0,
                q: 0.707,
            }],
            limiter_enabled: false,
        };
        let measured_ls_low = measure_sine_gain_db(&low_shelf, 40.0, 0.1);
        let measured_ls_high = measure_sine_gain_db(&low_shelf, 10_000.0, 0.1);
        assert!(
            (measured_ls_low - 6.0).abs() < 0.4,
            "low shelf @40Hz was {measured_ls_low}"
        );
        assert!(
            measured_ls_high.abs() < 0.2,
            "low shelf @10kHz was {measured_ls_high}"
        );

        let high_shelf = EqProfile {
            id: "hs".to_string(),
            name: "HS -6".to_string(),
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::HighShelf,
                freq_hz: 4_000.0,
                gain_db: -6.0,
                q: 0.707,
            }],
            limiter_enabled: false,
        };
        let measured_hs_high = measure_sine_gain_db(&high_shelf, 14_000.0, 0.1);
        let measured_hs_low = measure_sine_gain_db(&high_shelf, 100.0, 0.1);
        assert!(
            (measured_hs_high + 6.0).abs() < 0.4,
            "high shelf @14kHz was {measured_hs_high}"
        );
        assert!(
            measured_hs_low.abs() < 0.2,
            "high shelf @100Hz was {measured_hs_low}"
        );
    }

    #[test]
    fn lowpass_highpass_attenuate_stopband() {
        let lp = EqProfile {
            id: "lp".to_string(),
            name: "LP".to_string(),
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::LowPass,
                freq_hz: 1_000.0,
                gain_db: 0.0,
                q: 0.707,
            }],
            limiter_enabled: false,
        };
        assert!(measure_sine_gain_db(&lp, 100.0, 0.1).abs() < 0.2);
        assert!(measure_sine_gain_db(&lp, 10_000.0, 0.1) < -30.0);

        let hp = EqProfile {
            id: "hp".to_string(),
            name: "HP".to_string(),
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::HighPass,
                freq_hz: 1_000.0,
                gain_db: 0.0,
                q: 0.707,
            }],
            limiter_enabled: false,
        };
        assert!(measure_sine_gain_db(&hp, 10_000.0, 0.1).abs() < 0.2);
        assert!(measure_sine_gain_db(&hp, 100.0, 0.1) < -30.0);
    }

    #[test]
    fn soft_limiter_prevents_hard_clipping() {
        let profile = EqProfile {
            id: "lim".to_string(),
            name: "Hot".to_string(),
            enabled: true,
            preamp_db: 12.0,
            bands: Vec::new(),
            limiter_enabled: true,
        };
        let mut dsp = ParametricEqDsp::from_profile(&profile, 48_000);
        let mut buf = vec![0.9_f32, -0.9, 1.5, -2.0, 0.1, -0.1];
        dsp.process(&mut buf, 48_000, 2);

        for sample in &buf {
            assert!(sample.is_finite());
            assert!(sample.abs() < 1.0, "expected < 1.0, got {sample}");
        }
        assert!(soft_limit(f64::NAN) == 0.0);
        assert!((soft_limit(0.5) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn live_handle_updates_and_reset_clears_state() {
        let mut dsp = ParametricEqDsp::new();
        let handle = dsp.handle();

        let boost = EqProfile {
            id: "b".to_string(),
            name: "Boost".to_string(),
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz: 1_000.0,
                gain_db: 6.0,
                q: 1.0,
            }],
            limiter_enabled: false,
        };
        handle.apply_profile(&boost);

        let mut impulse = [1.0_f32, 1.0, 0.0, 0.0, 0.0, 0.0];
        dsp.process(&mut impulse, 48_000, 2);
        assert!(impulse[2].abs() > 0.0);

        dsp.reset();
        let mut zeros = [0.0_f32; 8];
        dsp.process(&mut zeros, 48_000, 2);
        assert!(zeros.iter().all(|&s| s == 0.0));

        // Same topology update preserves state without panicking, and mono/multichannel work.
        let mut tweaked = boost.clone();
        tweaked.bands[0].gain_db = -3.0;
        handle.apply_profile(&tweaked);
        let mut mono = [0.5_f32, -0.5, 0.25];
        dsp.process(&mut mono, 44_100, 1);
        assert!(mono.iter().all(|s| s.is_finite()));

        let mut quad = [0.2_f32, -0.2, 0.3, -0.3];
        dsp.process(&mut quad, 48_000, 4);
        assert!(quad.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn evaluate_response_db_handles_bypass_and_curve() {
        let freqs = [20.0_f32, 100.0, 1_000.0, 10_000.0, 0.0];
        let bypassed = EqProfile::flat();
        assert_eq!(
            evaluate_response_db(&bypassed, 48_000.0, &freqs),
            vec![0.0_f32; freqs.len()]
        );

        let profile = EqProfile {
            id: "eval".to_string(),
            name: "Eval".to_string(),
            enabled: true,
            preamp_db: -2.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz: 1_000.0,
                gain_db: 8.0,
                q: 2.0,
            }],
            limiter_enabled: true,
        };
        let curve = evaluate_response_db(&profile, 48_000.0, &freqs);
        assert_eq!(curve.len(), freqs.len());
        assert!(
            (curve[2] - 6.0).abs() < 0.1,
            "expected ~6 dB at 1 kHz, got {}",
            curve[2]
        );
        assert!((curve[0] + 2.0).abs() < 0.1);
        assert_eq!(curve[4], 0.0);
    }

    #[test]
    fn profile_sanitization_and_non_finite_safety() {
        let dirty = EqProfile {
            id: "   ".to_string(),
            name: "".to_string(),
            enabled: true,
            preamp_db: f32::NAN,
            bands: (0..20)
                .map(|_| EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Peaking,
                    freq_hz: 999_999.0,
                    gain_db: f32::INFINITY,
                    q: -5.0,
                })
                .collect(),
            limiter_enabled: true,
        };
        let clean = dirty.sanitized();
        assert_eq!(clean.id, "custom");
        assert_eq!(clean.name, "Custom");
        assert_eq!(clean.preamp_db, 0.0);
        assert_eq!(clean.bands.len(), MAX_EQ_BANDS);
        assert_eq!(clean.bands[0].freq_hz, EQ_MAX_FREQ_HZ);
        assert_eq!(clean.bands[0].gain_db, 0.0);
        assert_eq!(clean.bands[0].q, EQ_MIN_Q);
    }
}
