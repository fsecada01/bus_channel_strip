// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Audio-to-GUI data for the graphs and meters.
//!
//! One graph is visible at a time, so there are two rings, before and after one module, and a
//! selector naming that module. Level meters are a few atomics each. Everything is preallocated:
//! the audio thread never waits, allocates or locks. Meter ballistics and scales live here too, so
//! they can be tested without the GUI.

// Without the GUI only the tests use any of this.
#![cfg_attr(not(feature = "gui"), allow(dead_code))]

use std::sync::atomic::{fence, AtomicU32, AtomicU64, AtomicU8, Ordering};

/// Samples of history per ring. A power of two.
pub const TAP_LEN: usize = 8192;

/// Selector value when no graph is on screen.
pub const TAP_NONE: u8 = u8::MAX;

/// Meter and tap code of the Sheen stage. Codes below it are the module indices.
pub const SHEEN_CODE: usize = 7;
/// Number of meter codes.
pub const METER_CODES: usize = 8;

// -- Saved view switches ------------------------------------------------------

/// Set in the saved switches while EARS ONLY is on. Bit `code` below it hides that module's meters.
pub const EARS_ONLY: u32 = 1 << 8;

pub fn ears_only(switches: u32) -> bool {
    switches & EARS_ONLY != 0
}

/// Whether the meters of module `code` are on screen, and so need data.
pub fn meters_shown(switches: u32, code: usize) -> bool {
    !ears_only(switches) && switches & (1 << code) == 0
}

pub fn toggle_meters(switches: u32, code: usize) -> u32 {
    switches ^ (1 << code)
}

// -- Level data ---------------------------------------------------------------

/// A value the audio thread raises and the GUI takes, so no peak is lost between frames.
/// Only holds non-negative numbers, whose bit patterns sort like the numbers do.
#[derive(Default)]
pub struct HeldMax(AtomicU32);

impl HeldMax {
    pub fn raise(&self, value: f32) {
        if value > 0.0 {
            self.0.fetch_max(value.to_bits(), Ordering::Relaxed);
        }
    }

    /// The highest value since the last call.
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }
}

/// Time constant of the RMS integrator: 99 % of a step in 600 ms.
const RMS_TIME_CONSTANT_S: f32 = 0.130_29;

/// Per-sample coefficient of the RMS and correlation integrators.
pub fn rms_coefficient(sample_rate: f32) -> f32 {
    (-1.0 / (RMS_TIME_CONSTANT_S * sample_rate.max(1.0))).exp()
}

/// **Audio thread only.** What a level meter carries from one block to the next.
#[derive(Clone, Copy, Default)]
pub struct MeterState {
    mean_square: [f32; 2],
    over: [bool; 2],
}

/// Left and right levels of one point in the chain.
#[derive(Default)]
pub struct MeterData {
    peak: [HeldMax; 2],
    mean_square: [AtomicU32; 2],
    overs: AtomicU32,
}

fn block_peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |peak, x| peak.max(x.abs()))
}

impl MeterData {
    /// **Audio thread.** Sample peaks only.
    pub fn publish_peak(&self, channels: &[&mut [f32]]) {
        for (side, peak) in self.peak.iter().enumerate() {
            // A mono bus shows on both sides.
            if let Some(samples) = channels.get(side).or_else(|| channels.first()) {
                peak.raise(block_peak(samples));
            }
        }
    }

    /// **Audio thread.** Peaks, RMS and runs of samples at or above full scale.
    pub fn publish(&self, state: &mut MeterState, channels: &[&mut [f32]], coefficient: f32) {
        self.publish_peak(channels);
        for side in 0..2 {
            let Some(samples) = channels.get(side).or_else(|| channels.first()) else {
                continue;
            };
            let mut mean_square = state.mean_square[side];
            let mut over = state.over[side];
            let mut runs = 0;
            for &x in samples.iter() {
                let square = x * x;
                mean_square = square + coefficient * (mean_square - square);
                let now_over = x.abs() >= 1.0;
                runs += u32::from(now_over && !over);
                over = now_over;
            }
            if !mean_square.is_finite() || mean_square < 1e-20 {
                mean_square = 0.0;
            }
            state.mean_square[side] = mean_square;
            state.over[side] = over;
            self.mean_square[side].store(mean_square.to_bits(), Ordering::Relaxed);
            // The right side of a mono bus is a copy and must not count twice.
            if side < channels.len() {
                self.overs.fetch_add(runs, Ordering::Relaxed);
            }
        }
    }

