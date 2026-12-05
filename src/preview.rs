// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! What a module's current settings do, measured by running a private copy of the module on test
//! signals. Runs on the GUI thread and touches nothing the audio thread owns, so the pictures follow
//! the real processing without repeating its maths.
//!
//! Each `...Settings` type is the part of the parameters its picture depends on: a picture is only
//! measured again when that changes.

use crate::buttercomp2::{
    ButterComp2, ButterComp2Model, FetCompressor, FetRatio, OpticalCompressor, VcaCompressor,
};
use crate::haas::{CombMode, HaasModule};
use crate::punch::{apply_clipping, ClipMode, OversamplingFactor, PunchModule};
use crate::spectral;
use crate::transformer::{TransformerModel, TransformerModule};
use crate::BusChannelStripParams;
use nice_plug::buffer::Buffer;
use nice_plug::util;
use realfft::RealFftPlanner;
use std::f32::consts::TAU;

/// Rate the private copies run at.
const RATE: f32 = 48_000.0;
/// Block size they are fed with.
const BLOCK: usize = 512;

/// Runs `process` over two channels, a block at a time.
fn run(left: &mut [f32], right: &mut [f32], mut process: impl FnMut(&mut Buffer)) {
    for (l, r) in left.chunks_mut(BLOCK).zip(right.chunks_mut(BLOCK)) {
        let samples = l.len().min(r.len());
        let mut buffer = Buffer::default();
        // SAFETY: `l` and `r` outlive `buffer` and both hold `samples` samples.
        unsafe {
            buffer.set_slices(samples, |slices| {
                slices.clear();
                slices.push(&mut l[..samples]);
                slices.push(&mut r[..samples]);
            });
        }
        process(&mut buffer);
    }
}

fn db(amplitude: f32) -> f32 {
    20.0 * amplitude.max(1e-6).log10()
}

// -- Compressor ---------------------------------------------------------------

/// Input levels of the compressor curve, dBFS.
pub const COMP_MIN_DB: f32 = -48.0;
const COMP_STEP_DB: f32 = 3.0;
const COMP_POINTS: usize = 17;
/// Tone length per level, long enough for every model's attack to settle.
const COMP_TONE: usize = 14_400;
/// Samples measured at its end: 20 periods of the 1 kHz tone.
const COMP_MEASURE: usize = 960;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CompressorSettings {
    Classic {
        compress: f32,
        output: f32,
        sidechain_hp: f32,
        mix: f32,
    },
    Vca {
        threshold: f32,
        ratio: f32,
        attack: f32,
        release: f32,
        sidechain_hp: f32,
        mix: f32,
    },
    Optical {
        threshold: f32,
        speed: f32,
        character: f32,
        sidechain_hp: f32,
        mix: f32,
    },
    Fet {
        input: f32,
        output: f32,
        attack: f32,
        release: f32,
        ratio: FetRatio,
        auto_release: bool,
        sidechain_hp: f32,
        mix: f32,
    },
}

impl CompressorSettings {
    pub fn read(params: &BusChannelStripParams) -> Self {
        let p = &params.buttercomp2;
        let mix = p.comp_dry_wet.value();
        let sidechain_hp = p.comp_sc_hp_freq.value();
        match p.comp_model.value() {
            ButterComp2Model::Classic => Self::Classic {
                compress: p.comp_compress.value(),
                output: p.comp_output.value(),
                sidechain_hp,
                mix,
            },
            ButterComp2Model::Vca => Self::Vca {
                threshold: p.vca_thresh.value(),
                ratio: p.vca_ratio.value(),
                attack: p.vca_atk.value(),
                release: p.vca_rel.value(),
                sidechain_hp,
                mix,
            },
            ButterComp2Model::Optical => Self::Optical {
                threshold: p.opt_thresh.value(),
                speed: p.opt_speed.value(),
                character: p.opt_char.value(),
                sidechain_hp,
                mix,
            },
            ButterComp2Model::Fet => Self::Fet {
                input: p.fet_input_db.value(),
                output: p.fet_output_db.value(),
                attack: p.fet_attack_ms.value(),
                release: p.fet_release_ms.value(),
                ratio: p.fet_ratio.value(),
                auto_release: p.fet_auto_release.value(),
                sidechain_hp,
                mix,
            },
        }
    }

