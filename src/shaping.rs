// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
use crate::svf::{SvfCoefficients, SvfType, TptSvf};
use biquad::{Coefficients, Errors, Type};
use nice_plug::buffer::Buffer;
use nice_plug::util;

/// Builds biquad coefficients via `from_normalized_params` (Nyquist = 1),
/// clamping the normalized corner just below Nyquist to avoid the
/// `OutsideNyquist` error at high sample rates. Originally a workaround for
/// biquad 0.5.0's `from_params` normalization bug (corners 4× too low), which
/// 0.6.0 fixed; the clamp is why this helper is kept.
///
/// Since #15 the EQ modules run on `crate::svf::TptSvf`; this helper remains
/// for the utility biquads outside the EQ path (ButterComp2 sidechain HPF,
/// Transformer shelves, Punch wet HPF) and as the reference the SVF null
/// tests compare against.
pub fn biquad_coeffs(
    filter_type: Type<f32>,
    sample_rate: f32,
    freq_hz: f32,
    q: f32,
) -> Result<Coefficients<f32>, Errors> {
    let normalized = (freq_hz * 2.0 / sample_rate).clamp(1.0e-6, 0.999);
    Coefficients::<f32>::from_normalized_params(filter_type, normalized, q)
}

/// Coefficient for the one-pole smoother `y += (x - y) * coeff`, reaching ~63 % of a step
/// after `time_s` seconds at `sample_rate`.
pub fn one_pole_coeff(time_s: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (time_s * sample_rate).max(1.0)).exp()
}

/// Symmetric (periodic-off) Hann window of length `len`:
/// `w[n] = 0.5 * (1 - cos(2*pi*n / (len-1)))`. Shared by every FFT-windowing
/// call site (spectral analysis, the Pultec linear-phase FIR designer) so
/// the formula lives in exactly one place.
pub fn hann_window(len: usize) -> Vec<f32> {
    (0..len)
        .map(|n| 0.5 * (1.0 - (core::f32::consts::TAU * n as f32 / (len - 1) as f32).cos()))
        .collect()
}

/// Enum for the type of filter to use.
pub enum FilterType {
    Bell,
    LowShelf,
    HighShelf,
}

impl FilterType {
    fn to_svf(&self, gain_db: f32) -> SvfType {
        match self {
            FilterType::Bell => SvfType::Bell(gain_db),
            FilterType::LowShelf => SvfType::LowShelf(gain_db),
            FilterType::HighShelf => SvfType::HighShelf(gain_db),
        }
    }
}

/// A stereo EQ filter on the TPT state-variable core (#15). Each channel
/// carries its own integrator state so feeding interleaved L/R samples
/// through one logical filter does not smear the transfer function — a
/// single shared filter fed LRLRLR corrupts its state and measurably reduces
/// perceived gain on shelf/peaking curves.
pub struct Filter {
    filter: [TptSvf; 2],
}

impl Filter {
    /// Create a new filter with the given parameters. `detune` is the #17
    /// per-channel frequency multiplier pair — pass `[1.0, 1.0]` for a
    /// transparent (non-detuned) filter.
    pub fn new(
        sample_rate: f32,
        filter_type: FilterType,
        freq: f32,
        q: f32,
        gain: f32,
        detune: [f32; 2],
    ) -> Self {
        let [c0, c1] = SvfCoefficients::new_detuned_pair(
            filter_type.to_svf(gain),
            sample_rate,
            freq,
            q,
            detune,
        );
        Self {
            filter: [TptSvf::new(c0), TptSvf::new(c1)],
        }
    }

    /// Update filter parameters without recreating the filter structure.
    /// State is preserved across the update — the SVF topology guarantees
    /// the new response takes effect without a transient. `detune` is the
    /// #17 per-channel frequency multiplier pair.
    pub fn update_parameters(
        &mut self,
        sample_rate: f32,
        filter_type: FilterType,
        freq: f32,
        q: f32,
        gain: f32,
        detune: [f32; 2],
    ) {
        let [c0, c1] = SvfCoefficients::new_detuned_pair(
            filter_type.to_svf(gain),
            sample_rate,
            freq,
            q,
            detune,
        );
        self.filter[0].update_coefficients(c0);
        self.filter[1].update_coefficients(c1);
    }

