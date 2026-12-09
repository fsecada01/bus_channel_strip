// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Latency-matched bypass path for the inline saturation stages.
//!
//! Transformer saturation, the Pultec tube stage, ButterComp2 All-Buttons and Sheen WARMTH run
//! their nonlinearity inside an [`Oversampler`], whose round trip delays the signal by
//! `Oversampler::latency_samples()` base-rate samples (17 at 4x, 11 at 2x). When a stage is
//! "off" it used to return its undelayed input, so crossing the on/off threshold spliced two
//! copies of the signal that many samples apart: a click, a comb/phase step, and (on re-engage)
//! stale oversampler history replaying.
//!
//! [`SatDryPath`] fixes that per channel and per stage:
//!
//! * It keeps a short ring of the exact signal that feeds the oversampler, fed **every sample**
//!   whether the stage is on or off, and reads it back delayed by the oversampler latency.
//!   That latency is a whole number of samples ([`Oversampler::new_saturation`] pads it), so
//!   the delayed copy is exact: this is the whole signal while the stage is off.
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
//! # Modules that are off
//!
//! The host reports the delay of every stage at all times (ADR-0020), so a module that is
//! bypassed, out of the rack or under global bypass still runs its signal through the ring with
//! [`SatDryPath::drain`], which keeps the ring current for its return. The FET on another
//! compressor model is the exception: the other models carry their own copy of its delay, and
//! the FET's rings refill while it runs unheard before a swap.
//!
//! The ring only holds the preceding signal while it is fed. If a block feeds it neither way
//! (a layout the module skips) the ring goes stale, and replaying it on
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
    /// The delay, in samples.
    latency: usize,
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
    pub fn new(sample_rate: f32, latency: usize) -> Self {
        // The round trip is one FIR of 2 * latency + 1 base-rate taps, so that many past
        // inputs reproduce its state exactly.
        let prime_len = 2 * latency + 2;
        let size = (prime_len + 1).next_power_of_two();
        Self {
            ring: vec![0.0; size],
            mask: size - 1,
            head: 0,
            latency,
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
            Oversampler::new_saturation(factor).latency_samples() as usize,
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

    /// Keep delaying while the whole module is off (bypassed, out of the rack, another model,
    /// global bypass), so the plugin's latency does not move. The next [`Self::route`] primes
    /// the oversampler from the ring and, if the stage comes back on, crossfades into it.
    #[inline]
    pub fn drain(&mut self, x: f32) -> f32 {
        if self.stale {
            self.reset();
        }
        self.started = true;
        self.live = false;
        self.pos = 0;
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

    /// Delayed dry sample; `x[n]` was just written, so `x[n - latency]` sits `latency` slots
    /// behind `head - 1`.
    #[inline]
    fn delayed(&self) -> f32 {
        self.ring[self.head.wrapping_sub(1 + self.latency) & self.mask]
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

    /// A switched-off stage plays only this delay (as does the FET outside All-Buttons), so it
    /// has to be an exact delayed copy, at both of the saturation factors.
    #[test]
    fn dry_path_is_an_exact_delay() {
        for (factor, latency) in [(4_usize, 17_usize), (2, 11)] {
            let mut p = SatDryPath::for_factor(48_000.0, factor);
            let mut os = Oversampler::new_saturation(factor);
            let x: Vec<f32> = (0..256).map(|n| (n as f32 * 0.37).sin()).collect();
            for (n, &v) in x.iter().enumerate() {
                let r = p.route(false, &mut os);
                let y = p.finish(v, r, 0.0);
                if n >= latency {
                    assert_eq!(y, x[n - latency], "{factor}x, sample {n}");
                }
            }
        }
    }

    #[test]
    fn invalidate_stops_stale_history_replaying() {
        let mut p = SatDryPath::new(48_000.0, 17);
        let mut os = Oversampler::new_saturation(4);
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
        let mut p = SatDryPath::new(48_000.0, 17);
        let mut os = Oversampler::new_saturation(4);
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
        let mut p = SatDryPath::new(48_000.0, 17);
        let mut os = Oversampler::new_saturation(4);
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
        let mut p = SatDryPath::new(sr, 17);
        let mut os = Oversampler::new_saturation(4);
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