    pub fn take_peak(&self) -> [f32; 2] {
        [self.peak[0].take(), self.peak[1].take()]
    }

    pub fn mean_square(&self) -> [f32; 2] {
        [0, 1].map(|side| f32::from_bits(self.mean_square[side].load(Ordering::Relaxed)))
    }

    pub fn take_overs(&self) -> u32 {
        self.overs.swap(0, Ordering::Relaxed)
    }

    fn clear(&self) {
        self.take_peak();
        self.take_overs();
        for mean_square in &self.mean_square {
            mean_square.store(0, Ordering::Relaxed);
        }
    }
}

/// One module's meters: ahead of it, behind it, and how much it took off.
#[derive(Default)]
pub struct ModuleMeter {
    pub pre: MeterData,
    pub post: MeterData,
    /// Largest gain or clip reduction, dB.
    pub reduction_db: HeldMax,
}

/// **Audio thread only.** Integrators of the stereo correlation meter.
#[derive(Clone, Copy, Default)]
pub struct CorrelationState {
    left_right: f32,
    left_left: f32,
    right_right: f32,
}

impl CorrelationState {
    /// Feeds one block. `None` while there is too little signal to say anything.
    pub fn update(&mut self, left: &[f32], right: &[f32], coefficient: f32) -> Option<f32> {
        let step = 1.0 - coefficient;
        for (&l, &r) in left.iter().zip(right) {
            self.left_right = coefficient * self.left_right + step * l * r;
            self.left_left = coefficient * self.left_left + step * l * l;
            self.right_right = coefficient * self.right_right + step * r * r;
        }
        if !(self.left_right + self.left_left + self.right_right).is_finite() {
            *self = Self::default();
        }
        let power = self.left_left * self.right_right;
        (power > 1e-16).then(|| (self.left_right / power.sqrt()).clamp(-1.0, 1.0))
    }
}

/// Every meter the audio thread feeds.
pub struct Meters {
    /// After the input trim.
    pub input: MeterData,
    /// After the output gain.
    pub output: MeterData,
    pub modules: [ModuleMeter; METER_CODES],
    /// Haas output correlation as f32 bits, NaN while silent.
    correlation: AtomicU32,
}

impl Meters {
    pub fn new() -> Self {
        Self {
            input: MeterData::default(),
            output: MeterData::default(),
            modules: std::array::from_fn(|_| ModuleMeter::default()),
            correlation: AtomicU32::new(f32::NAN.to_bits()),
        }
    }

    pub fn set_correlation(&self, value: Option<f32>) {
        self.correlation
            .store(value.unwrap_or(f32::NAN).to_bits(), Ordering::Relaxed);
    }

    /// -1 to +1, or `None` while silent.
    pub fn correlation(&self) -> Option<f32> {
        let value = f32::from_bits(self.correlation.load(Ordering::Relaxed));
        value.is_finite().then_some(value)
    }

    /// **GUI thread.** Drops whatever was left over from an earlier editor.
    pub fn clear(&self) {
        self.input.clear();
        self.output.clear();
        for module in &self.modules {
            module.pre.clear();
            module.post.clear();
            module.reduction_db.take();
        }
        self.set_correlation(None);
    }
}

// -- Ballistics and scales (GUI side) -----------------------------------------

/// Bottom of every level meter, dBFS.
pub const METER_FLOOR_DB: f32 = -60.0;
/// Peak fall: 26 dB in 3 s.
pub const PEAK_FALL_DB_PER_S: f32 = 26.0 / 3.0;
/// How long a peak is held, seconds.
pub const PEAK_HOLD_S: f32 = 10.0;

/// Level of a sample peak, dBFS.
pub fn peak_db(amplitude: f32) -> f32 {
    (20.0 * amplitude.max(1e-9).log10()).max(METER_FLOOR_DB)
}

/// RMS level with AES-17 calibration: a sine reads the same as its peak.
pub fn rms_db(mean_square: f32) -> f32 {
    (10.0 * (2.0 * mean_square).max(1e-18).log10()).max(METER_FLOOR_DB)
}

/// Instant rise, steady fall.
pub fn peak_fall(previous_db: f32, new_db: f32, seconds: f32) -> f32 {
    new_db.max(previous_db - PEAK_FALL_DB_PER_S * seconds)
}

/// The highest recent peak. A click holds it for good, the next one clears it.
#[derive(Clone, Copy)]
pub struct PeakHold {
    pub db: f32,
    age_s: f32,
    pub infinite: bool,
}

