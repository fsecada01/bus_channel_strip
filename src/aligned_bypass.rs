// SPDX-License-Identifier: GPL-3.0-or-later

//! Bypass for stages with latency (ADR-0020).
//!
//! A stage's own delay lines hold audio partway through its gain staging, so they cannot stand
//! in for it when it is switched off: the samples in flight would play with a drive or a trim
//! applied and its make-up missing. [`AlignedBypass`] keeps the untouched input instead, around
//! the stage and its trims.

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

/// Stands the delayed, untouched input in for a stage with latency.
///
/// Per block: [`capture`](Self::capture) what the stage receives, run it, then
/// [`resolve`](Self::resolve) what it hands on. Switching the stage off cuts straight to the
/// delayed input. Switching it on, or from one signal path to another, stays on the delayed input
/// until the stage's delay lines have refilled, then fades into the stage.
#[derive(Default)]
pub struct AlignedBypass {
    history: DelayHistory,
    fade_samples: usize,
    /// How the last block was routed: `None` before the first, `Some(None)` bypassed.
    route: Option<Option<u8>>,
    /// Samples left on the delayed input before the fade.
    hold: usize,
    /// Samples left of the fade into the stage.
    fade: usize,
}

impl AlignedBypass {
    pub fn new(max_delay: usize, max_block: usize, sample_rate: f32) -> Self {
        Self {
            history: DelayHistory::new(max_delay, max_block),
            fade_samples: ((sample_rate * 0.001) as usize).max(1),
            ..Self::default()
        }
    }

    pub fn capture(&mut self, buffer: &mut nice_plug::prelude::Buffer) {
        self.history.push(buffer.as_slice());
    }

    pub fn was_bypassed(&self) -> bool {
        self.route == Some(None)
    }

    /// `path` names the stage's signal path in this block, `None` when it is bypassed.
    pub fn resolve(
        &mut self,
        buffer: &mut nice_plug::prelude::Buffer,
        latency: usize,
        path: Option<u8>,
    ) {
        let switched = self.route.is_some_and(|last| last != path);
        self.route = Some(path);
        if switched {
            self.hold = latency;
            self.fade = self.fade_samples;
        }
        let samples = buffer.samples();
        let channels = buffer.as_slice();
        for i in 0..samples {
            // How much of the delayed input this frame takes.
            let dry = if path.is_none() || self.hold > 0 {
                self.hold = self.hold.saturating_sub(1);
                1.0
            } else if self.fade > 0 {
                let dry = self.fade as f32 / self.fade_samples as f32;
                self.fade -= 1;
                dry
            } else {
                break;
            };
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
        self.route = None;
        self.hold = 0;
        self.fade = 0;
    }
}
