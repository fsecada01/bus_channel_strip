//! What happens when an inline saturation oversampler is switched on/off by its amount (or
//! ratio) knob.
//!
//! Transformer, Pultec tube, ButterComp2 All-Buttons and Sheen WARMTH run their nonlinearity
//! inside an `Oversampler`, which delays the signal by `Oversampler::latency_samples()`
//! (16.5 base-rate samples at 4x, 11 at 2x). Below an off threshold each module used to return
//! the undelayed input, so crossing the threshold spliced two copies of the signal that many
//! samples apart (a click up to ~full scale, 13x-42x the steady-state step). They now output the
//! input at the same latency while off (`saturation_xfade`), crossfaded over 1 ms.
//!
//! This file measures, per module, (1) the delay difference between the on and off paths,
//! (2) the largest sample-to-sample step in the output where the knob crosses the threshold
//! compared with the steady-state step of the same sine. `saturation_onoff_is_latency_matched`
//! asserts the fixed behaviour; the `#[ignore]`d report prints the table:
//! `cargo +nightly test --release saturation_onoff -- --ignored --nocapture`

use crate::buttercomp2::{FetCompressor, FetRatio};
use crate::pultec::PultecEQ;
use crate::sheen::SheenModule;
use crate::transformer::{TransformerModel, TransformerModule};
use nice_plug::buffer::Buffer;
use std::f32::consts::PI;

const BLOCK: usize = 64;
const AMP: f32 = 0.5;

/// One module with a single "amount" knob whose off threshold we sweep across.
trait Dut {
    fn set(&mut self, knob: f32);
    fn run(&mut self, x: &mut [f32]);
    /// Whether the oversampled (delayed) path is taken at this knob value.
    fn on(&self, knob: f32) -> bool;
    /// Knob values clearly below and above the threshold.
    fn lo_hi(&self) -> (f32, f32);
}

/// Run `x` (mono) through a stereo `process(Buffer)` call, writing the left channel back.
fn through_buffer(x: &mut [f32], f: impl FnOnce(&mut Buffer)) {
    let n = x.len();
    let mut l = x.to_vec();
    let mut r = x.to_vec();
    let mut buf = Buffer::default();
    // SAFETY: `l` and `r` outlive `buf` and both hold exactly `n` samples.
    unsafe {
        buf.set_slices(n, |ss| {
            ss.clear();
            ss.push(&mut l);
            ss.push(&mut r);
        });
    }
    f(&mut buf);
    x.copy_from_slice(&l);
}

/// Second field is the input drive param (0..1); `drive_gain` is only applied on the on path.
struct TransformerDut(TransformerModule, f32);
impl Dut for TransformerDut {
    fn set(&mut self, knob: f32) {
        // Input saturation only; with drive 0 the on/off gain is not confounded by drive_gain.
        self.0.update_parameters(
            TransformerModel::Vintage,
            self.1,
            knob,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            false,
        );
    }
    fn run(&mut self, x: &mut [f32]) {
        through_buffer(x, |b| self.0.process(b));
    }
    fn on(&self, knob: f32) -> bool {
        knob * 0.6 >= 0.01 // saturation_amount = param * 0.6, off when < 0.01
    }
    fn lo_hi(&self) -> (f32, f32) {
        let thr = 0.01 / 0.6;
        (thr * 0.5, thr * 2.0)
    }
}

struct PultecDut(PultecEQ);
impl Dut for PultecDut {
    fn set(&mut self, knob: f32) {
        self.0.update_parameters(
            60.0, 0.0, 0.67, 200.0, 0.0, 0.5, 8000.0, 0.0, 0.5, 10000.0, 0.0, knob,
        );
    }
    fn run(&mut self, x: &mut [f32]) {
        through_buffer(x, |b| self.0.process(b));
    }
    fn on(&self, knob: f32) -> bool {
        knob > 0.01 // `tube_stage` returns early when tube_drive <= 0.01
    }
    fn lo_hi(&self) -> (f32, f32) {
        (0.005, 0.02)
    }
}

