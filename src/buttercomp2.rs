// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
use crate::oversampler::{saturation_os_factor, Oversampler, SATURATION_OS_MAX_FACTOR};
use crate::saturation_xfade::SatDryPath;
use crate::shaping::{biquad_coeffs, BlockRamp};
use biquad::{Biquad, DirectForm1, Type};
use nice_plug::buffer::Buffer;
use nice_plug::prelude::Enum;

/// Maximum oversampling factor for the FET All-Buttons second-harmonic saturation; it sizes
/// the stack scratch. The factor in use is `saturation_os_factor(sample_rate)`: 4× below
/// 88.2 kHz, 2× from there up (ADR-0017). 4× is enough to keep 2nd/3rd-harmonic of full-bandwidth content out of the
/// audible fold-back zone; the saturation is only engaged in All-Buttons
/// mode so the CPU cost is localised.
const FET_ALL_BUTTONS_OS_MAX: usize = SATURATION_OS_MAX_FACTOR;

// ============================================================================
// Sidechain HP Filter constants
// ============================================================================
// The detection path of VCA/FET is HP-filtered so low-frequency energy (kick
// drums, bass) does not pump the compressor. Output audio is unchanged —
// only what the detector "hears" is high-passed.

/// Minimum SC HP frequency — below this the filter is effectively off.
/// Chosen so session-default value == off (backward compatibility).
const SC_HP_OFF_HZ: f32 = 20.0;
/// Q for the sidechain HP filter. Butterworth Q (0.707) is neutral and
/// predictable; higher Q would ring and make attack timing unpredictable.
const SC_HP_Q: f32 = 0.707;

/// Whether `hz` is far enough above the bottom of the range to filter at all.
fn sc_hp_engaged(hz: f32) -> bool {
    hz > SC_HP_OFF_HZ + 0.1
}

/// Retune a stereo pair of detector high-pass filters, only when the frequency moved.
/// `update_coefficients` keeps the filter state, so knob moves don't click.
fn set_sc_hp_coefficients(
    left: &mut DirectForm1<f32>,
    right: &mut DirectForm1<f32>,
    cached_hz: &mut f32,
    hz: f32,
    sample_rate: f32,
) {
    if !cached_hz.is_nan() && (hz - *cached_hz).abs() <= 0.1 {
        return;
    }
    *cached_hz = hz;
    let hz = hz.clamp(SC_HP_OFF_HZ, 800.0);
    if let Ok(c) = biquad_coeffs(Type::HighPass, sample_rate, hz, SC_HP_Q) {
        left.update_coefficients(c);
        right.update_coefficients(c);
    }
}

/// Parallel blend of the unprocessed and compressed signal. Exactly `wet` at `mix` = 1.
#[inline]
fn blend(dry: f32, wet: f32, mix: f32) -> f32 {
    wet * mix + dry * (1.0 - mix)
}

// ============================================================================
// ButterComp2 Model Enum
// ============================================================================

/// Selectable compressor personality for the ButterComp2 slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum, Default)]
pub enum ButterComp2Model {
    #[default]
    #[name = "Classic"]
    Classic,
    #[name = "Optical"]
    Optical,
    #[name = "VCA"]
    Vca,
    #[name = "1176 FET"]
    Fet,
}

// ============================================================================
// FET Ratio Enum
// ============================================================================

/// 1176-style ratio selector. `All` corresponds to the iconic "all-buttons-in" mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum FetRatio {
    #[name = "4:1"]
    R4,
    #[name = "8:1"]
    R8,
    #[name = "12:1"]
    R12,
    #[name = "20:1"]
    R20,
    #[name = "ALL"]
    All,
}

impl FetRatio {
    pub fn value(self) -> f32 {
        match self {
            Self::R4 => 4.0,
            Self::R8 => 8.0,
            Self::R12 => 12.0,
            Self::R20 => 20.0,
            // All-buttons mode: gain computer uses 20:1 then enforces a separate GR cap.
            Self::All => 20.0,
        }
    }
}

// ============================================================================
// FetCompressor — Pure Rust 1176-style FET compressor
// ============================================================================

/// Minimum input level before log conversion (prevents -inf dB).
const FET_LEVEL_FLOOR: f32 = 1e-6;
/// Floor for dB computations — avoids NaN from zero inputs.
const FET_DB_FLOOR: f32 = -120.0;
/// Envelope minimum in dB — prevents denormals in long-decay tails.
const FET_ENVELOPE_MIN_DB: f32 = -60.0;
/// All-Buttons mode: second-harmonic saturation coefficient.
const FET_ALL_BUTTONS_SAT: f32 = 0.15;
/// All-Buttons mode: maximum GR cap in dB (prevents runaway compression).
const FET_ALL_BUTTONS_GR_CAP: f32 = -18.0;
/// Auto-release: shortest release time (ms) — active during loud sustained signals.
const FET_AUTO_RELEASE_MIN_MS: f32 = 40.0;
/// Auto-release: longest release time (ms) — active during transients.
const FET_AUTO_RELEASE_MAX_MS: f32 = 1100.0;

/// 1176-style peak-detecting FET compressor with linked stereo detection.
///
/// All mutable state is pre-allocated in struct fields — no heap allocation in
/// `process_sample()`. This struct intentionally does NOT implement `Copy`.
pub struct FetCompressor {
    sample_rate: f32,
    // Linked stereo detection — single shared gain-reduction envelope.
    envelope_db: f32,
    fast_env_db: f32,
    envelope_fast_db: f32, // All-Buttons dual-release secondary arm.
    // Cached ballistic coefficients — recomputed only on parameter change.
    coeff_attack: f32,
    coeff_release: f32,
    coeff_fast_attack: f32,
    coeff_fast_release: f32,
    // Parameter dirty-check cache — avoids pow() on every buffer.
    cached_input_db: f32,
    cached_output_db: f32,
    cached_attack_ms: f32,
    cached_release_ms: f32,
    cached_ratio: FetRatio,
    cached_auto_release: bool,
    // Linear gain values derived from dB params.
    input_gain_linear: f32,
    output_gain_linear: f32,
    // The two gains above are this block's targets; `process` ramps to them.
    input_ramp: BlockRamp,
    output_ramp: BlockRamp,
    // Detection-path high-pass filter — stops kick/bass from triggering GR.
    // Applied only to the signal feeding the detector; audio path is untouched.
    sc_hp_l: DirectForm1<f32>,
    sc_hp_r: DirectForm1<f32>,
    cached_sc_hp_hz: f32,
    // Per-channel oversamplers for the All-Buttons saturation stage. Only
    // active when `cached_ratio == FetRatio::All` — other ratios bypass them.
    sat_os_l: Oversampler,
    sat_os_r: Oversampler,
    // Delayed-dry paths for the two oversamplers: outside All-Buttons the output is still
    // delayed by the oversampler latency (crossfaded over 1 ms on a ratio change), so
    // switching the ratio never splices two signals a few samples apart.
    sat_dry_l: SatDryPath,
    sat_dry_r: SatDryPath,
    // `MIX`, and the plugin input delayed by the same latency for it to blend with.
    mix: f32,
    mix_ramp: BlockRamp,
    mix_dry_l: SatDryPath,
    mix_dry_r: SatDryPath,
}

impl FetCompressor {
    pub fn new(sample_rate: f32) -> Self {
        // Filters are initialised at the "off" frequency; update_parameters()
        // will reconfigure them before first use.
        let flat_hp = biquad_coeffs(Type::HighPass, sample_rate, SC_HP_OFF_HZ, SC_HP_Q)
            .expect("20 Hz HP at any sample rate is always valid");
        let os_factor = saturation_os_factor(sample_rate);
        let mut s = Self {
            sample_rate,
            envelope_db: 0.0,
            fast_env_db: 0.0,
            envelope_fast_db: 0.0,
            coeff_attack: 0.0,
            coeff_release: 0.0,
            coeff_fast_attack: 0.0,
            coeff_fast_release: 0.0,
            // NaN sentinel forces coefficient computation on first update_parameters() call.
            cached_input_db: f32::NAN,
            cached_output_db: f32::NAN,
            cached_attack_ms: f32::NAN,
            cached_release_ms: f32::NAN,
            cached_ratio: FetRatio::R4,
            cached_auto_release: false,
            input_gain_linear: 1.0,
            output_gain_linear: 1.0,
            input_ramp: BlockRamp::default(),
            output_ramp: BlockRamp::default(),
            sc_hp_l: DirectForm1::<f32>::new(flat_hp),
            sc_hp_r: DirectForm1::<f32>::new(flat_hp),
            cached_sc_hp_hz: f32::NAN,
            sat_os_l: Oversampler::new_saturation(os_factor),
            sat_os_r: Oversampler::new_saturation(os_factor),
            sat_dry_l: SatDryPath::for_factor(sample_rate, os_factor),
            sat_dry_r: SatDryPath::for_factor(sample_rate, os_factor),
            mix: 1.0,
            mix_ramp: BlockRamp::default(),
            mix_dry_l: SatDryPath::for_factor(sample_rate, os_factor),
            mix_dry_r: SatDryPath::for_factor(sample_rate, os_factor),
        };
        s.recompute_coefficients(0.2, 250.0, false);
        s
    }

    fn recompute_coefficients(&mut self, attack_ms: f32, release_ms: f32, _auto_release: bool) {
        self.coeff_attack = (-1.0 / (attack_ms * 0.001 * self.sample_rate)).exp();
        self.coeff_release = (-1.0 / (release_ms * 0.001 * self.sample_rate)).exp();
        // Fixed fast coefficients used by the All-Buttons secondary envelope and auto-release.
        self.coeff_fast_attack = (-1.0 / (5.0 * 0.001 * self.sample_rate)).exp();
        self.coeff_fast_release = (-1.0 / (50.0 * 0.001 * self.sample_rate)).exp();
    }

    /// Update parameters — call once per buffer, not per sample.
    /// Coefficient recomputation only happens when values change beyond a threshold.
    // One arg per automatable parameter; a params struct would reshape the per-block call path.
    #[allow(clippy::too_many_arguments)]
    pub fn update_parameters(
        &mut self,
        input_db: f32,
        output_db: f32,
        attack_ms: f32,
        release_ms: f32,
        ratio: FetRatio,
        auto_release: bool,
        sc_hp_hz: f32,
    ) {
        if self.cached_input_db.is_nan() || (input_db - self.cached_input_db).abs() > 0.001 {
            self.cached_input_db = input_db;
            self.input_gain_linear = 10.0_f32.powf(input_db / 20.0);
        }
        if self.cached_output_db.is_nan() || (output_db - self.cached_output_db).abs() > 0.001 {
            self.cached_output_db = output_db;
            self.output_gain_linear = 10.0_f32.powf(output_db / 20.0);
        }
        let atk_changed =
            self.cached_attack_ms.is_nan() || (attack_ms - self.cached_attack_ms).abs() > 0.0001;
        let rel_changed =
            self.cached_release_ms.is_nan() || (release_ms - self.cached_release_ms).abs() > 0.5;
        let auto_changed = auto_release != self.cached_auto_release;
        if atk_changed || rel_changed || auto_changed {
            self.cached_attack_ms = attack_ms;
            self.cached_release_ms = release_ms;
            self.cached_auto_release = auto_release;
            self.recompute_coefficients(attack_ms, release_ms, auto_release);
        }
        self.cached_ratio = ratio;

        set_sc_hp_coefficients(
            &mut self.sc_hp_l,
            &mut self.sc_hp_r,
            &mut self.cached_sc_hp_hz,
            sc_hp_hz,
            self.sample_rate,
        );
    }

    /// 0 plays the unprocessed signal (at this model's latency), 1 the compressed one.
    pub fn set_mix(&mut self, mix: f32) {
        self.mix = mix.clamp(0.0, 1.0);
    }

