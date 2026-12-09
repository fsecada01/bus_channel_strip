// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Sheen Module — master-end "polish coat".
//!
//! Pinned at the end of the chain (post-Punch, pre-master-gain). Always present
//! in the signal flow regardless of slot order; not user-reorderable. The brass
//! "API" plate in the chassis header is the only front-panel surface; the
//! five sliders below live on a hidden back view.
//!
//! Five stages, in processing order:
//!
//! ```text
//! [in] -> BODY (low shelf) -> PRESENCE (peak) -> AIR (high shelf)
//!      -> WARMTH (Inflator polynomial @ 4x oversample, 2x from 88.2 kHz up)
//!      -> WIDTH (M/S side-only HPF + high shelf)
//!      -> [out]
//! ```
//!
//! Stage rationale and citations live in `docs/adr/0006-sheen-pinned-master-end-polish.md`.

use crate::detune::{micro_detune_pair, DetuneRng};
use crate::hysteresis::HysteresisCell;
use crate::oversampler::{saturation_os_factor, Oversampler, SATURATION_OS_MAX_FACTOR};
use crate::saturation_xfade::SatDryPath;
use crate::shaping::{Filter, FilterType};
use crate::svf::{SvfCoefficients, SvfType, TptSvf};
use nice_plug::buffer::Buffer;

// ============================================================================
// Stage constants — fixed frequencies / Qs from the spec
// ============================================================================

/// BODY: low shelf at 100 Hz, conservative Q for a smooth contour.
const BODY_FREQ_HZ: f32 = 100.0;
const BODY_Q: f32 = 0.707;

/// PRESENCE: peak EQ at 3 kHz, Q=1.0 for a focused but musical bell.
const PRESENCE_FREQ_HZ: f32 = 3000.0;
const PRESENCE_Q: f32 = 1.0;

/// AIR: high shelf at 14 kHz with a low Q. Low Q matters here — high-Q air
/// shelves create a resonant peak just below the corner that sounds glassy.
const AIR_FREQ_HZ: f32 = 14000.0;
const AIR_Q: f32 = 0.5;

/// WIDTH stage operates only on the side signal of an M/S decomposition.
/// The HPF kills bass below 150 Hz (mono lows protect the low end), the
/// shelf adds optional brilliance above 500 Hz.
const WIDTH_HPF_HZ: f32 = 150.0;
const WIDTH_HPF_Q: f32 = 0.707;
const WIDTH_SHELF_HZ: f32 = 500.0;
const WIDTH_SHELF_Q: f32 = 0.707;

/// At width_param = 1.0 the side gets +25% above 500 Hz (≈ +1.94 dB on the
/// side energy). Held intentionally subtle — width slamming sounds gimmicky.
const MAX_WIDTH_GAIN: f32 = 0.25;

// ============================================================================
// Inflator polynomial — Sonnox Curve = 0
// ============================================================================
//
// Public-domain reverse-engineered transfer function (RCJacH JSFX, nulls the
// original Sonnox at every Curve setting):
//
//   f(x) = A·x + B·x² + C·x³ - D·(x² - 2x³ + x⁴)
//
// At Curve = 0 (the most-loved setting per the polish-plugin synthesis):
//   A = 1.5, B = 0, C = -0.5, D = 0.0625
//
// Expanded into a single quartic in x:
//   f(x) = 1.5·x + (-0.0625)·x² + (-0.5 + 0.125)·x³ + (-0.0625)·x⁴
//        = 1.5·x  -  0.0625·x²  -  0.375·x³  -  0.0625·x⁴
//
// f(0) = 0 and f(1) = 1 by construction; f(-1) = -1.25 (asymmetric — adds
// even-order content). The Effect mix scales the asymmetry back at the
// 20% factory default, where the worst-case excursion is ≈ -1.05.

const INFLATOR_X1: f32 = 1.5;
const INFLATOR_X2: f32 = -0.0625;
const INFLATOR_X3: f32 = -0.375;
const INFLATOR_X4: f32 = -0.0625;

// The quartic is only a waveshaper on [-1.5, 1]: f'(x) = 0 at both ends and
// f rises monotonically between them. Past either end it folds back over
// (f(2) = -1.25), so a hot input would invert the shaped path. Clamping to
// the stationary points keeps the curve C1 and identical inside the domain.
const INFLATOR_MIN_IN: f32 = -1.5;
const INFLATOR_MAX_IN: f32 = 1.0;

/// Base (below 88.2 kHz) 4× oversampling for the warmth shaper, routed through the same
/// Kaiser-windowed halfband FIR cascade (`crate::oversampler::Oversampler`)
/// used by ButterComp2/Pultec/Transformer — the v2.0 DSP-track floor for
/// every nonlinear module (see `docs/V2_ROADMAP.md` §3.1, tracked in #14).
/// The polynomial generates 4th-order products (cubic+quartic); 4× keeps
/// their alias well clear of the audible band with real stopband rejection
/// instead of the legacy 2×/linear-interp scheme's crude suppression.
const OS_MAX: usize = SATURATION_OS_MAX_FACTOR;

// ============================================================================
// SheenModule
// ============================================================================

pub struct SheenModule {
    sample_rate: f32,

    // EQ stages — `Filter` keeps per-channel state so stereo processing stays
    // phase-coherent (per `feedback_stereo_biquad_state.md`).
    body: Filter,
    presence: Filter,
    air: Filter,

    /// Per-instance stereo micro-detune (#17, TMT-style) applied to BODY /
    /// PRESENCE / AIR — WIDTH's `width_hpf`/`width_shelf` only ever see the
    /// mono-derived side signal, so there's no L/R to decorrelate there.
    /// Redrawn on `reset()`. Not exposed as a parameter.
    detune_rng: DetuneRng,
    detune: [f32; 2],

    // WIDTH side-channel filters. These see ONE signal (the M/S-derived
    // side), so a single TPT SVF — not a stereo `Filter` — is correct.
    width_hpf: TptSvf,
    width_shelf: TptSvf,