    /// Output peak for a steady tone peaking at `input_db`.
    fn output_db(self, input_db: f32) -> f32 {
        let amplitude = util::db_to_gain(input_db);
        let mut left: Vec<f32> = (0..COMP_TONE)
            .map(|i| amplitude * (TAU * 1000.0 * i as f32 / RATE).sin())
            .collect();
        let mut right = left.clone();
        match self {
            Self::Classic {
                compress,
                output,
                sidechain_hp,
                mix,
            } => {
                let mut comp = ButterComp2::new(RATE);
                comp.update_parameters(compress, output, mix);
                comp.set_sc_hp(sidechain_hp);
                comp.end_block();
                run(&mut left, &mut right, |buffer| comp.process(buffer));
            }
            Self::Vca {
                threshold,
                ratio,
                attack,
                release,
                sidechain_hp,
                mix,
            } => {
                let mut comp = VcaCompressor::new(RATE);
                comp.update_parameters(threshold, ratio, attack, release, sidechain_hp);
                comp.set_mix(mix);
                run(&mut left, &mut right, |buffer| comp.process(buffer));
            }
            Self::Optical {
                threshold,
                speed,
                character,
                sidechain_hp,
                mix,
            } => {
                let mut comp = OpticalCompressor::new(RATE);
                comp.update_parameters(threshold, speed, character);
                comp.set_sc_hp(sidechain_hp);
                comp.set_mix(mix);
                run(&mut left, &mut right, |buffer| {
                    comp.process(buffer, threshold)
                });
            }
            Self::Fet {
                input,
                output,
                attack,
                release,
                ratio,
                auto_release,
                sidechain_hp,
                mix,
            } => {
                let mut comp = FetCompressor::new(RATE);
                comp.update_parameters(
                    input,
                    output,
                    attack,
                    release,
                    ratio,
                    auto_release,
                    sidechain_hp,
                );
                comp.set_mix(mix);
                run(&mut left, &mut right, |buffer| comp.process(buffer));
            }
        }
        db(left[COMP_TONE - COMP_MEASURE..]
            .iter()
            .fold(0.0, |peak, x| peak.max(x.abs())))
    }

    /// (input, output) peak levels in dBFS, quietest first. Each level is a run of its own, so
    /// they are spread over a few threads: a graph is measured again while a knob is being dragged.
    pub fn curve(self) -> Vec<(f32, f32)> {
        let mut curve: Vec<(f32, f32)> = (0..COMP_POINTS)
            .map(|i| (COMP_MIN_DB + i as f32 * COMP_STEP_DB, 0.0))
            .collect();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(6));
        std::thread::scope(|scope| {
            for levels in curve.chunks_mut(COMP_POINTS.div_ceil(threads)) {
                scope.spawn(move || {
                    for (input, output) in levels {
                        *output = self.output_db(*input);
                    }
                });
            }
        });
        curve
    }
}

// -- Punch --------------------------------------------------------------------

/// Input range of the clipping curve, dBFS.
pub const CLIP_MIN_DB: f32 = -24.0;
pub const CLIP_MAX_DB: f32 = 6.0;
const CLIP_POINTS: usize = 61;
/// Silence ahead of the test hit, the hit itself, and the columns they are drawn in.
const HIT_LEAD: usize = 480;
const HIT_LENGTH: usize = 7_200;
const HIT_COLUMNS: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PunchSettings {
    threshold: f32,
    mode: ClipMode,
    softness: f32,
    oversampling: OversamplingFactor,
    attack: f32,
    sustain: f32,
    attack_time: f32,
    release_time: f32,
    sensitivity: f32,
    input: f32,
    output: f32,
    mix: f32,
    wet_hpf: f32,
}