    /// Reset all envelope state. May be called from the audio thread (no allocation).
    pub fn reset(&mut self) {
        self.input_ramp.reset();
        self.output_ramp.reset();
        self.envelope_db = 0.0;
        self.fast_env_db = 0.0;
        self.envelope_fast_db = 0.0;
        self.sc_hp_l.reset_state();
        self.sc_hp_r.reset_state();
        self.sat_os_l.reset();
        self.sat_os_r.reset();
        self.sat_dry_l.reset();
        self.sat_dry_r.reset();
        self.mix_ramp.reset();
        self.mix_dry_l.reset();
        self.mix_dry_r.reset();
    }

    /// Delay `buffer` by the saturation stage's latency without compressing it, for when the
    /// FET is not the running compressor (ADR-0020). Keeps the `MIX` dry path current too.
    pub fn process_bypassed(&mut self, buffer: &mut Buffer) {
        let paths = [
            (&mut self.sat_dry_l, &mut self.mix_dry_l),
            (&mut self.sat_dry_r, &mut self.mix_dry_r),
        ];
        for ((sat, mix), channel) in paths.into_iter().zip(buffer.as_slice().iter_mut()) {
            for sample in channel.iter_mut() {
                mix.delay(*sample);
                *sample = sat.drain(*sample);
            }
        }
    }

    /// Per-block bookkeeping, called by the host once per processed block. A bypassed or absent
    /// module still feeds its delayed-dry rings through `process_bypassed` (ADR-0020); a block
    /// that fed nothing leaves them stale, so they are not read back. See [`SatDryPath::end_block`].
    pub fn end_block(&mut self) {
        self.sat_dry_l.end_block();
        self.sat_dry_r.end_block();
        self.mix_dry_l.end_block();
        self.mix_dry_r.end_block();
        self.mix_ramp.end_block();
        self.input_ramp.end_block();
        self.output_ramp.end_block();
    }

    /// False if `process` did not run in the previous block.
    pub fn is_running(&self) -> bool {
        self.input_ramp.is_running()
    }

    /// Current gain reduction in dB, normalized to the shared meter convention
    /// (0.0 = no reduction, positive = attenuation amount). `envelope_db` is
    /// stored negative (0 = no reduction), so this negates it.
    pub fn get_gain_reduction_db(&self) -> f32 {
        -self.envelope_db
    }

    /// All-Buttons odd-order saturation of one sample through its oversampler.
    #[inline]
    fn saturate(os: &mut Oversampler, x: f32) -> f32 {
        let mut scratch = [0.0_f32; FET_ALL_BUTTONS_OS_MAX];
        let factor = os.factor();
        {
            let up = os.upsample(x, 0);
            for i in 0..factor {
                let x = up[i];
                scratch[i] = x + FET_ALL_BUTTONS_SAT * x * x * x.signum();
            }
        }
        os.downsample(&scratch[..factor], 0)
    }

    /// Process one stereo sample pair with linked peak detection.
    ///
    /// No allocation, no locking, no panics — safe for the audio thread.
    #[inline]
    #[cfg(test)]
    pub fn process_sample(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        self.process_sample_with(
            in_l,
            in_r,
            self.input_gain_linear,
            self.output_gain_linear,
            -self.cached_input_db,
        )
    }

    #[inline]
    fn process_sample_with(
        &mut self,
        in_l: f32,
        in_r: f32,
        input_gain: f32,
        output_gain: f32,
        effective_threshold: f32,
    ) -> (f32, f32) {
        let is_all_buttons = self.cached_ratio == FetRatio::All;

        // Stage 1 — Input drive (applied equally to both channels and sidechain).
        let driven_l = in_l * input_gain;
        let driven_r = in_r * input_gain;

        // Stage 1.5 — Sidechain HP filter. Runs on a *copy* of the driven
        // signal; the main audio path below uses the unfiltered driven_l/r.
        // At SC_HP_OFF_HZ the filter still updates state but has ~flat
        // response above ~30 Hz, so the detector behaviour matches legacy
        // sessions when sc_hp is left at default.
        let det_l = self.sc_hp_l.run(driven_l);
        let det_r = self.sc_hp_r.run(driven_r);

        // Stage 2 — Linked peak detection (max of absolute values, stereo-linked).
        let x_abs = det_l.abs().max(det_r.abs());

        // Stage 3 — Gain computer in log domain.
        let x_db = (20.0 * x_abs.max(FET_LEVEL_FLOOR).log10()).max(FET_DB_FLOOR);
        // Threshold shifts with input drive: louder input → earlier engagement.
        let over_db = (x_db - effective_threshold).max(0.0);
        let ratio_val = self.cached_ratio.value();
        let mut gr_target = if over_db > 0.0 {
            -over_db * (1.0 - 1.0 / ratio_val)
        } else {
            0.0
        };

        // All-Buttons hard GR cap — prevents extreme pumping artefacts.
        if is_all_buttons {
            gr_target = gr_target.max(FET_ALL_BUTTONS_GR_CAP);
        }

        // Stage 4 — Attack/Release ballistics.
        let coeff_attack = if is_all_buttons {
            // All-Buttons mode enforces minimum 0.02 ms attack for characteristic aggression.
            (-1.0 / (0.02_f32 * 0.001 * self.sample_rate)).exp()
        } else {
            self.coeff_attack
        };

        if gr_target < self.envelope_db {
            // More GR needed — follow attack coefficient.
            self.envelope_db = coeff_attack * self.envelope_db + (1.0 - coeff_attack) * gr_target;
        } else if is_all_buttons {
            // All-Buttons: blend slow and fast release envelopes for the characteristic sound.
            let coeff_r_fast = (-1.0 / (50.0_f32 * 0.001 * self.sample_rate)).exp();
            self.envelope_fast_db =
                coeff_r_fast * self.envelope_fast_db + (1.0 - coeff_r_fast) * gr_target;
            self.envelope_db = 0.7
                * (self.coeff_release * self.envelope_db + (1.0 - self.coeff_release) * gr_target)
                + 0.3 * self.envelope_fast_db;
        } else if self.cached_auto_release {
            // Auto-release: release time scales dynamically with current GR depth.
            // Update the fast-tracking secondary envelope.
            if gr_target < self.fast_env_db {
                self.fast_env_db = self.coeff_fast_attack * self.fast_env_db
                    + (1.0 - self.coeff_fast_attack) * gr_target;
            } else {
                self.fast_env_db = self.coeff_fast_release * self.fast_env_db
                    + (1.0 - self.coeff_fast_release) * gr_target;
            }
            let gr_magnitude = self.fast_env_db.abs();
            let t_auto_ms = (FET_AUTO_RELEASE_MIN_MS
                + (gr_magnitude / 20.0) * (FET_AUTO_RELEASE_MAX_MS - FET_AUTO_RELEASE_MIN_MS))
                .clamp(FET_AUTO_RELEASE_MIN_MS, FET_AUTO_RELEASE_MAX_MS);
            let coeff_auto_rel = (-1.0 / (t_auto_ms * 0.001 * self.sample_rate)).exp();
            self.envelope_db =
                coeff_auto_rel * self.envelope_db + (1.0 - coeff_auto_rel) * gr_target;
        } else {
            self.envelope_db =
                self.coeff_release * self.envelope_db + (1.0 - self.coeff_release) * gr_target;
        }

        // Clamp envelopes and prevent denormals.
        self.envelope_db = self.envelope_db.clamp(FET_ENVELOPE_MIN_DB, 0.0);
        self.fast_env_db = self.fast_env_db.clamp(FET_ENVELOPE_MIN_DB, 0.0);
        self.envelope_fast_db = self.envelope_fast_db.clamp(FET_ENVELOPE_MIN_DB, 0.0);

        // Convert GR from dB to linear.
        let gr_linear = 10.0_f32.powf(self.envelope_db / 20.0);

        // Apply GR to the driven signal.
        let mut out_l = driven_l * gr_linear;
        let mut out_r = driven_r * gr_linear;

        // Stage 5 — All-Buttons second-harmonic injection (odd-order
        // saturation, asymmetric). Run through a halfband oversampler (4× below
        // 88.2 kHz, 2× above; ADR-0017) so
        // the `x²·sign(x)` nonlinearity's 3rd-harmonic energy doesn't alias
        // into the audible band for content near Nyquist.
        // The oversampler delays the signal, so the stage always outputs at that latency: the
        // saturated sample in All-Buttons, the delayed GR'd signal otherwise, crossfaded over
        // 1 ms when the ratio flips.
        let route_l = self.sat_dry_l.route(is_all_buttons, &mut self.sat_os_l);
        let route_r = self.sat_dry_r.route(is_all_buttons, &mut self.sat_os_r);
        let wet_l = if route_l.needs_wet() {
            Self::saturate(&mut self.sat_os_l, out_l)
        } else {
            0.0
        };
        let wet_r = if route_r.needs_wet() {
            Self::saturate(&mut self.sat_os_r, out_r)
        } else {
            0.0
        };
        out_l = self.sat_dry_l.finish(out_l, route_l, wet_l);
        out_r = self.sat_dry_r.finish(out_r, route_r, wet_r);

        // Stage 6 — Output makeup gain.
        out_l *= output_gain;
        out_r *= output_gain;

        (out_l, out_r)
    }

    /// Process a full stereo buffer in place.
    ///
    /// # Safety invariant
    /// Caller must ensure the buffer has exactly 2 channels (guaranteed by the plugin's
    /// `AUDIO_IO_LAYOUTS` declaration which specifies a stereo main output).
    pub fn process(&mut self, buffer: &mut Buffer) {
        let samples = buffer.samples();
        self.input_ramp.begin(self.input_gain_linear, samples);
        self.output_ramp.begin(self.output_gain_linear, samples);
        self.mix_ramp.begin(self.mix, samples);
        for mut frame in buffer.iter_samples() {
            let mut iter = frame.iter_mut();
            // SAFETY: Stereo bus — 2 channels guaranteed by plugin layout declaration.
            if let (Some(l), Some(r)) = (iter.next(), iter.next()) {
                let input_gain = self.input_ramp.advance();
                let output_gain = self.output_ramp.advance();
                // The threshold is `-input_db`. While the gain ramps it must come from the gain
                // actually applied: a separate ramp in dB disagrees with a linear-amplitude one
                // and bumps the level mid-ramp.
                let threshold = if input_gain == self.input_gain_linear {
                    -self.cached_input_db
                } else {
                    -20.0 * input_gain.log10()
                };
                let mix = self.mix_ramp.advance();
                // Fed every sample so it is current whenever `MIX` moves off 1.
                let dry_l = self.mix_dry_l.delay(*l);
                let dry_r = self.mix_dry_r.delay(*r);
                let (out_l, out_r) =
                    self.process_sample_with(*l, *r, input_gain, output_gain, threshold);
                *l = blend(dry_l, out_l, mix);
                *r = blend(dry_r, out_r, mix);
            }
        }
        self.input_ramp.finish();
        self.output_ramp.finish();
        self.mix_ramp.finish();
    }
}

// ============================================================================
// VcaCompressor — RMS-detecting, soft-knee, feed-forward bus compressor
// SSL G-Bus style: linked stereo detection, configurable threshold/ratio/A/R
// ============================================================================

/// RMS window used for level detection (10 ms is a standard ballistic choice).
const VCA_RMS_WINDOW_S: f32 = 0.010;
/// Soft-knee width in dB — transitions from linear to compressed region over 6 dB.
const VCA_KNEE_WIDTH_DB: f32 = 6.0;
/// Denormal guard for the squared RMS accumulator — prevents CPU load spikes.
const VCA_DENORMAL_FLOOR: f32 = 1e-15;
/// Minimum RMS level before log conversion — avoids -inf dB.
const VCA_MIN_RMS_LINEAR: f32 = 1e-6;
/// Minimum linear GR multiplier — prevents complete signal extinction.
const VCA_GR_MIN_LINEAR: f32 = 0.001;