    // WARMTH oversamplers — one halfband-FIR Oversampler per channel, run
    // inline (one sample in → OS_MAX samples out) like Pultec's tube
    // stage and Transformer's saturation core.
    warmth_os: [Oversampler; 2],
    /// Per-channel delayed-dry path: with WARMTH off the stage still outputs the signal at the
    /// oversampler latency, crossfaded over 1 ms when WARMTH switches (see `saturation_xfade`).
    warmth_dry: [SatDryPath; 2],
    /// Play-operator hysteresis cells (#16, ADR-0012) for the "tape"
    /// sub-mode — one per channel, engaged only when `tape_mode` is set.
    warmth_hysteresis: [HysteresisCell; 2],
    /// Tracks whether the WARMTH stage was active on the previous buffer, so
    /// `process()` can restart the tape-mode hysteresis cells exactly once on
    /// re-entry. (The `warmth_os` FIR history is rebuilt by `warmth_dry`.)
    warmth_was_active: bool,
    /// #16: routes WARMTH through the hysteresis cell when true. Off by
    /// default — WARMTH's factory-default sound is unchanged unless a user
    /// opts in.
    tape_mode: bool,

    // Cached parameter values. Compared against incoming params each buffer
    // so coefficients only regenerate when a slider actually moves —
    // tan/powf in the SVF coefficient design is the most expensive op in
    // this module.
    body_db: f32,
    presence_db: f32,
    air_db: f32,
    warmth_effect: f32,
    width_param: f32,

    // Per-stage bypasses. Each one is a flat boolean check at the top of its
    // stage block — no allocation, no indirection.
    body_bypass: bool,
    presence_bypass: bool,
    air_bypass: bool,
    warmth_bypass: bool,
    width_bypass: bool,

    /// Master Sheen bypass. When true, `process()` returns immediately
    /// without touching the buffer.
    sheen_bypass: bool,

    // Coefficient-regen flags. Set in `update_parameters` when the cached
    // value disagrees with the new value; consumed and cleared by
    // `regen_coeffs_if_dirty` at the top of `process()`.
    dirty_body: bool,
    dirty_presence: bool,
    dirty_air: bool,
    dirty_width: bool,

    /// #22: smoothed WARMTH harmonic-content proxy for the GUI saturation
    /// meter. Fast attack / slow release; decays toward 0 whenever WARMTH
    /// isn't actively running (bypassed or effect ~0).
    warmth_saturation_level: f32,
}

impl SheenModule {
    /// Construct a new SheenModule at the given host sample rate. Initial
    /// parameter cache matches the spec's factory defaults so the first
    /// processed buffer already has the right tonality even before the
    /// host pushes its first parameter update.
    pub fn new(sample_rate: f32) -> Self {
        let mut detune_rng = DetuneRng::seed_from_entropy();
        let detune = micro_detune_pair(&mut detune_rng);

        let body = Filter::new(
            sample_rate,
            FilterType::LowShelf,
            BODY_FREQ_HZ,
            BODY_Q,
            1.0, // factory default body_db
            detune,
        );
        let presence = Filter::new(
            sample_rate,
            FilterType::Bell,
            PRESENCE_FREQ_HZ,
            PRESENCE_Q,
            0.0, // factory default presence_db (transparent)
            detune,
        );
        let air = Filter::new(
            sample_rate,
            FilterType::HighShelf,
            AIR_FREQ_HZ,
            AIR_Q,
            1.8, // factory default air_db
            detune,
        );

        let hpf_coeff =
            SvfCoefficients::new(SvfType::HighPass, sample_rate, WIDTH_HPF_HZ, WIDTH_HPF_Q);
        let shelf_coeff = SvfCoefficients::new(
            SvfType::HighShelf(width_shelf_db_for(0.5)), // factory default width=0.5
            sample_rate,
            WIDTH_SHELF_HZ,
            WIDTH_SHELF_Q,
        );

        // Oversamplers are used inline (one sample in → OS_MAX samples
        // out), so `max_block_size = 1` keeps their scratch buffers minimal
        // — same convention as Pultec's tube stage and Transformer's core.
        let os_factor = saturation_os_factor(sample_rate);
        let make_warmth_os = || Oversampler::new_saturation(os_factor);

        Self {
            sample_rate,
            body,
            presence,
            air,
            detune_rng,
            detune,
            width_hpf: TptSvf::new(hpf_coeff),
            width_shelf: TptSvf::new(shelf_coeff),
            warmth_os: [make_warmth_os(), make_warmth_os()],
            warmth_dry: std::array::from_fn(|_| SatDryPath::for_factor(sample_rate, os_factor)),
            warmth_hysteresis: std::array::from_fn(|_| {
                HysteresisCell::new(sample_rate * os_factor as f32)
            }),
            warmth_was_active: false,
            tape_mode: false,
            body_db: 1.0,
            presence_db: 0.0,
            air_db: 1.8,
            warmth_effect: 0.20,
            width_param: 0.5,
            body_bypass: false,
            presence_bypass: false,
            air_bypass: false,
            warmth_bypass: false,
            width_bypass: false,
            sheen_bypass: false,
            dirty_body: false,
            dirty_presence: false,
            dirty_air: false,
            dirty_width: false,
            warmth_saturation_level: 0.0,
        }
    }

    /// Update cached parameter state. Called once per buffer from the audio
    /// callback before `process()`. Coefficient regeneration is deferred to
    /// `process()` and skipped entirely when no value changed — a cheap
    /// no-op on the steady-state path where nothing is being automated.
    #[allow(clippy::too_many_arguments)]
    pub fn update_parameters(
        &mut self,
        sheen_bypass: bool,
        body_db: f32,
        body_bypass: bool,
        presence_db: f32,
        presence_bypass: bool,
        air_db: f32,
        air_bypass: bool,
        warmth_effect: f32,
        warmth_bypass: bool,
        warmth_tape_mode: bool,
        width_param: f32,
        width_bypass: bool,
    ) {
        self.sheen_bypass = sheen_bypass;

        // Float compare with a small epsilon — sliders smoothed via
        // SmoothingStyle::Linear bounce within ~1e-4 of the target each
        // frame, so a hard `!=` would treat every settled buffer as dirty.
        if (body_db - self.body_db).abs() > 1.0e-4 {
            self.body_db = body_db;
            self.dirty_body = true;
        }
        if (presence_db - self.presence_db).abs() > 1.0e-4 {
            self.presence_db = presence_db;
            self.dirty_presence = true;
        }
        if (air_db - self.air_db).abs() > 1.0e-4 {
            self.air_db = air_db;
            self.dirty_air = true;
        }
        if (width_param - self.width_param).abs() > 1.0e-4 {
            self.width_param = width_param;
            self.dirty_width = true;
        }
        // Warmth Effect doesn't drive a filter; clamp and stash directly.
        self.warmth_effect = warmth_effect.clamp(0.0, 1.0);

        self.body_bypass = body_bypass;
        self.presence_bypass = presence_bypass;
        self.air_bypass = air_bypass;
        self.warmth_bypass = warmth_bypass;
        self.tape_mode = warmth_tape_mode;
        self.width_bypass = width_bypass;
    }