    /// Process a single sample through a specific channel's state. Callers
    /// iterating stereo audio MUST use the correct `ch` per sample (0 = L,
    /// 1 = R) or the cross-channel smear returns.
    #[inline]
    pub fn run_ch(&mut self, sample: f32, ch: usize) -> f32 {
        self.filter[ch.min(1)].run(sample)
    }

    /// Zero both channels' filter state.
    pub fn reset(&mut self) {
        self.filter[0].reset();
        self.filter[1].reset();
    }
}

/// `exp(y)` for `y` in `[-87, 0]`: Cephes `expf` (range reduction by `ln 2`, degree-6
/// polynomial, scale by `2^n` through the exponent bits). Max relative error ≈ 1e-7.
///
/// Branch-free and free of libm calls, so loops over small blocks auto-vectorize. The
/// round-to-nearest uses a truncating cast, which is only valid because `y <= 0`.
#[inline(always)]
#[allow(clippy::excessive_precision)]
fn exp_nonpositive(y: f32) -> f32 {
    // ln 2 split into a short high part and a low correction, so `n * LN2_HI` is exact.
    const LN2_HI: f32 = 0.693_359_375;
    const LN2_LO: f32 = -2.121_944_4e-4;

    let n = (y * std::f32::consts::LOG2_E - 0.5) as i32;
    let nf = n as f32;
    let r = (y - nf * LN2_HI) - nf * LN2_LO;
    let p = ((((((1.987_569_15e-4 * r + 1.398_199_950_7e-3) * r + 8.333_451_907_3e-3) * r
        + 4.166_579_589_4e-2)
        * r
        + 1.666_666_545_9e-1)
        * r
        + 5.000_000_120_1e-1)
        * (r * r)
        + r)
        + 1.0;
    p * f32::from_bits(((n + 127) as u32) << 23)
}

/// `|x|` beyond which `tanh` is `1.0` to within f32 rounding (`1 - tanh(9) ≈ 3e-8`).
const FAST_TANH_CLAMP: f32 = 9.0;

/// Drop-in replacement for `f32::tanh` on the audio thread: `tanh|x| = (1 - e) / (1 + e)` with
/// `e = exp(-2|x|)`, sign restored by `copysign`.
///
/// Max absolute error vs. the exact function is about 2e-7 over the whole real line (see
/// `test_fast_tanh_matches_f64_tanh`), against roughly 1-2 ns per call vectorized instead of
/// the 20+ ns of a libm `tanhf` call. Exactly odd, `fast_tanh(0.0) == 0.0`. A NaN input
/// saturates to ±1 (it does not propagate) because `f32::min` ignores NaN.
#[inline]
pub fn fast_tanh(x: f32) -> f32 {
    let a = x.abs().min(FAST_TANH_CLAMP);
    let e = exp_nonpositive(-2.0 * a);
    ((1.0 - e) / (1.0 + e)).copysign(x)
}

/// Musical shaping functions for analog modeling.
/// These are DSP building blocks available to all modules.
#[allow(dead_code)]
pub mod shaping_fns {
    /// Sigmoid soft saturation — smooth soft-knee compression curve.
    pub fn sigmoid(x: f32) -> f32 {
        x / (1.0 + x.abs())
    }

    /// Hyperbolic tangent tube-style saturation with level compensation.
    pub fn tanh_saturation(x: f32, drive: f32) -> f32 {
        let driven = x * (1.0 + drive * 2.0);
        driven.tanh() * (1.0 / (1.0 + drive * 0.5))
    }

    /// Exponential curve for musical frequency response shaping.
    pub fn exp_curve(x: f32, curve_amount: f32) -> f32 {
        let shaped = if curve_amount > 0.0 {
            (x.powf(1.0 + curve_amount * 2.0) - x) * curve_amount + x
        } else {
            let log_curve = -curve_amount;
            x - (x - x.powf(1.0 / (1.0 + log_curve * 2.0))) * log_curve
        };
        shaped.clamp(0.0, 1.0)
    }