/// RMS-detecting, soft-knee, feed-forward VCA bus compressor.
///
/// All mutable state is pre-allocated in struct fields — no heap allocation in
/// `process_sample()`. Linked stereo detection produces a single shared envelope.
pub struct VcaCompressor {
    sample_rate: f32,
    /// Linked stereo RMS accumulator (mean-square, pre-sqrt).
    rms_sq: f32,
    coeff_rms: f32,
    /// Shared gain-reduction envelope, linear multiplier (init 1.0 = no GR).
    env_gr: f32,
    /// Cached ballistic coefficients — recomputed only on parameter change.
    coeff_atk: f32,
    coeff_rel: f32,
    /// Dirty-check cache — avoids exp() on every buffer call.
    cached_thresh: f32,
    cached_ratio: f32,
    cached_atk_ms: f32,
    cached_rel_ms: f32,
    // `process` ramps the threshold and the slope (1 / ratio) to the cached values: both feed the
    // gain computer directly, so a step in either is audible with a fast attack. Ramping the slope
    // rather than the ratio makes the change even in dB.
    thresh_ramp: BlockRamp,
    slope_ramp: BlockRamp,
    // Sidechain HP filter — prevents low-frequency pumping without altering
    // the audio path. See notes on FetCompressor for the pattern.
    sc_hp_l: DirectForm1<f32>,
    sc_hp_r: DirectForm1<f32>,
    cached_sc_hp_hz: f32,
    mix: f32,
    mix_ramp: BlockRamp,
}

impl VcaCompressor {
    pub fn new(sample_rate: f32) -> Self {
        let flat_hp = biquad_coeffs(Type::HighPass, sample_rate, SC_HP_OFF_HZ, SC_HP_Q)
            .expect("20 Hz HP at any sample rate is always valid");
        let mut s = Self {
            sample_rate,
            rms_sq: 0.0,
            coeff_rms: 0.0,
            env_gr: 1.0,
            coeff_atk: 0.0,
            coeff_rel: 0.0,
            // NaN sentinel forces coefficient computation on first update_parameters() call.
            cached_thresh: f32::NAN,
            cached_ratio: f32::NAN,
            cached_atk_ms: f32::NAN,
            cached_rel_ms: f32::NAN,
            thresh_ramp: BlockRamp::default(),
            slope_ramp: BlockRamp::default(),
            sc_hp_l: DirectForm1::<f32>::new(flat_hp),
            sc_hp_r: DirectForm1::<f32>::new(flat_hp),
            cached_sc_hp_hz: f32::NAN,
            mix: 1.0,
            mix_ramp: BlockRamp::default(),
        };
        s.recompute_coefficients(10.0, 100.0);
        s
    }

    fn recompute_coefficients(&mut self, atk_ms: f32, rel_ms: f32) {
        self.coeff_rms = (-1.0 / (VCA_RMS_WINDOW_S * self.sample_rate)).exp();
        self.coeff_atk = (-1.0 / (atk_ms * 0.001 * self.sample_rate)).exp();
        self.coeff_rel = (-1.0 / (rel_ms * 0.001 * self.sample_rate)).exp();
    }

    /// Update parameters — call once per buffer, not per sample.
    /// Coefficient recomputation only happens when values change beyond a threshold.
    pub fn update_parameters(
        &mut self,
        thresh_db: f32,
        ratio: f32,
        atk_ms: f32,
        rel_ms: f32,
        sc_hp_hz: f32,
    ) {
        let thresh_changed =
            self.cached_thresh.is_nan() || (thresh_db - self.cached_thresh).abs() > 0.001;
        let ratio_changed = self.cached_ratio.is_nan() || (ratio - self.cached_ratio).abs() > 0.001;
        let atk_changed = self.cached_atk_ms.is_nan() || (atk_ms - self.cached_atk_ms).abs() > 0.01;
        let rel_changed = self.cached_rel_ms.is_nan() || (rel_ms - self.cached_rel_ms).abs() > 0.01;
        if thresh_changed {
            self.cached_thresh = thresh_db;
        }
        if ratio_changed {
            self.cached_ratio = ratio;
        }
        if atk_changed || rel_changed {
            self.cached_atk_ms = atk_ms;
            self.cached_rel_ms = rel_ms;
            self.recompute_coefficients(atk_ms, rel_ms);
        }

        set_sc_hp_coefficients(
            &mut self.sc_hp_l,
            &mut self.sc_hp_r,
            &mut self.cached_sc_hp_hz,
            sc_hp_hz,
            self.sample_rate,
        );
    }

    /// 0 plays the unprocessed signal, 1 the compressed one.
    pub fn set_mix(&mut self, mix: f32) {
        self.mix = mix.clamp(0.0, 1.0);
    }

    /// Process one stereo sample pair with linked RMS detection.
    ///
    /// No allocation, no locking, no panics — safe for the audio thread.
    #[cfg(test)]
    pub fn process_sample(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        self.process_sample_with(in_l, in_r, self.cached_thresh, 1.0 / self.cached_ratio)
    }

    #[inline]
    fn process_sample_with(&mut self, in_l: f32, in_r: f32, t: f32, slope: f32) -> (f32, f32) {
        // Stage 0 — Detection-path HP. Audio path below uses raw in_l/in_r,
        // only the RMS detector sees the high-passed copy.
        let det_l = self.sc_hp_l.run(in_l);
        let det_r = self.sc_hp_r.run(in_r);

        // Stage 1 — Linked RMS accumulation (max-abs side-chain, mean-square IIR).
        let x_sq = det_l.abs().max(det_r.abs()).powi(2);
        self.rms_sq = self.coeff_rms * self.rms_sq + (1.0 - self.coeff_rms) * x_sq;
        // Denormal guard: clamp to a small positive floor before sqrt.
        self.rms_sq = self.rms_sq.max(VCA_DENORMAL_FLOOR);
        let rms = self.rms_sq.sqrt();

        // Stage 2 — Level to dB.
        let x_db = if rms < VCA_MIN_RMS_LINEAR {
            -120.0_f32
        } else {
            20.0 * rms.log10()
        };

        // Stage 3 — Soft-knee gain computer.
        let w = VCA_KNEE_WIDTH_DB;
        let over = x_db - t;
        let gr_db = if x_db < t - w * 0.5 {
            0.0_f32
        } else if x_db > t + w * 0.5 {
            over * (slope - 1.0)
        } else {
            let frac = (over + w * 0.5) / w; // 0..1 inside knee
            frac * frac * over * (slope - 1.0)
        };
        // gr_db ≤ 0; convert to linear and clamp to prevent full extinction.
        let gr_linear_target = 10.0_f32.powf(gr_db / 20.0).clamp(VCA_GR_MIN_LINEAR, 1.0);

        // Stage 4 — Attack/release envelope on the linear GR multiplier.
        if gr_linear_target < self.env_gr {
            // More GR needed — attack phase.
            self.env_gr = self.coeff_atk * self.env_gr + (1.0 - self.coeff_atk) * gr_linear_target;
        } else {
            // Less GR needed — release phase.
            self.env_gr = self.coeff_rel * self.env_gr + (1.0 - self.coeff_rel) * gr_linear_target;
        }
        self.env_gr = self.env_gr.clamp(VCA_GR_MIN_LINEAR, 1.0);

        // Stage 5 — Apply shared GR to both channels.
        (in_l * self.env_gr, in_r * self.env_gr)
    }

    /// Process a full stereo buffer in place.
    ///
    /// # Safety invariant
    /// Caller must ensure the buffer has exactly 2 channels (guaranteed by the plugin's
    /// `AUDIO_IO_LAYOUTS` declaration which specifies a stereo main output).
    pub fn process(&mut self, buffer: &mut Buffer) {
        let samples = buffer.samples();
        self.thresh_ramp.begin(self.cached_thresh, samples);
        self.slope_ramp.begin(1.0 / self.cached_ratio, samples);
        self.mix_ramp.begin(self.mix, samples);
        for mut frame in buffer.iter_samples() {
            let mut iter = frame.iter_mut();
            // SAFETY: Stereo bus — 2 channels guaranteed by plugin layout declaration.
            if let (Some(l), Some(r)) = (iter.next(), iter.next()) {
                let thresh = self.thresh_ramp.advance();
                let slope = self.slope_ramp.advance();
                let mix = self.mix_ramp.advance();
                let (out_l, out_r) = self.process_sample_with(*l, *r, thresh, slope);
                *l = blend(*l, out_l, mix);
                *r = blend(*r, out_r, mix);
            }
        }
        self.thresh_ramp.finish();
        self.slope_ramp.finish();
        self.mix_ramp.finish();
    }

    /// Call once at the end of every plugin block, whether or not `process` ran.
    pub fn end_block(&mut self) {
        self.thresh_ramp.end_block();
        self.slope_ramp.end_block();
        self.mix_ramp.end_block();
    }

    /// False if `process` did not run in the previous block.
    pub fn is_running(&self) -> bool {
        self.thresh_ramp.is_running()
    }

    /// Reset all envelope and accumulator state. Safe to call from audio thread.
    pub fn reset(&mut self) {
        self.env_gr = 1.0;
        self.rms_sq = 0.0;
        self.sc_hp_l.reset_state();
        self.sc_hp_r.reset_state();
        self.thresh_ramp.reset();
        self.slope_ramp.reset();
        self.mix_ramp.reset();
    }

    /// Current gain reduction in dB, normalized to the shared meter convention
    /// (0.0 = no reduction, positive = attenuation amount). `env_gr` is a
    /// linear multiplier in `[VCA_GR_MIN_LINEAR, 1.0]` (1.0 = no reduction).
    pub fn get_gain_reduction_db(&self) -> f32 {
        -20.0 * self.env_gr.log10()
    }
}

// ============================================================================
// OpticalCompressor — LA-2A style opto-cell model
// Dual-integrator (fast envelope + slow memory), log-law gain curve,
// speed/character parameters, per-channel processing.
// ============================================================================

/// Fixed compression ratio for the optical model (3:1 like the LA-2A programme dependent mode).
const OPT_RATIO: f32 = 3.0;
/// Log-law shaping coefficient — higher values make the curve more non-linear.
const OPT_LOG_SHAPE_K: f32 = 4.0;
/// Denormal guard added to absolute signal level before log conversion.
const OPT_DENORM_GUARD: f32 = 1e-9;
/// Minimum signal level in dB (floor for peak pre-filter and level computations).
const OPT_MIN_LEVEL_DB: f32 = -90.0;
/// Maximum gain reduction in dB — prevents runaway compression.
const OPT_MAX_GR_DB: f32 = 40.0;
/// Maximum value of the slow memory integrator in dB.
const OPT_ENV_SLOW_MAX: f32 = 30.0;
/// GR threshold (dB) above which the slow integrator tracks (opto "memory" engages).
const OPT_ENV_SLOW_THRESHOLD: f32 = 0.5;
/// Slow memory decay multiplier applied to the memory_ms time constant.
const OPT_MEMORY_DECAY_FACTOR: f32 = 4.0;
/// Attack time for the peak pre-filter (ms) — fast enough to catch transients.
const OPT_PEAK_HOLD_ATK_MS: f32 = 0.5;
/// Release time for the peak pre-filter (ms).
const OPT_PEAK_HOLD_REL_MS: f32 = 5.0;