pub struct PunchPicture {
    /// (input, output) in dBFS.
    pub clip: Vec<(f32, f32)>,
    /// Peak of the test hit per column, before and after.
    pub before: Vec<f32>,
    pub after: Vec<f32>,
}

/// A drum-like hit peaking at -3 dBFS: a click on a short low tone.
fn test_hit() -> Vec<f32> {
    let raw: Vec<f32> = (0..HIT_LENGTH)
        .map(|i| {
            let t = i as f32 / RATE;
            0.7 * (-t / 0.045).exp() * (TAU * 110.0 * t).sin()
                + 0.5 * (-t / 0.004).exp() * (TAU * 2000.0 * t).sin()
        })
        .collect();
    let peak = raw.iter().fold(1e-6_f32, |peak, x| peak.max(x.abs()));
    raw.iter().map(|x| x * 0.707 / peak).collect()
}

fn envelope(signal: &[f32]) -> Vec<f32> {
    (0..HIT_COLUMNS)
        .map(|column| {
            let from = column * signal.len() / HIT_COLUMNS;
            let to = (column + 1) * signal.len() / HIT_COLUMNS;
            signal[from..to]
                .iter()
                .fold(0.0_f32, |peak, x| peak.max(x.abs()))
        })
        .collect()
}

impl PunchSettings {
    pub fn read(params: &BusChannelStripParams) -> Self {
        let p = &params.punch;
        Self {
            threshold: p.punch_threshold.value(),
            mode: p.punch_clip_mode.value(),
            softness: p.punch_softness.value(),
            oversampling: p.punch_oversampling.value(),
            attack: p.punch_attack.value(),
            sustain: p.punch_sustain.value(),
            attack_time: p.punch_attack_time.value(),
            release_time: p.punch_release_time.value(),
            sensitivity: p.punch_sensitivity.value(),
            input: p.punch_input_gain.value(),
            output: p.punch_output_gain.value(),
            mix: p.punch_mix.value(),
            wet_hpf: p.punch_wet_hpf_hz.value(),
        }
    }

    /// Steady-level view of the clipper with its gains and mix; the transient shaper is left out.
    fn clip_curve(self) -> Vec<(f32, f32)> {
        let threshold = util::db_to_gain(self.threshold);
        let softness = self.softness.clamp(0.0, 1.0);
        (0..CLIP_POINTS)
            .map(|i| {
                let input_db =
                    CLIP_MIN_DB + (CLIP_MAX_DB - CLIP_MIN_DB) * i as f32 / (CLIP_POINTS - 1) as f32;
                let driven = util::db_to_gain(input_db) * util::db_to_gain(self.input);
                let wet = apply_clipping(driven, threshold, softness, self.mode);
                let mixed = driven * (1.0 - self.mix) + wet * self.mix;
                (input_db, db(mixed.abs() * util::db_to_gain(self.output)))
            })
            .collect()
    }

    pub fn picture(self) -> PunchPicture {
        let latency = crate::punch::PUNCH_LATENCY_SAMPLES;
        let mut input = vec![0.0; HIT_LEAD];
        input.extend(test_hit());
        let length = input.len();

        let mut left = input.clone();
        left.resize(length + latency, 0.0);
        let mut right = left.clone();
        let mut punch = PunchModule::new(RATE);
        punch.set_true_peak_enabled(false);
        punch.update_parameters(
            self.threshold,
            self.mode,
            self.softness,
            self.oversampling,
            self.attack,
            self.sustain,
            self.attack_time,
            self.release_time,
            self.sensitivity,
            self.input,
            self.output,
            self.mix,
            self.wet_hpf,
        );
        run(&mut left, &mut right, |buffer| punch.process(buffer));

        PunchPicture {
            clip: self.clip_curve(),
            before: envelope(&input),
            after: envelope(&left[latency..]),
        }
    }
}

