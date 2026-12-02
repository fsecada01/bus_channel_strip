// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Latency-matched bypass path for the inline saturation stages.
//!
//! Transformer saturation, the Pultec tube stage, ButterComp2 All-Buttons and Sheen WARMTH run
//! their nonlinearity inside an [`Oversampler`], whose round trip delays the signal by
//! `Oversampler::latency_samples()` base-rate samples (16.5 at 4x, 11 at 2x). When a stage is
//! "off" it used to return its undelayed input, so crossing the on/off threshold spliced two
//! copies of the signal that many samples apart: a click, a comb/phase step, and (on re-engage)
//! stale oversampler history replaying.
//!
//! [`SatDryPath`] fixes that per channel and per stage:
//!
//! * It keeps a short ring of the exact signal that feeds the oversampler, fed **every sample**
//!   whether the stage is on or off, and reads it back delayed by the oversampler latency
//!   (cubic Lagrange interpolation, so the 0.5-sample fraction at 4x is honoured; an integer
//!   latency reads a single tap exactly).
//! * While the stage is off the oversampler is left idle (the CPU saving the early return was
//!   for). On the off-to-on edge it is *primed* from the ring: the last few dozen inputs are
//!   run through the up/down cascade with an identity nonlinearity, which leaves its FIR
//!   history exactly as if it had been running all along, so nothing stale replays.
//! * A fixed [`XFADE_SECONDS`] linear ramp, started on the edge of the on/off decision,
//!   crossfades between the delayed dry sample and the wet (oversampled) sample. The two are
//!   the same signal at the same delay, so a linear (amplitude) ramp is the right law.
//!
//! A stage whose decision never changes is untouched: the steady "on" output is the wet sample
//! bit for bit, and the extra cost is one ring write per sample.
//!
//! # Skipped modules
//!
//! The ring only holds the preceding signal while the stage is being fed. Whenever its module is
//! not run for a block (bypassed, removed from the chain, ButterComp2 on another model, global
//! bypass, a mono/surround layout the module skips) the ring goes stale, and replaying it on
//! return would leak up to one oversampler latency of old audio. Rather than asking every skip
//! site to remember to invalidate, the host calls [`SatDryPath::end_block`] on every path once
//! per processed block: a path whose write head did not move during the block was not fed, so it
//! is marked stale and snaps (silent ring, oversampler re-primed) on its next use. The per-sample
//! cost is nil; the head is already advanced by [`SatDryPath::finish`].
//!
//! Everything is allocated in [`SatDryPath::new`]; nothing here allocates, locks or panics on
//! the audio thread.

use crate::oversampler::Oversampler;

/// Length of the on/off crossfade.
pub const XFADE_SECONDS: f32 = 0.001;

/// Largest interpolation window (taps) the dry delay reads.
const TAPS: usize = 4;

/// What the caller has to compute for this sample.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Route {
    /// Stage fully off: do not touch the oversampler; [`SatDryPath::finish`] returns the
    /// delayed dry sample.
    Dry,
    /// Stage fully on: [`SatDryPath::finish`] returns the wet sample unchanged.
    Wet,
    /// Mid-ramp: both are needed; carries the wet weight in (0, 1).
    Blend(f32),
}

impl Route {
    /// Whether the oversampled path must be run for this sample.
    #[inline]
    pub fn needs_wet(self) -> bool {
        self != Route::Dry
    }
}

/// One channel's delayed-dry ring plus the on/off crossfade state. See the module docs.
pub struct SatDryPath {
    ring: Vec<f32>,
    mask: usize,
    /// Index the next sample is written to.
    head: usize,
    /// Lagrange weights for taps `x[n - base - k]`, `k = 0..TAPS`.
    weights: [f32; TAPS],
    base: usize,
    /// How many past inputs prime the oversampler on the off-to-on edge.
    prime_len: usize,
    /// Ramp position in `0..=len`: 0 is fully dry, `len` fully wet. Integer so the ramp lands
    /// on exactly 0 and 1 and a static setting is never left a rounding error short of wet.
    pos: u32,
    len: u32,
    /// The oversampler's history is current (it ran on the previous sample).
    live: bool,
    /// False until the first decision after construction, `reset` or `invalidate`: that one
    /// snaps instead of ramping so a static setting never fades in.
    started: bool,
    /// The ring does not hold the signal that preceded the next sample (module was skipped).
    stale: bool,
    /// `head` as of the last [`Self::end_block`]; equal to `head` means nothing was fed since.
    seen_head: usize,
}