/// LA-2A style optical compressor with program-dependent release.
///
/// Per-channel processing to model independent opto-cell behaviour per channel.
/// All mutable state pre-allocated — no heap allocation in any processing method.
pub struct OpticalCompressor {
    sample_rate: f32,
    /// Fast ballistics integrator, per channel (GR dB, init 0.0).
    env_fast_l: f32,
    env_fast_r: f32,
    /// Slow memory integrator, per channel (GR dB, init 0.0).
    env_slow_l: f32,
    env_slow_r: f32,
    /// Peak pre-filter state, per channel (dB, init OPT_MIN_LEVEL_DB).
    peak_hold_l: f32,
    peak_hold_r: f32,
    /// Cached ballistic coefficients — same for both channels.
    attack_coeff: f32,
    release_coeff: f32,
    memory_coeff: f32,
    memory_decay_coeff: f32,
    peak_atk_coeff: f32,
    peak_rel_coeff: f32,
    memory_weight: f32,
    knee_db: f32,
    /// Dirty-check cache — avoids exp() on every buffer call.
    cached_thresh: f32,
    cached_speed: f32,
    cached_char: f32,
    // Detection-path high-pass. Off at the minimum frequency, where the detector hears the
    // input itself, as it did before this model had the control.
    sc_hp_l: DirectForm1<f32>,
    sc_hp_r: DirectForm1<f32>,
    cached_sc_hp_hz: f32,
    sc_hp_on: bool,
    mix: f32,
    mix_ramp: BlockRamp,
}

impl OpticalCompressor {
    pub fn new(sample_rate: f32) -> Self {
        let flat_hp = biquad_coeffs(Type::HighPass, sample_rate, SC_HP_OFF_HZ, SC_HP_Q)
            .expect("20 Hz HP at any sample rate is always valid");
        let mut s = Self {
            sample_rate,
            env_fast_l: 0.0,
            env_fast_r: 0.0,
            env_slow_l: 0.0,
            env_slow_r: 0.0,
            peak_hold_l: OPT_MIN_LEVEL_DB,
            peak_hold_r: OPT_MIN_LEVEL_DB,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            memory_coeff: 0.0,
            memory_decay_coeff: 0.0,
            peak_atk_coeff: 0.0,
            peak_rel_coeff: 0.0,
            memory_weight: 0.0,
            knee_db: 0.0,
            // NaN sentinel forces coefficient computation on first update_parameters() call.
            cached_thresh: f32::NAN,
            cached_speed: f32::NAN,
            cached_char: f32::NAN,
            sc_hp_l: DirectForm1::<f32>::new(flat_hp),
            sc_hp_r: DirectForm1::<f32>::new(flat_hp),
            cached_sc_hp_hz: f32::NAN,
            sc_hp_on: false,
            mix: 1.0,
            mix_ramp: BlockRamp::default(),
        };
        s.recompute_coefficients(0.5, 0.5);
        s
    }

    fn recompute_coefficients(&mut self, speed: f32, char_val: f32) {
        // Log-space interpolation for perceptually uniform sweeping of time constants.
        let attack_ms = (50.0_f32.ln() * (1.0 - speed) + 3.0_f32.ln() * speed).exp();
        let release_ms = (3000.0_f32.ln() * (1.0 - speed) + 80.0_f32.ln() * speed).exp();
        let memory_ms = (6000.0_f32.ln() * (1.0 - speed) + 500.0_f32.ln() * speed).exp();

        self.attack_coeff = (-1.0 / (attack_ms * 0.001 * self.sample_rate)).exp();
        self.release_coeff = (-1.0 / (release_ms * 0.001 * self.sample_rate)).exp();
        self.memory_coeff = (-1.0 / (memory_ms * 0.001 * self.sample_rate)).exp();
        self.memory_decay_coeff =
            (-1.0 / (memory_ms * OPT_MEMORY_DECAY_FACTOR * 0.001 * self.sample_rate)).exp();

        self.peak_atk_coeff = (-1.0 / (OPT_PEAK_HOLD_ATK_MS * 0.001 * self.sample_rate)).exp();
        self.peak_rel_coeff = (-1.0 / (OPT_PEAK_HOLD_REL_MS * 0.001 * self.sample_rate)).exp();

        // character sweeps memory_weight 0.3..0.9 and knee 12..3 dB.
        self.memory_weight = 0.3 + char_val * 0.6;
        self.knee_db = 12.0 - char_val * 9.0;
    }

    /// Update parameters — call once per buffer, not per sample.
    /// Coefficient recomputation only happens when values change beyond a threshold.
    pub fn update_parameters(&mut self, thresh_db: f32, speed: f32, char_val: f32) {
        let thresh_changed =
            self.cached_thresh.is_nan() || (thresh_db - self.cached_thresh).abs() > 0.001;
        let speed_changed = self.cached_speed.is_nan() || (speed - self.cached_speed).abs() > 0.005;
        let char_changed = self.cached_char.is_nan() || (char_val - self.cached_char).abs() > 0.005;
        if thresh_changed {
            self.cached_thresh = thresh_db;
        }
        if speed_changed || char_changed {
            self.cached_speed = speed;
            self.cached_char = char_val;
            self.recompute_coefficients(speed, char_val);
        }
    }

    /// Corner of the detector high-pass; at its minimum it is off.
    pub fn set_sc_hp(&mut self, hz: f32) {
        self.sc_hp_on = sc_hp_engaged(hz);
        set_sc_hp_coefficients(
            &mut self.sc_hp_l,
            &mut self.sc_hp_r,
            &mut self.cached_sc_hp_hz,
            hz,
            self.sample_rate,
        );
    }

    /// 0 plays the unprocessed signal, 1 the compressed one.
    pub fn set_mix(&mut self, mix: f32) {
        self.mix = mix.clamp(0.0, 1.0);
    }

    /// Call once at the end of every plugin block, whether or not `process` ran.
    pub fn end_block(&mut self) {
        self.mix_ramp.end_block();
    }

    /// Compute log-law shaped gain reduction (in dB, positive = amount of GR to apply).
    ///
    /// Uses a soft-knee around `thresh_db` then applies a non-linear log curve to
    /// model the response of an opto-cell element.
    #[inline]
    fn gain_computer(&self, x_db: f32, thresh_db: f32) -> f32 {
        let over = x_db - thresh_db;
        let half_knee = self.knee_db * 0.5;
        let gr_target = if over <= -half_knee {
            0.0_f32
        } else if over >= half_knee {
            over * (1.0 - 1.0 / OPT_RATIO)
        } else {
            // Quadratic interpolation through the knee region.
            (over + half_knee) * (over + half_knee) / (2.0 * self.knee_db) * (1.0 - 1.0 / OPT_RATIO)
        };
        // Log-law shaping: emulates the non-linear response of an opto-cell.
        let shaped = if gr_target > 0.0 {
            gr_target * (1.0 + gr_target * OPT_LOG_SHAPE_K).ln() / (1.0 + OPT_LOG_SHAPE_K).ln()
        } else {
            0.0
        };
        shaped.clamp(0.0, OPT_MAX_GR_DB)
    }

    /// Single-channel processing kernel — takes and returns state by value to avoid
    /// borrow checker conflicts when calling from `process_sample`.
    ///
    /// The level is read from `det`; the gain is applied to `x`.
    ///
    /// Returns `(output_sample, new_env_fast, new_env_slow, new_peak_hold)`.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn process_sample_channel(
        &self,
        x: f32,
        det: f32,
        env_fast: f32,
        env_slow: f32,
        peak_hold: f32,
        thresh_db: f32,
    ) -> (f32, f32, f32, f32) {
        // Stage 1 — Peak pre-filter (smooth peak tracking to reduce inter-sample clicks).
        let x_abs = det.abs() + OPT_DENORM_GUARD;
        let x_db_raw = 20.0 * x_abs.log10();
        let x_db = x_db_raw.max(OPT_MIN_LEVEL_DB);
        let new_peak = if x_db > peak_hold {
            self.peak_atk_coeff * peak_hold + (1.0 - self.peak_atk_coeff) * x_db
        } else {
            self.peak_rel_coeff * peak_hold + (1.0 - self.peak_rel_coeff) * x_db
        };
        let new_peak = new_peak.max(OPT_MIN_LEVEL_DB);

        // Stage 2 — Gain computer.
        let gr_shaped = self.gain_computer(new_peak, thresh_db);

        // Stage 3 — Fast envelope with program-dependent release.
        let env_slow_norm = (env_slow / OPT_ENV_SLOW_MAX).clamp(0.0, 1.0);
        let new_env_fast = if gr_shaped > env_fast {
            // Attack phase.
            self.attack_coeff * env_fast + (1.0 - self.attack_coeff) * gr_shaped
        } else {
            // Program-dependent release: memory integrator blends toward slower release.
            let coeff_mod = (self.release_coeff
                + self.memory_weight * (self.memory_coeff - self.release_coeff) * env_slow_norm)
                .clamp(self.release_coeff, self.memory_coeff);
            coeff_mod * env_fast + (1.0 - coeff_mod) * gr_shaped
        };
        let new_env_fast = new_env_fast.clamp(0.0, OPT_MAX_GR_DB);

        // Stage 4 — Slow memory integrator (opto "memory" / tube warm-up effect).
        let new_env_slow = if gr_shaped > OPT_ENV_SLOW_THRESHOLD {
            self.memory_coeff * env_slow + (1.0 - self.memory_coeff) * gr_shaped
        } else {
            self.memory_decay_coeff * env_slow
        };
        let new_env_slow = new_env_slow.clamp(0.0, OPT_ENV_SLOW_MAX);

        // Stage 5 — Convert GR from dB to linear and apply.
        let gr_linear = 10.0_f32.powf(-new_env_fast / 20.0);
        let output = x * gr_linear;

        (output, new_env_fast, new_env_slow, new_peak)
    }

    /// Process one stereo sample pair with independent per-channel detection.
    ///
    /// No allocation, no locking, no panics — safe for the audio thread.
    #[inline]
    pub fn process_sample(&mut self, in_l: f32, in_r: f32, thresh_db: f32) -> (f32, f32) {
        // Run even when off, so the filters are settled when `SC HP` is turned up.
        let hp_l = self.sc_hp_l.run(in_l);
        let hp_r = self.sc_hp_r.run(in_r);
        let (det_l, det_r) = if self.sc_hp_on {
            (hp_l, hp_r)
        } else {
            (in_l, in_r)
        };
        let (out_l, ef_l, es_l, ph_l) = self.process_sample_channel(
            in_l,
            det_l,
            self.env_fast_l,
            self.env_slow_l,
            self.peak_hold_l,
            thresh_db,
        );
        let (out_r, ef_r, es_r, ph_r) = self.process_sample_channel(
            in_r,
            det_r,
            self.env_fast_r,
            self.env_slow_r,
            self.peak_hold_r,
            thresh_db,
        );
        self.env_fast_l = ef_l;
        self.env_slow_l = es_l;
        self.peak_hold_l = ph_l;
        self.env_fast_r = ef_r;
        self.env_slow_r = es_r;
        self.peak_hold_r = ph_r;
        (out_l, out_r)
    }

    /// Process a full stereo buffer in place.
    ///
    /// # Safety invariant
    /// Caller must ensure the buffer has exactly 2 channels (guaranteed by the plugin's
    /// `AUDIO_IO_LAYOUTS` declaration which specifies a stereo main output).
    pub fn process(&mut self, buffer: &mut Buffer, thresh_db: f32) {
        self.mix_ramp.begin(self.mix, buffer.samples());
        for mut frame in buffer.iter_samples() {
            let mut iter = frame.iter_mut();
            // SAFETY: Stereo bus — 2 channels guaranteed by plugin layout declaration.
            if let (Some(l), Some(r)) = (iter.next(), iter.next()) {
                let mix = self.mix_ramp.advance();
                let (out_l, out_r) = self.process_sample(*l, *r, thresh_db);
                *l = blend(*l, out_l, mix);
                *r = blend(*r, out_r, mix);
            }
        }
        self.mix_ramp.finish();
    }

    /// Reset all envelope and pre-filter state. Safe to call from audio thread.
    pub fn reset(&mut self) {
        self.env_fast_l = 0.0;
        self.env_fast_r = 0.0;
        self.env_slow_l = 0.0;
        self.env_slow_r = 0.0;
        self.peak_hold_l = OPT_MIN_LEVEL_DB;
        self.peak_hold_r = OPT_MIN_LEVEL_DB;
        self.sc_hp_l.reset_state();
        self.sc_hp_r.reset_state();
        self.mix_ramp.reset();
    }

    /// Current gain reduction in dB, normalized to the shared meter convention
    /// (0.0 = no reduction, positive = attenuation amount). `env_fast_l/r` are
    /// already positive-dB attenuation — reports the worst-case (max) channel.
    pub fn get_gain_reduction_db(&self) -> f32 {
        self.env_fast_l.max(self.env_fast_r)
    }
}