// -- Transformer --------------------------------------------------------------

const TONE_FFT: usize = 4096;
/// Whole periods of the test tone in one FFT, so no window is needed: about 996 Hz.
const TONE_BIN: usize = 85;
/// Peak of the test tone, -6 dBFS.
const TONE_AMPLITUDE: f32 = 0.5;
/// Highest harmonic shown.
const HARMONICS: usize = 8;
const LOOP_POINTS: usize = 96;
/// Bottom of the harmonics display, dB below the tone.
pub const HARMONIC_FLOOR_DB: f32 = -100.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformerSettings {
    model: TransformerModel,
    input_drive: f32,
    input_saturation: f32,
    output_drive: f32,
    output_saturation: f32,
    low: f32,
    high: f32,
    compression: f32,
    hysteresis_bypass: bool,
}

pub struct TransformerPicture {
    /// One cycle of the tone, (input, output) with 1.0 = the tone's peak. Delay is taken out.
    pub shape: Vec<(f32, f32)>,
    /// Harmonics 2 to 8, dB relative to the tone.
    pub harmonics_db: [f32; HARMONICS - 1],
}

impl TransformerSettings {
    pub fn read(params: &BusChannelStripParams) -> Self {
        let p = &params.transformer;
        Self {
            model: p.transformer_model.value(),
            input_drive: p.transformer_input_drive.value(),
            input_saturation: p.transformer_input_saturation.value(),
            output_drive: p.transformer_output_drive.value(),
            output_saturation: p.transformer_output_saturation.value(),
            low: p.transformer_low_response.value(),
            high: p.transformer_high_response.value(),
            compression: p.transformer_compression.value(),
            hysteresis_bypass: p.transformer_hysteresis_bypass.value(),
        }
    }

    pub fn picture(self) -> TransformerPicture {
        // Two FFT lengths to settle, then one to measure, starting on a zero crossing.
        let mut left: Vec<f32> = (0..3 * TONE_FFT)
            .map(|i| {
                TONE_AMPLITUDE * (TAU * ((TONE_BIN * i) % TONE_FFT) as f32 / TONE_FFT as f32).sin()
            })
            .collect();
        let mut right = left.clone();
        let mut transformer = TransformerModule::new(RATE);
        transformer.update_parameters(
            self.model,
            self.input_drive,
            self.input_saturation,
            self.output_drive,
            self.output_saturation,
            self.low,
            self.high,
            self.compression,
            self.hysteresis_bypass,
        );
        run(&mut left, &mut right, |buffer| transformer.process(buffer));

        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(TONE_FFT);
        let mut input = left[2 * TONE_FFT..].to_vec();
        let mut spectrum = fft.make_output_vec();
        let mut picture = TransformerPicture {
            shape: Vec::new(),
            harmonics_db: [HARMONIC_FLOOR_DB; HARMONICS - 1],
        };
        if fft.process(&mut input, &mut spectrum).is_err() {
            return picture;
        }

        let bins: [_; HARMONICS] = std::array::from_fn(|h| spectrum[TONE_BIN * (h + 1)]);
        let tone = bins[0].norm().max(1e-9);
        for (value, bin) in picture.harmonics_db.iter_mut().zip(&bins[1..]) {
            *value = (20.0 * (bin.norm() / tone).max(1e-9).log10()).max(HARMONIC_FLOOR_DB);
        }

        // The input was a sine, so its phase is -90 degrees; the rest of the tone's phase is delay.
        let delay = bins[0].arg() + TAU / 4.0;
        picture.shape = (0..=LOOP_POINTS)
            .map(|i| {
                let theta = TAU * i as f32 / LOOP_POINTS as f32;
                let output: f32 = bins
                    .iter()
                    .enumerate()
                    .map(|(h, bin)| {
                        let order = (h + 1) as f32;
                        let amplitude = 2.0 * bin.norm() / TONE_FFT as f32;
                        amplitude * (order * theta + bin.arg() - order * delay).cos()
                    })
                    .sum();
                (theta.sin(), output / TONE_AMPLITUDE)
            })
            .collect();
        picture
    }
}