struct FetDut(FetCompressor);
impl Dut for FetDut {
    fn set(&mut self, knob: f32) {
        let ratio = if knob > 0.5 {
            FetRatio::All
        } else {
            FetRatio::R20
        };
        // 0 dB input drive: threshold at 0 dBFS, so only the saturation differs.
        self.0
            .update_parameters(0.0, 0.0, 0.1, 100.0, ratio, false, 20.0);
    }
    fn run(&mut self, x: &mut [f32]) {
        for s in x.iter_mut() {
            *s = self.0.process_sample(*s, *s).0;
        }
    }
    fn on(&self, knob: f32) -> bool {
        knob > 0.5
    }
    fn lo_hi(&self) -> (f32, f32) {
        (0.0, 1.0)
    }
}

struct SheenDut(SheenModule);
impl Dut for SheenDut {
    fn set(&mut self, knob: f32) {
        // Only WARMTH is live; BODY/PRESENCE/AIR/WIDTH bypassed.
        self.0.update_parameters(
            false, 0.0, true, 0.0, true, 0.0, true, knob, false, false, 0.0, true,
        );
    }
    fn run(&mut self, x: &mut [f32]) {
        through_buffer(x, |b| self.0.process(b));
    }
    fn on(&self, knob: f32) -> bool {
        knob > 1.0e-6 // warmth_active = effect > 1e-6
    }
    fn lo_hi(&self) -> (f32, f32) {
        (0.5e-6, 2.0e-6)
    }
}

fn make(which: usize, sr: f32) -> Box<dyn Dut> {
    match which {
        0 => Box::new(TransformerDut(TransformerModule::new(sr), 0.0)),
        4 => Box::new(TransformerDut(TransformerModule::new(sr), 1.0)),
        1 => Box::new(PultecDut(PultecEQ::new(sr))),
        2 => Box::new(FetDut(FetCompressor::new(sr))),
        _ => Box::new(SheenDut(SheenModule::new(sr))),
    }
}

const NAMES: [&str; 5] = [
    "Transformer sat",
    "Pultec tube",
    "ButterComp2 AllBtn",
    "Sheen WARMTH",
    "Transformer drv=1",
];

/// Phase (rad) and gain of the output relative to `AMP * sin(w n)`, fitted over the tail.
fn fit(dut: &mut dyn Dut, knob: f32, freq: f32, sr: f32) -> (f32, f32) {
    let w = 2.0 * PI * freq / sr;
    let total = 8192;
    let mut y: Vec<f32> = (0..total).map(|n| AMP * (w * n as f32).sin()).collect();
    dut.set(knob);
    for blk in y.chunks_mut(BLOCK) {
        dut.run(blk);
    }
    // Least-squares fit y = a sin(wn) + b cos(wn) over the last 4096 samples (f64).
    let (mut ss, mut cc, mut sc, mut ys, mut yc) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (n, &v) in y.iter().enumerate().skip(total - 4096) {
        let (s, c) = ((w as f64 * n as f64).sin(), (w as f64 * n as f64).cos());
        ss += s * s;
        cc += c * c;
        sc += s * c;
        ys += v as f64 * s;
        yc += v as f64 * c;
    }
    let det = ss * cc - sc * sc;
    let a = (ys * cc - yc * sc) / det;
    let b = (yc * ss - ys * sc) / det;
    (
        (b.atan2(a)) as f32,
        ((a * a + b * b).sqrt() / AMP as f64) as f32,
    )
}

/// Group delay in samples from the phase slope across +/- 100 Hz, and gain at `freq`.
fn steady(which: usize, knob: f32, freq: f32, sr: f32) -> (f32, f32) {
    let d = 100.0;
    let (p_hi, _) = fit(&mut *make(which, sr), knob, freq + d, sr);
    let (p_lo, _) = fit(&mut *make(which, sr), knob, freq - d, sr);
    let (_, g) = fit(&mut *make(which, sr), knob, freq, sr);
    let mut dp = p_hi - p_lo;
    while dp > PI {
        dp -= 2.0 * PI;
    }
    while dp < -PI {
        dp += 2.0 * PI;
    }
    let tau = -dp / (2.0 * PI * 2.0 * d / sr);
    (tau, g)
}