    /// Process a stereo buffer in place. Lock-free, allocation-free.
    pub fn process(&mut self, buffer: &mut Buffer) {
        if self.sheen_bypass {
            // Meter would otherwise freeze at its last reading — same decay
            // rate as the per-sample WARMTH-inactive branch below (issue #22).
            self.warmth_saturation_level *= 0.99;
            self.process_bypassed(buffer);
            return;
        }

        self.regen_coeffs_if_dirty();

        // Computed once per buffer (params are buffer-granular, like every
        // other cached value here) so the per-sample loop below doesn't
        // re-evaluate it, and so the active→skipped transition can be
        // detected exactly once rather than per-sample.
        let warmth_active = !self.warmth_bypass && self.warmth_effect > 1.0e-6;
        if warmth_active && !self.warmth_was_active {
            // WARMTH is engaging after a gap. The oversampler history is rebuilt from the
            // dry ring by `SatDryPath` (no stale FIR content replays); the tape-mode
            // hysteresis cell has no such history, so restart it from rest here rather
            // than from whatever it held when WARMTH stopped.
            for h in &mut self.warmth_hysteresis {
                h.reset();
            }
        }
        self.warmth_was_active = warmth_active;

        let mut warmth_scratch = [0.0_f32; OS_MAX];

        for mut frame in buffer.iter_samples() {
            let mut iter = frame.iter_mut();
            let (l_ref, r_ref) = match (iter.next(), iter.next()) {
                (Some(l), Some(r)) => (l, r),
                // Mono or surround layouts: skip rather than corrupt.
                _ => continue,
            };

            let mut l = *l_ref;
            let mut r = *r_ref;

            // ── BODY ─ low shelf @ 100 Hz ───────────────────────────────
            if !self.body_bypass {
                l = self.body.run_ch(l, 0);
                r = self.body.run_ch(r, 1);
            }

            // ── PRESENCE ─ peaking @ 3 kHz ──────────────────────────────
            if !self.presence_bypass {
                l = self.presence.run_ch(l, 0);
                r = self.presence.run_ch(r, 1);
            }

            // ── AIR ─ high shelf @ 14 kHz ───────────────────────────────
            if !self.air_bypass {
                l = self.air.run_ch(l, 0);
                r = self.air.run_ch(r, 1);
            }

            // ── WARMTH ─ Inflator-style polynomial @ 4× (2× from 88.2 kHz) oversample ──
            // Skip the whole stage when effect is at-or-below noise floor;
            // saves the polynomial and the oversampler hop on the dry path.
            // The stage always outputs at the oversampler latency: wet while active, the
            // delayed dry copy while off, a 1 ms crossfade between them as it switches.
            let route_l = self.warmth_dry[0].route(warmth_active, &mut self.warmth_os[0]);
            let route_r = self.warmth_dry[1].route(warmth_active, &mut self.warmth_os[1]);
            if route_l.needs_wet() || route_r.needs_wet() {
                let pre_l = l;
                let pre_r = r;
                let wet_l = if route_l.needs_wet() {
                    self.process_warmth(l, 0, &mut warmth_scratch)
                } else {
                    0.0
                };
                let wet_r = if route_r.needs_wet() {
                    self.process_warmth(r, 1, &mut warmth_scratch)
                } else {
                    0.0
                };
                l = self.warmth_dry[0].finish(pre_l, route_l, wet_l);
                r = self.warmth_dry[1].finish(pre_r, route_r, wet_r);
                // #22: smoothed harmonic-content proxy for the GUI meter —
                // fast attack / slow release, mirroring Transformer's.
                let diff = ((wet_l - pre_l).abs() + (wet_r - pre_r).abs()) * 0.5;
                if diff > self.warmth_saturation_level {
                    self.warmth_saturation_level = diff;
                } else {
                    self.warmth_saturation_level += (diff - self.warmth_saturation_level) * 0.01;
                }
            } else {
                l = self.warmth_dry[0].finish(l, route_l, 0.0);
                r = self.warmth_dry[1].finish(r, route_r, 0.0);
                self.warmth_saturation_level *= 0.99;
            }

            // ── WIDTH ─ M/S side-only HPF + shelf ───────────────────────
            // Side channel sees a HPF (mono-fy bass) and a high shelf
            // (subtly lift sides above 500 Hz). Mid passes through clean.
            if !self.width_bypass {
                let mid = (l + r) * 0.5;
                let mut side = (l - r) * 0.5;
                side = self.width_hpf.run(side);
                side = self.width_shelf.run(side);
                l = mid + side;
                r = mid - side;
            }

            *l_ref = l;
            *r_ref = r;
        }
    }

    /// Delay `buffer` by the WARMTH stage's latency without processing it, for a bypassed
    /// Sheen and for global bypass (ADR-0020).
    pub fn process_bypassed(&mut self, buffer: &mut Buffer) {
        for (dry, channel) in self.warmth_dry.iter_mut().zip(buffer.as_slice().iter_mut()) {
            for sample in channel.iter_mut() {
                *sample = dry.drain(*sample);
            }
        }
    }

    /// Per-block bookkeeping, called by the host once per processed block. A bypassed or absent
    /// module still feeds its delayed-dry rings through `process_bypassed` (ADR-0020); a block
    /// that fed nothing leaves them stale, so they are not read back. See [`SatDryPath::end_block`].
    pub fn end_block(&mut self) {
        for d in &mut self.warmth_dry {
            d.end_block();
        }
    }