// ButterComp2 FFI bindings
#[repr(C)]
pub struct ButterComp2StateOpaque {
    _private: [u8; 0],
}

pub type ButterComp2State = ButterComp2StateOpaque;

extern "C" {
    fn buttercomp2_create(sample_rate: f64) -> *mut ButterComp2State;
    fn buttercomp2_destroy(state: *mut ButterComp2State);
    fn buttercomp2_set_compress(state: *mut ButterComp2State, compress: f64);
    fn buttercomp2_set_output(state: *mut ButterComp2State, output: f64);
    fn buttercomp2_set_dry_wet(state: *mut ButterComp2State, dry_wet: f64);
    fn buttercomp2_set_sidechain_hp(
        state: *mut ButterComp2State,
        enabled: i32,
        b0: f64,
        b1: f64,
        b2: f64,
        a1: f64,
        a2: f64,
    );
    fn buttercomp2_snap_parameters(state: *mut ButterComp2State);
    fn buttercomp2_process_stereo(
        state: *mut ButterComp2State,
        left_channel: *mut f32,
        right_channel: *mut f32,
        num_samples: i32,
    );
    fn buttercomp2_reset(state: *mut ButterComp2State);
    /// #22: current gain reduction in dB (0.0 = no reduction, positive =
    /// attenuation amount), block-rate smoothed. For the GUI meter only.
    fn buttercomp2_get_gain_reduction_db(state: *mut ButterComp2State) -> f64;
}

/// ButterComp2 wrapper for Rust integration
///
/// Airwindows ButterComp2: "The single richest, lushest 'glue' compressor"
/// Features 4 independent compressors per channel in bipolar, interleaved configuration
pub struct ButterComp2 {
    state: *mut ButterComp2State,
    /// Set by `process`, cleared by `end_block`.
    ran: bool,
    sample_rate: f32,
    /// The sidechain high-pass frequency last passed down.
    sc_hp_hz: f32,
}

impl ButterComp2 {
    /// Create a new ButterComp2 instance
    pub fn new(sample_rate: f32) -> Self {
        let state = unsafe { buttercomp2_create(sample_rate as f64) };
        assert!(!state.is_null(), "Failed to create ButterComp2 state");
        Self {
            state,
            ran: false,
            sample_rate,
            sc_hp_hz: SC_HP_OFF_HZ,
        }
    }

    /// Update compressor parameters: the original's three knobs, passed straight through.
    ///
    /// # Arguments
    /// * `compress` - 0.0 to 1.0: up to 14 dB of drive into the compressor, and its speed
    /// * `output` - 0.0 to 1.0: 0 to 2x gain, so 0.5 is unity
    /// * `dry_wet` - 0.0 = dry, 1.0 = wet
    pub fn update_parameters(&mut self, compress: f32, output: f32, dry_wet: f32) {
        // Safety: self.state is the valid ButterComp2State* allocated in `new`.
        unsafe {
            buttercomp2_set_compress(self.state, f64::from(compress));
            buttercomp2_set_output(self.state, f64::from(output));
            buttercomp2_set_dry_wet(self.state, f64::from(dry_wet));
        }
    }

    /// High-pass what the detector hears, so low end does not drive the compression. The
    /// audio is not filtered. At 20 Hz the filter is off.
    pub fn set_sc_hp(&mut self, hz: f32) {
        if (hz - self.sc_hp_hz).abs() <= 0.1 {
            return;
        }
        let tuned = hz.clamp(SC_HP_OFF_HZ, 800.0);
        let Ok(c) = biquad_coeffs(Type::HighPass, self.sample_rate, tuned, SC_HP_Q) else {
            return;
        };
        self.sc_hp_hz = hz;
        // Safety: self.state is the valid ButterComp2State* allocated in `new`.
        unsafe {
            buttercomp2_set_sidechain_hp(
                self.state,
                i32::from(sc_hp_engaged(hz)),
                f64::from(c.b0),
                f64::from(c.b1),
                f64::from(c.b2),
                f64::from(c.a1),
                f64::from(c.a2),
            );
        }
    }

    /// Call once per processed block (with at least one sample). A block without `process`
    /// means the knobs may have moved unheard, so the next one must not ramp from old values.
    pub fn end_block(&mut self) {
        if !self.ran {
            // Safety: as in `update_parameters`.
            unsafe { buttercomp2_snap_parameters(self.state) }
        }
        self.ran = false;
    }

    /// Process audio buffer in place (stereo, lock-free, allocation-free).
    ///
    /// Calls the C++ function once per buffer (O(1) FFI overhead) rather than
    /// once per sample (O(block_size) overhead). The C++ implementation loops
    /// over `num_samples` internally — see buttercomp2_process_stereo in cpp/.
    pub fn process(&mut self, buffer: &mut Buffer) {
        let num_samples = buffer.samples();
        if num_samples == 0 {
            return;
        }
        self.ran = true;

        // Capture a *mut f32 to the start of each channel from the first sample
        // iteration. NIH-plug guarantees each channel is a contiguous, non-overlapping
        // f32 slice, so ch[n]+i accesses sample i of channel n.
        let mut ch: [*mut f32; 2] = [std::ptr::null_mut(); 2];
        let mut count = 0usize;
        if let Some(first) = buffer.iter_samples().next() {
            for s in first {
                if count < 2 {
                    ch[count] = s as *mut f32;
                    count += 1;
                }
            }
        }

        if count >= 2 {
            // Safety: ch[0] and ch[1] are valid *mut f32 pointers to the first
            // element of non-overlapping, contiguous channel slices of length
            // num_samples. buttercomp2_process_stereo iterates [0..num_samples).
            unsafe {
                buttercomp2_process_stereo(self.state, ch[0], ch[1], num_samples as i32);
            }
        }
    }

    /// Reset internal state
    pub fn reset(&mut self) {
        unsafe {
            buttercomp2_reset(self.state);
        }
    }

    /// Current gain reduction in dB, normalized to the shared meter convention
    /// (0.0 = no reduction, positive = attenuation amount).
    pub fn get_gain_reduction_db(&self) -> f32 {
        // Safety: self.state is a valid, non-null ButterComp2State* for the
        // lifetime of self — allocated in ButterComp2::new and freed only in
        // Drop, same invariant relied on by process()/reset() above.
        unsafe { buttercomp2_get_gain_reduction_db(self.state) as f32 }
    }
}

impl Drop for ButterComp2 {
    fn drop(&mut self) {
        if !self.state.is_null() {
            unsafe {
                buttercomp2_destroy(self.state);
            }
        }
    }
}

unsafe impl Send for ButterComp2 {}
unsafe impl Sync for ButterComp2 {}

#[cfg(test)]
mod tests {
    use super::*;

    // ── ButterComp2 (FFI-wrapped Classic model) ─────────────────────────────────