impl SatDryPath {
    /// `latency` is `Oversampler::latency_samples()` of the oversampler this path shadows; the
    /// factor of that oversampler must not change afterwards.
    pub fn new(sample_rate: f32, latency: f32) -> Self {
        let latency = latency.max(0.0);
        // Read window: nodes at delays base..base+3 with the target between nodes 1 and 2.
        let base = (latency.floor() as usize).saturating_sub(1);
        let t = latency - base as f32;
        let weights = [
            -(t - 1.0) * (t - 2.0) * (t - 3.0) / 6.0,
            t * (t - 2.0) * (t - 3.0) / 2.0,
            -t * (t - 1.0) * (t - 3.0) / 2.0,
            t * (t - 1.0) * (t - 2.0) / 6.0,
        ];
        // The round trip is one FIR of 2 * latency + 1 base-rate taps, so that many past
        // inputs reproduce its state exactly.
        let prime_len = (2.0 * latency).ceil() as usize + 2;
        let size = (prime_len + 1).max(base + TAPS + 1).next_power_of_two();
        Self {
            ring: vec![0.0; size],
            mask: size - 1,
            head: 0,
            weights,
            base,
            prime_len,
            pos: 0,
            len: (sample_rate * XFADE_SECONDS).round().max(1.0) as u32,
            live: false,
            started: false,
            stale: false,
            seen_head: 0,
        }
    }

    /// Same, for a stage whose oversampler runs at `factor` (the factor is fixed for its life).
    pub fn for_factor(sample_rate: f32, factor: usize) -> Self {
        Self::new(
            sample_rate,
            Oversampler::new_at_factor(factor, 1).latency_samples(),
        )
    }

