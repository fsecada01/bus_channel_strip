// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Punch Module - Combined Clipper + Transient Shaper
//!
//! A professional bus/mastering module designed to achieve louder mixes while
//! preserving perceived energy and punch. This module addresses the common problem
//! where clipping alone results in flat, lifeless mixes.
//!
//! Signal Flow:
//! ```text
//! [Input] -> [Gain] -> [Clipper] -----> [Mix] -> [Output]
//!                         |              ^
//!                    [Oversampling]      |
//!                         |              |
//!                    [Transient] --------+
//!                    Detector/Shaper
//!                    (parallel blend)
//! ```

use crate::oversampler::{Oversampler, HB_NUM_TAPS, STEEP_HB_NUM_TAPS};
use crate::shaping::biquad_coeffs;
// Shared with `TruePeakData`'s GUI-facing floor so the two can never drift.
use crate::spectral::TRUE_PEAK_FLOOR_DB;
use biquad::{Biquad, DirectForm1, Type};
use nice_plug::buffer::Buffer;
use nice_plug::prelude::Enum;

/// Minimum wet-path HPF cutoff. Below this the filter is effectively bypassed
/// (DC-blocking only). Simon-Phillips-style parallel drum submix typically
/// sets this between 120 Hz and 400 Hz to leave low end to the dry path.
const WET_HPF_MIN_HZ: f32 = 20.0;

/// Delay an engaged Punch adds, identical at every oversampling factor: the steep oversampler's
/// longest round trip (16×) rounded up to a whole sample. The wet path is padded up to it and the
/// dry path delayed by it, so parallel blends stay phase-aligned and the host can compensate.
pub const PUNCH_LATENCY_SAMPLES: usize = (STEEP_HB_NUM_TAPS - 1) / 2 + (HB_NUM_TAPS - 1) / 2;

/// Fixed-capacity integer delay line aligning Punch's wet and dry paths.
#[derive(Clone, Copy)]
struct AlignmentDelay {
    buf: [f32; PUNCH_LATENCY_SAMPLES],
    len: usize,
    pos: usize,
}

impl AlignmentDelay {
    fn new(len: usize) -> Self {
        Self {
            buf: [0.0; PUNCH_LATENCY_SAMPLES],
            len: len.min(PUNCH_LATENCY_SAMPLES),
            pos: 0,
        }
    }

    fn set_len(&mut self, len: usize) {
        let len = len.min(PUNCH_LATENCY_SAMPLES);
        if len != self.len {
            self.len = len;
            self.reset();
        }
    }

    fn reset(&mut self) {
        self.buf = [0.0; PUNCH_LATENCY_SAMPLES];
        self.pos = 0;
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        if self.len == 0 {
            return input;
        }
        let output = self.buf[self.pos];
        self.buf[self.pos] = input;
        self.pos = if self.pos + 1 == self.len {
            0
        } else {
            self.pos + 1
        };
        output
    }
}

// ============================================================================
// Clipping Mode Enum
// ============================================================================

/// Clipping algorithm modes
#[derive(Clone, Copy, PartialEq, Eq, Debug, Enum, Default)]
pub enum ClipMode {
    /// Hard clip: mathematically cleanest, most transparent for small amounts
    #[default]
    #[name = "Hard"]
    Hard,
    /// Soft clip (tanh): natural compression curve, warmer character
    #[name = "Soft"]
    Soft,
    /// Cubic soft clip: polynomial curve, reduced high-frequency harmonics
    #[name = "Cubic"]
    Cubic,
}

// ============================================================================
// Oversampling Factor Enum
// ============================================================================

/// Oversampling factor for anti-aliasing
#[derive(Clone, Copy, PartialEq, Eq, Debug, Enum, Default)]
pub enum OversamplingFactor {
    /// No oversampling (testing only)
    #[name = "1x"]
    X1,
    /// 4x oversampling - good for real-time mixing (default: good alias suppression at lower CPU cost; user can increase)
    #[default]
    #[name = "4x"]
    X4,
    /// 8x oversampling - recommended default
    #[name = "8x"]
    X8,
    /// 16x oversampling - mastering quality
    #[name = "16x"]
    X16,
}

impl OversamplingFactor {
    /// Get the numeric factor
    pub fn factor(&self) -> usize {
        match self {
            Self::X1 => 1,
            Self::X4 => 4,
            Self::X8 => 8,
            Self::X16 => 16,
        }
    }
}

// ============================================================================
// Envelope Follower for Transient Detection
// ============================================================================

/// Single-pole envelope follower with attack/release
struct EnvelopeFollower {
    envelope: f32,
    attack_coeff: f32,
    release_coeff: f32,
}

impl EnvelopeFollower {
    fn new(sample_rate: f32, attack_ms: f32, release_ms: f32) -> Self {
        Self {
            envelope: 0.0,
            attack_coeff: Self::time_to_coeff(attack_ms, sample_rate),
            release_coeff: Self::time_to_coeff(release_ms, sample_rate),
        }
    }

    #[inline]
    fn time_to_coeff(time_ms: f32, sample_rate: f32) -> f32 {
        if time_ms <= 0.0 {
            1.0
        } else {
            (-1.0 / (time_ms * 0.001 * sample_rate)).exp()
        }
    }

    fn update_times(&mut self, sample_rate: f32, attack_ms: f32, release_ms: f32) {
        self.attack_coeff = Self::time_to_coeff(attack_ms, sample_rate);
        self.release_coeff = Self::time_to_coeff(release_ms, sample_rate);
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let abs_input = input.abs();
        let coeff = if abs_input > self.envelope {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.envelope = coeff * self.envelope + (1.0 - coeff) * abs_input;
        self.envelope
    }

    fn reset(&mut self) {
        self.envelope = 0.0;
    }
}

// ============================================================================
// Transient Detector
// ============================================================================

/// Differential envelope transient detector
/// Uses fast - slow envelope to detect transients
struct TransientDetector {
    fast_envelope: EnvelopeFollower,
    slow_envelope: EnvelopeFollower,
    sensitivity: f32,
    smoothed_transient: f32,
    smoothing_coeff: f32,
}

impl TransientDetector {
    fn new(sample_rate: f32) -> Self {
        // Fast envelope: 0.5ms attack, 5ms release (captures transient onset)
        let fast_envelope = EnvelopeFollower::new(sample_rate, 0.5, 5.0);
        // Slow envelope: 20ms attack, 100ms release (captures body/sustain)
        let slow_envelope = EnvelopeFollower::new(sample_rate, 20.0, 100.0);

        Self {
            fast_envelope,
            slow_envelope,
            sensitivity: 0.5,
            smoothed_transient: 0.0,
            smoothing_coeff: Self::calc_smoothing_coeff(sample_rate, 2.0),
        }
    }

    fn calc_smoothing_coeff(sample_rate: f32, time_ms: f32) -> f32 {
        (-1.0 / (time_ms * 0.001 * sample_rate)).exp()
    }