// -- Haas ---------------------------------------------------------------------

const WIDTH_FFT: usize = 8192;
/// Silence run first so the smoothed delay times have arrived.
const WIDTH_SETTLE: usize = 24_000;
/// Columns of the width curve across the frequency axis.
pub const WIDTH_COLUMNS: usize = 160;
/// Test impulse: a mid signal with side 6 dB under it.
const WIDTH_MID: f32 = 0.4;
const WIDTH_SIDE: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HaasSettings {
    mid_db: f32,
    side_db: f32,
    depth: f32,
    time_ms: f32,
    mode: CombMode,
    mix: f32,
}

pub struct HaasPicture {
    /// Side level relative to mid per column of the frequency axis, dB.
    pub side_over_mid_db: Vec<f32>,
    /// The same figure for the test signal going in.
    pub input_db: f32,
}

impl HaasSettings {
    pub fn read(params: &BusChannelStripParams) -> Self {
        let p = &params.haas;
        Self {
            mid_db: p.haas_mid_gain.value(),
            side_db: p.haas_side_gain.value(),
            depth: p.haas_comb_depth.value(),
            time_ms: p.haas_comb_time.value(),
            mode: p.haas_comb_mode.value(),
            mix: p.haas_mix.value(),
        }
    }

    pub fn picture(self) -> HaasPicture {
        let mut haas = HaasModule::new(RATE);
        haas.update_parameters(
            util::db_to_gain(self.mid_db),
            util::db_to_gain(self.side_db),
            self.depth,
            self.time_ms,
            self.mode,
            self.mix,
        );
        let mut left = vec![0.0; WIDTH_SETTLE];
        let mut right = vec![0.0; WIDTH_SETTLE];
        run(&mut left, &mut right, |buffer| haas.process(buffer));

        let mut left = vec![0.0; WIDTH_FFT];
        let mut right = vec![0.0; WIDTH_FFT];
        left[0] = WIDTH_MID + WIDTH_SIDE;
        right[0] = WIDTH_MID - WIDTH_SIDE;
        run(&mut left, &mut right, |buffer| haas.process(buffer));

        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WIDTH_FFT);
        let mut left_bins = fft.make_output_vec();
        let mut right_bins = fft.make_output_vec();
        let input_db = db(WIDTH_SIDE / WIDTH_MID);
        if fft.process(&mut left, &mut left_bins).is_err()
            || fft.process(&mut right, &mut right_bins).is_err()
        {
            return HaasPicture {
                side_over_mid_db: Vec::new(),
                input_db,
            };
        }