impl Default for PeakHold {
    fn default() -> Self {
        Self {
            db: METER_FLOOR_DB,
            age_s: 0.0,
            infinite: false,
        }
    }
}

impl PeakHold {
    pub fn update(&mut self, new_db: f32, seconds: f32) {
        self.age_s += seconds;
        if new_db >= self.db || (!self.infinite && self.age_s > PEAK_HOLD_S) {
            self.db = new_db;
            self.age_s = 0.0;
        }
    }

    pub fn click(&mut self) {
        let infinite = !self.infinite;
        if !infinite {
            *self = Self::default();
        }
        self.infinite = infinite;
    }
}

/// How the IN and OUT meters are numbered. Only the display changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MeterScale {
    Dbfs,
    K20,
    K14,
    K12,
}

impl MeterScale {
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::K20,
            2 => Self::K14,
            3 => Self::K12,
            _ => Self::Dbfs,
        }
    }

    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn next(self) -> Self {
        Self::from_code((self.code() + 1) % 4)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dbfs => "dBFS",
            Self::K20 => "K-20",
            Self::K14 => "K-14",
            Self::K12 => "K-12",
        }
    }

    /// The dBFS level that reads 0 on this scale.
    pub fn zero_dbfs(self) -> f32 {
        match self {
            Self::Dbfs => 0.0,
            Self::K20 => -20.0,
            Self::K14 => -14.0,
            Self::K12 => -12.0,
        }
    }

    pub fn reading(self, dbfs: f32) -> f32 {
        dbfs - self.zero_dbfs()
    }

    /// dBFS levels above which a reading is loud, and too loud.
    pub fn zone_limits(self) -> (f32, f32) {
        match self {
            Self::Dbfs => (-18.0, -6.0),
            _ => (self.zero_dbfs(), self.zero_dbfs() + 4.0),
        }
    }
}

/// Single-writer (audio), single-reader (GUI) history of mono samples.
pub struct TapRing {
    samples: Box<[AtomicU32]>,
    /// Samples written since creation. Published after the samples themselves.
    written: AtomicU64,
}

impl TapRing {
    fn new() -> Self {
        Self {
            samples: (0..TAP_LEN).map(|_| AtomicU32::new(0)).collect(),
            written: AtomicU64::new(0),
        }
    }

    /// Samples written since creation.
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Acquire)
    }

    /// **Audio thread only.** Appends the mono sum of `channels`.
    pub fn push(&self, channels: &[&mut [f32]]) {
        let len = channels.iter().map(|c| c.len()).min().unwrap_or(0);
        if len == 0 {
            return;
        }
        let scale = 1.0 / channels.len() as f32;
        let start = self.written.load(Ordering::Relaxed);
        // A block longer than the ring keeps only its end.
        for i in len.saturating_sub(TAP_LEN)..len {
            let mono = channels.iter().map(|c| c[i]).sum::<f32>() * scale;
            let at = (start + i as u64) as usize & (TAP_LEN - 1);
            self.samples[at].store(mono.to_bits(), Ordering::Relaxed);
        }
        self.written.store(start + len as u64, Ordering::Release);
    }

    /// **Audio thread only.** Appends `len` samples of silence.
    pub fn push_silence(&self, len: usize) {
        let start = self.written.load(Ordering::Relaxed);
        for i in len.saturating_sub(TAP_LEN)..len {
            let at = (start + i as u64) as usize & (TAP_LEN - 1);
            self.samples[at].store(0.0_f32.to_bits(), Ordering::Relaxed);
        }
        self.written.store(start + len as u64, Ordering::Release);
    }

    /// Copies the newest `out.len()` samples, oldest first. False, with `out` unusable, when fewer
    /// than that have arrived since `since` or the writer overtook the copy.
    pub fn latest(&self, since: u64, out: &mut [f32]) -> bool {
        let wanted = out.len() as u64;
        let end = self.written();
        if out.len() > TAP_LEN || end.saturating_sub(since) < wanted {
            return false;
        }
        let start = end - wanted;
        for (i, slot) in out.iter_mut().enumerate() {
            let at = (start + i as u64) as usize & (TAP_LEN - 1);
            *slot = f32::from_bits(self.samples[at].load(Ordering::Relaxed));
        }
        fence(Ordering::Acquire);
        self.written.load(Ordering::Relaxed) - start <= TAP_LEN as u64
    }
}