    fn update_parameters(
        &mut self,
        sample_rate: f32,
        attack_time_ms: f32,
        release_time_ms: f32,
        sensitivity: f32,
    ) {
        // Fast envelope tracks transients
        self.fast_envelope
            .update_times(sample_rate, attack_time_ms * 0.1, attack_time_ms);
        // Slow envelope tracks body
        self.slow_envelope
            .update_times(sample_rate, release_time_ms * 0.2, release_time_ms);
        self.sensitivity = sensitivity;
        // Anti-click smoothing
        self.smoothing_coeff = Self::calc_smoothing_coeff(sample_rate, 1.0);
    }

    /// Process a sample and return transient amount (0.0 to 1.0+)
    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let fast_env = self.fast_envelope.process(input);
        let slow_env = self.slow_envelope.process(input);

        // Differential: transient = how much faster is rising than slow
        let raw_transient = if slow_env > 0.0001 {
            ((fast_env - slow_env) / slow_env).max(0.0)
        } else {
            0.0
        };

        // Apply sensitivity scaling
        let scaled_transient = raw_transient * self.sensitivity * 4.0;

        // Smooth to prevent clicks
        self.smoothed_transient = self.smoothing_coeff * self.smoothed_transient
            + (1.0 - self.smoothing_coeff) * scaled_transient;

        self.smoothed_transient
    }

    fn reset(&mut self) {
        self.fast_envelope.reset();
        self.slow_envelope.reset();
        self.smoothed_transient = 0.0;
    }
}

// ============================================================================
// Clipper Algorithms
// ============================================================================

/// Hard clip: y = clamp(x, -threshold, threshold)
#[inline]
fn hard_clip(input: f32, threshold: f32) -> f32 {
    input.clamp(-threshold, threshold)
}

/// Soft clip using tanh saturation.
///
/// Passes input through up to the knee, then bends towards the threshold. The curve leaves the
/// knee with the same value and slope (1) as the pass-through, so there is no step or corner.
#[inline]
fn soft_clip_tanh(input: f32, threshold: f32, softness: f32) -> f32 {
    let knee = threshold * (1.0 - softness * 0.3);
    let level = input.abs();
    // NaN passes through: `min` below would turn it into a full-level sample.
    if level <= knee || level.is_nan() {
        input
    } else {
        let room = (threshold - knee).max(f32::MIN_POSITIVE);
        let shaped = knee + room * ((level - knee) / room).tanh();
        shaped.min(threshold).copysign(input)
    }
}

/// Cubic soft clip: polynomial curve
#[inline]
fn soft_clip_cubic(input: f32, threshold: f32, softness: f32) -> f32 {
    let knee_start = threshold * (1.0 - softness * 0.5);

    if input.abs() < knee_start {
        input
    } else {
        let sign = input.signum();
        let abs_input = input.abs();

        // Cubic polynomial soft clip
        let x = (abs_input - knee_start) / (threshold - knee_start + 0.0001);
        let x_clamped = x.clamp(0.0, 2.0);

        // Cubic curve: y = x - x^3/3 (maps 0..sqrt(3) to 0..sqrt(3)*2/3)
        let cubic = if x_clamped < 1.0 {
            x_clamped - x_clamped * x_clamped * x_clamped / 3.0
        } else {
            // Beyond the knee, hard limit
            2.0 / 3.0
        };

        let output_range = threshold - knee_start;
        sign * (knee_start + cubic * output_range * 1.5)
    }
}

/// Apply clipping based on mode
#[inline]
pub(crate) fn apply_clipping(input: f32, threshold: f32, softness: f32, mode: ClipMode) -> f32 {
    match mode {
        ClipMode::Hard => {
            if softness > 0.01 {
                // Blend hard with soft for intermediate modes
                let hard = hard_clip(input, threshold);
                let soft = soft_clip_tanh(input, threshold, softness);
                hard * (1.0 - softness) + soft * softness
            } else {
                hard_clip(input, threshold)
            }
        }
        ClipMode::Soft => soft_clip_tanh(input, threshold, softness.max(0.5)),
        ClipMode::Cubic => soft_clip_cubic(input, threshold, softness.max(0.5)),
    }
}

// ============================================================================
// True-Peak Detector (ITU-R BS.1770-4)
// ============================================================================

/// ITU-R BS.1770-4 requires ≥4x oversampling for intersample-peak detection.
const TRUE_PEAK_OS_FACTOR: usize = 4;
/// Hold time (ms) before a peak reading starts decaying.
const TRUE_PEAK_HOLD_MS: f32 = 300.0;
/// Decay rate once the hold period elapses (dB/s), PPM-style.
const TRUE_PEAK_DECAY_DB_PER_S: f32 = 20.0;

/// ITU-R BS.1770-4 true-peak (intersample-peak) detector for a single
/// channel. Peak of a sample interval is `max(|s|)` across the 4 points a
/// 4x `Oversampler` interpolates for it; only `upsample()` is ever called.
struct TruePeakDetector {
    oversampler: Oversampler,
    /// Current metered value in dBTP, with peak-hold-then-decay ballistics.
    held_peak_db: f32,
    /// Samples remaining in the current hold period.
    hold_counter: usize,
    hold_samples: usize,
    decay_db_per_sample: f32,
}

impl TruePeakDetector {
    fn new(sample_rate: f32, max_block_size: usize) -> Self {
        Self {
            oversampler: Oversampler::new_upsample_only(TRUE_PEAK_OS_FACTOR, max_block_size),
            held_peak_db: TRUE_PEAK_FLOOR_DB,
            hold_counter: 0,
            hold_samples: ((sample_rate * TRUE_PEAK_HOLD_MS / 1000.0) as usize).max(1),
            decay_db_per_sample: TRUE_PEAK_DECAY_DB_PER_S / sample_rate.max(1.0),
        }
    }

    /// `idx` is this sample's position within the current block (see
    /// `Oversampler::upsample`).
    #[inline]
    fn process(&mut self, input: f32, idx: usize) {
        let upsampled = self.oversampler.upsample(input, idx);
        let mut block_peak = 0.0f32;
        for &s in upsampled {
            block_peak = block_peak.max(s.abs());
        }
        let block_peak_db = linear_to_db(block_peak);

        if block_peak_db >= self.held_peak_db {
            self.held_peak_db = block_peak_db;
            self.hold_counter = self.hold_samples;
        } else if self.hold_counter > 0 {
            self.hold_counter -= 1;
        } else {
            self.held_peak_db = (self.held_peak_db - self.decay_db_per_sample).max(block_peak_db);
        }
    }

    /// Current metered true-peak value in dBTP.
    fn value_db(&self) -> f32 {
        self.held_peak_db
    }

    fn reset(&mut self) {
        self.oversampler.reset();
        self.held_peak_db = TRUE_PEAK_FLOOR_DB;
        self.hold_counter = 0;
    }
}

// ============================================================================
// Punch Module - Main Processor
// ============================================================================