    /// Reset the warmth oversamplers' halfband-FIR delay lines. EQ filter
    /// state is left to settle naturally with silence input: the host calls
    /// `reset()` on transport start where the buffer leading edge is silence
    /// anyway, so any residual filter energy decays within ~100 samples for
    /// our chosen Q values, and leaving it avoids a step at the reset point.
    pub fn reset(&mut self) {
        // #17: redraw this instance's stereo micro-detune and force BODY /
        // PRESENCE / AIR to regenerate coefficients with it on the very next
        // `process()` call — the dirty flags otherwise only trip on a slider
        // move, which could leave the old detune in effect indefinitely.
        self.detune = micro_detune_pair(&mut self.detune_rng);
        self.dirty_body = true;
        self.dirty_presence = true;
        self.dirty_air = true;
        for os in &mut self.warmth_os {
            os.reset();
        }
        for d in &mut self.warmth_dry {
            d.reset();
        }
        for h in &mut self.warmth_hysteresis {
            h.reset();
        }
        self.warmth_saturation_level = 0.0;
    }

    /// Current WARMTH saturation level for the GUI meter. Not a calibrated
    /// unit, just a relative "how much coloration is happening right now"
    /// signal; 0.0 = none.
    pub fn get_warmth_saturation_level(&self) -> f32 {
        self.warmth_saturation_level
    }

    /// Pure frequency-response probe (dB) for the inline EQ spectrum strip
    /// (issue #22), covering the BODY/PRESENCE/AIR stages only — WARMTH and
    /// WIDTH aren't frequency-response-relevant. Computed straight from
    /// parameter values with no access to any live filter/audio-thread
    /// state, so it's safe to call from the GUI thread.
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // only the GUI editor calls this outside tests
    pub fn frequency_response_db(
        sample_rate: f32,
        body_db: f32,
        body_bypass: bool,
        presence_db: f32,
        presence_bypass: bool,
        air_db: f32,
        air_bypass: bool,
        probe_hz: f32,
    ) -> f32 {
        let w = core::f32::consts::TAU * probe_hz / sample_rate;
        let mut total_db = 0.0;
        if !body_bypass {
            total_db += SvfCoefficients::new(
                SvfType::LowShelf(body_db),
                sample_rate,
                BODY_FREQ_HZ,
                BODY_Q,
            )
            .magnitude_db(w);
        }
        if !presence_bypass {
            total_db += SvfCoefficients::new(
                SvfType::Bell(presence_db),
                sample_rate,
                PRESENCE_FREQ_HZ,
                PRESENCE_Q,
            )
            .magnitude_db(w);
        }
        if !air_bypass {
            total_db +=
                SvfCoefficients::new(SvfType::HighShelf(air_db), sample_rate, AIR_FREQ_HZ, AIR_Q)
                    .magnitude_db(w);
        }
        total_db
    }

    // ------------------------------------------------------------------
    // Internal helpers
    // ------------------------------------------------------------------

    /// Regenerate any dirty filter coefficients. Each branch only runs when
    /// its corresponding slider actually moved since last buffer.
    fn regen_coeffs_if_dirty(&mut self) {
        if self.dirty_body {
            self.body.update_parameters(
                self.sample_rate,
                FilterType::LowShelf,
                BODY_FREQ_HZ,
                BODY_Q,
                self.body_db,
                self.detune,
            );
            self.dirty_body = false;
        }
        if self.dirty_presence {
            self.presence.update_parameters(
                self.sample_rate,
                FilterType::Bell,
                PRESENCE_FREQ_HZ,
                PRESENCE_Q,
                self.presence_db,
                self.detune,
            );
            self.dirty_presence = false;
        }
        if self.dirty_air {
            self.air.update_parameters(
                self.sample_rate,
                FilterType::HighShelf,
                AIR_FREQ_HZ,
                AIR_Q,
                self.air_db,
                self.detune,
            );
            self.dirty_air = false;
        }
        if self.dirty_width {
            let shelf_db = width_shelf_db_for(self.width_param);
            self.width_shelf.update_coefficients(SvfCoefficients::new(
                SvfType::HighShelf(shelf_db),
                self.sample_rate,
                WIDTH_SHELF_HZ,
                WIDTH_SHELF_Q,
            ));
            self.dirty_width = false;
        }
    }

    /// Oversampled Inflator pass for one channel (4× below 88.2 kHz, 2× from there up;
    /// ADR-0017). Upsamples through the
    /// shared Kaiser-windowed halfband FIR cascade, applies the Inflator
    /// transfer function (with per-sample wet/dry mix) at the oversampled rate, then
    /// downsamples back — same pattern as Pultec's tube stage and
    /// Transformer's saturation core, replacing the legacy 2×
    /// linear-interpolation-up / 1-pole-IIR-down scheme.
    #[inline]
    fn process_warmth(&mut self, x: f32, ch: usize, scratch: &mut [f32; OS_MAX]) -> f32 {
        let mix = self.warmth_effect;
        let dry = 1.0 - mix;

        let factor = self.warmth_os[ch].factor();
        {
            let up = self.warmth_os[ch].upsample(x, 0);
            for i in 0..factor {
                // Off still calls through with amount=0 (an exact passthrough,
                // see HysteresisCell::process) rather than skipping the cell
                // entirely, so y_prev keeps tracking the live signal instead
                // of freezing at a stale value that would click when tape
                // mode is re-engaged.
                let hyst_amount = if self.tape_mode { mix } else { 0.0 };
                let shaped = inflator(self.warmth_hysteresis[ch].process(up[i], hyst_amount));
                scratch[i] = dry * up[i] + mix * shaped;
            }
        }
        self.warmth_os[ch].downsample(&scratch[..factor], 0)
    }
}

/// Map the `width_param` (0..=1) to dB for the side-channel high shelf.
/// At width = 0.0 → 0 dB (no width change). At width = 1.0 → +1.94 dB.
#[inline]
fn width_shelf_db_for(width_param: f32) -> f32 {
    let w = width_param.clamp(0.0, 1.0);
    20.0 * (1.0 + MAX_WIDTH_GAIN * w).log10()
}