/// The two rings and which module feeds them.
pub struct Taps {
    selected: AtomicU8,
    pub pre: TapRing,
    pub post: TapRing,
    /// Ring positions at the last selection, so a graph never shows the previous module.
    pre_since: AtomicU64,
    post_since: AtomicU64,
}

impl Taps {
    pub fn new() -> Self {
        Self {
            selected: AtomicU8::new(TAP_NONE),
            pre: TapRing::new(),
            post: TapRing::new(),
            pre_since: AtomicU64::new(0),
            post_since: AtomicU64::new(0),
        }
    }

    /// The tapped module's code, or [`TAP_NONE`].
    pub fn selected(&self) -> u8 {
        self.selected.load(Ordering::Relaxed)
    }

    /// **GUI thread.** Chooses which module feeds the rings.
    pub fn select(&self, code: u8) {
        self.pre_since.store(self.pre.written(), Ordering::Relaxed);
        self.post_since
            .store(self.post.written(), Ordering::Relaxed);
        self.selected.store(code, Ordering::Relaxed);
    }

    /// **GUI thread.** Stops feeding the rings, if module `code` is the one feeding them.
    pub fn release(&self, code: u8) {
        if self.selected() == code {
            self.select(TAP_NONE);
        }
    }

    /// **GUI thread.** Newest samples ahead of the selected module.
    pub fn latest_pre(&self, out: &mut [f32]) -> bool {
        self.pre.latest(self.pre_since.load(Ordering::Relaxed), out)
    }