/// Professional Punch Module: Clipper + Transient Shaper
///
/// Designed to achieve louder mixes while preserving perceived energy and punch.
pub struct PunchModule {
    sample_rate: f32,

    // Clipper parameters
    clip_threshold: f32, // -12dB to 0dB (stored as linear)
    clip_mode: ClipMode, // Hard / Soft / Cubic
    softness: f32,       // 0.0 - 1.0
    oversampling: OversamplingFactor,

    // Transient shaper parameters
    attack: f32,       // -1.0 to +1.0 (cut to boost)
    sustain: f32,      // -1.0 to +1.0
    attack_time: f32,  // 0.1ms - 30ms
    release_time: f32, // 10ms - 500ms
    sensitivity: f32,  // 0.0 - 1.0

    // Global controls
    input_gain: f32,  // Linear gain
    output_gain: f32, // Linear gain
    mix: f32,         // 0.0 - 1.0 dry/wet
    wet_hpf_hz: f32,  // HPF cutoff on wet path only (20 Hz = effectively off)

    // Internal state - per channel (stereo)
    transient_detector_l: TransientDetector,
    transient_detector_r: TransientDetector,
    oversampler_l: Oversampler,
    oversampler_r: Oversampler,
    /// Oversampled-rate padding topping the wet path's delay up to [`PUNCH_LATENCY_SAMPLES`].
    wet_align: [AlignmentDelay; 2],
    /// Base-rate [`PUNCH_LATENCY_SAMPLES`] delay on the dry path (and on the bypass drain).
    dry_align: [AlignmentDelay; 2],

    // Parallel-path HPF — applied to the clipped/shaped wet signal only so
    // Simon-Phillips-style drum submix blends punch/attack energy on top of
    // an unfiltered dry without muddying the low end.
    wet_hpf_l: DirectForm1<f32>,
    wet_hpf_r: DirectForm1<f32>,

    // Metering (for GUI)
    current_gain_reduction: f32,
    /// Worst clipped fraction of the last block.
    block_clip: f32,
    current_transient_activity: f32,
    true_peak_l: TruePeakDetector,
    true_peak_r: TruePeakDetector,
    /// Whether the true-peak meter runs. It only feeds the editor's readout, so
    /// the plugin turns it off while the editor is closed (4x up-sample plus
    /// peak scan per channel per sample, about 6% of the chain). Defaults to on
    /// so standalone use of the module keeps its metering.
    true_peak_enabled: bool,
}

impl PunchModule {
    /// Maximum oversampling factor
    const MAX_OS_FACTOR: usize = 16;
    /// Maximum block size for oversampling buffers
    const MAX_BLOCK_SIZE: usize = 8192;

    /// Create a new Punch module instance
    pub fn new(sample_rate: f32) -> Self {
        let hpf_coeffs = biquad_coeffs(Type::HighPass, sample_rate, WET_HPF_MIN_HZ, 0.707)
            .expect("HighPass with defaults is always valid");

        Self {
            sample_rate,

            // Default clipper settings
            clip_threshold: 0.891, // -1dB
            clip_mode: ClipMode::Hard,
            softness: 0.0,
            oversampling: OversamplingFactor::X4,

            // Default transient shaper settings
            attack: 0.2,         // +20% boost
            sustain: 0.0,        // Neutral
            attack_time: 5.0,    // 5ms
            release_time: 100.0, // 100ms
            sensitivity: 0.5,    // 50%

            // Default global controls
            input_gain: 1.0,
            output_gain: 1.0,
            mix: 1.0,
            wet_hpf_hz: WET_HPF_MIN_HZ,

            // Initialize per-channel state
            transient_detector_l: TransientDetector::new(sample_rate),
            transient_detector_r: TransientDetector::new(sample_rate),
            oversampler_l: Oversampler::new_steep(Self::MAX_OS_FACTOR, Self::MAX_BLOCK_SIZE),
            oversampler_r: Oversampler::new_steep(Self::MAX_OS_FACTOR, Self::MAX_BLOCK_SIZE),
            // Oversamplers start at 1×, where the wet path needs the full padding.
            wet_align: [AlignmentDelay::new(PUNCH_LATENCY_SAMPLES); 2],
            dry_align: [AlignmentDelay::new(PUNCH_LATENCY_SAMPLES); 2],

            wet_hpf_l: DirectForm1::<f32>::new(hpf_coeffs),
            wet_hpf_r: DirectForm1::<f32>::new(hpf_coeffs),

            // Metering
            current_gain_reduction: 0.0,
            block_clip: 0.0,
            current_transient_activity: 0.0,
            true_peak_l: TruePeakDetector::new(sample_rate, Self::MAX_BLOCK_SIZE),
            true_peak_r: TruePeakDetector::new(sample_rate, Self::MAX_BLOCK_SIZE),
            true_peak_enabled: true,
        }
    }

    /// Update all parameters
    #[allow(clippy::too_many_arguments)]
    pub fn update_parameters(
        &mut self,
        // Clipper
        clip_threshold_db: f32,
        clip_mode: ClipMode,
        softness: f32,
        oversampling: OversamplingFactor,
        // Transient shaper
        attack: f32,
        sustain: f32,
        attack_time_ms: f32,
        release_time_ms: f32,
        sensitivity: f32,
        // Global
        input_gain_db: f32,
        output_gain_db: f32,
        mix: f32,
        wet_hpf_hz: f32,
    ) {
        // Convert dB to linear
        self.clip_threshold = db_to_linear(clip_threshold_db);
        self.clip_mode = clip_mode;
        self.softness = softness.clamp(0.0, 1.0);
        self.oversampling = oversampling;

        self.attack = attack.clamp(-1.0, 1.0);
        self.sustain = sustain.clamp(-1.0, 1.0);
        self.attack_time = attack_time_ms.clamp(0.1, 30.0);
        self.release_time = release_time_ms.clamp(10.0, 500.0);
        self.sensitivity = sensitivity.clamp(0.0, 1.0);

        self.input_gain = db_to_linear(input_gain_db);
        self.output_gain = db_to_linear(output_gain_db);
        self.mix = mix.clamp(0.0, 1.0);

        // Recompute HPF coefficients only when cutoff changes, preserving
        // filter state across parameter updates (update_coefficients keeps
        // the state delay line intact → no clicks).
        let new_hpf = wet_hpf_hz.clamp(WET_HPF_MIN_HZ, 1000.0);
        if (new_hpf - self.wet_hpf_hz).abs() > 0.01 {
            self.wet_hpf_hz = new_hpf;
            if let Ok(coeff) = biquad_coeffs(Type::HighPass, self.sample_rate, new_hpf, 0.707) {
                self.wet_hpf_l.update_coefficients(coeff);
                self.wet_hpf_r.update_coefficients(coeff);
            }
        }

        // Update oversamplers
        let os_factor = self.oversampling.factor();
        self.oversampler_l.set_factor(os_factor);
        self.oversampler_r.set_factor(os_factor);
        let padding = ((PUNCH_LATENCY_SAMPLES as f32 - self.oversampler_l.latency_samples())
            * os_factor as f32)
            .round() as usize;
        for align in &mut self.wet_align {
            align.set_len(padding);
        }

        // Update transient detectors at NATIVE sample rate.
        // Detection now runs pre-oversampling, so time constants are calibrated
        // to the native rate. Using oversampled rate would make them too fast
        // (e.g., 8x oversampled at 44.1kHz would be ~353kHz rate).
        self.transient_detector_l.update_parameters(
            self.sample_rate,
            self.attack_time,
            self.release_time,
            self.sensitivity,
        );
        self.transient_detector_r.update_parameters(
            self.sample_rate,
            self.attack_time,
            self.release_time,
            self.sensitivity,
        );
    }