    /// A tone through Classic at heavy compression, sidechain filter at `sc_hp`.
    fn classic_tone(freq: f32, sc_hp: Option<f32>) -> Vec<f32> {
        let mut left: Vec<f32> = (0..48_000)
            .map(|i| 0.5 * (core::f32::consts::TAU * freq * i as f32 / 48_000.0).sin())
            .collect();
        let mut right = left.clone();
        let mut comp = ButterComp2::new(48_000.0);
        comp.update_parameters(0.8, 0.5, 1.0);
        if let Some(hz) = sc_hp {
            comp.set_sc_hp(hz);
        }
        for (l, r) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
            let mut buffer = Buffer::default();
            let samples = l.len();
            // SAFETY: the slices outlive the buffer.
            unsafe {
                buffer.set_slices(samples, |slices| {
                    slices.clear();
                    slices.push(l);
                    slices.push(r);
                });
            }
            comp.process(&mut buffer);
        }
        left.split_off(24_000)
    }

    fn tone_rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn classic_sidechain_filter_at_20_hz_is_off() {
        assert_eq!(classic_tone(60.0, Some(20.0)), classic_tone(60.0, None));
    }

    #[test]
    fn classic_sidechain_filter_spares_low_end_and_leaves_highs_alone() {
        let gain = |freq: f32| {
            let change =
                tone_rms(&classic_tone(freq, Some(500.0))) / tone_rms(&classic_tone(freq, None));
            20.0 * change.log10()
        };
        let (low, high) = (gain(60.0), gain(5_000.0));
        println!("classic sidechain at 500 Hz: 60 Hz {low:+.2} dB, 5 kHz {high:+.2} dB");
        assert!(low > 1.0, "60 Hz changed by {low} dB");
        assert!(high.abs() < 0.5, "5 kHz changed by {high} dB");
    }

    /// Process a stereo pair in blocks of `block` samples.
    fn run_stereo(
        comp: &mut ButterComp2,
        params: (f32, f32, f32),
        input: (&[f32], &[f32]),
        block: usize,
    ) -> (Vec<f32>, Vec<f32>) {
        let (compress, output, dry_wet) = params;
        let (mut l, mut r) = (input.0.to_vec(), input.1.to_vec());
        for (l, r) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
            comp.update_parameters(compress, output, dry_wet);
            let n = l.len();
            let mut buf = Buffer::default();
            unsafe {
                buf.set_slices(n, |ss| {
                    ss.clear();
                    ss.push(l);
                    ss.push(r);
                });
            }
            comp.process(&mut buf);
        }
        (l, r)
    }

    /// Output 0.5 (unity), fully wet, the same signal on both channels.
    fn run_buttercomp2(comp: &mut ButterComp2, compress: f32, signal: &[f32]) -> Vec<f32> {
        run_stereo(comp, (compress, 0.5, 1.0), (signal, signal), signal.len()).0
    }

    fn sine(amp: f32, hz: f32, sr: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / sr).sin())
            .collect()
    }

    /// Airwindows ButterComp2's per-sample loop (`ButterComp2Proc.cpp`, MIT, Chris Johnson),
    /// without its noise and dither, kept here as the ground truth for the C++ port.
    fn upstream_reference(
        sr: f64,
        (a, b, c): (f64, f64, f64),
        left: &[f32],
        right: &[f32],
    ) -> (Vec<f32>, Vec<f32>) {
        #[derive(Clone, Copy)]
        struct Channel {
            control_a: [f64; 2],
            control_b: [f64; 2],
            target: [f64; 2],
            last_output: f64,
        }
        let rest = Channel {
            control_a: [1.0; 2],
            control_b: [1.0; 2],
            target: [1.0; 2],
            last_output: 0.0,
        };
        let overallscale = sr / 44_100.0;
        let inputgain = 10f64.powf(a * 14.0 / 20.0);
        let compfactor = 0.012 * (a / 135.0);
        let output = b * 2.0;
        let outputgain = (inputgain - 1.0) / 1.5 + 1.0;
        let mut state = [rest; 2];
        let mut flip = false;
        let mut out = (Vec::new(), Vec::new());
        for (l, r) in left.iter().zip(right) {
            let mut frame = [f64::from(*l), f64::from(*r)];
            for (sample, ch) in frame.iter_mut().zip(&mut state) {
                let dry = *sample;
                let x = dry * inputgain;
                let remainder = compfactor / (1.0 + ch.last_output.abs()) / overallscale;
                let divisor = 1.0 - remainder;
                let mut half = [0.0; 2];
                let mut calc = [0.0; 2];
                for (side, signed) in [x, -x].into_iter().enumerate() {
                    let v = (signed + 1.0).max(0.0);
                    half[side] = (v / 2.0).min(1.0);
                    ch.target[side] = ch.target[side] * divisor + v * v * remainder;
                    calc[side] = (1.0 / ch.target[side]).powi(2);
                }
                let side = usize::from(x <= 0.0);
                let control = if flip {
                    &mut ch.control_a
                } else {
                    &mut ch.control_b
                };
                control[side] = control[side] * divisor + calc[side] * remainder;
                let multiplier = control[0] * half[0] + control[1] * half[1];
                let wet = x * multiplier / outputgain * output;
                *sample = wet * c + dry * (1.0 - c);
                ch.last_output = *sample;
            }
            flip = !flip;
            out.0.push(frame[0] as f32);
            out.1.push(frame[1] as f32);
        }
        out
    }

    #[test]
    fn classic_matches_the_upstream_algorithm() {
        for sr in [44_100.0_f32, 48_000.0, 96_000.0] {
            let left = sine(0.8, 110.0, sr, 20_000);
            let right: Vec<f32> = sine(0.3, 997.0, sr, 20_000)
                .iter()
                .zip(sine(0.6, 60.0, sr, 20_000))
                .map(|(a, b)| a + b)
                .collect();
            for params in [
                (0.0_f32, 0.5_f32, 1.0_f32),
                (0.35, 0.5, 1.0),
                (1.0, 0.8, 1.0),
                (0.7, 0.25, 0.4),
            ] {
                let mut comp = ButterComp2::new(sr);
                let got = run_stereo(&mut comp, params, (&left, &right), 256);
                let wide = (
                    f64::from(params.0),
                    f64::from(params.1),
                    f64::from(params.2),
                );
                let want = upstream_reference(f64::from(sr), wide, &left, &right);
                for (name, got, want) in [("L", &got.0, &want.0), ("R", &got.1, &want.1)] {
                    for (i, (g, w)) in got.iter().zip(want).enumerate() {
                        assert!(
                            (g - w).abs() < 1e-6,
                            "{sr} Hz {params:?} {name} sample {i}: {g} vs {w}"
                        );
                    }
                }
            }
        }
    }

    /// Settled level change in dB of a 100 Hz sine of amplitude `amp`.
    fn level_change_db(compress: f32, amp: f32) -> f32 {
        let sr = 48_000.0;
        let input = sine(amp, 100.0, sr, 5 * 48_000);
        let out = run_buttercomp2(&mut ButterComp2::new(sr), compress, &input);
        let energy = |s: &[f32]| s[4 * 48_000..].iter().map(|v| v * v).sum::<f32>();
        10.0 * (energy(&out) / energy(&input)).log10()
    }

    /// The levels measured from the original algorithm on 2026-12-02.
    #[test]
    fn classic_compresses_loud_signals_and_lifts_quiet_ones() {
        for (compress, amp, want) in [
            (0.5, 0.05, 1.68),
            (0.5, 0.9, -7.48),
            (1.0, 0.05, 2.18),
            (1.0, 0.9, -24.58),
        ] {
            let got = level_change_db(compress, amp);
            assert!(
                (got - want).abs() < 0.1,
                "compress {compress}, amplitude {amp}: {got} dB, want {want}"
            );
        }
    }

    #[test]
    fn classic_is_unity_at_the_default_settings() {
        let input = sine(0.9, 100.0, 48_000.0, 4_800);
        let out = run_buttercomp2(&mut ButterComp2::new(48_000.0), 0.0, &input);
        for (x, y) in input.iter().zip(&out) {
            assert!((x - y).abs() < 1e-6, "{y} vs {x}");
        }
    }

    #[test]
    fn classic_output_does_not_depend_on_the_block_size() {
        let input = sine(0.9, 100.0, 48_000.0, 4_097);
        let run = |block| {
            run_stereo(
                &mut ButterComp2::new(48_000.0),
                (0.8, 0.5, 1.0),
                (&input, &input),
                block,
            )
        };
        assert_eq!(run(input.len()), run(63));
    }

    /// A knob move is spread over a block; a move made while the compressor sat out is not.
    #[test]
    fn classic_ramps_a_knob_move_but_not_one_made_while_skipped() {
        let input = [0.5_f32; 256];
        let block = |comp: &mut ButterComp2, output| {
            let out = run_stereo(comp, (0.0, output, 1.0), (&input, &input), 256).0;
            comp.end_block();
            out
        };
        let mut comp = ButterComp2::new(48_000.0);
        block(&mut comp, 1.0);
        let moved = block(&mut comp, 0.5);
        assert!(moved[0] > 0.99, "{}", moved[0]);
        assert!((moved[255] - 0.5).abs() < 1e-6, "{}", moved[255]);

        block(&mut comp, 1.0);
        block(&mut comp, 1.0);
        comp.end_block(); // a block in which it did not run
        let returned = block(&mut comp, 0.5);
        assert!((returned[0] - 0.5).abs() < 1e-6, "{}", returned[0]);
    }

    /// Seconds of one-sided input must not wind the gain up into a burst on the audio after it.
    #[test]
    fn classic_gain_stays_bounded_after_one_sided_input() {
        for dc in [-1.0_f32, -0.5, -0.3, 0.5, 1.0] {
            let mut comp = ButterComp2::new(48_000.0);
            let held = vec![dc; 8 * 48_000];
            run_stereo(&mut comp, (1.0, 0.5, 1.0), (&held, &held), 480);
            let input = sine(0.5, 100.0, 48_000.0, 4 * 48_000);
            let out = run_stereo(&mut comp, (1.0, 0.5, 1.0), (&input, &input), 480).0;
            let peak = out.iter().fold(0.0_f32, |p, v| p.max(v.abs()));
            // At most the makeup's 1.36x times the capped detector's 2x.
            assert!(peak < 1.5, "after {dc}: peak {peak}");
        }
    }

    /// One absurdly large (but finite) sample must not mute half of the wave for seconds.
    #[test]
    fn classic_recovers_from_a_huge_input_sample() {
        let input = sine(0.5, 100.0, 48_000.0, 48_000);
        let mut spiked = input.clone();
        spiked[100] = 1.0e30;
        let run = |signal: &[f32]| {
            run_stereo(
                &mut ButterComp2::new(48_000.0),
                (1.0, 0.5, 1.0),
                (signal, signal),
                480,
            )
            .0
        };
        let (clean, out) = (run(&input), run(&spiked));
        for i in 24_000..48_000 {
            assert!(
                (out[i] - clean[i]).abs() < 0.05,
                "sample {i}: {} vs {}",
                out[i],
                clean[i]
            );
        }
    }

    /// Exact digital silence must let both halves of the detector recover, not only one.
    #[test]
    fn classic_recovers_both_halves_during_digital_silence() {
        let loud = sine(0.9, 100.0, 48_000.0, 5 * 48_000);
        let silence = vec![0.0_f32; 20 * 48_000];
        let quiet = sine(0.01, 100.0, 48_000.0, 480);
        let mut comp = ButterComp2::new(48_000.0);
        for signal in [&loud, &silence] {
            run_stereo(&mut comp, (1.0, 0.5, 1.0), (signal, signal), 480);
        }
        let out = run_stereo(&mut comp, (1.0, 0.5, 1.0), (&quiet, &quiet), 480).0;
        let fresh = run_stereo(
            &mut ButterComp2::new(48_000.0),
            (1.0, 0.5, 1.0),
            (&quiet, &quiet),
            480,
        )
        .0;
        for (i, (a, b)) in out.iter().zip(&fresh).enumerate() {
            assert!((a - b).abs() < 5e-4, "sample {i}: {a} vs {b}");
        }
    }

    /// The original's detector stops at Compress 0 and would hold whatever reduction it had.
    #[test]
    fn classic_releases_when_compress_returns_to_zero() {
        let input = sine(0.9, 100.0, 48_000.0, 48_000);
        let mut comp = ButterComp2::new(48_000.0);
        run_stereo(&mut comp, (1.0, 0.5, 1.0), (&input, &input), 256);
        let out = run_stereo(&mut comp, (0.0, 0.5, 1.0), (&input, &input), 256).0;
        for (i, (x, y)) in input.iter().zip(&out).enumerate().skip(24_000) {
            assert!((x - y).abs() < 1e-3, "sample {i}: {y} vs {x}");
        }
    }

    #[test]
    fn classic_reset_restores_the_initial_state() {
        let input = sine(0.9, 100.0, 48_000.0, 9_600);
        let mut comp = ButterComp2::new(48_000.0);
        let first = run_buttercomp2(&mut comp, 1.0, &input);
        comp.reset();
        assert_eq!(run_buttercomp2(&mut comp, 1.0, &input), first);
    }

    /// One bad sample must not silence or poison the compressor until the host resets it.
    #[test]
    fn classic_recovers_from_a_non_finite_input() {
        let input = sine(0.5, 100.0, 48_000.0, 9_600);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut comp = ButterComp2::new(48_000.0);
            let mut poisoned = input.clone();
            poisoned[100] = bad;
            let out = run_buttercomp2(&mut comp, 1.0, &poisoned);
            assert!(out.iter().all(|v| v.is_finite()), "{bad}");
            assert!(out[4_800..].iter().any(|v| v.abs() > 0.01), "{bad}");
        }
    }

    // ── #22 ButterComp2 (Classic) GR meter accessor ─────────────────────────────

    #[test]
    fn test_buttercomp2_gr_accessor_zero_at_rest() {
        let comp = ButterComp2::new(44100.0);
        assert_eq!(comp.get_gain_reduction_db(), 0.0);
    }

    #[test]
    fn test_buttercomp2_gr_accessor_positive_when_reducing() {
        let mut comp = ButterComp2::new(44100.0);
        let signal = vec![0.9_f32; 20_000];
        run_buttercomp2(&mut comp, 1.0, &signal);
        let gr = comp.get_gain_reduction_db();
        assert!(gr > 0.0, "expected positive GR reading, got {gr}");
        assert!(gr.is_finite());
    }

    #[test]
    fn test_buttercomp2_gr_accessor_resets_to_zero() {
        let mut comp = ButterComp2::new(44100.0);
        let signal = vec![0.9_f32; 20_000];
        run_buttercomp2(&mut comp, 1.0, &signal);
        assert!(comp.get_gain_reduction_db() > 0.0);
        comp.reset();
        assert_eq!(comp.get_gain_reduction_db(), 0.0);
    }

    // ── FetRatio ──────────────────────────────────────────────────────────────

    #[test]
    fn test_fet_ratio_values() {
        assert!((FetRatio::R4.value() - 4.0).abs() < 1e-5);
        assert!((FetRatio::R8.value() - 8.0).abs() < 1e-5);
        assert!((FetRatio::R12.value() - 12.0).abs() < 1e-5);
        assert!((FetRatio::R20.value() - 20.0).abs() < 1e-5);
        // All-buttons uses 20:1 for the gain computer
        assert!((FetRatio::All.value() - 20.0).abs() < 1e-5);
    }

    // ── FetCompressor ─────────────────────────────────────────────────────────

    #[test]
    fn test_fet_compressor_new_initial_state() {
        let fet = FetCompressor::new(44100.0);
        assert!((fet.envelope_db - 0.0).abs() < 1e-5);
        assert!((fet.fast_env_db - 0.0).abs() < 1e-5);
        assert!((fet.input_gain_linear - 1.0).abs() < 1e-5);
        assert!((fet.output_gain_linear - 1.0).abs() < 1e-5);
        assert!(fet.coeff_attack > 0.0 && fet.coeff_attack < 1.0);
        assert!(fet.coeff_release > 0.0 && fet.coeff_release < 1.0);
    }

    #[test]
    fn test_fet_compressor_reset_clears_envelopes() {
        let mut fet = FetCompressor::new(44100.0);
        for _ in 0..500 {
            fet.process_sample(1.0, 1.0);
        }
        fet.reset();
        assert!(
            (fet.envelope_db - 0.0).abs() < 1e-5,
            "envelope_db after reset: {}",
            fet.envelope_db
        );
        assert!(
            (fet.fast_env_db - 0.0).abs() < 1e-5,
            "fast_env_db after reset: {}",
            fet.fast_env_db
        );
        assert!(
            (fet.envelope_fast_db - 0.0).abs() < 1e-5,
            "envelope_fast_db after reset: {}",
            fet.envelope_fast_db
        );
    }

    #[test]
    fn test_fet_compressor_quiet_signal_passes_through() {
        let mut fet = FetCompressor::new(44100.0);
        fet.update_parameters(0.0, 0.0, 0.2, 250.0, FetRatio::R4, false, 20.0);
        // Very quiet signal (well below 0 dB effective threshold)
        let input = 0.001_f32;
        // Outside All-Buttons the stage still outputs at the saturation oversampler's latency
        // (see `saturation_xfade`), so let a constant input flush through before measuring.
        let (mut out_l, mut out_r) = (0.0, 0.0);
        for _ in 0..64 {
            (out_l, out_r) = fet.process_sample(input, input);
        }
        assert!(
            (out_l / input - 1.0).abs() < 0.01,
            "Quiet signal gain: {}",
            out_l / input
        );
        assert!((out_r / input - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_fet_compressor_loud_signal_is_attenuated() {
        // Drive the SC above its 20 Hz HPF corner with a 200 Hz sine. A DC
        // signal here would be filtered to ~0 by the SC HPF and bypass the
        // detector entirely — this test exercises true gain reduction.
        let sr = 44_100.0_f32;
        let mut fet = FetCompressor::new(sr);
        // +6 dB input drive → effective_threshold = -6 dBFS; 0 dBFS signal engages GR
        fet.update_parameters(6.0, 0.0, 0.001, 100.0, FetRatio::R4, false, 20.0);
        let omega = 2.0 * core::f32::consts::PI * 200.0 / sr;
        let mut peak = 0.0_f32;
        for i in 0..4000 {
            let x = (omega * i as f32).sin();
            let (out_l, _) = fet.process_sample(x, x);
            if i > 2000 {
                peak = peak.max(out_l.abs());
            }
        }
        assert!(
            peak < 1.0,
            "Loud signal should be attenuated (peak < unity), got {peak}"
        );
        assert!(peak > 0.0, "Output peak should be positive");
    }

    #[test]
    fn test_fet_compressor_all_buttons_gr_cap() {
        let mut fet = FetCompressor::new(44100.0);
        fet.update_parameters(18.0, 0.0, 0.001, 100.0, FetRatio::All, false, 20.0);

        for _ in 0..5000 {
            fet.process_sample(1.0, 1.0);
        }

        // GR should never exceed the -18 dB cap
        assert!(
            fet.envelope_db >= FET_ALL_BUTTONS_GR_CAP,
            "All-Buttons GR cap violated: envelope_db = {}",
            fet.envelope_db
        );
    }

    /// All-Buttons saturation runs through a halfband oversampler. Hit it
    /// with a high-frequency sine that would aggressively alias at native
    /// rate and verify output stays finite — the saturation should still
    /// produce audible harmonics, but the energy should not fold back.
    #[test]
    fn test_fet_all_buttons_saturation_oversampled_bounded() {
        let mut fet = FetCompressor::new(44100.0);
        fet.update_parameters(6.0, 0.0, 0.001, 50.0, FetRatio::All, false, 20.0);
        // Sweep a sine at ~0.35·Nyquist through 4096 samples — high enough
        // that a naive native-rate x²·sign(x) would alias visibly.
        let mut max_abs = 0.0_f32;
        for i in 0..4096 {
            let x = (2.0 * core::f32::consts::PI * 0.35 * i as f32).sin() * 0.7;
            let (l, r) = fet.process_sample(x, x);
            assert!(
                l.is_finite() && r.is_finite(),
                "non-finite at i={i}: {l},{r}"
            );
            max_abs = max_abs.max(l.abs()).max(r.abs());
        }
        // Saturation should produce a bounded output — under 1.5 in linear
        // for this input level (0.7 amplitude input, All-Buttons saturation
        // coefficient 0.15 → max growth ~x + 0.15·x² ≈ 1.1·|x|).
        assert!(
            max_abs < 1.5,
            "All-Buttons saturation blew up: max |out| = {max_abs}"
        );
    }

    /// ADR-0017: from 88.2 kHz up the All-Buttons saturator oversamples 2x instead of 4x.
    /// The slice lengths follow the oversampler's own factor, so the stage must stay finite
    /// and bounded at those rates, and still adds harmonics to a hot signal.
    #[test]
    fn test_fet_all_buttons_runs_at_2x_from_88k() {
        for (sr, factor) in [
            (44_100.0_f32, 4),
            (88_200.0, 2),
            (96_000.0, 2),
            (192_000.0, 2),
        ] {
            let mut fet = FetCompressor::new(sr);
            assert_eq!(fet.sat_os_l.factor(), factor, "sample rate {sr}");
            fet.update_parameters(6.0, 0.0, 0.001, 50.0, FetRatio::All, false, 20.0);
            let mut max_abs = 0.0_f32;
            for i in 0..4096 {
                let x = (2.0 * core::f32::consts::PI * 0.17 * i as f32).sin() * 0.7;
                let (l, r) = fet.process_sample(x, x);
                assert!(
                    l.is_finite() && r.is_finite(),
                    "non-finite at {sr} Hz, i={i}"
                );
                max_abs = max_abs.max(l.abs()).max(r.abs());
            }
            assert!(max_abs < 1.5, "blew up at {sr} Hz: {max_abs}");
        }
    }

    #[test]
    fn test_fet_compressor_envelope_clamped_in_range() {
        let mut fet = FetCompressor::new(44100.0);
        for _ in 0..5000 {
            fet.process_sample(100.0, 100.0);
        }
        assert!(
            fet.envelope_db >= FET_ENVELOPE_MIN_DB,
            "envelope_db below floor: {}",
            fet.envelope_db
        );
        assert!(
            fet.envelope_db <= 0.0,
            "envelope_db must be <= 0: {}",
            fet.envelope_db
        );
    }

    #[test]
    fn test_fet_compressor_process_produces_finite_output() {
        let mut fet = FetCompressor::new(44100.0);
        fet.update_parameters(6.0, -6.0, 1.0, 200.0, FetRatio::R8, true, 20.0);
        for _ in 0..100 {
            let (l, r) = fet.process_sample(0.5, -0.5);
            assert!(l.is_finite(), "Output L must be finite, got {l}");
            assert!(r.is_finite(), "Output R must be finite, got {r}");
        }
    }

    #[test]
    fn test_fet_compressor_update_dirty_check_skips_recompute() {
        let mut fet = FetCompressor::new(44100.0);
        // First call seeds the cache (NaN → real value)
        fet.update_parameters(0.0, 0.0, 1.0, 200.0, FetRatio::R4, false, 20.0);
        let coeff_before = fet.coeff_attack;
        // Same parameters — dirty check should skip recompute
        fet.update_parameters(0.0, 0.0, 1.0, 200.0, FetRatio::R4, false, 20.0);
        assert!(
            (fet.coeff_attack - coeff_before).abs() < 1e-9,
            "Dirty-check bypass: coeff should not change"
        );
    }

    #[test]
    fn test_fet_compressor_update_new_attack_recomputes() {
        let mut fet = FetCompressor::new(44100.0);
        // First call seeds the cache
        fet.update_parameters(0.0, 0.0, 1.0, 200.0, FetRatio::R4, false, 20.0);
        let coeff_before = fet.coeff_attack;
        // Different attack time — dirty check fires, coefficients recomputed
        fet.update_parameters(0.0, 0.0, 10.0, 200.0, FetRatio::R4, false, 20.0);
        assert!(
            (fet.coeff_attack - coeff_before).abs() > 1e-5,
            "New attack time should change coeff_attack"
        );
    }

    #[test]
    fn test_fet_compressor_coeff_attack_formula() {
        // coeff = exp(-1 / (ms * 0.001 * sr))
        let sr = 44100.0_f32;
        let ms = 1.0_f32;
        let expected = (-1.0_f32 / (ms * 0.001 * sr)).exp();
        let mut fet = FetCompressor::new(sr);
        fet.update_parameters(0.0, 0.0, ms, 200.0, FetRatio::R4, false, 20.0);
        assert!(
            (fet.coeff_attack - expected).abs() < 1e-7,
            "coeff mismatch: {} vs {expected}",
            fet.coeff_attack
        );
    }

    // ── VcaCompressor ─────────────────────────────────────────────────────────

    #[test]
    fn test_vca_compressor_new_does_not_panic() {
        let _vca = VcaCompressor::new(44100.0);
        let _vca = VcaCompressor::new(48000.0);
    }

    #[test]
    fn test_vca_compressor_process_produces_finite_output() {
        let mut vca = VcaCompressor::new(44100.0);
        vca.update_parameters(-18.0, 4.0, 5.0, 100.0, 20.0);
        for _ in 0..200 {
            let (l, r) = vca.process_sample(0.5, 0.5);
            assert!(l.is_finite(), "VCA output L must be finite");
            assert!(r.is_finite(), "VCA output R must be finite");
        }
    }

    #[test]
    fn test_vca_compressor_quiet_passes_through() {
        let mut vca = VcaCompressor::new(44100.0);
        vca.update_parameters(-18.0, 4.0, 5.0, 100.0, 20.0);
        let input = 0.0001_f32;
        let (out_l, out_r) = vca.process_sample(input, input);
        assert!(out_l.is_finite());
        assert!(out_r.is_finite());
    }

    #[test]
    fn test_vca_sc_hp_reduces_gr_for_low_frequency_content() {
        // A loud 30 Hz sine produces full GR with SC HP off, but should
        // produce less GR when the detector filter cuts at 200 Hz.
        let sr = 44100.0_f32;
        let freq = 30.0_f32;
        let amp = 0.5_f32;
        let gain_from = |sc_hp: f32| -> f32 {
            let mut vca = VcaCompressor::new(sr);
            // Tight thresh + high ratio so any level above -30 dB engages GR.
            vca.update_parameters(-30.0, 8.0, 1.0, 50.0, sc_hp);
            let mut max_gr_db = 0.0_f32;
            for i in 0..8000 {
                let x = amp * (2.0 * std::f32::consts::PI * freq * i as f32 / sr).sin();
                vca.process_sample(x, x);
                let gr_db = 20.0 * vca.env_gr.log10();
                if gr_db < max_gr_db {
                    max_gr_db = gr_db;
                }
            }
            max_gr_db
        };
        let gr_off = gain_from(20.0); // filter effectively off
        let gr_on = gain_from(200.0); // filter at 200 Hz
                                      // With the HP on, the detector sees less low energy → less GR (less negative).
        assert!(
            gr_on > gr_off,
            "SC HP should reduce GR for LF content: gr_on={gr_on:.2} dB, gr_off={gr_off:.2} dB"
        );
    }

    #[test]
    fn test_fet_sc_hp_reduces_gr_for_low_frequency_content() {
        let sr = 44100.0_f32;
        let freq = 30.0_f32;
        let amp = 0.7_f32;
        let env_from = |sc_hp: f32| -> f32 {
            let mut fet = FetCompressor::new(sr);
            // Moderate input drive + 8:1 so a 30 Hz tone clearly engages the detector.
            fet.update_parameters(6.0, 0.0, 0.2, 100.0, FetRatio::R8, false, sc_hp);
            let mut max_env = 0.0_f32;
            for i in 0..8000 {
                let x = amp * (2.0 * std::f32::consts::PI * freq * i as f32 / sr).sin();
                fet.process_sample(x, x);
                if fet.envelope_db < max_env {
                    max_env = fet.envelope_db;
                }
            }
            max_env
        };
        let e_off = env_from(20.0);
        let e_on = env_from(200.0);
        assert!(
            e_on > e_off,
            "FET SC HP should reduce LF-induced GR: e_on={e_on:.2} dB, e_off={e_off:.2} dB"
        );
    }

    // ── OpticalCompressor ─────────────────────────────────────────────────────

    #[test]
    fn test_optical_compressor_new_does_not_panic() {
        let _opt = OpticalCompressor::new(44100.0);
    }

    #[test]
    fn test_optical_compressor_process_produces_finite_output() {
        let mut opt = OpticalCompressor::new(44100.0);
        opt.update_parameters(-12.0, 0.5, 0.5);
        for _ in 0..200 {
            let (l, r) = opt.process_sample(0.7, -0.7, -12.0);
            assert!(l.is_finite(), "Optical output L: {l}");
            assert!(r.is_finite(), "Optical output R: {r}");
        }
    }

    #[test]
    fn test_optical_compressor_loud_signal_is_attenuated() {
        let mut opt = OpticalCompressor::new(44100.0);
        opt.update_parameters(-12.0, 0.8, 0.5);
        // Warm up
        for _ in 0..2000 {
            opt.process_sample(1.0, 1.0, -12.0);
        }
        let (out_l, _) = opt.process_sample(1.0, 1.0, -12.0);
        assert!(
            out_l < 1.0,
            "Optical compressor should reduce loud signal, got {out_l}"
        );
    }

    // ── #22 GR meter accessors ────────────────────────────────────────────────

    #[test]
    fn test_fet_compressor_gr_accessor_zero_at_rest() {
        let fet = FetCompressor::new(44100.0);
        assert_eq!(fet.get_gain_reduction_db(), 0.0);
    }

    #[test]
    fn test_fet_compressor_gr_accessor_positive_when_reducing() {
        let sr = 44_100.0_f32;
        let mut fet = FetCompressor::new(sr);
        fet.update_parameters(6.0, 0.0, 0.001, 100.0, FetRatio::R4, false, 20.0);
        let omega = 2.0 * core::f32::consts::PI * 200.0 / sr;
        for i in 0..4000 {
            let x = (omega * i as f32).sin();
            fet.process_sample(x, x);
        }
        let gr = fet.get_gain_reduction_db();
        assert!(gr > 0.0, "Expected positive GR reading, got {gr}");
        assert!(
            (gr - (-fet.envelope_db)).abs() < 1e-6,
            "GR accessor should equal -envelope_db: gr={gr}, envelope_db={}",
            fet.envelope_db
        );
    }

    #[test]
    fn test_vca_compressor_gr_accessor_zero_at_rest() {
        let vca = VcaCompressor::new(44100.0);
        assert_eq!(vca.get_gain_reduction_db(), 0.0);
    }

    #[test]
    fn test_vca_compressor_gr_accessor_positive_when_reducing() {
        let mut vca = VcaCompressor::new(44100.0);
        vca.update_parameters(-30.0, 8.0, 1.0, 50.0, 20.0);
        for _ in 0..2000 {
            vca.process_sample(0.8, 0.8);
        }
        let gr = vca.get_gain_reduction_db();
        assert!(gr > 0.0, "Expected positive GR reading, got {gr}");
        assert!(
            (gr - (-20.0 * vca.env_gr.log10())).abs() < 1e-4,
            "GR accessor should match env_gr-derived dB, got {gr}"
        );
    }

    #[test]
    fn test_optical_compressor_gr_accessor_zero_at_rest() {
        let opt = OpticalCompressor::new(44100.0);
        assert_eq!(opt.get_gain_reduction_db(), 0.0);
    }

    #[test]
    fn test_optical_compressor_gr_accessor_positive_when_reducing() {
        let mut opt = OpticalCompressor::new(44100.0);
        opt.update_parameters(-12.0, 0.8, 0.5);
        for _ in 0..2000 {
            opt.process_sample(1.0, 1.0, -12.0);
        }
        let gr = opt.get_gain_reduction_db();
        assert!(gr > 0.0, "Expected positive GR reading, got {gr}");
        assert!(
            (gr - opt.env_fast_l.max(opt.env_fast_r)).abs() < 1e-6,
            "GR accessor should equal max(env_fast_l, env_fast_r), got {gr}"
        );
    }

    /// FET input and output gain changes must glide across the block, not step (a step clicks).
    #[test]
    fn test_fet_gain_changes_ramp_across_the_block() {
        const N: usize = 256;
        // Far below the threshold, so the output is just the two gains times the input.
        const LEVEL: f32 = 1e-4;
        for (name, input_db, output_db) in [("input", 12.0, 0.0), ("output", 0.0, 12.0)] {
            let mut fet = FetCompressor::new(48_000.0);
            let set = |fet: &mut FetCompressor, i: f32, o: f32| {
                fet.update_parameters(i, o, 0.2, 250.0, FetRatio::R4, false, 20.0);
            };
            let run = |fet: &mut FetCompressor| {
                let mut l = vec![LEVEL; N];
                let mut r = vec![LEVEL; N];
                let mut buffer = Buffer::default();
                // SAFETY: the slices outlive the buffer, which is dropped before they are read.
                unsafe {
                    buffer.set_slices(N, |slices| {
                        slices.clear();
                        slices.push(&mut l);
                        slices.push(&mut r);
                    });
                }
                fet.process(&mut buffer);
                drop(buffer);
                l
            };
            set(&mut fet, 0.0, 0.0);
            let mut before = run(&mut fet);
            for _ in 0..8 {
                before = run(&mut fet);
            }
            set(&mut fet, input_db, output_db);
            let mut samples = vec![before[N - 1]];
            for _ in 0..3 {
                samples.extend(run(&mut fet));
            }

            let total = samples[samples.len() - 1] - samples[0];
            assert!(total > 2.0 * LEVEL, "{name}: gain did not arrive ({total})");
            let largest = samples
                .windows(2)
                .fold(0.0_f32, |max, w| max.max((w[1] - w[0]).abs()));
            assert!(
                largest <= 0.05 * total,
                "{name}: step of {largest} in a change of {total}"
            );
        }
    }

    /// VCA threshold and ratio changes must glide across the block even with the fastest attack.
    #[test]
    fn test_vca_threshold_and_ratio_ramp_across_the_block() {
        const N: usize = 256;
        const LEVEL: f32 = 0.5;
        for (name, from, to) in [
            ("threshold", (0.0, 4.0), (-30.0, 4.0)),
            ("ratio", (-30.0, 1.5), (-30.0, 20.0)),
        ] {
            let mut vca = VcaCompressor::new(48_000.0);
            let set = |vca: &mut VcaCompressor, p: (f32, f32)| {
                vca.update_parameters(p.0, p.1, 0.1, 100.0, 20.0);
            };
            let run = |vca: &mut VcaCompressor| {
                // Alternating, so the detector's high-pass does not remove it.
                let mut l: Vec<f32> = (0..N)
                    .map(|n| if n % 2 == 0 { LEVEL } else { -LEVEL })
                    .collect();
                let mut r = l.clone();
                let mut buffer = Buffer::default();
                // SAFETY: the slices outlive the buffer, which is dropped before they are read.
                unsafe {
                    buffer.set_slices(N, |slices| {
                        slices.clear();
                        slices.push(&mut l);
                        slices.push(&mut r);
                    });
                }
                vca.process(&mut buffer);
                drop(buffer);
                l.iter().map(|x| x.abs()).collect::<Vec<f32>>()
            };
            set(&mut vca, from);
            let mut before = run(&mut vca);
            for _ in 0..40 {
                before = run(&mut vca); // settle the 10 ms RMS detector
            }
            set(&mut vca, to);
            let mut samples = vec![before[N - 1]];
            for _ in 0..3 {
                samples.extend(run(&mut vca));
            }

            let total = (samples[samples.len() - 1] - samples[0]).abs();
            assert!(total > 0.05, "{name}: gain did not change ({total})");
            let largest = samples
                .windows(2)
                .fold(0.0_f32, |max, w| max.max((w[1] - w[0]).abs()));
            assert!(
                largest <= 0.05 * total,
                "{name}: step of {largest} in a change of {total}"
            );
        }
    }

    /// Raising FET Input also lowers the threshold. Both must move together across the block: a
    /// threshold that jumps ahead of the drive cuts a notch into a signal that is above it.
    #[test]
    fn test_fet_threshold_follows_the_input_ramp() {
        const N: usize = 256;
        const LEVEL: f32 = 0.5;
        let mut fet = FetCompressor::new(48_000.0);
        let set = |fet: &mut FetCompressor, input_db: f32| {
            fet.update_parameters(input_db, 0.0, 0.02, 250.0, FetRatio::R4, false, 20.0);
        };
        let run = |fet: &mut FetCompressor| {
            // Alternating, so the detector's high-pass does not remove it.
            let mut l: Vec<f32> = (0..N)
                .map(|n| if n % 2 == 0 { LEVEL } else { -LEVEL })
                .collect();
            let mut r = l.clone();
            let mut buffer = Buffer::default();
            // SAFETY: the slices outlive the buffer, which is dropped before they are read.
            unsafe {
                buffer.set_slices(N, |slices| {
                    slices.clear();
                    slices.push(&mut l);
                    slices.push(&mut r);
                });
            }
            fet.process(&mut buffer);
            drop(buffer);
            l.iter().map(|x| x.abs()).collect::<Vec<f32>>()
        };
        set(&mut fet, 0.0);
        let mut before = run(&mut fet);
        for _ in 0..40 {
            before = run(&mut fet);
        }
        set(&mut fet, 12.0);
        let mut samples = vec![before[N - 1]];
        for _ in 0..3 {
            samples.extend(run(&mut fet));
        }

        let largest = samples
            .windows(2)
            .fold(0.0_f32, |max, w| max.max((w[1] - w[0]).abs()));
        assert!(
            largest <= 0.02 * LEVEL,
            "step of {largest} at level {LEVEL}"
        );
    }

    /// `reset` forgets the detector filters too: a stale tail, or a non-finite sample stuck in
    /// them, would otherwise steer the gain afterwards.
    #[test]
    fn test_reset_clears_the_detector_filters() {
        fn tone(n: usize) -> f32 {
            0.5 * (n as f32 * 0.1).sin()
        }

        let optical = || {
            let mut c = OpticalCompressor::new(48_000.0);
            c.update_parameters(-40.0, 50.0, 50.0);
            c.set_sc_hp(200.0);
            c
        };
        let (mut used, mut fresh) = (optical(), optical());
        used.process_sample(f32::NAN, f32::NAN, -40.0);
        used.reset();
        for n in 0..256 {
            assert_eq!(
                used.process_sample(tone(n), tone(n), -40.0),
                fresh.process_sample(tone(n), tone(n), -40.0),
                "Optical, sample {n}"
            );
        }

        let vca = || {
            let mut c = VcaCompressor::new(48_000.0);
            c.update_parameters(-40.0, 10.0, 10.0, 100.0, 200.0);
            c
        };
        let (mut used, mut fresh) = (vca(), vca());
        used.process_sample(f32::NAN, f32::NAN);
        used.reset();
        for n in 0..256 {
            assert_eq!(
                used.process_sample(tone(n), tone(n)),
                fresh.process_sample(tone(n), tone(n)),
                "VCA, sample {n}"
            );
        }

        let fet = || {
            let mut c = FetCompressor::new(48_000.0);
            c.update_parameters(30.0, 0.0, 0.02, 250.0, FetRatio::R20, false, 200.0);
            c
        };
        let (mut used, mut fresh) = (fet(), fet());
        used.process_sample(f32::NAN, f32::NAN);
        used.reset();
        for n in 0..256 {
            assert_eq!(
                used.process_sample(tone(n), tone(n)),
                fresh.process_sample(tone(n), tone(n)),
                "FET, sample {n}"
            );
        }
    }
}