        let last = left_bins.len() - 1;
        let bin_of = |hz: f32| ((hz * WIDTH_FFT as f32 / RATE).round() as usize).min(last);
        let side_over_mid_db = (0..WIDTH_COLUMNS)
            .map(|column| {
                let frac = |c: usize| c as f32 / WIDTH_COLUMNS as f32;
                let from = bin_of(spectral::x_frac_to_freq(frac(column), RATE));
                let to = bin_of(spectral::x_frac_to_freq(frac(column + 1), RATE)).max(from);
                let (mut mid, mut side) = (0.0_f32, 0.0_f32);
                for bin in from..=to {
                    mid += (left_bins[bin] + right_bins[bin]).norm_sqr();
                    side += (left_bins[bin] - right_bins[bin]).norm_sqr();
                }
                10.0 * (side.max(1e-12) / mid.max(1e-12)).log10()
            })
            .collect();
        HaasPicture {
            side_over_mid_db,
            input_db,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vca(threshold: f32, ratio: f32) -> CompressorSettings {
        CompressorSettings::Vca {
            threshold,
            ratio,
            attack: 1.0,
            release: 200.0,
            sidechain_hp: 20.0,
            mix: 1.0,
        }
    }

    #[test]
    fn the_compressor_curve_bends_above_the_threshold() {
        let curve = vca(-24.0, 4.0).curve();
        let gain = |i: usize| curve[i].1 - curve[i].0;
        let quiet = gain(0);
        let loud = gain(curve.len() - 1);
        assert!(quiet.abs() < 1.0, "unity below threshold, got {quiet}");
        assert!(loud < quiet - 10.0, "reduced above threshold, got {loud}");
    }

    #[test]
    fn every_compressor_model_gives_a_finite_curve() {
        let params = BusChannelStripParams::default();
        let settings = [
            CompressorSettings::read(&params),
            vca(-18.0, 2.0),
            CompressorSettings::Optical {
                threshold: -18.0,
                speed: 0.5,
                character: 0.5,
                sidechain_hp: 20.0,
                mix: 1.0,
            },
            CompressorSettings::Fet {
                input: 12.0,
                output: -6.0,
                attack: 0.2,
                release: 250.0,
                ratio: FetRatio::All,
                auto_release: false,
                sidechain_hp: 20.0,
                mix: 1.0,
            },
        ];
        for setting in settings {
            let curve = setting.curve();
            assert!(
                curve.iter().all(|(_, out)| out.is_finite() && *out > -90.0),
                "{setting:?} {curve:?}"
            );
        }
    }

    #[test]
    fn the_clip_curve_flattens_at_the_threshold() {
        let mut settings = PunchSettings::read(&BusChannelStripParams::default());
        settings.threshold = -6.0;
        settings.softness = 0.0;
        settings.mode = ClipMode::Hard;
        settings.input = 0.0;
        settings.output = 0.0;
        settings.mix = 1.0;
        let picture = settings.picture();
        let (first_in, first_out) = picture.clip[0];
        assert!((first_in - first_out).abs() < 0.01);
        assert!((picture.clip.last().unwrap().1 + 6.0).abs() < 0.01);
        let peak = |envelope: &[f32]| envelope.iter().fold(0.0_f32, |p, x| p.max(*x));
        assert!(peak(&picture.after) < peak(&picture.before));
    }

    #[test]
    fn driving_the_transformer_adds_harmonics() {
        let mut settings = TransformerSettings::read(&BusChannelStripParams::default());
        settings.input_saturation = 0.0;
        settings.output_saturation = 0.0;
        settings.input_drive = 0.0;
        settings.output_drive = 0.0;
        let clean = settings.picture();
        settings.input_saturation = 1.0;
        settings.output_saturation = 1.0;
        settings.input_drive = 1.0;
        settings.output_drive = 1.0;
        let driven = settings.picture();
        let loudest = |p: &TransformerPicture| {
            p.harmonics_db
                .iter()
                .copied()
                .fold(HARMONIC_FLOOR_DB, f32::max)
        };
        assert!(
            loudest(&driven) > loudest(&clean) + 6.0,
            "{} vs {}",
            loudest(&driven),
            loudest(&clean)
        );
        // The shape starts and ends together and rises with the input.
        let shape = &driven.shape;
        assert!(shape[shape.len() / 4].1 > 0.0 && shape[3 * shape.len() / 4].1 < 0.0);
    }

    #[test]
    fn haas_side_gain_moves_the_width_curve() {
        let mut settings = HaasSettings::read(&BusChannelStripParams::default());
        settings.mid_db = 0.0;
        settings.side_db = 0.0;
        settings.depth = 0.0;
        settings.mix = 1.0;
        let flat = settings.picture();
        let middle = |p: &HaasPicture| p.side_over_mid_db[WIDTH_COLUMNS / 2];
        assert!(
            (middle(&flat) - flat.input_db).abs() < 0.5,
            "{}",
            middle(&flat)
        );
        settings.side_db = 6.0;
        let wide = settings.picture();
        assert!((middle(&wide) - middle(&flat) - 6.0).abs() < 0.5);
    }
}