/// Sonnox Inflator transfer function at Curve = 0, flat outside its
/// monotone domain `[INFLATOR_MIN_IN, INFLATOR_MAX_IN]`. Inlined hot path.
#[inline]
fn inflator(x: f32) -> f32 {
    let x = x.clamp(INFLATOR_MIN_IN, INFLATOR_MAX_IN);
    let x2 = x * x;
    let x3 = x2 * x;
    let x4 = x2 * x2;
    INFLATOR_X1 * x + INFLATOR_X2 * x2 + INFLATOR_X3 * x3 + INFLATOR_X4 * x4
}

// Compile-time assertion that the scratch capacity covers the shared saturation policy's base
// factor (the v2.0 floor, #14). From 88.2 kHz up the factor drops to 2 (ADR-0017); `OS_MAX` is
// only the maximum, which sizes the scratch array.
const _: () = assert!(
    OS_MAX >= crate::oversampler::SATURATION_OS_BASE_FACTOR,
    "WARMTH scratch must cover the saturation base oversampling factor"
);

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// inflator() must satisfy the two anchoring values that define the
    /// Inflator @ Curve = 0 transfer: f(0) = 0 and f(1) = 1.
    #[test]
    fn inflator_anchors_at_0_and_1() {
        assert!(inflator(0.0).abs() < 1.0e-7);
        assert!((inflator(1.0) - 1.0).abs() < 1.0e-6);
    }

    /// inflator() must produce its documented asymmetry at -1: f(-1) = -1.25.
    /// This is the source of the even-order harmonic content.
    #[test]
    fn inflator_asymmetry_at_minus_one() {
        let want = -1.25_f32;
        assert!(
            (inflator(-1.0) - want).abs() < 1.0e-6,
            "got {}, want {want}",
            inflator(-1.0)
        );
    }

    /// inflator() small-signal gain at the origin must be the documented
    /// A coefficient (1.5×). Approximate with a tiny derivative.
    #[test]
    fn inflator_small_signal_gain_is_one_point_five() {
        let dx = 1.0e-4_f32;
        let slope = (inflator(dx) - inflator(-dx)) / (2.0 * dx);
        assert!(
            (slope - 1.5).abs() < 1.0e-3,
            "small-signal slope {slope}, want 1.5"
        );
    }

    /// Past its domain the quartic folds back over; the clamped shaper must
    /// stay monotone, flatten at both stationary points, and match the plain
    /// quartic inside the domain.
    #[test]
    fn inflator_clamp_is_monotone_and_flat_outside_domain() {
        let quartic = |x: f32| {
            INFLATOR_X1 * x
                + INFLATOR_X2 * x * x
                + INFLATOR_X3 * x * x * x
                + INFLATOR_X4 * x * x * x * x
        };
        let mut prev = inflator(-3.0);
        for i in -300..=300 {
            let x = i as f32 * 0.01;
            let y = inflator(x);
            assert!(y >= prev - 1.0e-6, "not monotone at x={x}: {y} < {prev}");
            prev = y;
            if (INFLATOR_MIN_IN..=INFLATOR_MAX_IN).contains(&x) {
                assert!((y - quartic(x)).abs() < 1.0e-6, "clamp altered x={x}");
            }
        }
        assert_eq!(inflator(2.5), inflator(INFLATOR_MAX_IN));
        assert_eq!(inflator(-2.5), inflator(INFLATOR_MIN_IN));
    }

    /// A hot input into WARMTH must never make the output fall as the input
    /// rises — the unclamped quartic did exactly that above 0 dBFS.
    #[test]
    fn warmth_hot_input_does_not_fold_over() {
        let n = 8192;
        let omega = 2.0 * core::f32::consts::PI * 200.0 / SR;
        let mut prev_peak = 0.0_f32;
        for step in 0..=12 {
            let amp = 10.0_f32.powf(step as f32 / 20.0);
            let mut sheen = SheenModule::new(SR);
            sheen.update_parameters(
                false, // sheen master ON
                0.0, true, // body bypassed
                0.0, true, // presence bypassed
                0.0, true, // air bypassed
                1.0, false, false, // warmth full, engaged, tape mode off
                0.0, true, // width bypassed
            );
            let mut data_l: Vec<f32> = (0..n).map(|i| amp * (omega * i as f32).sin()).collect();
            let mut data_r = data_l.clone();
            let mut buffer = Buffer::default();
            unsafe {
                buffer.set_slices(n, |slices| {
                    slices.clear();
                    slices.push(&mut data_l);
                    slices.push(&mut data_r);
                });
            }
            sheen.process(&mut buffer);
            let peak = data_l[n / 2..].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            assert!(
                peak >= prev_peak - 1.0e-3,
                "output peak fell from {prev_peak} to {peak} at +{step} dBFS input"
            );
            prev_peak = peak;
        }
    }

    /// width_shelf_db_for(0) must produce 0 dB so the WIDTH stage is
    /// transparent at the minimum slider position (other than the HPF
    /// removing bass-side energy).
    #[test]
    fn width_zero_is_zero_db() {
        assert!(width_shelf_db_for(0.0).abs() < 1.0e-6);
    }

    /// width_shelf_db_for(1) must produce the expected +1.94 dB upper
    /// bound on the side-channel boost.
    #[test]
    fn width_one_is_one_point_nine_four_db() {
        let want = 20.0_f32 * (1.0_f32 + MAX_WIDTH_GAIN).log10();
        assert!((width_shelf_db_for(1.0) - want).abs() < 1.0e-6);
    }

    /// Master sheen_bypass must leave every input sample bit-identical.
    /// This is the only path that lets a user A/B against the dry signal.
    #[test]
    fn master_bypass_is_bit_exact() {
        let mut sheen = SheenModule::new(SR);
        sheen.update_parameters(
            true, // sheen_bypass = true
            3.0, false, 3.0, false, 4.0, false, 1.0, false, false, 1.0, false,
        );

        let n = 1024;
        let mut data_l: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.1).sin()).collect();
        let mut data_r: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.13).cos()).collect();
        let in_l = data_l.clone();
        let in_r = data_r.clone();

        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |slices| {
                slices.clear();
                slices.push(&mut data_l);
                slices.push(&mut data_r);
            });
        }
        sheen.process(&mut buffer);

        // Bit-exact, delayed by the WARMTH stage's latency, which the host is told about.
        let lat = sheen.warmth_os[0].latency_samples() as usize;
        for i in lat..n {
            assert_eq!(data_l[i], in_l[i - lat], "L drifted at {i} under bypass");
            assert_eq!(data_r[i], in_r[i - lat], "R drifted at {i} under bypass");
        }
    }

    /// #17: with a pinned asymmetric detune, BODY (the low shelf) should
    /// measurably decorrelate an identical L/R input — proof the per-channel
    /// `Filter` corners are actually diverging, not just plumbed through.
    #[test]
    fn detune_decorrelates_channels() {
        let mut sheen = SheenModule::new(SR);
        sheen.detune = [1.003, 0.997];
        sheen.dirty_body = true;
        sheen.update_parameters(
            false, // sheen master ON
            12.0, false, // body: heavy boost, engaged
            0.0, true, // presence bypassed
            0.0, true, // air bypassed
            0.0, true, false, // warmth bypassed, tape mode off
            0.0, true, // width bypassed
        );

        let n = 4096;
        let omega = 2.0 * core::f32::consts::PI * BODY_FREQ_HZ / SR;
        let mut data_l: Vec<f32> = (0..n).map(|i| (omega * i as f32).sin()).collect();
        let mut data_r: Vec<f32> = data_l.clone();

        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |slices| {
                slices.clear();
                slices.push(&mut data_l);
                slices.push(&mut data_r);
            });
        }
        sheen.process(&mut buffer);

        let max_diff = data_l[n / 2..]
            .iter()
            .zip(data_r[n / 2..].iter())
            .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
        assert!(
            max_diff > 1.0e-4,
            "detuned L/R BODY corners should decorrelate the shelf response, got max_diff={max_diff:.6}"
        );
    }

    /// All five per-stage bypasses on + master ON must leave the signal untouched apart from
    /// the WARMTH oversampler's latency (it used to be bit-exact; the delayed-dry path now keeps
    /// WARMTH on/off switching click-free). Catches stages that accidentally mutate the buffer
    /// even when their per-stage bypass should skip the work.
    #[test]
    fn all_stages_bypassed_is_a_pure_latency_delay() {
        let mut sheen = SheenModule::new(SR);
        sheen.update_parameters(
            false, // sheen master ON
            3.0, true, // body bypassed
            3.0, true, // presence bypassed
            4.0, true, // air bypassed
            1.0, true, false, // warmth bypassed, tape mode off
            1.0, true, // width bypassed
        );

        let n = 512;
        let mut data_l: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.07).sin()).collect();
        let mut data_r: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.11).cos()).collect();

        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |slices| {
                slices.clear();
                slices.push(&mut data_l);
                slices.push(&mut data_r);
            });
        }
        sheen.process(&mut buffer);

        // With WARMTH bypassed the stage still outputs the signal at the warmth oversampler's
        // latency (so toggling WARMTH never splices two shifted copies), i.e. the input delayed
        // by `LAT` samples. These slow sines are interpolated to well within 1e-4.
        let lat = sheen.warmth_os[0].latency_samples();
        for i in 32..n {
            let want_l = ((i as f32 - lat) * 0.07).sin();
            let want_r = ((i as f32 - lat) * 0.11).cos();
            assert!((data_l[i] - want_l).abs() < 1e-4, "L drifted at {i}");
            assert!((data_r[i] - want_r).abs() < 1e-4, "R drifted at {i}");
        }
    }

    /// v2.0 DSP track (#14): WARMTH must run at the 4× internal-oversampling
    /// floor like every other nonlinear module (ButterComp2/Pultec/Transformer
    /// already do), not the legacy 2× rate. ADR-0017: from 88.2 kHz up it runs at 2×.
    #[test]
    fn warmth_oversample_factor_is_four_below_88k_and_two_above() {
        assert_eq!(
            OS_MAX,
            crate::oversampler::SATURATION_OS_BASE_FACTOR,
            "WARMTH scratch capacity must match the saturation base factor (#14)"
        );
        for (sr, expected) in [
            (44_100.0, 4),
            (48_000.0, 4),
            (88_200.0, 2),
            (96_000.0, 2),
            (192_000.0, 2),
        ] {
            assert_eq!(saturation_os_factor(sr), expected, "sample rate {sr}");
            assert_eq!(
                SheenModule::new(sr).warmth_os[0].factor(),
                expected,
                "sample rate {sr}"
            );
        }
    }

    /// Hit the WARMTH oversampler with a hot, near-Nyquist, full-effect
    /// signal and verify the output stays finite and bounded — guards
    /// against FIR state corruption or overflow from the 4× halfband
    /// cascade, mirroring the equivalent tests in pultec.rs/transformer.rs.
    #[test]
    fn warmth_saturation_oversampled_bounded() {
        let mut sheen = SheenModule::new(SR);
        // Flat EQ stages, WARMTH pushed to full effect.
        sheen.update_parameters(
            false, 0.0, true, 0.0, true, 0.0, true, 1.0, false, false, 0.0, true,
        );

        let n = 2048;
        let mut data_l: Vec<f32> = (0..n)
            .map(|i| (2.0 * core::f32::consts::PI * 0.45 * i as f32).sin())
            .collect();
        let mut data_r: Vec<f32> = (0..n)
            .map(|i| (2.0 * core::f32::consts::PI * 0.47 * i as f32).sin())
            .collect();

        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |slices| {
                slices.clear();
                slices.push(&mut data_l);
                slices.push(&mut data_r);
            });
        }
        sheen.process(&mut buffer);

        for (i, (&l, &r)) in data_l.iter().zip(data_r.iter()).enumerate() {
            assert!(l.is_finite(), "L non-finite at {i}: {l}");
            assert!(r.is_finite(), "R non-finite at {i}: {r}");
            assert!(l.abs() < 4.0, "L implausibly large at {i}: {l}");
            assert!(r.abs() < 4.0, "R implausibly large at {i}: {r}");
        }
    }

    /// Regression test for the PR #27 review finding: skipping WARMTH
    /// (bypass or near-zero effect) must flush `warmth_os`'s FIR delay
    /// lines, not just stop pushing new samples into them. Fill the stage
    /// with a hot signal, bypass it for one buffer (the active→skipped
    /// transition that must trigger the flush), then re-activate on pure
    /// silence: with `dry = 1.0 - mix = 0.0` (full-wet), a correctly-reset
    /// oversampler convolving zero input against a zeroed delay line must
    /// produce bit-exact silence. Stale pre-bypass delay-line content
    /// would instead leak through as nonzero output on re-activation.
    #[test]
    fn warmth_bypass_reactivation_flushes_stale_oversampler_state() {
        let mut sheen = SheenModule::new(SR);
        let n = 256;

        // Phase 1: WARMTH active, hot near-Nyquist signal — fills the FIR
        // delay lines with substantial energy.
        sheen.update_parameters(
            false, 0.0, true, 0.0, true, 0.0, true, 1.0, false, false, 0.0, true,
        );
        let mut hot_l: Vec<f32> = (0..n)
            .map(|i| (2.0 * core::f32::consts::PI * 0.45 * i as f32).sin())
            .collect();
        let mut hot_r = hot_l.clone();
        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |slices| {
                slices.clear();
                slices.push(&mut hot_l);
                slices.push(&mut hot_r);
            });
        }
        sheen.process(&mut buffer);

        // Phase 2: bypass WARMTH for one buffer — this is the
        // active→skipped transition that must trigger the flush.
        sheen.update_parameters(
            false, 0.0, true, 0.0, true, 0.0, true, 1.0, true, false, 0.0, true,
        );
        let mut silent_l = vec![0.0_f32; n];
        let mut silent_r = vec![0.0_f32; n];
        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |slices| {
                slices.clear();
                slices.push(&mut silent_l);
                slices.push(&mut silent_r);
            });
        }
        sheen.process(&mut buffer);

        // Phase 3: re-activate WARMTH on pure silence.
        sheen.update_parameters(
            false, 0.0, true, 0.0, true, 0.0, true, 1.0, false, false, 0.0, true,
        );
        let mut check_l = vec![0.0_f32; n];
        let mut check_r = vec![0.0_f32; n];
        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |slices| {
                slices.clear();
                slices.push(&mut check_l);
                slices.push(&mut check_r);
            });
        }
        sheen.process(&mut buffer);

        for (i, (&l, &r)) in check_l.iter().zip(check_r.iter()).enumerate() {
            assert_eq!(l, 0.0, "L leaked stale oversampler energy at {i}: {l}");
            assert_eq!(r, 0.0, "R leaked stale oversampler energy at {i}: {r}");
        }
    }

    /// Factory defaults must produce finite output (no NaN, no infinity)
    /// across a noisy multi-frequency input — guards against denormal
    /// blow-up in the cascaded biquads.
    #[test]
    fn factory_defaults_produce_finite_output() {
        let mut sheen = SheenModule::new(SR);
        // Spec defaults: body+1 dB, presence 0, air +1.8, warmth 0.2, width 0.5
        sheen.update_parameters(
            false, 1.0, false, 0.0, false, 1.8, false, 0.20, false, false, 0.50, false,
        );

        let n = 4096;
        let mut data_l: Vec<f32> = (0..n)
            .map(|i| 0.5 * ((i as f32) * 0.05).sin() + 0.2 * ((i as f32) * 0.31).cos())
            .collect();
        let mut data_r: Vec<f32> = (0..n)
            .map(|i| 0.5 * ((i as f32) * 0.07).cos() + 0.2 * ((i as f32) * 0.29).sin())
            .collect();

        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |slices| {
                slices.clear();
                slices.push(&mut data_l);
                slices.push(&mut data_r);
            });
        }
        sheen.process(&mut buffer);

        for (i, (&l, &r)) in data_l.iter().zip(data_r.iter()).enumerate() {
            assert!(l.is_finite(), "L not finite at {i}: {l}");
            assert!(r.is_finite(), "R not finite at {i}: {r}");
            assert!(l.abs() < 4.0, "L exploded at {i}: {l}");
            assert!(r.abs() < 4.0, "R exploded at {i}: {r}");
        }
    }

    // ── WARMTH tape sub-mode (#16, ADR-0012) ────────────────────────────────

    /// Tape mode must actually change WARMTH's output on a hot signal —
    /// proof the hysteresis cell is wired in, not a dead field. Bounded and
    /// finite output confirms the play operator doesn't destabilize the
    /// existing oversampled Inflator path.
    #[test]
    fn warmth_tape_mode_diverges_from_default_polynomial_path() {
        let n = 1024;
        let make_signal = || -> (Vec<f32>, Vec<f32>) {
            let l: Vec<f32> = (0..n)
                .map(|i| (2.0 * core::f32::consts::PI * 0.1 * i as f32).sin() * 0.9)
                .collect();
            let r = l.clone();
            (l, r)
        };

        let mut sheen_off = SheenModule::new(SR);
        sheen_off.update_parameters(
            false, 0.0, true, 0.0, true, 0.0, true, 1.0, false, false, 0.0, true,
        );
        let (mut l_off, mut r_off) = make_signal();
        let mut buf_off = Buffer::default();
        unsafe {
            buf_off.set_slices(n, |s| {
                s.clear();
                s.push(&mut l_off);
                s.push(&mut r_off);
            });
        }
        sheen_off.process(&mut buf_off);

        let mut sheen_on = SheenModule::new(SR);
        sheen_on.update_parameters(
            false, 0.0, true, 0.0, true, 0.0, true, 1.0, false, true, 0.0, true,
        );
        let (mut l_on, mut r_on) = make_signal();
        let mut buf_on = Buffer::default();
        unsafe {
            buf_on.set_slices(n, |s| {
                s.clear();
                s.push(&mut l_on);
                s.push(&mut r_on);
            });
        }
        sheen_on.process(&mut buf_on);

        let mut diverged = false;
        for i in 0..n {
            assert!(l_on[i].is_finite(), "non-finite at {i}: {}", l_on[i]);
            assert!(r_on[i].is_finite(), "non-finite at {i}: {}", r_on[i]);
            assert!(l_on[i].abs() < 4.0, "implausibly large at {i}: {}", l_on[i]);
            if (l_on[i] - l_off[i]).abs() > 1.0e-6 {
                diverged = true;
            }
        }
        assert!(diverged, "tape mode never changed WARMTH's output");
    }

    #[test]
    fn sheen_reset_clears_warmth_hysteresis_state() {
        let mut sheen = SheenModule::new(SR);
        sheen.warmth_hysteresis[0].process(0.9, 0.6);
        sheen.reset();
        let mut fresh = HysteresisCell::new(SR * OS_MAX as f32);
        for &x in &[0.01_f32, 0.3, -0.2] {
            assert_eq!(
                sheen.warmth_hysteresis[0].process(x, 0.6),
                fresh.process(x, 0.6),
                "warmth hysteresis state not cleared by reset"
            );
        }
    }

    // ── #22 WARMTH saturation meter ─────────────────────────────────────────

    #[test]
    fn warmth_saturation_level_zero_at_rest() {
        let sheen = SheenModule::new(SR);
        assert_eq!(sheen.get_warmth_saturation_level(), 0.0);
    }

    #[test]
    fn warmth_saturation_level_rises_when_active() {
        let mut sheen = SheenModule::new(SR);
        sheen.update_parameters(
            false, 0.0, true, 0.0, true, 0.0, true, 1.0, false, false, 0.0, true,
        );
        let n = 2048;
        let mut l: Vec<f32> = (0..n)
            .map(|i| (2.0 * core::f32::consts::PI * 0.1 * i as f32).sin() * 0.9)
            .collect();
        let mut r = l.clone();
        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |s| {
                s.clear();
                s.push(&mut l);
                s.push(&mut r);
            });
        }
        sheen.process(&mut buffer);
        let level = sheen.get_warmth_saturation_level();
        assert!(
            level > 0.0,
            "expected positive saturation level, got {level}"
        );
        assert!(level.is_finite());
    }

    #[test]
    fn warmth_saturation_level_decays_when_bypassed() {
        let mut sheen = SheenModule::new(SR);
        sheen.warmth_saturation_level = 0.5;
        sheen.update_parameters(
            false, 0.0, true, 0.0, true, 0.0, true, 1.0, true, false, 0.0, true,
        );
        let n = 64;
        let mut l = vec![0.3_f32; n];
        let mut r = vec![0.3_f32; n];
        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |s| {
                s.clear();
                s.push(&mut l);
                s.push(&mut r);
            });
        }
        sheen.process(&mut buffer);
        assert!(
            sheen.get_warmth_saturation_level() < 0.5,
            "saturation level should decay while WARMTH is bypassed, got {}",
            sheen.get_warmth_saturation_level()
        );
    }

    /// Regression for the module-level (master) bypass path — distinct from
    /// `warmth_saturation_level_decays_when_bypassed` above, which only
    /// bypasses the WARMTH stage while the module keeps running `process()`.
    /// When `sheen_bypass` itself is on, `process()` early-returns before
    /// ever reaching the per-sample loop; without an explicit decay there
    /// the GUI meter freezes at its last reading forever (issue #22 review).
    #[test]
    fn warmth_saturation_level_decays_when_module_bypassed() {
        let mut sheen = SheenModule::new(SR);
        sheen.warmth_saturation_level = 0.5;
        sheen.update_parameters(
            true, 0.0, true, 0.0, true, 0.0, true, 1.0, false, false, 0.0, true,
        );
        let n = 64;
        let mut l = vec![0.3_f32; n];
        let mut r = vec![0.3_f32; n];
        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(n, |s| {
                s.clear();
                s.push(&mut l);
                s.push(&mut r);
            });
        }
        sheen.process(&mut buffer);
        assert!(
            sheen.get_warmth_saturation_level() < 0.5,
            "saturation level should decay while the module is master-bypassed, got {}",
            sheen.get_warmth_saturation_level()
        );
    }

    // ── #22 frequency_response_db ───────────────────────────────────────────

    #[test]
    fn frequency_response_all_bypassed_is_flat() {
        let db = SheenModule::frequency_response_db(SR, 6.0, true, 6.0, true, 6.0, true, 1000.0);
        assert_eq!(db, 0.0, "all stages bypassed should sum to 0 dB");
    }

    #[test]
    fn frequency_response_body_boost_at_center_matches_shelf_gain() {
        let db = SheenModule::frequency_response_db(
            SR,
            6.0,
            false,
            0.0,
            true,
            0.0,
            true,
            BODY_FREQ_HZ * 0.1,
        );
        // Deep in the shelf's flat region (well below its corner), a low
        // shelf should read close to its full boost.
        assert!(
            (db - 6.0).abs() < 0.5,
            "expected ~6 dB deep in the BODY shelf's boost region, got {db}"
        );
    }

    #[test]
    fn frequency_response_presence_peaks_at_center_freq() {
        let db = SheenModule::frequency_response_db(
            SR,
            0.0,
            true,
            5.0,
            false,
            0.0,
            true,
            PRESENCE_FREQ_HZ,
        );
        assert!(
            (db - 5.0).abs() < 0.1,
            "expected ~5 dB at PRESENCE's own center freq, got {db}"
        );
    }

    #[test]
    fn frequency_response_stages_sum() {
        let body_only = SheenModule::frequency_response_db(
            SR,
            4.0,
            false,
            0.0,
            true,
            0.0,
            true,
            PRESENCE_FREQ_HZ,
        );
        let presence_only = SheenModule::frequency_response_db(
            SR,
            0.0,
            true,
            3.0,
            false,
            0.0,
            true,
            PRESENCE_FREQ_HZ,
        );
        let both = SheenModule::frequency_response_db(
            SR,
            4.0,
            false,
            3.0,
            false,
            0.0,
            true,
            PRESENCE_FREQ_HZ,
        );
        assert!(
            (both - (body_only + presence_only)).abs() < 0.05,
            "stages should sum in dB: body={body_only}, presence={presence_only}, both={both}"
        );
    }
}
