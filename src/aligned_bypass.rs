// SPDX-License-Identifier: GPL-3.0-or-later

//! Bypass for stages with latency (ADR-0020).
//!
//! A stage's own delay lines hold audio partway through its gain staging, so they cannot stand
//! in for it when it is switched off: the samples in flight would play with a drive or a trim
//! applied and its make-up missing. [`AlignedBypass`] keeps the untouched input instead, around
//! the stage and its trims, and [`Crossfade`]s between the two while the stage is still running.

/// How long a switch takes to fade.
const FADE_SECONDS: f32 = 0.005;

/// The recent input of up to two channels.
#[derive(Default)]
pub struct DelayHistory {
    channels: [Vec<f32>; 2],
    /// Where the next block goes.
    write: usize,
    /// Where the last block pushed begins.
    block_start: usize,
}

impl DelayHistory {
    /// Room to read blocks of up to `max_block` samples back by up to `max_delay`.
    pub fn new(max_delay: usize, max_block: usize) -> Self {
        let len = max_delay + max_block;
        Self {
            channels: [vec![0.0; len], vec![0.0; len]],
            write: 0,
            block_start: 0,
        }
    }

    pub fn push(&mut self, block: &[&mut [f32]]) {
        let len = self.channels[0].len();
        let Some(samples) = block.first().map(|channel| channel.len()) else {
            return;
        };
        if len == 0 {
            return;
        }
        for (history, channel) in self.channels.iter_mut().zip(block) {
            for (i, &x) in channel.iter().enumerate() {
                history[(self.write + i) % len] = x;
            }
        }
        self.block_start = self.write;
        self.write = (self.write + samples) % len;
    }

    /// Sample `i` of the last block pushed, as it was `delay` samples earlier.
    #[inline]
    pub fn get(&self, channel: usize, i: usize, delay: usize) -> f32 {
        let len = self.channels[channel].len();
        if len == 0 {
            return 0.0;
        }
        self.channels[channel][(self.block_start + i + len - delay.min(len)) % len]
    }

    /// RMS of the last `samples`-long block pushed, read `delay` samples back.
    pub fn delayed_rms(&self, channels: usize, samples: usize, delay: usize) -> f32 {
        let channels = channels.min(self.channels.len());
        if channels * samples == 0 {
            return 0.0;
        }
        let mut sum_sq = 0.0_f32;
        for channel in 0..channels {
            for i in 0..samples {
                let x = self.get(channel, i, delay);
                sum_sq += x * x;
            }
        }
        (sum_sq / (channels * samples) as f32).sqrt()
    }

    pub fn reset(&mut self) {
        self.channels
            .iter_mut()
            .for_each(|history| history.fill(0.0));
        self.write = 0;
        self.block_start = 0;
    }
}

/// A switch between two sides, both of which run for as long as they can be heard.
pub struct Crossfade {
    /// False before the first aim, which takes its side at once.
    primed: bool,
    to_second: bool,
    /// The second side's share of the output.
    mix: f32,
    /// Samples the newcomer still runs unheard.
    hold: usize,
    step: f32,
}

impl Default for Crossfade {
    fn default() -> Self {
        Self {
            primed: false,
            to_second: false,
            mix: 0.0,
            hold: 0,
            step: 1.0,
        }
    }
}

impl Crossfade {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            step: 1.0 / (sample_rate * FADE_SECONDS).max(1.0),
            ..Self::default()
        }
    }

    /// Choose the side to head for, once per block and ahead of running either. A side that was
    /// not being heard first runs for `settle` samples, to refill its delay lines. A switch
    /// reversed partway turns round where it is.
    pub fn aim(&mut self, to_second: bool, settle: usize) {
        if !self.primed {
            self.settle(to_second);
        } else if to_second != self.to_second {
            let unheard = self.mix == if to_second { 0.0 } else { 1.0 };
            self.hold = if unheard { settle } else { 0 };
            self.to_second = to_second;
        }
    }

    /// Take a side at once.
    pub fn settle(&mut self, to_second: bool) {
        self.primed = true;
        self.to_second = to_second;
        self.mix = if to_second { 1.0 } else { 0.0 };
        self.hold = 0;
    }

    /// Forget the side: the next aim takes its own at once.
    pub fn reset(&mut self) {
        self.primed = false;
        self.to_second = false;
        self.mix = 0.0;
        self.hold = 0;
    }

    pub fn first_runs(&self) -> bool {
        !self.to_second || self.mix < 1.0
    }

    pub fn second_runs(&self) -> bool {
        self.to_second || self.mix > 0.0
    }

    /// Move on by one sample and return the second side's share of it.
    #[inline]
    pub fn advance(&mut self) -> f32 {
        if self.hold > 0 {
            self.hold -= 1;
        } else if self.to_second {
            self.mix = (self.mix + self.step).min(1.0);
        } else {
            self.mix = (self.mix - self.step).max(0.0);
        }
        self.mix
    }
}

/// Stands the delayed, untouched input in for a stage with latency.
///
/// Per block: [`aim`](Self::aim), [`capture`](Self::capture) what the stage receives, run the
/// stage if [`stage_runs`](Self::stage_runs), then [`resolve`](Self::resolve) what it hands on.
/// A stage being switched off keeps running until it has faded out. A stage being switched on
/// runs unheard until its delay lines have refilled, then fades in.
#[derive(Default)]
pub struct AlignedBypass {
    history: DelayHistory,
    /// The stage is the first side, the delayed input the second.
    switch: Crossfade,
}

impl AlignedBypass {
    pub fn new(max_delay: usize, max_block: usize, sample_rate: f32) -> Self {
        Self {
            history: DelayHistory::new(max_delay, max_block),
            switch: Crossfade::new(sample_rate),
        }
    }

    /// Returns true if the stage had stopped and starts again with this block.
    pub fn aim(&mut self, bypass: bool, settle: usize) -> bool {
        let stopped = !self.stage_runs();
        // The delayed input is always current, so only the stage needs time to settle.
        self.switch.aim(bypass, if bypass { 0 } else { settle });
        stopped && self.stage_runs()
    }

    /// Take a side at once, for a switch that is not heard.
    pub fn settle(&mut self, bypass: bool) {
        self.switch.settle(bypass);
    }

    pub fn stage_runs(&self) -> bool {
        self.switch.first_runs()
    }

    pub fn capture(&mut self, buffer: &mut nice_plug::prelude::Buffer) {
        self.history.push(buffer.as_slice());
    }

    pub fn resolve(&mut self, buffer: &mut nice_plug::prelude::Buffer, latency: usize) {
        if !self.switch.second_runs() {
            return;
        }
        let samples = buffer.samples();
        let channels = buffer.as_slice();
        for i in 0..samples {
            let dry = self.switch.advance();
            for (channel, data) in channels.iter_mut().enumerate().take(2) {
                let delayed = self.history.get(channel, i, latency);
                data[i] = if dry >= 1.0 {
                    delayed
                } else {
                    data[i] + (delayed - data[i]) * dry
                };
            }
        }
    }

    pub fn reset(&mut self) {
        self.history.reset();
        self.switch.reset();
    }
}