    /// Process a stereo buffer in-place.
    ///
    /// Signal path (pumping-free design):
    ///   Input → InputGain → TransientShape → Oversample → Clip → Downsample → Mix → OutputGain
    ///
    /// The transient detector runs at the NATIVE sample rate on the pre-clip signal.
    /// Gain adjustment is applied BEFORE oversampling, so the clipper naturally
    /// limits any resulting peaks. This eliminates post-clip time-varying gain
    /// modulation, which was the root cause of the pumping artifacts.
    pub fn process(&mut self, buffer: &mut Buffer) {
        let os_factor = self.oversampling.factor();
        let mut temp_os_buffer = [0.0f32; Self::MAX_OS_FACTOR];

        let mut max_gr = 0.0f32;
        let mut max_transient = 0.0f32;

        for (sample_idx, mut channel_samples) in buffer.iter_samples().enumerate() {
            // Stack-allocated channel pointer array — no Vec, no heap allocation on the audio thread.
            // SAFETY: each pointer is derived from a valid `&mut f32` reference within this
            // sample block. Channels are processed sequentially, so no aliasing occurs.
            let mut channel_ptrs: [*mut f32; 2] = [std::ptr::null_mut(); 2];
            let mut num_channels = 0_usize;
            for s in channel_samples.iter_mut() {
                if num_channels < 2 {
                    channel_ptrs[num_channels] = s as *mut f32;
                    num_channels += 1;
                }
            }

            for ch_idx in 0..num_channels {
                // SAFETY: channel_ptrs[ch_idx] was assigned from a valid mutable reference
                // and remains valid for the duration of this loop body.
                let sample_ptr = channel_ptrs[ch_idx];
                let sample = unsafe { *sample_ptr };

                // 1. Apply input gain
                let gained = sample * self.input_gain;
                let dry = self.dry_align[ch_idx].process(gained);

                let (oversampler, transient_detector) = if ch_idx == 0 {
                    (&mut self.oversampler_l, &mut self.transient_detector_l)
                } else {
                    (&mut self.oversampler_r, &mut self.transient_detector_r)
                };

                // 2. Detect transients at NATIVE sample rate on the pre-clip signal.
                //    Operating pre-clip avoids the feedback loop where clipping changes
                //    the envelope the detector is tracking.
                let transient_amount = transient_detector.process(gained);
                max_transient = max_transient.max(transient_amount);

                // 3. Apply transient shaping gain PRE-CLIP.
                //    Because the gain change happens before the clipper, any resulting
                //    peaks are naturally limited by the clipper — no pumping.
                let pre_clip = if self.attack.abs() > 0.001 || self.sustain.abs() > 0.001 {
                    let t = transient_amount.min(1.0);
                    // Transient (fast-onset) gain: boost/cut on signal attacks
                    let transient_mult = 1.0 + t * self.attack * 0.5;
                    // Sustain (slow-decay) gain: boost/cut on held portions
                    let sustain_mult = 1.0 + (1.0 - t) * self.sustain * 0.3;
                    // Blend based on transient amount; clamp to prevent extreme levels
                    let gain = (transient_mult * t + sustain_mult * (1.0 - t)).clamp(0.25, 2.0);
                    gained * gain
                } else {
                    gained
                };

                // 4. Oversample → Clip → Downsample
                let upsampled = oversampler.upsample(pre_clip, sample_idx);

                for (os_idx, &os_sample) in upsampled.iter().enumerate() {
                    let clipped = apply_clipping(
                        os_sample,
                        self.clip_threshold,
                        self.softness,
                        self.clip_mode,
                    );

                    // Gain reduction metering
                    if os_sample.abs() > 0.0001 {
                        let gr = (os_sample.abs() - clipped.abs()) / os_sample.abs();
                        max_gr = max_gr.max(gr);
                    }

                    temp_os_buffer[os_idx] = self.wet_align[ch_idx].process(clipped);
                }

                let processed = oversampler.downsample(&temp_os_buffer[..os_factor], sample_idx);

                // 5. Apply wet-path HPF so the parallel blend adds attack/punch
                //    without muddying the dry signal's low end. When cutoff is
                //    at its minimum the filter is effectively a DC-block only.
                let wet_hpf = if ch_idx == 0 {
                    &mut self.wet_hpf_l
                } else {
                    &mut self.wet_hpf_r
                };
                let wet = wet_hpf.run(processed);

                // 6. Mix and output
                let mixed = dry * (1.0 - self.mix) + wet * self.mix;
                let output = mixed * self.output_gain;

                // 7. True-peak metering (ITU-R BS.1770-4) on the final output.
                let true_peak_detector = if ch_idx == 0 {
                    &mut self.true_peak_l
                } else {
                    &mut self.true_peak_r
                };
                if self.true_peak_enabled {
                    true_peak_detector.process(output, sample_idx);
                }

                // SAFETY: sample_ptr is valid and aligned (set above from NIH-plug buffer).
                unsafe {
                    *sample_ptr = output;
                }
            }
        }

        self.block_clip = max_gr;

        // Update metering (smoothed)
        self.current_gain_reduction = self.current_gain_reduction * 0.9 + max_gr * 0.1;
        self.current_transient_activity =
            self.current_transient_activity * 0.9 + max_transient * 0.1;
    }