    /// **GUI thread.** Newest samples after the selected module.
    pub fn latest_post(&self, out: &mut [f32]) -> bool {
        self.post
            .latest(self.post_since.load(Ordering::Relaxed), out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(ring: &TapRing, left: &[f32], right: &[f32]) {
        let (mut left, mut right) = (left.to_vec(), right.to_vec());
        ring.push(&[&mut left, &mut right]);
    }

    fn ramp(from: usize, len: usize) -> Vec<f32> {
        (from..from + len).map(|i| i as f32).collect()
    }

    #[test]
    fn the_newest_samples_come_back_in_order_as_a_mono_sum() {
        let ring = TapRing::new();
        push(&ring, &[1.0, 2.0, 3.0], &[3.0, 4.0, 5.0]);
        let mut out = [0.0; 2];
        assert!(ring.latest(0, &mut out));
        assert_eq!(out, [3.0, 4.0]);
    }

    #[test]
    fn releasing_leaves_another_modules_taps_alone() {
        let taps = Taps::new();
        taps.select(2);
        taps.release(5);
        assert_eq!(taps.selected(), 2);
        taps.release(2);
        assert_eq!(taps.selected(), TAP_NONE);
    }

    #[test]
    fn silence_pushes_the_old_audio_out() {
        let ring = TapRing::new();
        push(&ring, &[1.0; 8], &[1.0; 8]);
        ring.push_silence(4);
        let mut out = [9.0; 6];
        assert!(ring.latest(0, &mut out));
        assert_eq!(out, [1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(ring.written(), 12);
    }

    #[test]
    fn history_wraps_around_the_ring() {
        let ring = TapRing::new();
        let mut at = 0;
        while at < TAP_LEN + 1000 {
            let block = ramp(at, 512);
            push(&ring, &block, &block);
            at += 512;
        }
        let mut out = vec![0.0; 2048];
        assert!(ring.latest(0, &mut out));
        assert_eq!(out, ramp(at - 2048, 2048));
    }

    #[test]
    fn a_block_longer_than_the_ring_keeps_its_end() {
        let ring = TapRing::new();
        let block = ramp(0, TAP_LEN * 2 + 10);
        push(&ring, &block, &block);
        let mut out = vec![0.0; 4];
        assert!(ring.latest(0, &mut out));
        assert_eq!(out, ramp(block.len() - 4, 4));
    }

    fn sine(peak: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|i| peak * (std::f32::consts::TAU * 1000.0 * i as f32 / 48_000.0).sin())
            .collect()
    }

    fn feed(data: &MeterData, state: &mut MeterState, signal: &[f32]) {
        let (mut left, mut right) = (signal.to_vec(), signal.to_vec());
        data.publish(state, &[&mut left, &mut right], rms_coefficient(48_000.0));
    }

    #[test]
    fn a_sine_at_minus_20_reads_zero_on_k20_for_peak_and_rms() {
        let data = MeterData::default();
        let mut state = MeterState::default();
        feed(&data, &mut state, &sine(0.1, 96_000));
        let peak = MeterScale::K20.reading(peak_db(data.take_peak()[0]));
        let rms = MeterScale::K20.reading(rms_db(data.mean_square()[1]));
        assert!(peak.abs() < 0.05, "peak {peak}");
        assert!(rms.abs() < 0.05, "rms {rms}");
        assert_eq!(data.take_peak(), [0.0, 0.0], "a peak is read once");
    }

    #[test]
    fn rms_covers_99_percent_of_a_step_in_600_ms() {
        let data = MeterData::default();
        let mut state = MeterState::default();
        feed(&data, &mut state, &vec![0.5; 28_800]);
        let reached = data.mean_square()[0] / 0.25;
        assert!((reached - 0.99).abs() < 0.002, "reached {reached}");
    }

    #[test]
    fn overs_count_runs_not_samples() {
        let data = MeterData::default();
        let mut state = MeterState::default();
        feed(&data, &mut state, &[1.0, 1.2, 0.5, -1.0, 0.1, 1.0]);
        assert_eq!(data.take_overs(), 6, "three runs on each side");
        // A run carried into the next block is still the same run.
        feed(&data, &mut state, &[1.0, 0.0]);
        assert_eq!(data.take_overs(), 0);
    }

    #[test]
    fn peaks_fall_26_db_in_3_s_and_the_hold_lasts_10_s() {
        assert!((peak_fall(-6.0, -60.0, 3.0) + 32.0).abs() < 1e-3);
        assert_eq!(peak_fall(-30.0, -6.0, 0.016), -6.0);
        let mut hold = PeakHold::default();
        hold.update(-3.0, 0.1);
        hold.update(-20.0, 9.0);
        assert_eq!(hold.db, -3.0);
        hold.update(-20.0, 2.0);
        assert_eq!(hold.db, -20.0);
        hold.click();
        hold.update(-1.0, 0.1);
        hold.update(-20.0, 100.0);
        assert_eq!(hold.db, -1.0, "held for good after a click");
        hold.click();
        assert_eq!(hold.db, METER_FLOOR_DB);
    }

    #[test]
    fn correlation_is_one_for_mono_and_minus_one_out_of_phase() {
        let signal = sine(0.5, 48_000);
        let inverted: Vec<f32> = signal.iter().map(|x| -x).collect();
        let coefficient = rms_coefficient(48_000.0);
        let same = CorrelationState::default().update(&signal, &signal, coefficient);
        assert!((same.unwrap() - 1.0).abs() < 1e-3);
        let opposite = CorrelationState::default().update(&signal, &inverted, coefficient);
        assert!((opposite.unwrap() + 1.0).abs() < 1e-3);
        let silence = CorrelationState::default().update(&[0.0; 64], &[0.0; 64], coefficient);
        assert_eq!(silence, None);
    }

    #[test]
    fn ears_only_overrides_the_module_switches_without_changing_them() {
        let switches = toggle_meters(0, 2);
        assert!(!meters_shown(switches, 2));
        assert!(meters_shown(switches, 1));
        let quiet = switches | EARS_ONLY;
        assert!(!meters_shown(quiet, 1));
        assert_eq!(quiet & !EARS_ONLY, switches);
    }

    #[test]
    fn the_scales_cycle_and_colour_from_their_own_zero() {
        let mut scale = MeterScale::Dbfs;
        for _ in 0..4 {
            scale = scale.next();
        }
        assert_eq!(scale, MeterScale::Dbfs);
        // K-scales turn amber at their 0 mark and red 4 dB above it.
        assert_eq!(MeterScale::K14.zone_limits(), (-14.0, -10.0));
        assert_eq!(MeterScale::K20.zone_limits(), (-20.0, -16.0));
    }

    #[test]
    fn nothing_is_read_until_enough_has_arrived_since_selecting() {
        let taps = Taps::new();
        assert_eq!(taps.selected(), TAP_NONE);
        let block = ramp(0, 100);
        push(&taps.pre, &block, &block);
        taps.select(2);
        assert_eq!(taps.selected(), 2);
        let mut out = [0.0; 64];
        assert!(!taps.latest_pre(&mut out), "stale audio must not show");
        push(&taps.pre, &block, &block);
        assert!(taps.latest_pre(&mut out));
        assert_eq!(out[63], 99.0);
        assert!(!taps.latest_post(&mut out), "the other ring is still empty");
    }
}