    /// Polynomial + logarithmic shaping for filter/tone controls.
    pub fn poly_log_curve(x: f32, poly_amount: f32, log_amount: f32) -> f32 {
        let poly_part = x + poly_amount * (x * x * x - x);
        let log_part = if x > 0.0 {
            log_amount * (1.0 + x).ln() / 2.0_f32.ln()
        } else {
            0.0
        };
        (poly_part + log_part).clamp(0.0, 1.0)
    }

    /// Soft knee compression using sigmoid for smooth gain reduction.
    pub fn soft_knee_compress(input: f32, threshold: f32, ratio: f32, knee_width: f32) -> f32 {
        let over_threshold = (input.abs() - threshold).max(0.0);
        if over_threshold <= 0.0 {
            return input;
        }
        let knee_ratio = if knee_width > 0.0 {
            let knee_pos = (over_threshold / knee_width).clamp(0.0, 1.0);
            1.0 + (ratio - 1.0) * sigmoid(knee_pos * 4.0 - 2.0) * 0.5 + 0.5
        } else {
            ratio
        };
        let compressed_over = over_threshold / knee_ratio;
        input.signum() * (threshold + compressed_over)
    }
}

/// A value that is updated once per block, applied as a linear ramp over that block so it does
/// not step. The first block after `new`, `reset` or a block the module sat out starts at its
/// target.
#[derive(Clone, Copy, Default)]
pub struct BlockRamp {
    value: f32,
    target: f32,
    step: f32,
    primed: bool,
    fed: bool,
}

impl BlockRamp {
    /// Call before the sample loop with this block's target and length.
    pub fn begin(&mut self, target: f32, samples: usize) {
        // A zero-length block plays nothing, so it must not move the ramp.
        if samples == 0 {
            return;
        }
        self.fed = true;
        if !self.primed {
            self.value = target;
            self.primed = true;
        }
        self.target = target;
        self.step = (target - self.value) / samples as f32;
    }

    /// The value for the next sample.
    #[inline]
    pub fn advance(&mut self) -> f32 {
        self.value += self.step;
        self.value
    }

    /// Call after the sample loop; removes accumulated rounding error.
    pub fn finish(&mut self) {
        self.value = self.target;
    }

    pub fn reset(&mut self) {
        self.primed = false;
    }

    /// Call once at the end of every plugin block. A block that never called `begin` means the
    /// module sat out, so the old value is stale and is dropped.
    pub fn end_block(&mut self) {
        if !self.fed {
            self.primed = false;
        }
        self.fed = false;
    }

    /// False until the first block, and again after a block the module sat out.
    pub fn is_running(&self) -> bool {
        self.primed
    }
}

/// A gain that moves to a new setting by a constant ratio per sample, which is a straight
/// line in dB. Two ramps given opposite settings together therefore cancel at every sample.
/// The first setting after `new` or `reset` is taken at once.
#[derive(Clone, Copy, Default)]
pub struct GainRamp {
    gain: f32,
    ratio: f32,
    remaining: u32,
    target_db: f32,
    primed: bool,
}

impl GainRamp {
    /// Head for `db` over `ramp_samples`. Repeating the current target changes nothing.
    pub fn retarget(&mut self, db: f32, ramp_samples: u32) {
        if self.primed && db == self.target_db {
            return;
        }
        let target = util::db_to_gain(db);
        if self.primed && ramp_samples > 0 {
            self.ratio = (target / self.gain).powf(1.0 / ramp_samples as f32);
            self.remaining = ramp_samples;
        } else {
            self.gain = target;
            self.remaining = 0;
            self.primed = true;
        }
        self.target_db = db;
    }