    /// Deepest clipping in the last processed block, dB. 0 = nothing clipped.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn block_clip_db(&self) -> f32 {
        -20.0 * (1.0 - self.block_clip.clamp(0.0, 0.999)).log10()
    }

    /// Delay `buffer` by [`PUNCH_LATENCY_SAMPLES`] without processing it, keeping the latency
    /// reported for an engaged Punch honest while it is out of the rack or the whole plugin is
    /// bypassed. Shares the dry-path delay line, so moving between the two paths is seamless.
    pub fn process_bypassed(&mut self, buffer: &mut Buffer) {
        for (align, samples) in self.dry_align.iter_mut().zip(buffer.as_slice().iter_mut()) {
            for sample in samples.iter_mut() {
                *sample = align.process(*sample);
            }
        }
    }

    /// Reset all internal state
    pub fn reset(&mut self) {
        self.transient_detector_l.reset();
        self.transient_detector_r.reset();
        self.oversampler_l.reset();
        self.oversampler_r.reset();
        for align in self.wet_align.iter_mut().chain(self.dry_align.iter_mut()) {
            align.reset();
        }
        self.current_gain_reduction = 0.0;
        self.block_clip = 0.0;
        self.current_transient_activity = 0.0;
        self.true_peak_l.reset();
        self.true_peak_r.reset();
    }

    /// Like `reset()` but leaves the clipper's oversampler/transient-detector
    /// state untouched — a full `reset()` while bypassed would click when
    /// bypass turns back off.
    pub fn reset_true_peak_meter(&mut self) {
        self.true_peak_l.reset();
        self.true_peak_r.reset();
    }

    /// Enable or disable the true-peak meter. Turning it off clears its history
    /// and reading, so turning it back on starts from the floor instead of
    /// from a stale oversampler state.
    pub fn set_true_peak_enabled(&mut self, enabled: bool) {
        if self.true_peak_enabled && !enabled {
            self.reset_true_peak_meter();
        }
        self.true_peak_enabled = enabled;
    }

    /// Get current gain reduction (0.0 - 1.0) for metering. Used as the
    /// Punch saturation-meter proxy (issue #22).
    pub fn get_gain_reduction(&self) -> f32 {
        self.current_gain_reduction
    }

    /// Decay the saturation-meter proxy toward zero without touching any
    /// other state. `current_gain_reduction` is only updated inside
    /// `process()` (same 0.9/0.1 smoothing factor used there), so while
    /// bypassed it would otherwise freeze at its last reading (issue #22).
    pub fn decay_gain_reduction_meter(&mut self) {
        self.current_gain_reduction *= 0.9;
    }

    /// Get current transient activity (0.0 - 1.0+) for metering.
    /// Reserved for future transient detector visualization.
    #[allow(dead_code)]
    pub fn get_transient_activity(&self) -> f32 {
        self.current_transient_activity
    }

    /// Current true-peak reading (dBTP) for each channel, per ITU-R BS.1770-4.
    pub fn get_true_peak_db(&self) -> (f32, f32) {
        (self.true_peak_l.value_db(), self.true_peak_r.value_db())
    }
}

// ============================================================================
// Utility Functions
// ============================================================================