/// Triangular knob sweep across the threshold, updated once per block like a host would.
/// Returns (steady max step, worst off->on step, worst on->off step), all in output units.
fn sweep(which: usize, freq: f32, sr: f32) -> (f32, f32, f32) {
    let mut dut = make(which, sr);
    let (lo, hi) = dut.lo_hi();
    let half = 200usize; // blocks per ramp
    let periods = 4usize;
    let nblocks = half * 2 * periods;
    let w = 2.0 * PI * freq / sr;
    let mut y: Vec<f32> = (0..nblocks * BLOCK)
        .map(|n| AMP * (w * n as f32).sin())
        .collect();
    let mut on_state = Vec::with_capacity(nblocks);
    for b in 0..nblocks {
        let ph = b % (2 * half);
        let t = if ph < half { ph } else { 2 * half - ph } as f32 / half as f32;
        let knob = lo + (hi - lo) * t;
        on_state.push(dut.on(knob));
        dut.set(knob);
        dut.run(&mut y[b * BLOCK..(b + 1) * BLOCK]);
    }
    assert!(y.iter().all(|v| v.is_finite()));
    let step = |n: usize| (y[n] - y[n - 1]).abs();
    let first_flip = (1..nblocks)
        .find(|&b| on_state[b] != on_state[b - 1])
        .unwrap();
    let steady = (1000..first_flip * BLOCK - BLOCK)
        .map(step)
        .fold(0.0, f32::max);
    let (mut up, mut down) = (0.0f32, 0.0f32);
    // Skip the first period so the module is past its start-up transient.
    for b in (2 * half)..nblocks {
        if on_state[b] != on_state[b - 1] {
            let worst = (b * BLOCK..b * BLOCK + BLOCK).map(step).fold(0.0, f32::max);
            if on_state[b] {
                up = up.max(worst);
            } else {
                down = down.max(worst);
            }
        }
    }
    (steady, up, down)
}

/// Measurements for one module/frequency/rate.
struct Row {
    d_delay: f32,
    d_gain_db: f32,
    steady: f32,
    up: f32,
    down: f32,
}

fn measure(which: usize, freq: f32, sr: f32) -> Row {
    let mut probe = make(which, sr);
    let (lo, hi) = probe.lo_hi();
    probe.set(lo);
    let (tau_off, g_off) = steady(which, lo, freq, sr);
    let (tau_on, g_on) = steady(which, hi, freq, sr);
    let (steady_step, up, down) = sweep(which, freq, sr);
    Row {
        d_delay: tau_on - tau_off,
        d_gain_db: 20.0 * (g_on / g_off).log10(),
        steady: steady_step,
        up,
        down,
    }
}

/// Every saturation stage must output at the oversampler latency whether it is on or off, and
/// crossing its on/off threshold must not step the output by more than the signal's own slope.
#[test]
fn saturation_onoff_is_latency_matched_and_click_free() {
    for sr in [48_000.0_f32, 96_000.0] {
        for which in [0, 4, 1, 2, 3] {
            for freq in [1000.0_f32, 5000.0] {
                let r = measure(which, freq, sr);
                let tag = format!("{} @ {freq} Hz, {sr} Hz", NAMES[which]);
                assert!(
                    r.d_delay.abs() < 0.5,
                    "{tag}: on/off delay differs by {} samples",
                    r.d_delay
                );
                assert!(
                    r.up <= 2.0 * r.steady && r.down <= 2.0 * r.steady,
                    "{tag}: crossing step off->on {} / on->off {} exceeds 2x the steady step {}",
                    r.up,
                    r.down,
                    r.steady
                );
            }
        }
    }
}

#[test]
#[ignore = "measurement harness; prints a table (run with --ignored --nocapture)"]
fn saturation_onoff_phase_and_step_report() {
    for sr in [48_000.0_f32, 96_000.0] {
        println!(
            "
=== {sr} Hz ({}x saturation oversampling) ===",
            crate::oversampler::saturation_os_factor(sr)
        );
        println!(
            "{:<20} {:>6} {:>12} {:>10} {:>12} {:>12} {:>9} {:>9}",
            "module",
            "freq",
            "dDelay(smp)",
            "dGain(dB)",
            "steady step",
            "off->on",
            "x steady",
            "on->off"
        );
        for which in [0, 4, 1, 2, 3] {
            for freq in [1000.0_f32, 5000.0] {
                let r = measure(which, freq, sr);
                println!(
                    "{:<20} {:>6} {:>12.2} {:>10.2} {:>12.4} {:>12.4} {:>9.1} {:>9.4}",
                    NAMES[which],
                    freq,
                    r.d_delay,
                    r.d_gain_db,
                    r.steady,
                    r.up,
                    r.up / r.steady,
                    r.down,
                );
            }
        }
    }
}