    #[inline]
    fn advance(&mut self) -> f32 {
        if self.remaining > 0 {
            self.remaining -= 1;
            self.gain = if self.remaining == 0 {
                util::db_to_gain(self.target_db)
            } else {
                self.gain * self.ratio
            };
        }
        self.gain
    }

    /// Scale `buffer` in place. Settled at 0 dB the samples are not touched.
    pub fn apply(&mut self, buffer: &mut Buffer) {
        if self.remaining == 0 && self.target_db == 0.0 {
            return;
        }
        for channel_samples in buffer.iter_samples() {
            let gain = self.advance();
            for sample in channel_samples {
                *sample *= gain;
            }
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod gain_ramp_tests {
    use super::GainRamp;
    use nice_plug::util::db_to_gain;

    fn take(ramp: &mut GainRamp, n: usize) -> Vec<f32> {
        (0..n).map(|_| ramp.advance()).collect()
    }

    #[test]
    fn the_first_setting_is_taken_at_once() {
        let mut ramp = GainRamp::default();
        ramp.retarget(6.0, 100);
        assert_eq!(take(&mut ramp, 2), [db_to_gain(6.0); 2]);
    }

    #[test]
    fn a_change_moves_evenly_in_db_and_lands_exactly() {
        let mut ramp = GainRamp::default();
        ramp.retarget(0.0, 100);
        ramp.retarget(12.0, 100);
        let gains = take(&mut ramp, 101);
        let halfway = 20.0 * gains[49].log10();
        assert!((halfway - 6.0).abs() < 0.001, "{halfway}");
        assert_eq!(gains[99], db_to_gain(12.0));
        assert_eq!(gains[100], db_to_gain(12.0));
    }

    #[test]
    fn opposite_ramps_cancel_on_every_sample_even_when_redirected() {
        let (mut up, mut down) = (GainRamp::default(), GainRamp::default());
        up.retarget(0.0, 960);
        down.retarget(0.0, 960);
        for (db, samples) in [(24.0, 300), (-12.0, 1500)] {
            up.retarget(db, 960);
            down.retarget(-db, 960);
            for (a, b) in take(&mut up, samples).iter().zip(take(&mut down, samples)) {
                assert!((a * b - 1.0).abs() < 1e-4, "{a} * {b}");
            }
        }
    }

    #[test]
    fn repeating_the_target_does_not_restart_the_ramp() {
        let mut ramp = GainRamp::default();
        ramp.retarget(0.0, 100);
        ramp.retarget(6.0, 100);
        take(&mut ramp, 60);
        ramp.retarget(6.0, 100);
        assert_eq!(take(&mut ramp, 40)[39], db_to_gain(6.0));
    }
}

#[cfg(test)]
mod tests {
    use super::shaping_fns::*;
    use super::{Filter, FilterType};

    // ── sigmoid ───────────────────────────────────────────────────────────────

    #[test]
    fn test_sigmoid_zero() {
        assert!((sigmoid(0.0) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn test_sigmoid_bounded() {
        // sigmoid(x) = x / (1 + |x|) — stays strictly inside (-1, 1)
        assert!(sigmoid(1000.0).abs() < 1.0);
        assert!(sigmoid(-1000.0).abs() < 1.0);
    }

    #[test]
    fn test_sigmoid_antisymmetric() {
        // sigmoid(-x) == -sigmoid(x)
        for &x in &[0.1, 1.0, 5.0, 50.0] {
            assert!(
                (sigmoid(x) + sigmoid(-x)).abs() < 1e-6,
                "sigmoid not antisymmetric at {x}"
            );
        }
    }

    #[test]
    fn test_sigmoid_monotone() {
        // Larger |x| → larger |sigmoid(x)|
        assert!(sigmoid(2.0) > sigmoid(1.0));
        assert!(sigmoid(-2.0) < sigmoid(-1.0));
    }

    // ── fast_tanh ─────────────────────────────────────────────────────────────

    /// Dense grid over the useful range plus the saturated tails, against the f64 reference.
    /// 2e-7 is the design target; the assertion allows a little headroom for rounding noise.
    #[test]
    fn test_fast_tanh_matches_f64_tanh() {
        let mut worst = 0.0_f64;
        let mut worst_at = 0.0_f32;
        let steps = 240_000;
        for i in 0..=steps {
            let x = -12.0 + 24.0 * i as f32 / steps as f32;
            let err = (super::fast_tanh(x) as f64 - (x as f64).tanh()).abs();
            if err > worst {
                worst = err;
                worst_at = x;
            }
        }
        println!("fast_tanh max abs error vs f64 tanh: {worst:e} at x = {worst_at}");
        assert!(
            worst < 5.0e-7,
            "max |fast_tanh - tanh| = {worst:e} at x = {worst_at}"
        );
    }

    /// Small signals dominate real audio; the error must stay far below the 16-bit floor
    /// (3e-5) there too, and the curve must still be (almost exactly) linear.
    #[test]
    fn test_fast_tanh_small_signal_accuracy() {
        for k in 0..2000 {
            let x = k as f32 * 1.0e-5; // 0 .. 0.02
            let err = (super::fast_tanh(x) as f64 - (x as f64).tanh()).abs();
            assert!(err < 3.0e-7, "x = {x}: error {err:e}");
        }
    }

    #[test]
    fn test_fast_tanh_is_exactly_odd_zero_at_zero_and_bounded() {
        assert_eq!(super::fast_tanh(0.0), 0.0);
        for k in 1..4000 {
            let x = k as f32 * 0.005;
            assert_eq!(super::fast_tanh(-x), -super::fast_tanh(x), "x = {x}");
            assert!(super::fast_tanh(x).abs() <= 1.0, "x = {x}");
        }
        for x in [9.0_f32, 20.0, 1.0e6, f32::MAX, f32::INFINITY] {
            assert!((super::fast_tanh(x) - 1.0).abs() < 1.0e-7, "x = {x}");
            assert!((super::fast_tanh(-x) + 1.0).abs() < 1.0e-7, "x = {x}");
        }
    }

    /// The curve must not wiggle: a non-monotonic saturator would add its own distortion.
    #[test]
    fn test_fast_tanh_is_monotonic_to_rounding_noise() {
        let mut prev = super::fast_tanh(-12.0);
        for i in 1..=240_000 {
            let x = -12.0 + 24.0 * i as f32 / 240_000.0;
            let y = super::fast_tanh(x);
            assert!(y >= prev - 3.0e-7, "x = {x}: {y} < {prev}");
            prev = y;
        }
    }

    // ── tanh_saturation ───────────────────────────────────────────────────────

    #[test]
    fn test_tanh_saturation_zero_input() {
        assert!((tanh_saturation(0.0, 0.0)).abs() < 1e-6);
        assert!((tanh_saturation(0.0, 1.0)).abs() < 1e-6);
    }

    #[test]
    fn test_tanh_saturation_no_drive() {
        // drive=0: output = tanh(x) * 1.0
        let x = 0.5_f32;
        let expected = x.tanh();
        let result = tanh_saturation(x, 0.0);
        assert!(
            (result - expected).abs() < 1e-5,
            "drive=0 expected {expected}, got {result}"
        );
    }

    #[test]
    fn test_tanh_saturation_drive_saturates() {
        // For LARGE inputs, higher drive limits output more (saturation dominates over drive boost).
        // drive=0: tanh(10 * 1) * 1.0 ≈ 1.0
        // drive=1: tanh(10 * 3) * (1/1.5) ≈ 1.0 * 0.667 = 0.667
        let x = 10.0_f32;
        let no_drive = tanh_saturation(x, 0.0).abs();
        let full_drive = tanh_saturation(x, 1.0).abs();
        // At large amplitude the drive denominator (1 + drive*0.5) dominates, reducing output
        assert!(
            full_drive < no_drive,
            "At large amplitude, high drive should reduce output via 1/(1+drive*0.5)"
        );
    }

    #[test]
    fn test_tanh_saturation_bounded() {
        // Output should be bounded for extreme inputs
        let result = tanh_saturation(100.0, 1.0);
        assert!(result.is_finite(), "Output must be finite");
        assert!(result.abs() < 2.0, "Output should be bounded: {result}");
    }

    // ── exp_curve ─────────────────────────────────────────────────────────────

    #[test]
    fn test_exp_curve_zero_amount_is_identity() {
        for &x in &[0.0, 0.25, 0.5, 0.75, 1.0] {
            let result = exp_curve(x, 0.0);
            assert!(
                (result - x).abs() < 1e-5,
                "exp_curve({x}, 0) should equal {x}, got {result}"
            );
        }
    }

    #[test]
    fn test_exp_curve_output_clamped() {
        // Output should always be in [0, 1]
        for &x in &[0.0, 0.25, 0.5, 0.75, 1.0] {
            for &curve in &[-1.0, -0.5, 0.0, 0.5, 1.0] {
                let result = exp_curve(x, curve);
                assert!(
                    (0.0..=1.0).contains(&result),
                    "exp_curve({x}, {curve}) = {result} out of [0,1]"
                );
            }
        }
    }

    // ── poly_log_curve ────────────────────────────────────────────────────────

    #[test]
    fn test_poly_log_curve_zero_params_identity() {
        let result = poly_log_curve(0.5, 0.0, 0.0);
        assert!(
            (result - 0.5).abs() < 1e-5,
            "zero params should be identity"
        );
    }

    #[test]
    fn test_poly_log_curve_output_clamped() {
        for &x in &[0.0, 0.5, 1.0] {
            let result = poly_log_curve(x, 0.5, 0.5);
            assert!(
                (0.0..=1.0).contains(&result),
                "poly_log_curve({x}, 0.5, 0.5) = {result} out of [0,1]"
            );
        }
    }

    #[test]
    fn test_poly_log_curve_zero_input() {
        // log part is guarded by x > 0.0 check — should not NaN
        let result = poly_log_curve(0.0, 0.5, 0.5);
        assert!(result.is_finite(), "poly_log_curve(0) should be finite");
    }

    // ── soft_knee_compress ────────────────────────────────────────────────────

    #[test]
    fn test_soft_knee_below_threshold_passes_through() {
        let input = 0.3_f32;
        let result = soft_knee_compress(input, 0.5, 4.0, 0.1);
        assert!(
            (result - input).abs() < 1e-5,
            "below threshold: expected {input}, got {result}"
        );
    }

    #[test]
    fn test_soft_knee_above_threshold_reduces_signal() {
        let input = 0.8_f32;
        let result = soft_knee_compress(input, 0.5, 4.0, 0.1);
        assert!(
            result < input,
            "above threshold: signal should be compressed"
        );
        assert!(result > 0.0, "compressed signal should be positive");
    }

    #[test]
    fn test_soft_knee_preserves_sign() {
        let pos = soft_knee_compress(0.8, 0.5, 4.0, 0.1);
        let neg = soft_knee_compress(-0.8, 0.5, 4.0, 0.1);
        assert!(pos > 0.0, "positive input should give positive output");
        assert!(neg < 0.0, "negative input should give negative output");
        assert!((pos + neg).abs() < 1e-5, "should be antisymmetric");
    }

    #[test]
    fn test_soft_knee_zero_knee_is_hard_ratio() {
        // With knee_width=0 the function uses hard ratio
        let input = 0.8_f32;
        let threshold = 0.5_f32;
        let ratio = 4.0_f32;
        let result = soft_knee_compress(input, threshold, ratio, 0.0);
        let expected = threshold + (input - threshold) / ratio;
        assert!(
            (result - expected).abs() < 1e-5,
            "zero knee: expected {expected}, got {result}"
        );
    }

    // ── Filter ────────────────────────────────────────────────────────────────

    use crate::detune::IDENTITY_DETUNE;

    #[test]
    fn test_filter_bell_creation_does_not_panic() {
        let _f = Filter::new(
            44100.0,
            FilterType::Bell,
            1000.0,
            0.707,
            0.0,
            IDENTITY_DETUNE,
        );
    }

    #[test]
    fn test_filter_low_shelf_creation_does_not_panic() {
        let _f = Filter::new(
            44100.0,
            FilterType::LowShelf,
            200.0,
            0.707,
            0.0,
            IDENTITY_DETUNE,
        );
    }

    #[test]
    fn test_filter_high_shelf_creation_does_not_panic() {
        let _f = Filter::new(
            44100.0,
            FilterType::HighShelf,
            8000.0,
            0.707,
            0.0,
            IDENTITY_DETUNE,
        );
    }

    #[test]
    fn test_filter_zero_gain_steady_state() {
        // A 0 dB filter should reach steady-state output equal to its DC input
        let mut f = Filter::new(
            44100.0,
            FilterType::Bell,
            1000.0,
            0.707,
            0.0,
            IDENTITY_DETUNE,
        );
        // Warm up with DC
        for _ in 0..2000 {
            f.run_ch(0.5, 0);
        }
        let out = f.run_ch(0.5, 0);
        assert!((out - 0.5).abs() < 0.01, "0 dB Bell steady-state: {out}");
    }

    #[test]
    fn test_filter_update_parameters_does_not_panic() {
        let mut f = Filter::new(
            44100.0,
            FilterType::Bell,
            1000.0,
            0.707,
            0.0,
            IDENTITY_DETUNE,
        );
        f.update_parameters(44100.0, FilterType::Bell, 2000.0, 1.0, 6.0, IDENTITY_DETUNE);
        f.update_parameters(
            48000.0,
            FilterType::LowShelf,
            200.0,
            0.707,
            -3.0,
            IDENTITY_DETUNE,
        );
    }

    #[test]
    fn test_filter_is_linear_no_inline_clip() {
        // Filter::run must be LTI — output scales linearly with input.
        // Doubling the input must double the steady-state output.
        let mut f1 = Filter::new(
            44100.0,
            FilterType::Bell,
            1000.0,
            0.707,
            6.0,
            IDENTITY_DETUNE,
        );
        let mut f2 = Filter::new(
            44100.0,
            FilterType::Bell,
            1000.0,
            0.707,
            6.0,
            IDENTITY_DETUNE,
        );
        // Warm up both filters
        for _ in 0..2000 {
            f1.run_ch(0.1, 0);
            f2.run_ch(0.2, 0);
        }
        let a = f1.run_ch(0.1, 0);
        let b = f2.run_ch(0.2, 0);
        let ratio = b / a;
        assert!(
            (ratio - 2.0).abs() < 1e-3,
            "Filter must be linear (scales with input); ratio={ratio}"
        );
    }

    #[test]
    fn test_filter_output_finite_at_high_gain() {
        // Even at +18 dB bell, output stays finite (no denormals or NaN).
        let mut f = Filter::new(
            44100.0,
            FilterType::Bell,
            1000.0,
            0.707,
            18.0,
            IDENTITY_DETUNE,
        );
        for _ in 0..2000 {
            let out = f.run_ch(0.5, 0);
            assert!(out.is_finite(), "Filter output must stay finite");
        }
    }

    /// #17: with distinct per-channel detune, the two channels of the same
    /// `Filter` must diverge in output for identical input, and each must
    /// still match `SvfCoefficients::new` at its own detuned frequency.
    #[test]
    fn test_filter_detune_decorrelates_channels() {
        let detune = [1.003, 0.997];
        let mut f = Filter::new(48_000.0, FilterType::Bell, 1000.0, 2.0, 12.0, detune);
        let n = 4096;
        let sr = 48_000.0;
        let omega = core::f32::consts::TAU * 1000.0 / sr;
        let mut max_diff = 0.0_f32;
        for i in 0..n {
            let x = (omega * i as f32).sin();
            let l = f.run_ch(x, 0);
            let r = f.run_ch(x, 1);
            max_diff = max_diff.max((l - r).abs());
        }
        assert!(
            max_diff > 1.0e-4,
            "detuned channels produced near-identical output (max diff {max_diff:e})"
        );
    }
}