/// Convert decibels to linear gain
#[inline]
fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// Convert linear gain to decibels
#[inline]
fn linear_to_db(linear: f32) -> f32 {
    if linear > 0.0 {
        20.0 * linear.log10()
    } else {
        -120.0
    }
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oversampler::{design_halfband_kaiser, HB_NUM_TAPS};

    #[test]
    fn test_hard_clip_basic() {
        // Signal below threshold - should pass through
        assert!((hard_clip(0.5, 1.0) - 0.5).abs() < 0.0001);

        // Signal at threshold - should pass through
        assert!((hard_clip(1.0, 1.0) - 1.0).abs() < 0.0001);

        // Signal above threshold - should clip
        assert!((hard_clip(1.5, 1.0) - 1.0).abs() < 0.0001);

        // Negative signal
        assert!((hard_clip(-1.5, 1.0) - (-1.0)).abs() < 0.0001);
    }

    #[test]
    fn test_soft_clip_tanh() {
        // Below threshold should pass through
        let result = soft_clip_tanh(0.3, 1.0, 0.5);
        assert!((result - 0.3).abs() < 0.01);

        // Above threshold should be reduced but not hard clipped
        let result = soft_clip_tanh(1.5, 1.0, 0.5);
        assert!(result < 1.5); // Should be reduced
        assert!(result > 0.8); // But not too much
    }

    /// Sweep every clip mode through its knee: no jumps, never over the threshold, never
    /// falling as the input rises.
    #[test]
    fn test_clip_curves_have_no_jumps() {
        const STEPS: i32 = 20_000;
        // Cubic mode rises at up to 1.5x just above its knee; the others at up to 1x.
        for (mode, max_slope) in [
            (ClipMode::Hard, 1.0_f32),
            (ClipMode::Soft, 1.0),
            (ClipMode::Cubic, 1.5),
        ] {
            for threshold in [0.1_f32, 0.5, 1.0] {
                for softness in [0.0_f32, 0.02, 0.3, 0.5, 0.8, 1.0] {
                    let step = 4.0 * threshold / STEPS as f32;
                    let mut previous = apply_clipping(-2.0 * threshold, threshold, softness, mode);
                    let mut previous_rise = None;
                    for i in 1..=STEPS {
                        let x = -2.0 * threshold + i as f32 * step;
                        let y = apply_clipping(x, threshold, softness, mode);
                        let rise = y - previous;
                        let at = format!("{mode:?} t={threshold} s={softness} x={x}");
                        assert!(
                            rise <= step * max_slope * 1.01 + 1e-6,
                            "jump {rise} at {at}"
                        );
                        assert!(rise >= -1e-6, "falls by {rise} at {at}");
                        assert!(y.abs() <= threshold + 1e-6, "{y} over threshold at {at}");
                        // Soft mode has no corner either: its slope changes gradually.
                        if let (ClipMode::Soft, Some(last)) = (mode, previous_rise) {
                            let bend: f32 = rise - last;
                            assert!(bend.abs() <= step * 0.05, "corner {bend} at {at}");
                        }
                        previous_rise = Some(rise);
                        previous = y;
                    }
                }
            }
        }
    }

    #[test]
    fn test_soft_clip_passes_nan_through() {
        assert!(soft_clip_tanh(f32::NAN, 1.0, 0.5).is_nan());
    }

    #[test]
    fn test_soft_clip_cubic() {
        // Below knee should pass through
        let result = soft_clip_cubic(0.3, 1.0, 0.5);
        assert!((result - 0.3).abs() < 0.01);

        // In knee region should be smoothly limited
        let result = soft_clip_cubic(1.2, 1.0, 0.5);
        assert!(result <= 1.0);
    }

    #[test]
    fn test_envelope_follower() {
        let mut env = EnvelopeFollower::new(44100.0, 1.0, 100.0);

        // Initial state should be 0
        assert!(env.envelope < 0.0001);

        // Process a step input
        for _ in 0..100 {
            env.process(1.0);
        }

        // Envelope should have risen
        assert!(env.envelope > 0.5);
    }

    #[test]
    fn test_transient_detector() {
        let mut detector = TransientDetector::new(44100.0);

        // Process silence
        for _ in 0..100 {
            detector.process(0.0);
        }

        // Sharp transient should trigger detection
        let transient = detector.process(1.0);
        // The first sample after silence should register some transient activity
        // (may be small initially as envelopes need time to respond)

        // Continue with the transient - the peak detection comes shortly after
        let mut max_transient = transient;
        for _ in 0..50 {
            let t = detector.process(1.0);
            max_transient = max_transient.max(t);
        }

        // max_transient should be positive (transient was detected)
        assert!(max_transient > 0.0, "Transient should be detected");

        // Now process much longer sustained signal - detector should settle
        for _ in 0..2000 {
            detector.process(1.0);
        }
        let sustained = detector.process(1.0);

        // After long sustained signal, transient activity should be very low
        // because fast and slow envelopes have converged
        assert!(
            sustained < max_transient,
            "Sustained should be less than peak transient"
        );
    }

    #[test]
    fn test_db_conversion() {
        // 0dB should be 1.0
        assert!((db_to_linear(0.0) - 1.0).abs() < 0.0001);

        // -6dB should be ~0.5
        assert!((db_to_linear(-6.0) - 0.501).abs() < 0.01);

        // +6dB should be ~2.0
        assert!((db_to_linear(6.0) - 1.995).abs() < 0.01);
    }

    // ── True-Peak Detector (ITU-R BS.1770-4) ─────────────────────────────────

    /// A sine at Fs/3 (3 samples/cycle) rarely samples its own true peak, so
    /// this checks the detector recovers closer to the real amplitude than
    /// the raw sample-domain peak does.
    #[test]
    fn test_true_peak_detector_exceeds_sample_domain_peak() {
        let sr = 44_100.0_f32;
        let mut detector = TruePeakDetector::new(sr, 4096);
        let amplitude = 0.9_f32;
        let two_pi = core::f32::consts::TAU;
        let cycle_samples = 3.0_f32;

        let mut raw_sample_peak = 0.0f32;
        let n = 300;
        for idx in 0..n {
            let x = amplitude * (two_pi * idx as f32 / cycle_samples).sin();
            raw_sample_peak = raw_sample_peak.max(x.abs());
            detector.process(x, idx % 4096);
        }

        assert!(
            raw_sample_peak < 0.85,
            "raw sample peak should understate the true amplitude, got {raw_sample_peak}"
        );

        let true_peak_db = detector.value_db();
        let raw_sample_peak_db = linear_to_db(raw_sample_peak);
        assert!(
            true_peak_db > raw_sample_peak_db,
            "true-peak reading ({true_peak_db} dBTP) should exceed the raw sample peak \
             ({raw_sample_peak_db} dBTP) for an intersample-peak signal"
        );
        let expected_db = linear_to_db(amplitude);
        assert!(
            (true_peak_db - expected_db).abs() < 1.0,
            "true-peak reading ({true_peak_db} dBTP) should be close to the actual \
             amplitude ({expected_db} dBTP)"
        );
    }

    #[test]
    fn test_true_peak_detector_starts_at_floor() {
        let detector = TruePeakDetector::new(44_100.0, 512);
        assert!(
            (detector.value_db() - TRUE_PEAK_FLOOR_DB).abs() < 0.01,
            "Fresh detector should start at the floor, got {}",
            detector.value_db()
        );
    }

    #[test]
    fn test_true_peak_detector_holds_then_decays() {
        let sr = 44_100.0_f32;
        let mut detector = TruePeakDetector::new(sr, 512);

        // Group delay through the cascaded FIRs means the peak doesn't
        // appear until several samples after the impulse.
        detector.process(0.99, 0);
        for idx in 1..50 {
            detector.process(0.0, idx);
        }
        let peak_after_hit = detector.value_db();
        assert!(
            peak_after_hit > -6.0,
            "should register a near-0dBTP hit after the FIR group delay, got {peak_after_hit}"
        );

        // Still within the hold window — should not have decayed.
        for idx in 50..60 {
            detector.process(0.0, idx % 512);
        }
        assert!(
            (detector.value_db() - peak_after_hit).abs() < 0.01,
            "value should be held steady shortly after the peak"
        );

        // Past the hold window: 10k extra samples at 20 dB/s guarantees >3 dB decay.
        let hold_samples = (sr * TRUE_PEAK_HOLD_MS / 1000.0) as usize;
        for idx in 0..(hold_samples + 10_000) {
            detector.process(0.0, idx % 512);
        }
        assert!(
            detector.value_db() < peak_after_hit - 3.0,
            "value should have decayed well below the initial peak after hold+decay, \
             got {} (was {peak_after_hit})",
            detector.value_db()
        );
    }

    /// Regression for the module-level bypass path (lib.rs calls this
    /// instead of `process()` when `punch_bypass` is on) — without it the
    /// GUI saturation meter freezes at its last reading forever (issue #22
    /// review).
    #[test]
    fn test_punch_module_decay_gain_reduction_meter_reduces_toward_zero() {
        let mut m = PunchModule::new(44100.0);
        m.current_gain_reduction = 0.8;

        for _ in 0..100 {
            m.decay_gain_reduction_meter();
        }
        let level = m.get_gain_reduction();
        assert!(
            level < 1e-3,
            "expected gain-reduction meter to have decayed near zero after 100 calls, got {level}"
        );
    }

    #[test]
    fn test_true_peak_detector_reset() {
        let mut detector = TruePeakDetector::new(44_100.0, 512);
        detector.process(0.99, 0);
        for idx in 1..50 {
            detector.process(0.0, idx);
        }
        assert!(detector.value_db() > TRUE_PEAK_FLOOR_DB + 1.0);

        detector.reset();
        assert!(
            (detector.value_db() - TRUE_PEAK_FLOOR_DB).abs() < 0.01,
            "reset() should return the detector to the floor"
        );
    }

    #[test]
    fn test_punch_module_true_peak_getter_reports_hot_signal() {
        let sr = 44_100.0_f32;
        let mut punch = PunchModule::new(sr);
        punch.update_parameters(
            -1.0,
            ClipMode::Hard,
            0.0,
            OversamplingFactor::X4,
            0.0,
            0.0,
            5.0,
            100.0,
            0.5,
            0.0,
            0.0,
            1.0,
            20.0,
        );

        let n = 256;
        let mut l: Vec<f32> = (0..n)
            .map(|i| 0.95 * (core::f32::consts::TAU * 3.0 * i as f32 / n as f32).sin())
            .collect();
        let mut r = l.clone();
        let mut buf = Buffer::default();
        unsafe {
            buf.set_slices(n, |ss| {
                ss.clear();
                ss.push(&mut l);
                ss.push(&mut r);
            });
        }
        punch.process(&mut buf);

        let (peak_l, peak_r) = punch.get_true_peak_db();
        assert!(
            peak_l > -6.0 && peak_r > -6.0,
            "a near-full-scale sine driven through the clipper should report a \
             true-peak reading close to its ceiling, got L={peak_l} R={peak_r}"
        );
    }

    #[test]
    fn test_true_peak_meter_disabled_leaves_audio_untouched_and_reading_at_floor() {
        let sr = 44_100.0_f32;
        let n = 256;
        let params = |p: &mut PunchModule| {
            p.update_parameters(
                -1.0,
                ClipMode::Hard,
                0.0,
                OversamplingFactor::X4,
                0.0,
                0.0,
                5.0,
                100.0,
                0.5,
                0.0,
                0.0,
                1.0,
                20.0,
            )
        };
        let sine: Vec<f32> = (0..n)
            .map(|i| 0.95 * (core::f32::consts::TAU * 3.0 * i as f32 / n as f32).sin())
            .collect();
        let run = |punch: &mut PunchModule| -> Vec<f32> {
            let mut l = sine.clone();
            let mut r = sine.clone();
            let mut buf = Buffer::default();
            unsafe {
                buf.set_slices(n, |ss| {
                    ss.clear();
                    ss.push(&mut l);
                    ss.push(&mut r);
                });
            }
            punch.process(&mut buf);
            l
        };

        let mut on = PunchModule::new(sr);
        params(&mut on);
        let out_on = run(&mut on);

        let mut off = PunchModule::new(sr);
        params(&mut off);
        off.set_true_peak_enabled(false);
        let out_off = run(&mut off);

        assert_eq!(out_on, out_off, "the meter must not change the audio path");
        let (pl, pr) = off.get_true_peak_db();
        assert_eq!((pl, pr), (TRUE_PEAK_FLOOR_DB, TRUE_PEAK_FLOOR_DB));

        // Turning it back on resumes metering from the floor.
        off.set_true_peak_enabled(true);
        run(&mut off);
        let (pl, pr) = off.get_true_peak_db();
        assert!(
            pl > -6.0 && pr > -6.0,
            "metering should resume, got L={pl} R={pr}"
        );
    }

    #[test]
    fn test_reset_true_peak_meter_returns_to_floor_without_disturbing_clipper() {
        let sr = 44_100.0_f32;
        let mut punch = PunchModule::new(sr);
        punch.update_parameters(
            -1.0,
            ClipMode::Hard,
            0.0,
            OversamplingFactor::X4,
            0.0,
            0.0,
            5.0,
            100.0,
            0.5,
            0.0,
            0.0,
            1.0,
            20.0,
        );

        let n = 256;
        let mut l: Vec<f32> = (0..n)
            .map(|i| 0.95 * (core::f32::consts::TAU * 3.0 * i as f32 / n as f32).sin())
            .collect();
        let mut r = l.clone();
        let mut buf = Buffer::default();
        unsafe {
            buf.set_slices(n, |ss| {
                ss.clear();
                ss.push(&mut l);
                ss.push(&mut r);
            });
        }
        punch.process(&mut buf);
        let (peak_l, _) = punch.get_true_peak_db();
        assert!(
            peak_l > TRUE_PEAK_FLOOR_DB + 1.0,
            "sanity: hot signal should register above the floor before reset"
        );

        punch.reset_true_peak_meter();
        let (peak_l, peak_r) = punch.get_true_peak_db();
        assert!(
            (peak_l - TRUE_PEAK_FLOOR_DB).abs() < 0.01
                && (peak_r - TRUE_PEAK_FLOOR_DB).abs() < 0.01,
            "reset_true_peak_meter() should bring both channels back to the floor, \
             got L={peak_l} R={peak_r}"
        );
    }

    #[test]
    fn test_punch_module_creation() {
        let punch = PunchModule::new(44100.0);
        assert!((punch.clip_threshold - 0.891).abs() < 0.01); // -1dB
        assert_eq!(punch.clip_mode, ClipMode::Hard);
    }

    #[test]
    fn test_punch_module_update_parameters() {
        let mut punch = PunchModule::new(44100.0);

        punch.update_parameters(
            -3.0,                   // threshold
            ClipMode::Soft,         // mode
            0.5,                    // softness
            OversamplingFactor::X4, // oversampling
            0.5,                    // attack
            -0.2,                   // sustain
            10.0,                   // attack_time
            200.0,                  // release_time
            0.7,                    // sensitivity
            0.0,                    // input gain
            0.0,                    // output gain
            1.0,                    // mix
            20.0,                   // wet HPF (off)
        );

        assert_eq!(punch.clip_mode, ClipMode::Soft);
        assert!((punch.softness - 0.5).abs() < 0.001);
        assert!((punch.attack - 0.5).abs() < 0.001);
    }

    #[test]
    fn test_oversampler_factor_1() {
        let mut os = Oversampler::new(16, 1024);
        os.set_factor(1);

        let input = 0.5;
        let upsampled = os.upsample(input, 0);
        assert_eq!(upsampled.len(), 1);
        assert!((upsampled[0] - input).abs() < 0.001);

        // Copy values before calling downsample to avoid borrow conflict
        let upsampled_copy: Vec<f32> = upsampled.to_vec();
        let result = os.downsample(&upsampled_copy, 0);
        assert!((result - input).abs() < 0.001);
    }

    #[test]
    fn test_oversampler_factor_4() {
        let mut os = Oversampler::new(16, 1024);
        os.set_factor(4);

        let input = 1.0;
        let upsampled = os.upsample(input, 1); // idx 1 to test interpolation
        assert_eq!(upsampled.len(), 4);

        // All values should be reasonable
        for &val in upsampled {
            assert!(val.abs() <= 2.1);
        }
    }

    #[test]
    fn test_halfband_kaiser_design_properties() {
        let c = design_halfband_kaiser(8.0);
        // Center tap should dominate and approach 0.5 after normalization
        let center = HB_NUM_TAPS / 2;
        assert!(c[center] > 0.4 && c[center] < 0.6);
        // Halfband property: every other tap from center is zero.
        for (n, &v) in c.iter().enumerate() {
            let offset = n as i32 - center as i32;
            if offset != 0 && offset.unsigned_abs() % 2 == 0 {
                assert!(v.abs() < 1.0e-6, "tap {n} (offset {offset}) should be 0");
            }
        }
        // DC gain normalized to 1.0
        let sum: f32 = c.iter().sum();
        assert!((sum - 1.0).abs() < 1.0e-5);
        // Symmetric
        for k in 0..center {
            assert!((c[k] - c[HB_NUM_TAPS - 1 - k]).abs() < 1.0e-6);
        }
    }

    #[test]
    fn test_oversampler_dc_passthrough() {
        // After filter settles, a DC input should pass through at ~unity gain
        // through an upsample→downsample roundtrip.
        let mut os = Oversampler::new(16, 256);
        os.set_factor(4);

        let mut last = 0.0;
        for idx in 0..200 {
            let up = os.upsample(1.0, idx);
            let up_copy: [f32; 4] = [up[0], up[1], up[2], up[3]];
            last = os.downsample(&up_copy, idx);
        }
        // After steady state, unity gain at DC.
        assert!(
            (last - 1.0).abs() < 0.01,
            "DC roundtrip should be ~1.0, got {last}"
        );
    }

    #[test]
    fn test_oversampler_roundtrip_lowfreq_fidelity() {
        // A 1 kHz sine at 44.1 kHz should roundtrip with minimal attenuation.
        let mut os = Oversampler::new(16, 1024);
        os.set_factor(4);
        let sr = 44_100.0_f32;
        let freq = 1_000.0_f32;
        let two_pi = core::f32::consts::TAU;

        // Warm up filters past the FIR group delay.
        for idx in 0..200 {
            let x = (two_pi * freq * idx as f32 / sr).sin();
            let up = os.upsample(x, idx);
            let up_copy: [f32; 4] = [up[0], up[1], up[2], up[3]];
            let _ = os.downsample(&up_copy, idx);
        }

        // Measure peak magnitude of output over a full cycle.
        let mut max_out: f32 = 0.0;
        for idx in 200..400 {
            let x = (two_pi * freq * idx as f32 / sr).sin();
            let up = os.upsample(x, idx);
            let up_copy: [f32; 4] = [up[0], up[1], up[2], up[3]];
            let y = os.downsample(&up_copy, idx);
            max_out = max_out.max(y.abs());
        }
        // Passband fidelity: 1 kHz is far below the halfband cutoff (Fs/4 =
        // 11 kHz native), so magnitude should be essentially unity.
        assert!(
            max_out > 0.95 && max_out < 1.05,
            "1 kHz roundtrip magnitude out of range: {max_out}"
        );
    }

    /// Evaluate |H(e^{jw})| of the FIR at normalized radian frequency w.
    fn fir_mag(coeffs: &[f32; HB_NUM_TAPS], w: f32) -> f32 {
        let mut re = 0.0_f32;
        let mut im = 0.0_f32;
        for (n, &v) in coeffs.iter().enumerate() {
            let phase = w * n as f32;
            re += v * phase.cos();
            im -= v * phase.sin();
        }
        (re * re + im * im).sqrt()
    }

    #[test]
    fn test_halfband_freq_response() {
        let c = design_halfband_kaiser(8.0);
        let pi = core::f32::consts::PI;
        // DC: unity passband
        let h_dc = fir_mag(&c, 0.0);
        assert!(
            (h_dc - 1.0).abs() < 0.01,
            "|H(0)| should be ~1.0, got {h_dc}"
        );
        // Cutoff (π/2): halfband filters pass through at exactly 0.5
        let h_half = fir_mag(&c, pi * 0.5);
        assert!(
            (h_half - 0.5).abs() < 0.05,
            "|H(π/2)| should be ~0.5, got {h_half}"
        );
        // Nyquist (π): halfband zero
        let h_nyq = fir_mag(&c, pi);
        assert!(h_nyq < 1.0e-4, "|H(π)| should be ~0, got {h_nyq}");
        // Well into the stopband (0.8π): expect significant attenuation
        // relative to linear interpolation's ~-13 dB at Nyquist.
        let h_sb = fir_mag(&c, 0.8 * pi);
        assert!(
            h_sb < 0.1,
            "|H(0.8π)| should be in stopband (<0.1), got {h_sb}"
        );
    }

    const ALL_FACTORS: [OversamplingFactor; 4] = [
        OversamplingFactor::X1,
        OversamplingFactor::X4,
        OversamplingFactor::X8,
        OversamplingFactor::X16,
    ];

    /// Punch with a 0 dB ceiling and no transient shaping, so quiet signals pass unclipped.
    fn transparent_punch(sr: f32, oversampling: OversamplingFactor, mix: f32) -> PunchModule {
        let mut punch = PunchModule::new(sr);
        punch.update_parameters(
            0.0,
            ClipMode::Hard,
            0.0,
            oversampling,
            0.0,
            0.0,
            5.0,
            100.0,
            0.5,
            0.0,
            0.0,
            mix,
            WET_HPF_MIN_HZ,
        );
        punch
    }

    /// Runs `input` through both channels and returns the left output.
    fn run(punch: &mut PunchModule, input: &[f32], bypassed: bool) -> Vec<f32> {
        let mut l = input.to_vec();
        let mut r = input.to_vec();
        {
            let mut buf = Buffer::default();
            unsafe {
                buf.set_slices(input.len(), |ss| {
                    ss.clear();
                    ss.push(&mut l);
                    ss.push(&mut r);
                });
            }
            if bypassed {
                punch.process_bypassed(&mut buf);
            } else {
                punch.process(&mut buf);
            }
        }
        l
    }

    fn sine(amp: f32, freq: f32, sr: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| amp * (core::f32::consts::TAU * freq * n as f32 / sr).sin())
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn test_impulse_lands_at_reported_latency_for_every_factor() {
        for factor in ALL_FACTORS {
            let mut punch = transparent_punch(48_000.0, factor, 1.0);
            let mut input = vec![0.0; 1024];
            input[10] = 0.25;
            let out = run(&mut punch, &input, false);
            let peak = out
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .unwrap()
                .0;
            assert_eq!(
                peak,
                10 + PUNCH_LATENCY_SAMPLES,
                "{}x: impulse peak landed at {peak}",
                factor.factor()
            );
        }
    }

    #[test]
    fn test_parallel_blend_does_not_comb_filter() {
        // 1336 Hz was the first comb notch of the unaligned 4× path (16.5 samples at 44.1 kHz).
        let sr = 44_100.0;
        for factor in ALL_FACTORS {
            for freq in [1000.0, 1336.0, 2909.0, 9000.0] {
                let mut punch = transparent_punch(sr, factor, 0.5);
                let input = sine(0.03, freq, sr, 8192);
                let out = run(&mut punch, &input, false);
                let gain_db = 20.0 * (rms(&out[2048..]) / rms(&input[2048..])).log10();
                assert!(
                    gain_db.abs() < 0.5,
                    "{}x at {freq} Hz: 50% blend changed the level by {gain_db:.2} dB",
                    factor.factor()
                );
            }
        }
    }

    #[test]
    fn test_oversampled_wet_path_is_flat_to_19khz_at_44k() {
        let sr = 44_100.0;
        for factor in [
            OversamplingFactor::X4,
            OversamplingFactor::X8,
            OversamplingFactor::X16,
        ] {
            for freq in [16_000.0, 19_000.0] {
                let mut punch = transparent_punch(sr, factor, 1.0);
                let input = sine(0.03, freq, sr, 8192);
                let out = run(&mut punch, &input, false);
                let gain_db = 20.0 * (rms(&out[2048..]) / rms(&input[2048..])).log10();
                assert!(
                    gain_db.abs() < 0.3,
                    "{}x at {freq} Hz: {gain_db:.2} dB",
                    factor.factor()
                );
            }
        }
    }

    #[test]
    fn test_bypassed_drain_delays_by_reported_latency() {
        let mut punch = transparent_punch(48_000.0, OversamplingFactor::X8, 1.0);
        let input: Vec<f32> = (1..=512).map(|n| n as f32 / 512.0).collect();
        let out = run(&mut punch, &input, true);
        assert!(out[..PUNCH_LATENCY_SAMPLES].iter().all(|&s| s == 0.0));
        assert_eq!(
            &out[PUNCH_LATENCY_SAMPLES..],
            &input[..input.len() - PUNCH_LATENCY_SAMPLES]
        );
    }
}