    /// Forget everything: next decision snaps, ring reads as silence.
    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.head = 0;
        self.pos = 0;
        self.live = false;
        self.started = false;
        self.stale = false;
        self.seen_head = 0;
    }

    /// The module was skipped for a while (bypassed, removed from the chain): the ring no longer
    /// holds the preceding signal. Cheap flag; the next [`Self::route`] clears and snaps.
    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    /// Call once per processed block (with at least one sample), after the module had its chance
    /// to run. If nothing was fed since the previous call the module was skipped for the whole
    /// block, so the ring is [`invalidated`](Self::invalidate); otherwise this just records the
    /// head. Idempotent and allocation-free.
    #[inline]
    pub fn end_block(&mut self) {
        if self.head == self.seen_head {
            self.invalidate();
        } else {
            self.seen_head = self.head;
        }
    }

    /// A plain latency-matched delay, for a parallel dry signal that has no oversampler to
    /// switch: feed every sample, and call [`Self::end_block`] as for the crossfade.
    #[inline]
    pub fn delay(&mut self, x: f32) -> f32 {
        if self.stale {
            self.reset();
        }
        self.finish(x, Route::Dry, 0.0)
    }

    /// Decide this sample's route. Call **before** [`Self::finish`] and before the oversampler
    /// is fed this sample. `on` is the stage's on/off decision for this sample. Primes `os`
    /// from the ring when the stage comes back from idle.
    #[inline]
    pub fn route(&mut self, on: bool, os: &mut Oversampler) -> Route {
        if self.stale {
            self.reset();
        }
        if !self.started {
            self.started = true;
            self.pos = if on { self.len } else { 0 };
            // After construction, `reset` or a skip the ring is silence, so priming from it
            // clears whatever history the oversampler still holds.
            self.live = false;
        }
        if on {
            if !self.live {
                self.prime(os);
                self.live = true;
            }
            self.pos = (self.pos + 1).min(self.len);
        } else {
            self.pos = self.pos.saturating_sub(1);
        }
        if self.pos == self.len {
            Route::Wet
        } else if self.pos == 0 {
            self.live = false;
            Route::Dry
        } else {
            Route::Blend(self.pos as f32 / self.len as f32)
        }
    }

    /// Feed `x` (the signal that goes into the oversampler this sample) and return the stage
    /// output: the wet sample for [`Route::Wet`], the delayed dry sample for [`Route::Dry`],
    /// the crossfade of both for [`Route::Blend`]. `wet` is ignored for [`Route::Dry`].
    #[inline]
    pub fn finish(&mut self, x: f32, route: Route, wet: f32) -> f32 {
        self.ring[self.head & self.mask] = x;
        self.head = self.head.wrapping_add(1);
        match route {
            Route::Wet => wet,
            Route::Dry => self.delayed(),
            Route::Blend(g) => {
                let dry = self.delayed();
                dry + (wet - dry) * g
            }
        }
    }

    /// Delayed dry sample; `x[n]` was just written, so `x[n - j]` sits `j` slots behind `head - 1`.
    #[inline]
    fn delayed(&self) -> f32 {
        let newest = self.head.wrapping_sub(1);
        let mut acc = 0.0;
        for (k, w) in self.weights.iter().enumerate() {
            acc += w * self.ring[newest.wrapping_sub(self.base + k) & self.mask];
        }
        acc
    }

    /// Run the last `prime_len` inputs through `os` with an identity nonlinearity (oldest first),
    /// discarding the output, after clearing its history.
    fn prime(&self, os: &mut Oversampler) {
        let oldest = self.head.wrapping_sub(self.prime_len);
        os.prime((0..self.prime_len).map(|i| self.ring[oldest.wrapping_add(i) & self.mask]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_latency_reads_one_exact_tap() {
        let mut p = SatDryPath::new(96_000.0, 11.0);
        let mut os = Oversampler::new_at_factor(2, 1);
        let x: Vec<f32> = (0..64).map(|n| (n as f32 * 0.37).sin()).collect();
        for (n, &v) in x.iter().enumerate() {
            let r = p.route(false, &mut os);
            let y = p.finish(v, r, 0.0);
            if n >= 11 {
                assert_eq!(y, x[n - 11], "sample {n}");
            }
        }
    }

    #[test]
    fn half_sample_latency_interpolates_a_slow_sine() {
        let (sr, f) = (48_000.0_f32, 1_000.0_f32);
        let w = 2.0 * std::f32::consts::PI * f / sr;
        let mut p = SatDryPath::new(sr, 16.5);
        let mut os = Oversampler::new_at_factor(4, 1);
        for n in 0..256 {
            let r = p.route(false, &mut os);
            let y = p.finish((w * n as f32).sin(), r, 0.0);
            if n >= 32 {
                let want = (w * (n as f32 - 16.5)).sin();
                assert!((y - want).abs() < 1e-3, "sample {n}: {y} vs {want}");
            }
        }
    }

    #[test]
    fn invalidate_stops_stale_history_replaying() {
        let mut p = SatDryPath::new(48_000.0, 16.5);
        let mut os = Oversampler::new_at_factor(4, 1);
        for _ in 0..64 {
            let r = p.route(false, &mut os);
            p.finish(1.0, r, 0.0);
        }
        p.invalidate();
        for n in 0..32 {
            let r = p.route(false, &mut os);
            let y = p.finish(0.0, r, 0.0);
            assert_eq!(y, 0.0, "stale ring content leaked at {n}");
        }
    }

    #[test]
    fn end_block_invalidates_only_a_path_that_was_not_fed() {
        let mut p = SatDryPath::new(48_000.0, 16.5);
        let mut os = Oversampler::new_at_factor(4, 1);
        // Fed every block: never stale, however many blocks go by.
        for _ in 0..10 {
            for _ in 0..16 {
                let r = p.route(false, &mut os);
                p.finish(1.0, r, 0.0);
            }
            p.end_block();
            assert!(!p.stale);
        }
        // A block that feeds nothing marks it stale; the next use snaps to a silent ring.
        p.end_block();
        assert!(p.stale);
        for n in 0..32 {
            let r = p.route(false, &mut os);
            assert_eq!(p.finish(0.0, r, 0.0), 0.0, "stale ring leaked at {n}");
        }
        p.end_block();
        assert!(!p.stale);
    }

    #[test]
    fn steady_on_returns_the_wet_sample_untouched() {
        let mut p = SatDryPath::new(48_000.0, 16.5);
        let mut os = Oversampler::new_at_factor(4, 1);
        for n in 0..500 {
            let wet = (n as f32 * 0.01).sin() * 0.3;
            let r = p.route(true, &mut os);
            assert_eq!(r, Route::Wet);
            assert_eq!(p.finish(0.1, r, wet).to_bits(), wet.to_bits());
        }
    }

    #[test]
    fn ramp_takes_one_millisecond_and_is_monotonic() {
        let sr = 48_000.0;
        let mut p = SatDryPath::new(sr, 16.5);
        let mut os = Oversampler::new_at_factor(4, 1);
        for _ in 0..100 {
            let r = p.route(false, &mut os);
            p.finish(0.0, r, 0.0);
        }
        let mut last = 0.0;
        let mut len = 0;
        loop {
            let r = p.route(true, &mut os);
            len += 1;
            match r {
                Route::Blend(g) => {
                    assert!(g > last);
                    last = g;
                }
                Route::Wet => break,
                Route::Dry => panic!("went dry while turning on"),
            }
            p.finish(0.0, r, 0.0);
        }
        assert_eq!(len, (sr * XFADE_SECONDS).round() as usize);
    }
}
