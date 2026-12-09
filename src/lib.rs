// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
use nice_plug::plugin::PluginState;
use nice_plug::prelude::*;
use std::sync::Arc;
mod aligned_bypass;
#[cfg(feature = "gui")]
mod analyzer;
#[cfg(test)]
mod biquad_sanity_test;
mod detune;
#[cfg(feature = "diagnostics")]
mod diagnostics;
#[cfg(feature = "gui")]
mod eq_curve;
mod hysteresis;
#[cfg(feature = "gui")]
mod level_meter;
#[cfg(any(feature = "gui", test))]
mod metering;
#[cfg(feature = "gui")]
mod module_graph;
mod oversampler;
mod params;
#[cfg(feature = "gui")]
mod preview;
#[cfg(feature = "gui")]
mod settings_graph;
// CPU timing harness; every test in it is #[ignore]d (see the file header).
#[cfg(test)]
mod perf_baseline;
#[cfg(test)]
mod plugin_integration_tests;
// Characterises the on/off latency step of the inline saturation oversamplers (ignored; prints).
#[cfg(all(
    test,
    feature = "transformer",
    feature = "pultec",
    feature = "buttercomp2",
    feature = "sheen"
))]
mod saturation_onoff_tests;
#[cfg(any(
    feature = "transformer",
    feature = "pultec",
    feature = "buttercomp2",
    feature = "sheen"
))]
mod saturation_xfade;
// Only consumed from `editor.rs` (gui-gated); kept testable in non-gui
// builds too so `cargo test` always exercises preset save/load and the
// factory preset library.
#[cfg(any(feature = "gui", test))]
mod presets;
mod shaping;
mod spectral;
mod svf;
// Only consumed from `components.rs` (gui-gated); kept testable in non-gui
// builds too so `cargo test` always exercises the tooltip-coverage checks.
#[cfg(any(feature = "gui", test))]
mod tooltips;
// Only consumed from `editor.rs` (gui-gated); kept testable in non-gui
// builds too so `cargo test` always exercises the zoom/window-size math.
#[cfg(any(feature = "gui", test))]
mod window_sizing;

use aligned_bypass::{AlignedBypass, Crossfade, DelayHistory};

#[cfg(feature = "api5500")]
mod api5500;
#[cfg(feature = "api5500")]
use api5500::Api5500;

#[cfg(feature = "buttercomp2")]
mod buttercomp2;
#[cfg(feature = "buttercomp2")]
use buttercomp2::{ButterComp2, ButterComp2Model, FetCompressor, OpticalCompressor, VcaCompressor};

#[cfg(feature = "pultec")]
mod pultec;
#[cfg(feature = "pultec")]
use pultec::PultecEQ;

#[cfg(feature = "dynamic_eq")]
mod dynamic_eq;
#[cfg(feature = "dynamic_eq")]
use dynamic_eq::{DynamicBandParams, DynamicEQ, DynamicMode};

#[cfg(feature = "transformer")]
mod transformer;
#[cfg(feature = "transformer")]
use transformer::TransformerModule;

#[cfg(feature = "punch")]
mod punch;
#[cfg(feature = "punch")]
use punch::PunchModule;

#[cfg(feature = "haas")]
mod haas;
#[cfg(feature = "haas")]
use haas::HaasModule;

#[cfg(feature = "sheen")]
mod sheen;
#[cfg(feature = "sheen")]
use sheen::SheenModule;

#[cfg(feature = "gui")]
mod choice_buttons;
#[cfg(feature = "gui")]
mod components;
#[cfg(feature = "gui")]
mod editor;
#[cfg(feature = "gui")]
mod fader;
#[cfg(feature = "gui")]
mod host_resize;
#[cfg(feature = "gui")]
mod icons;
#[cfg(feature = "gui")]
mod knob;
#[cfg(feature = "gui")]
mod pan_row;
#[cfg(feature = "gui")]
mod resize_grip;
#[cfg(feature = "gui")]
mod styles;
#[cfg(feature = "gui")]
mod ui_assets;
#[cfg(feature = "gui")]
mod value_entry;

/// Value of a smoothed parameter that is read once per block. Advances the smoother by the whole
/// block: `next()` moves a single sample, so calling it per block stretched a 5 ms ramp over about
/// 240 blocks. Values that would click when they step (gains, depth, mix) are also ramped across
/// the block inside their module (`shaping::BlockRamp`).
#[cfg(any(feature = "buttercomp2", feature = "haas"))]
#[inline]
fn block_smoothed(param: &FloatParam, samples: usize) -> f32 {
    param.smoothed.next_step(samples.max(1) as u32)
}

/// Smoothers only advance while their module is fed. After a block the module sat out, jump to
/// the current values so it does not come back gliding from old ones.
#[cfg(any(feature = "buttercomp2", feature = "haas"))]
fn resume_smoothers(running: bool, params: &[&FloatParam]) {
    if !running {
        for param in params {
            param.smoothed.reset(param.value());
        }
    }
}

/// Compute RMS across all channels from a slice-of-slices buffer view.
/// Allocation-free; safe to call on the audio thread.
fn rms_linear(channels: &[&mut [f32]]) -> f32 {
    let mut sum_sq = 0.0_f32;
    let mut n = 0_u32;
    for ch in channels.iter() {
        for &s in ch.iter() {
            sum_sq += s * s;
            n += 1;
        }
    }
    if n == 0 {
        0.0
    } else {
        (sum_sq / n as f32).sqrt()
    }
}

/// Smoothing coefficient for auto-gain: ~5-second time constant at 86 buffers/sec.
const AUTO_GAIN_SMOOTH: f32 = 0.9975;
/// Maximum auto-gain correction: ±18 dB in linear.
const AUTO_GAIN_MAX: f32 = 8.0; // +18.06 dB
const AUTO_GAIN_MIN: f32 = 0.125; // −18.06 dB

/// Module identifiers for reordering.
///
/// `Empty` is the sentinel for an unoccupied slot — the audio dispatcher
/// treats it as pass-through and the GUI renders it as an "add module"
/// picker. It is intentionally the LAST variant so existing sessions
/// (saved before Empty existed) still decode their non-Empty values
/// against the same enum indices 0..6.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Enum, Default)]
pub enum ModuleType {
    #[default]
    #[name = "API5500 EQ"]
    Api5500EQ,
    #[name = "ButterComp2"]
    ButterComp2,
    #[name = "Pultec EQ"]
    PultecEQ,
    #[name = "Dynamic EQ"]
    DynamicEQ,
    #[name = "Transformer"]
    Transformer,
    #[name = "Haas"]
    Haas,
    #[name = "Punch"]
    Punch,
    #[name = "Empty"]
    Empty,
}

// This is a shortened version of the gain example with most comments removed, check out
// https://github.com/robbert-vdh/nih-plug/blob/master/plugins/examples/gain/src/lib.rs to get
// started

struct BusChannelStrip {
    params: Arc<BusChannelStripParams>,
    /// API 5500–style input EQ module
    #[cfg(feature = "api5500")]
    eq_api5500: Api5500,
    /// ButterComp2 compressor module
    #[cfg(feature = "buttercomp2")]
    compressor: ButterComp2,
    /// 1176-style FET compressor — pure Rust, no FFI
    #[cfg(feature = "buttercomp2")]
    fet_compressor: FetCompressor,
    /// VCA bus compressor — SSL G-Bus style, pure Rust, no FFI
    #[cfg(feature = "buttercomp2")]
    vca_compressor: VcaCompressor,
    /// Optical compressor — LA-2A style, pure Rust, no FFI
    #[cfg(feature = "buttercomp2")]
    optical_compressor: OpticalCompressor,
    /// Pultec-style EQ module
    #[cfg(feature = "pultec")]
    pultec: PultecEQ,
    /// Latency (samples) most recently reported to the host: the saturation
    /// stages' constant share, plus Pultec's linear-phase FIR and an engaged
    /// Punch's oversampler alignment.
    /// `set_latency_samples` is only called when this changes, since a report
    /// can trigger a host-side graph rebuild.
    reported_latency: u32,
    /// The saturation stages' share of that figure, fixed for a sample rate:
    /// each one delays whether it is processing or not (ADR-0020).
    saturation_latency: u32,
    /// Dynamic EQ module
    #[cfg(feature = "dynamic_eq")]
    dynamic_eq: DynamicEQ,
    /// Transformer coloration module
    #[cfg(feature = "transformer")]
    transformer: TransformerModule,
    /// Punch module (Clipper + Transient Shaper)
    #[cfg(feature = "punch")]
    punch: PunchModule,
    /// Haas psychoacoustic stereo widener
    #[cfg(feature = "haas")]
    haas: HaasModule,
    /// Sheen — pinned master-end "polish coat". Always last in the chain
    /// (post-Punch, pre-master-gain). Not user-reorderable; not in
    /// `module_order_*`. Default-on at factory tonality (see ADR-0006).
    #[cfg(feature = "sheen")]
    sheen: SheenModule,

    /// Buffers for module reordering
    temp_buffer_1: Vec<Vec<f32>>,
    temp_buffer_2: Vec<Vec<f32>>,

    /// Spectrum data shared lock-free with the GUI thread.
    spectrum_data: Arc<spectral::SpectrumData>,
    /// audio → GUI: live sample rate, so the DynEQ spectrum canvas's
    /// crossover-line overlay can map Hz to pixels correctly instead of
    /// assuming a fixed 44.1 kHz (the overlay's own frequency-to-x math lives
    /// in editor.rs's SpectrumCanvas::draw).
    spectrum_sample_rate: Arc<spectral::LevelMeterData>,

    /// Pre-allocated FFT ring buffer — no audio-thread allocation.
    #[cfg(feature = "dynamic_eq")]
    fft_ring: Vec<f32>,
    #[cfg(feature = "dynamic_eq")]
    fft_ring_pos: usize,
    #[cfg(feature = "dynamic_eq")]
    fft_engine: Option<Arc<dyn realfft::RealToComplex<f32>>>,
    #[cfg(feature = "dynamic_eq")]
    fft_input: Vec<f32>,
    #[cfg(feature = "dynamic_eq")]
    fft_output: Vec<realfft::num_complex::Complex<f32>>,
    #[cfg(feature = "dynamic_eq")]
    fft_scratch: Vec<realfft::num_complex::Complex<f32>>,
    #[cfg(feature = "dynamic_eq")]
    fft_window: Vec<f32>,
    #[cfg(feature = "dynamic_eq")]
    fft_magnitude_smooth: Vec<f32>,

    // ── Sidechain masking analysis (ANALYZE SC, learned over LEARN_SECONDS) ───
    /// Circular ring buffer for the sidechain mono mix-down.
    #[cfg(feature = "dynamic_eq")]
    sc_ring: Vec<f32>,
    /// Write position shared by `sc_ring` and `learn_main_ring`.
    #[cfg(feature = "dynamic_eq")]
    sc_ring_pos: usize,
    /// Windowed sidechain snapshot for FFT (pre-allocated in initialize()).
    #[cfg(feature = "dynamic_eq")]
    sc_fft_input: Vec<f32>,
    /// Sidechain FFT output (pre-allocated, same size as fft_output).
    #[cfg(feature = "dynamic_eq")]
    sc_fft_output: Vec<realfft::num_complex::Complex<f32>>,
    /// Pre-DynEQ main mono mix-down, so learned thresholds don't read the band's own compression.
    #[cfg(feature = "dynamic_eq")]
    learn_main_ring: Vec<f32>,
    #[cfg(feature = "dynamic_eq")]
    learn_main_input: Vec<f32>,
    #[cfg(feature = "dynamic_eq")]
    learn_main_output: Vec<realfft::num_complex::Complex<f32>>,
    #[cfg(feature = "dynamic_eq")]
    learner: spectral::MaskingLearner,
    /// GUI → audio: GUI sets true to request an analysis on the next FFT frame.
    analysis_requested: Arc<std::sync::atomic::AtomicBool>,
    /// audio → GUI: results of the last masking analysis.
    analysis_result: Arc<spectral::AnalysisResult>,
    /// audio → GUI: signal before and after the module whose graph is on screen.
    #[cfg(feature = "gui")]
    taps: Arc<metering::Taps>,
    /// audio → GUI: levels, reduction and stereo correlation.
    #[cfg(feature = "gui")]
    meters: Arc<metering::Meters>,
    /// Integrators behind `meters`.
    #[cfg(feature = "gui")]
    meter_states: MeterStates,
    /// audio → GUI: per-band gain reduction for the DynEQ spectrum display.
    gr_data: Arc<spectral::GainReductionData>,
    /// audio → GUI: Punch's true-peak (ITU-R BS.1770-4) meter reading.
    true_peak_data: Arc<spectral::TruePeakData>,

    /// audio → GUI: ButterComp2 gain reduction, dB (issue #22 inline metering).
    buttercomp2_gr_data: Arc<spectral::LevelMeterData>,
    /// audio → GUI: Transformer saturation level (issue #22 inline metering).
    transformer_sat_data: Arc<spectral::LevelMeterData>,
    /// audio → GUI: Punch saturation level (issue #22 inline metering).
    punch_sat_data: Arc<spectral::LevelMeterData>,
    /// audio → GUI: Sheen WARMTH saturation level (issue #22 inline metering).
    sheen_sat_data: Arc<spectral::LevelMeterData>,

    /// Smoothed auto-gain correction factor (linear, 1.0 = unity).
    /// Updated per buffer; reset to 1.0 when auto-gain is disabled.
    auto_gain_correction: f32,
    /// The gain Auto Gain applies, ramped per block: the correction above with the input
    /// trim undone.
    auto_gain_ramp: shaping::BlockRamp,
    /// The gain ahead of and behind each module and Sheen, by module code.
    trim_ramps: [TrimRamps; params::TRIMMED],
    /// How long a trim takes to reach a new setting.
    trim_ramp_samples: u32,
    /// Samples of global-bypass audio still inside the latency-compensating delays. They
    /// were never processed, so Auto Gain does not measure them.
    bypass_tail: usize,
    /// Latency of one saturation pass at the current sample rate (ADR-0020).
    pass_latency: u32,
    /// Stands in for the whole plugin during global bypass.
    global_aligned: AlignedBypass,
    /// Stands in for each module that has a constant latency, by module code.
    slot_aligned: [AlignedBypass; params::TRIMMED],
    /// The trimmed input, so that Auto Gain can compare it with the output it made.
    auto_gain_input: DelayHistory,
    /// Between the FET compressor (second side) and the other models (first).
    comp_swap: Crossfade,
    /// The model on the other side of `comp_swap`: the last one chosen that is not the FET.
    #[cfg(feature = "buttercomp2")]
    comp_other_model: ButterComp2Model,
    /// The other models' share of the FET's saturation delay, so that both sides line up.
    comp_delay: DelayHistory,
    /// How long a compressor model runs unheard before it fades in.
    comp_swap_settle: usize,
}

/// A compressor swapped in has this long to catch up with the level before it is heard.
const COMP_SWAP_SETTLE_SECONDS: f32 = 0.05;

/// **Audio thread only.** What the meters carry between blocks.
#[cfg(feature = "gui")]
#[derive(Default)]
struct MeterStates {
    input: metering::MeterState,
    output: metering::MeterState,
    correlation: metering::CorrelationState,
}

/// What the open editor wants to be fed in this block.
#[cfg(feature = "gui")]
#[derive(Clone, Copy)]
struct Watch {
    /// Module code whose graph is on screen, or `TAP_NONE`.
    tapped: usize,
    /// The saved meter switches; `None` while no meter is on screen.
    meters: Option<u32>,
    rms_coefficient: f32,
}

#[cfg(feature = "gui")]
impl Watch {
    fn meters_of(self, code: usize) -> bool {
        self.meters
            .is_some_and(|switches| metering::meters_shown(switches, code))
    }
}

/// Inline saturation passes in this build: Pultec's tube stage, the Transformer's input and
/// output, the FET compressor and Sheen WARMTH.
const SATURATION_PASSES: u32 = cfg!(feature = "pultec") as u32
    + 2 * cfg!(feature = "transformer") as u32
    + cfg!(feature = "buttercomp2") as u32
    + cfg!(feature = "sheen") as u32;

fn saturation_latency(sample_rate: f32) -> u32 {
    SATURATION_PASSES * oversampler::saturation_pass_latency(sample_rate)
}

// `BusChannelStripParams` now lives in `params/` (one file per DSP module,
// wired together with bare `#[nested]` fields — issue #21). Re-exported here
// so `impl Plugin for BusChannelStrip` and friends need no changes.
pub use params::BusChannelStripParams;

impl Default for BusChannelStrip {
    fn default() -> Self {
        Self {
            params: Arc::new(BusChannelStripParams::default()),
            #[cfg(feature = "api5500")]
            eq_api5500: Api5500::new(44100.0), // default sample rate; will be overwritten in initialize()
            #[cfg(feature = "buttercomp2")]
            compressor: ButterComp2::new(44100.0), // default sample rate; will be overwritten in initialize()
            #[cfg(feature = "buttercomp2")]
            fet_compressor: FetCompressor::new(44100.0), // default sample rate; will be overwritten in initialize()
            #[cfg(feature = "buttercomp2")]
            vca_compressor: VcaCompressor::new(44100.0), // default sample rate; will be overwritten in initialize()
            #[cfg(feature = "buttercomp2")]
            optical_compressor: OpticalCompressor::new(44100.0), // default sample rate; will be overwritten in initialize()
            #[cfg(feature = "pultec")]
            pultec: PultecEQ::new(44100.0), // default sample rate; will be overwritten in initialize()
            reported_latency: 0,
            saturation_latency: saturation_latency(44100.0), // overwritten in initialize()
            #[cfg(feature = "dynamic_eq")]
            dynamic_eq: DynamicEQ::new(44100.0), // default sample rate; will be overwritten in initialize()
            #[cfg(feature = "transformer")]
            transformer: TransformerModule::new(44100.0), // default sample rate; will be overwritten in initialize()
            #[cfg(feature = "punch")]
            punch: PunchModule::new(44100.0), // default sample rate; will be overwritten in initialize()
            #[cfg(feature = "haas")]
            haas: HaasModule::new(44100.0), // default sample rate; will be overwritten in initialize()
            #[cfg(feature = "sheen")]
            sheen: SheenModule::new(44100.0), // default sample rate; will be overwritten in initialize()
            temp_buffer_1: Vec::new(),
            temp_buffer_2: Vec::new(),
            spectrum_data: Arc::new(spectral::SpectrumData::new()),
            spectrum_sample_rate: Arc::new(spectral::LevelMeterData::new()),
            #[cfg(feature = "gui")]
            taps: Arc::new(metering::Taps::new()),
            #[cfg(feature = "gui")]
            meters: Arc::new(metering::Meters::new()),
            #[cfg(feature = "gui")]
            meter_states: MeterStates::default(),
            #[cfg(feature = "dynamic_eq")]
            fft_ring: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            fft_ring_pos: 0,
            #[cfg(feature = "dynamic_eq")]
            fft_engine: None,
            #[cfg(feature = "dynamic_eq")]
            fft_input: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            fft_output: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            fft_scratch: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            fft_window: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            fft_magnitude_smooth: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            sc_ring: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            sc_ring_pos: 0,
            #[cfg(feature = "dynamic_eq")]
            sc_fft_input: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            sc_fft_output: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            learn_main_ring: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            learn_main_input: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            learn_main_output: Vec::new(),
            #[cfg(feature = "dynamic_eq")]
            learner: spectral::MaskingLearner::default(),
            analysis_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            analysis_result: Arc::new(spectral::AnalysisResult::new()),
            gr_data: Arc::new(spectral::GainReductionData::new()),
            true_peak_data: Arc::new(spectral::TruePeakData::new()),
            buttercomp2_gr_data: Arc::new(spectral::LevelMeterData::new()),
            transformer_sat_data: Arc::new(spectral::LevelMeterData::new()),
            punch_sat_data: Arc::new(spectral::LevelMeterData::new()),
            sheen_sat_data: Arc::new(spectral::LevelMeterData::new()),
            auto_gain_correction: 1.0,
            auto_gain_ramp: shaping::BlockRamp::default(),
            trim_ramps: Default::default(),
            trim_ramp_samples: 0,
            bypass_tail: 0,
            pass_latency: 0,
            global_aligned: AlignedBypass::default(),
            slot_aligned: Default::default(),
            auto_gain_input: DelayHistory::default(),
            comp_swap: Crossfade::default(),
            #[cfg(feature = "buttercomp2")]
            comp_other_model: ButterComp2Model::Classic,
            comp_delay: DelayHistory::default(),
            comp_swap_settle: 0,
        }
    }
}

/// Compact 0..7 index for ModuleType — used for duplicate-detection when
/// dispatching modules in user-chosen order. Keep in lock-step with the
/// enum definition; any reorder there requires updating this match.
/// Empty is included so the dedup `seen` array in process() has a stable
/// slot for it; duplicate Empties are harmless (no-op dispatch) but the
/// dedup loop still needs a valid index.
fn module_type_index(mt: ModuleType) -> usize {
    match mt {
        ModuleType::Api5500EQ => 0,
        ModuleType::ButterComp2 => 1,
        ModuleType::PultecEQ => 2,
        ModuleType::DynamicEQ => 3,
        ModuleType::Transformer => 4,
        ModuleType::Punch => 5,
        ModuleType::Haas => 6,
        ModuleType::Empty => 7,
    }
}

/// How long a trim takes to glide to a new setting.
const TRIM_RAMP_SECONDS: f32 = 0.02;

/// The gain ahead of and behind one module.
#[derive(Clone, Copy, Default)]
struct TrimRamps {
    input: shaping::GainRamp,
    output: shaping::GainRamp,
}

impl TrimRamps {
    fn reset(&mut self) {
        self.input.reset();
        self.output.reset();
    }
}

impl BusChannelStrip {
    /// Point module `code`'s trims at this block's settings.
    fn retarget_trims(&mut self, code: usize) {
        let (input, output) = self.params.trim(code).targets_db(self.module_off(code));
        let ramps = &mut self.trim_ramps[code];
        ramps.input.retarget(input, self.trim_ramp_samples);
        ramps.output.retarget(output, self.trim_ramp_samples);
    }

    /// Forget every trim's position: the next block takes the settings at once.
    fn reset_trims(&mut self) {
        self.trim_ramps.iter_mut().for_each(TrimRamps::reset);
    }

    // ── Per-module processing helpers ────────────────────────────────────────
    // Each helper is idempotent-safe to call zero or one times per buffer:
    //   • update_parameters() advances smoothers/coefficients even when bypassed
    //   • the bypass gate skips the actual DSP work
    // The module_order dispatch loop in process() calls each helper at most
    // once per buffer (duplicates are deduplicated).

    #[cfg(feature = "api5500")]
    fn process_module_api5500(&mut self, buffer: &mut Buffer) {
        self.eq_api5500.update_parameters(
            self.params.api5500.lf_freq.value(),
            self.params.api5500.lf_gain.value(),
            self.params.api5500.lmf_freq.value(),
            self.params.api5500.lmf_gain.value(),
            self.params.api5500.lmf_q.value(),
            self.params.api5500.mf_freq.value(),
            self.params.api5500.mf_gain.value(),
            self.params.api5500.mf_q.value(),
            self.params.api5500.hmf_freq.value(),
            self.params.api5500.hmf_gain.value(),
            self.params.api5500.hmf_q.value(),
            self.params.api5500.hf_freq.value(),
            self.params.api5500.hf_gain.value(),
        );
        if !self.params.api5500.eq_bypass.value() {
            self.eq_api5500.process(buffer);
        }
    }

    #[cfg(feature = "buttercomp2")]
    fn process_module_buttercomp(&mut self, buffer: &mut Buffer) {
        use std::sync::atomic::Ordering;
        if self.module_off(module_type_index(ModuleType::ButterComp2)) {
            self.buttercomp2_gr_data
                .value
                .store(0.0_f32.to_bits(), Ordering::Relaxed);
            self.fet_compressor.process_bypassed(buffer);
            self.comp_swap.reset();
            return;
        }
        let model = self.params.buttercomp2.comp_model.value();
        let fet = model == ButterComp2Model::Fet;
        if !fet {
            self.comp_other_model = model;
        }
        self.comp_swap
            .aim(fet, self.pass_latency as usize + self.comp_swap_settle);
        let swapping = self.comp_swap.first_runs() && self.comp_swap.second_runs();
        let gr_db = if swapping {
            self.run_compressor_swap(buffer, fet)
        } else if fet {
            self.run_compressor(ButterComp2Model::Fet, buffer)
        } else {
            self.run_other_compressor(buffer)
        };
        self.buttercomp2_gr_data
            .value
            .store(gr_db.to_bits(), Ordering::Relaxed);
    }

    /// Run the FET and the other model on the same input and crossfade between them. Returns the
    /// gain reduction of the one being switched to.
    #[cfg(feature = "buttercomp2")]
    fn run_compressor_swap(&mut self, buffer: &mut Buffer, to_fet: bool) -> f32 {
        let samples = buffer.samples();
        if self.temp_buffer_1.iter().any(|spare| spare.len() < samples) {
            // A block longer than the host promised: take the new model without a fade.
            self.comp_swap.settle(to_fet);
            return if to_fet {
                self.run_compressor(ButterComp2Model::Fet, buffer)
            } else {
                self.run_other_compressor(buffer)
            };
        }
        for (input, channel) in self.temp_buffer_1.iter_mut().zip(buffer.as_slice()) {
            input[..samples].copy_from_slice(channel);
        }
        let other_gr = self.run_other_compressor(buffer);
        let spares = self.temp_buffer_1.iter().zip(&mut self.temp_buffer_2);
        for ((input, other), channel) in spares.zip(buffer.as_slice()) {
            other[..samples].copy_from_slice(channel);
            channel.copy_from_slice(&input[..samples]);
        }
        let fet_gr = self.run_compressor(ButterComp2Model::Fet, buffer);
        let channels = buffer.as_slice();
        for i in 0..samples {
            let fet_share = self.comp_swap.advance();
            for (channel, other) in channels.iter_mut().zip(&self.temp_buffer_2) {
                channel[i] = other[i] + (channel[i] - other[i]) * fet_share;
            }
        }
        if to_fet {
            fet_gr
        } else {
            other_gr
        }
    }

    /// The model that is not the FET, delayed to line up with it.
    #[cfg(feature = "buttercomp2")]
    fn run_other_compressor(&mut self, buffer: &mut Buffer) -> f32 {
        let gr_db = self.run_compressor(self.comp_other_model, buffer);
        let delay = self.pass_latency as usize;
        self.comp_delay.push(buffer.as_slice());
        for (c, channel) in buffer.as_slice().iter_mut().enumerate().take(2) {
            for (i, sample) in channel.iter_mut().enumerate() {
                *sample = self.comp_delay.get(c, i, delay);
            }
        }
        gr_db
    }

    /// Run one compressor model with its current settings and return its gain reduction.
    #[cfg(feature = "buttercomp2")]
    fn run_compressor(&mut self, model: ButterComp2Model, buffer: &mut Buffer) -> f32 {
        let samples = buffer.samples();
        match model {
            ButterComp2Model::Classic => {
                self.compressor.update_parameters(
                    self.params.buttercomp2.comp_compress.value(),
                    self.params.buttercomp2.comp_output.value(),
                    self.params.buttercomp2.comp_dry_wet.value(),
                );
                self.compressor
                    .set_sc_hp(self.params.buttercomp2.comp_sc_hp_freq.value());
                self.compressor.process(buffer);
                self.compressor.get_gain_reduction_db()
            }
            ButterComp2Model::Vca => {
                let p = &self.params.buttercomp2;
                resume_smoothers(
                    self.vca_compressor.is_running(),
                    &[&p.vca_thresh, &p.vca_ratio, &p.vca_atk, &p.vca_rel],
                );
                self.vca_compressor.update_parameters(
                    block_smoothed(&self.params.buttercomp2.vca_thresh, samples),
                    block_smoothed(&self.params.buttercomp2.vca_ratio, samples),
                    block_smoothed(&self.params.buttercomp2.vca_atk, samples),
                    block_smoothed(&self.params.buttercomp2.vca_rel, samples),
                    self.params.buttercomp2.comp_sc_hp_freq.value(),
                );
                self.vca_compressor
                    .set_mix(self.params.buttercomp2.comp_dry_wet.value());
                self.vca_compressor.process(buffer);
                self.vca_compressor.get_gain_reduction_db()
            }
            ButterComp2Model::Optical => {
                let thresh = block_smoothed(&self.params.buttercomp2.opt_thresh, samples);
                let speed = block_smoothed(&self.params.buttercomp2.opt_speed, samples);
                let char_v = block_smoothed(&self.params.buttercomp2.opt_char, samples);
                self.optical_compressor
                    .update_parameters(thresh, speed, char_v);
                self.optical_compressor
                    .set_sc_hp(self.params.buttercomp2.comp_sc_hp_freq.value());
                self.optical_compressor
                    .set_mix(self.params.buttercomp2.comp_dry_wet.value());
                self.optical_compressor.process(buffer, thresh);
                self.optical_compressor.get_gain_reduction_db()
            }
            ButterComp2Model::Fet => {
                let p = &self.params.buttercomp2;
                resume_smoothers(
                    self.fet_compressor.is_running(),
                    &[
                        &p.fet_input_db,
                        &p.fet_output_db,
                        &p.fet_attack_ms,
                        &p.fet_release_ms,
                    ],
                );
                self.fet_compressor.update_parameters(
                    block_smoothed(&self.params.buttercomp2.fet_input_db, samples),
                    block_smoothed(&self.params.buttercomp2.fet_output_db, samples),
                    block_smoothed(&self.params.buttercomp2.fet_attack_ms, samples),
                    block_smoothed(&self.params.buttercomp2.fet_release_ms, samples),
                    self.params.buttercomp2.fet_ratio.value(),
                    self.params.buttercomp2.fet_auto_release.value(),
                    self.params.buttercomp2.comp_sc_hp_freq.value(),
                );
                self.fet_compressor
                    .set_mix(self.params.buttercomp2.comp_dry_wet.value());
                self.fet_compressor.process(buffer);
                self.fet_compressor.get_gain_reduction_db()
            }
        }
    }

    #[cfg(feature = "pultec")]
    fn process_module_pultec(&mut self, buffer: &mut Buffer) {
        self.pultec.update_parameters(
            self.params.pultec.pultec_lf_boost_freq.value(),
            self.params.pultec.pultec_lf_boost_gain.value(),
            self.params.pultec.pultec_lf_boost_bandwidth.value(),
            self.params.pultec.pultec_lf_cut_freq.value(),
            self.params.pultec.pultec_lf_cut_gain.value(),
            self.params.pultec.pultec_lf_cut_bandwidth.value(),
            self.params.pultec.pultec_hf_boost_freq.value(),
            self.params.pultec.pultec_hf_boost_gain.value(),
            self.params.pultec.pultec_hf_boost_bandwidth.value(),
            self.params.pultec.pultec_hf_cut_freq.value(),
            self.params.pultec.pultec_hf_cut_gain.value(),
            self.params.pultec.pultec_tube_drive.value(),
        );
        if !self.module_off(module_type_index(ModuleType::PultecEQ)) {
            self.pultec.process(buffer);
        } else {
            // Bypass still delays by the tube stage's latency, plus 512 samples in
            // linear-phase mode, so that the reported latency stays true (ADR-0020).
            self.pultec.process_bypassed(buffer);
        }
    }

    /// Close out one processed block for the four saturation stages' delayed-dry rings
    /// (Transformer, Pultec tube, ButterComp2 FET All-Buttons, Sheen WARMTH).
    ///
    /// Called from every exit of `process()`. A module that is bypassed, absent from
    /// `module_order_*` or under global bypass still feeds its rings through
    /// `process_bypassed`, so they are current when it returns (ADR-0020). The FET on another
    /// compressor model does not: `comp_delay` stands in for its delay, and its rings refill
    /// while it runs unheard before a swap. A path that was not fed at all is marked stale
    /// here, so it never replays old audio on return.
    ///
    /// The same call lets the parameter ramps of the compressors and Haas see which of them sat
    /// the block out.
    fn end_module_block(&mut self, samples: usize) {
        // A zero-length block feeds nothing from any module; it is not a skip.
        if samples == 0 {
            return;
        }
        #[cfg(feature = "transformer")]
        self.transformer.end_block();
        #[cfg(feature = "pultec")]
        self.pultec.end_block();
        #[cfg(feature = "buttercomp2")]
        self.compressor.end_block();
        #[cfg(feature = "buttercomp2")]
        self.fet_compressor.end_block();
        #[cfg(feature = "buttercomp2")]
        self.vca_compressor.end_block();
        #[cfg(feature = "buttercomp2")]
        self.optical_compressor.end_block();
        #[cfg(feature = "haas")]
        self.haas.end_block();
        #[cfg(feature = "sheen")]
        self.sheen.end_block();
        self.auto_gain_ramp.end_block();
    }

    /// What the editor is showing, read once per block. Nothing while it is closed.
    #[cfg(feature = "gui")]
    fn watch(&self) -> Watch {
        let open = self.params.editor_state.is_open();
        let switches = self.params.aids.load(std::sync::atomic::Ordering::Relaxed);
        let sample_rate = spectral::display_sample_rate(f32::from_bits(
            self.spectrum_sample_rate
                .value
                .load(std::sync::atomic::Ordering::Relaxed),
        ));
        Watch {
            tapped: if open {
                usize::from(self.taps.selected())
            } else {
                usize::from(metering::TAP_NONE)
            },
            meters: (open && !metering::ears_only(switches)).then_some(switches),
            rms_coefficient: metering::rms_coefficient(sample_rate),
        }
    }

    /// Feeds the IN or OUT meter.
    #[cfg(feature = "gui")]
    fn meter_end(&mut self, watch: Watch, output: bool, buffer: &Buffer) {
        if watch.meters.is_none() {
            return;
        }
        let (data, state) = if output {
            (&self.meters.output, &mut self.meter_states.output)
        } else {
            (&self.meters.input, &mut self.meter_states.input)
        };
        data.publish(state, buffer.as_slice_immutable(), watch.rms_coefficient);
    }

    /// Taps and meters the signal about to enter module `code`.
    /// No module runs under global bypass, so the graphs and the correlation reading are given
    /// silence rather than left showing the last audio.
    #[cfg(feature = "gui")]
    fn watch_bypassed(&mut self, watch: Watch, samples: usize) {
        if watch.tapped != usize::from(metering::TAP_NONE) {
            self.taps.pre.push_silence(samples);
            self.taps.post.push_silence(samples);
        }
        self.meter_states.correlation = Default::default();
        self.meters.set_correlation(None);
    }

    #[cfg(feature = "gui")]
    fn watch_pre(&self, watch: Watch, code: usize, buffer: &Buffer) {
        if watch.tapped == code {
            self.taps.pre.push(buffer.as_slice_immutable());
        }
        if watch.meters_of(code) {
            self.meters.modules[code]
                .pre
                .publish_peak(buffer.as_slice_immutable());
        }
    }

    /// Taps and meters what module `code` handed on.
    #[cfg(feature = "gui")]
    fn watch_post(&mut self, watch: Watch, code: usize, buffer: &Buffer) {
        let channels = buffer.as_slice_immutable();
        if watch.tapped == code {
            self.taps.post.push(channels);
        }
        // The Haas correlation is also drawn in its graph, which METERS does not switch off.
        let haas = code == module_type_index(ModuleType::Haas);
        if haas && (watch.meters_of(code) || watch.tapped == code) {
            if let [left, right, ..] = channels {
                let correlation =
                    self.meter_states
                        .correlation
                        .update(left, right, watch.rms_coefficient);
                self.meters.set_correlation(correlation);
            }
        }
        if !watch.meters_of(code) {
            return;
        }
        let meter = &self.meters.modules[code];
        meter.post.publish_peak(channels);
        #[cfg(feature = "buttercomp2")]
        if code == module_type_index(ModuleType::ButterComp2) {
            meter.reduction_db.raise(f32::from_bits(
                self.buttercomp2_gr_data
                    .value
                    .load(std::sync::atomic::Ordering::Relaxed),
            ));
        }
        #[cfg(feature = "punch")]
        if code == module_type_index(ModuleType::Punch) && self.punch_engaged() {
            meter.reduction_db.raise(self.punch.block_clip_db());
        }
    }

    /// Snapshot of the seven slot params, in slot order.
    fn module_order(&self) -> [ModuleType; 7] {
        [
            self.params.routing.module_order_1.value(),
            self.params.routing.module_order_2.value(),
            self.params.routing.module_order_3.value(),
            self.params.routing.module_order_4.value(),
            self.params.routing.module_order_5.value(),
            self.params.routing.module_order_6.value(),
            self.params.routing.module_order_7.value(),
        ]
    }

    /// Sync the Pultec linear-phase mode with its param and report the total
    /// latency to the host when it changes. The saturation stages' share is
    /// constant for a sample rate (ADR-0020). Pultec's share tracks
    /// `pultec_linear_phase` and Punch's tracks `punch_bypass` — params alone,
    /// not module-order membership — see ADR-0011 for why, and `process()`'s
    /// fallback drains via `process_bypassed` that this decision depends on.
    fn sync_latency(&mut self, set_latency: &mut dyn FnMut(u32)) {
        #[cfg_attr(not(any(feature = "pultec", feature = "punch")), allow(unused_mut))]
        let mut latency = self.saturation_latency;
        #[cfg(feature = "pultec")]
        {
            self.pultec
                .set_linear_phase(self.params.pultec.pultec_linear_phase.value());
            latency += self.pultec.latency_samples();
        }
        #[cfg(feature = "punch")]
        if self.punch_engaged() {
            latency += punch::PUNCH_LATENCY_SAMPLES as u32;
        }
        if latency != self.reported_latency {
            self.reported_latency = latency;
            set_latency(latency);
        }
    }

    /// The constant latency of module `code`, 0 for a module that has none. Punch is not here:
    /// its latency comes and goes with its bypass, which it handles itself.
    fn slot_latency(&self, code: usize) -> usize {
        let pass = self.pass_latency as usize;
        match code {
            #[cfg(feature = "buttercomp2")]
            c if c == module_type_index(ModuleType::ButterComp2) => pass,
            #[cfg(feature = "pultec")]
            c if c == module_type_index(ModuleType::PultecEQ) => {
                pass + self.pultec.latency_samples() as usize
            }
            #[cfg(feature = "transformer")]
            c if c == module_type_index(ModuleType::Transformer) => 2 * pass,
            #[cfg(feature = "sheen")]
            params::SHEEN_TRIM => pass,
            _ => 0,
        }
    }

    /// How long module `code` runs unheard when it is switched on. A linear-phase FIR rings on
    /// for as long again as its latency, with audio it was fed while off.
    fn slot_settle(&self, code: usize) -> usize {
        #[cfg(feature = "pultec")]
        if code == module_type_index(ModuleType::PultecEQ) {
            return self.slot_latency(code) + self.pultec.latency_samples() as usize;
        }
        self.slot_latency(code)
    }

    /// Whether module `code` is off for this block. A delayed module that was just bypassed is
    /// not off yet: it runs until it has faded out.
    fn module_off(&self, code: usize) -> bool {
        if self.slot_latency(code) > 0 {
            !self.slot_aligned[code].stage_runs()
        } else {
            self.params.module_bypassed(code)
        }
    }

    /// Settle whether module `code` runs this block, ahead of its trims and processing.
    fn aim_slot(&mut self, code: usize) {
        if self.slot_latency(code) == 0 {
            return;
        }
        let bypass = self.params.module_bypassed(code);
        let settle = self.slot_settle(code);
        // A module that returns takes its trims at once: a glide would put the OUT trim on
        // audio that went in under another IN trim.
        if self.slot_aligned[code].aim(bypass, settle) {
            self.trim_ramps[code].reset();
        }
    }

    /// Record what module `code` receives, ahead of its IN trim.
    fn capture_slot(&mut self, code: usize, buffer: &mut Buffer) {
        if self.slot_latency(code) > 0 {
            self.slot_aligned[code].capture(buffer);
        }
    }

    /// Settle what module `code` hands on, after its OUT trim.
    fn resolve_slot(&mut self, code: usize, buffer: &mut Buffer) {
        let latency = self.slot_latency(code);
        if latency > 0 {
            self.slot_aligned[code].resolve(buffer, latency);
        }
    }

    /// Add the latency a slot module owes the host without running it.
    fn delay_module(&mut self, mt: ModuleType, buffer: &mut Buffer) {
        self.capture_slot(module_type_index(mt), buffer);
        match mt {
            #[cfg(feature = "buttercomp2")]
            ModuleType::ButterComp2 => {
                self.fet_compressor.process_bypassed(buffer);
                self.comp_swap.reset();
            }
            #[cfg(feature = "pultec")]
            ModuleType::PultecEQ => self.pultec.process_bypassed(buffer),
            #[cfg(feature = "transformer")]
            ModuleType::Transformer => self.transformer.process_bypassed(buffer),
            #[cfg(feature = "punch")]
            ModuleType::Punch if self.punch_engaged() => self.punch.process_bypassed(buffer),
            _ => {}
        }
    }

    /// A module dropped from the chain still owes its reported latency
    /// (ADR-0011, ADR-0020): keep its delays draining.
    /// `out_of_rack` is false during global bypass, which leaves each module's routing as it was.
    fn delay_absent_modules(&mut self, seen: &[bool; 8], buffer: &mut Buffer, out_of_rack: bool) {
        for mt in [
            ModuleType::ButterComp2,
            ModuleType::PultecEQ,
            ModuleType::Transformer,
            ModuleType::Punch,
        ] {
            if !seen[module_type_index(mt)] {
                self.delay_module(mt, buffer);
                if out_of_rack {
                    let code = module_type_index(mt);
                    self.slot_aligned[code].settle(true);
                    self.resolve_slot(code, buffer);
                }
            }
        }
    }

    #[cfg(feature = "punch")]
    fn punch_engaged(&self) -> bool {
        !self.params.punch.punch_bypass.value()
    }

    #[cfg(feature = "transformer")]
    fn process_module_transformer(&mut self, buffer: &mut Buffer) {
        self.transformer.update_parameters(
            self.params.transformer.transformer_model.value(),
            self.params.transformer.transformer_input_drive.value(),
            self.params.transformer.transformer_input_saturation.value(),
            self.params.transformer.transformer_output_drive.value(),
            self.params
                .transformer
                .transformer_output_saturation
                .value(),
            self.params.transformer.transformer_low_response.value(),
            self.params.transformer.transformer_high_response.value(),
            self.params.transformer.transformer_compression.value(),
            self.params
                .transformer
                .transformer_hysteresis_bypass
                .value(),
        );
        if !self.module_off(module_type_index(ModuleType::Transformer)) {
            self.transformer.process(buffer);
        } else {
            // Meter would otherwise freeze at its last reading — see
            // decay_saturation_level()'s doc comment (issue #22).
            self.transformer.decay_saturation_level();
            self.transformer.process_bypassed(buffer);
        }
        {
            use std::sync::atomic::Ordering;
            let level = self.transformer.get_saturation_level();
            self.transformer_sat_data
                .value
                .store(level.to_bits(), Ordering::Relaxed);
        }
    }

    /// Mean of `channels` at sample `index`; 0 when no channel has that sample.
    #[cfg(feature = "dynamic_eq")]
    fn mono_sample(channels: &[&mut [f32]], index: usize) -> f32 {
        let (sum, count) = channels
            .iter()
            .filter_map(|channel| channel.get(index))
            .fold((0.0_f32, 0_u32), |(sum, count), &x| (sum + x, count + 1));
        if count == 0 {
            0.0
        } else {
            sum / count as f32
        }
    }

    /// Each DynEQ band's FREQ span, current FREQ and mode direction, for the masking learner.
    #[cfg(feature = "dynamic_eq")]
    fn dyneq_band_ranges(&self) -> [spectral::BandRange; 4] {
        let p = &self.params.dynamic_eq;
        let range = |freq: &FloatParam, mode: &EnumParam<DynamicMode>| spectral::BandRange {
            min_hz: freq.preview_plain(0.0),
            max_hz: freq.preview_plain(1.0),
            current_hz: freq.value(),
            downward: mode.value() == DynamicMode::CompressDownward,
        };
        [
            range(&p.dyneq_band1_freq, &p.dyneq_band1_mode),
            range(&p.dyneq_band2_freq, &p.dyneq_band2_mode),
            range(&p.dyneq_band3_freq, &p.dyneq_band3_mode),
            range(&p.dyneq_band4_freq, &p.dyneq_band4_mode),
        ]
    }

    #[cfg(feature = "dynamic_eq")]
    fn process_module_dynamic_eq(&mut self, buffer: &mut Buffer, aux: &mut AuxiliaryBuffers) {
        use std::sync::atomic::Ordering;

        // Pre-DynEQ main and sidechain rings — run regardless of bypass so
        // ANALYZE SC always reflects the live signals.
        if self.sc_ring.len() == spectral::FFT_SIZE
            && self.learn_main_ring.len() == spectral::FFT_SIZE
        {
            let main = buffer.as_slice_immutable();
            let sidechain = aux.inputs.first().map(|sc| sc.as_slice_immutable());
            for i in 0..buffer.samples() {
                self.learn_main_ring[self.sc_ring_pos] = Self::mono_sample(main, i);
                self.sc_ring[self.sc_ring_pos] =
                    sidechain.map_or(0.0, |sc| Self::mono_sample(sc, i));
                self.sc_ring_pos = (self.sc_ring_pos + 1) % spectral::FFT_SIZE;
            }
        }
        if self.analysis_requested.swap(false, Ordering::Relaxed) {
            self.learner.arm();
            self.analysis_result.begin_learning();
        }

        let dyneq_params = [
            DynamicBandParams {
                mode: self.params.dynamic_eq.dyneq_band1_mode.value(),
                detector_freq: self.params.dynamic_eq.dyneq_band1_detector_freq.value(),
                freq: self.params.dynamic_eq.dyneq_band1_freq.value(),
                q: self.params.dynamic_eq.dyneq_band1_q.value(),
                threshold_db: self.params.dynamic_eq.dyneq_band1_threshold.value(),
                ratio: self.params.dynamic_eq.dyneq_band1_ratio.value(),
                attack_ms: self.params.dynamic_eq.dyneq_band1_attack.value(),
                release_ms: self.params.dynamic_eq.dyneq_band1_release.value(),
                static_gain_db: self.params.dynamic_eq.dyneq_band1_gain.value(),
                enabled: self.params.dynamic_eq.dyneq_band1_enabled.value(),
                solo: self.params.dynamic_eq.dyneq_band1_solo.value(),
                detector_link: self.params.dynamic_eq.dyneq_band1_detector_link.value(),
                range_db: self.params.dynamic_eq.dyneq_band1_range.value(),
            },
            DynamicBandParams {
                mode: self.params.dynamic_eq.dyneq_band2_mode.value(),
                detector_freq: self.params.dynamic_eq.dyneq_band2_detector_freq.value(),
                freq: self.params.dynamic_eq.dyneq_band2_freq.value(),
                q: self.params.dynamic_eq.dyneq_band2_q.value(),
                threshold_db: self.params.dynamic_eq.dyneq_band2_threshold.value(),
                ratio: self.params.dynamic_eq.dyneq_band2_ratio.value(),
                attack_ms: self.params.dynamic_eq.dyneq_band2_attack.value(),
                release_ms: self.params.dynamic_eq.dyneq_band2_release.value(),
                static_gain_db: self.params.dynamic_eq.dyneq_band2_gain.value(),
                enabled: self.params.dynamic_eq.dyneq_band2_enabled.value(),
                solo: self.params.dynamic_eq.dyneq_band2_solo.value(),
                detector_link: self.params.dynamic_eq.dyneq_band2_detector_link.value(),
                range_db: self.params.dynamic_eq.dyneq_band2_range.value(),
            },
            DynamicBandParams {
                mode: self.params.dynamic_eq.dyneq_band3_mode.value(),
                detector_freq: self.params.dynamic_eq.dyneq_band3_detector_freq.value(),
                freq: self.params.dynamic_eq.dyneq_band3_freq.value(),
                q: self.params.dynamic_eq.dyneq_band3_q.value(),
                threshold_db: self.params.dynamic_eq.dyneq_band3_threshold.value(),
                ratio: self.params.dynamic_eq.dyneq_band3_ratio.value(),
                attack_ms: self.params.dynamic_eq.dyneq_band3_attack.value(),
                release_ms: self.params.dynamic_eq.dyneq_band3_release.value(),
                static_gain_db: self.params.dynamic_eq.dyneq_band3_gain.value(),
                enabled: self.params.dynamic_eq.dyneq_band3_enabled.value(),
                solo: self.params.dynamic_eq.dyneq_band3_solo.value(),
                detector_link: self.params.dynamic_eq.dyneq_band3_detector_link.value(),
                range_db: self.params.dynamic_eq.dyneq_band3_range.value(),
            },
            DynamicBandParams {
                mode: self.params.dynamic_eq.dyneq_band4_mode.value(),
                detector_freq: self.params.dynamic_eq.dyneq_band4_detector_freq.value(),
                freq: self.params.dynamic_eq.dyneq_band4_freq.value(),
                q: self.params.dynamic_eq.dyneq_band4_q.value(),
                threshold_db: self.params.dynamic_eq.dyneq_band4_threshold.value(),
                ratio: self.params.dynamic_eq.dyneq_band4_ratio.value(),
                attack_ms: self.params.dynamic_eq.dyneq_band4_attack.value(),
                release_ms: self.params.dynamic_eq.dyneq_band4_release.value(),
                static_gain_db: self.params.dynamic_eq.dyneq_band4_gain.value(),
                enabled: self.params.dynamic_eq.dyneq_band4_enabled.value(),
                solo: self.params.dynamic_eq.dyneq_band4_solo.value(),
                detector_link: self.params.dynamic_eq.dyneq_band4_detector_link.value(),
                range_db: self.params.dynamic_eq.dyneq_band4_range.value(),
            },
        ];
        self.dynamic_eq
            .set_detect_mode(self.params.dynamic_eq.dyneq_detect_mode.value());
        self.dynamic_eq.update_parameters(&dyneq_params);

        if !self.params.dynamic_eq.dyneq_bypass.value() {
            self.dynamic_eq.process(buffer);
        }

        // Publish per-band gain reduction to the GUI display (Relaxed — display only).
        {
            use std::sync::atomic::Ordering;
            let gr = self.dynamic_eq.get_gain_reduction_db();
            for (i, &db) in gr.iter().enumerate() {
                self.gr_data.bands[i].store(db.to_bits(), Ordering::Relaxed);
            }
            let trigger = self.dynamic_eq.take_trigger_levels_db();
            for (slot, db) in self.gr_data.trigger_db.iter().zip(trigger) {
                slot.store(db.to_bits(), Ordering::Relaxed);
            }
        }

        #[cfg(feature = "diagnostics")]
        self.spectrum_data
            .probe
            .note_block(diagnostics::peak(buffer.as_slice_immutable()));

        // Accumulate post-DynEQ samples into the FFT ring buffer.
        // All buffers are pre-allocated in initialize() — no audio-thread alloc.
        for channel_samples in buffer.iter_samples() {
            let mut mono = 0.0_f32;
            let mut n = 0_usize;
            for s in channel_samples {
                mono += *s;
                n += 1;
            }
            if n > 0 {
                mono /= n as f32;
            }
            self.fft_ring[self.fft_ring_pos] = mono;
            self.fft_ring_pos += 1;

            if self.fft_ring_pos >= spectral::FFT_SIZE {
                self.fft_ring_pos = 0;
                for (dst, (&src, &win)) in self
                    .fft_input
                    .iter_mut()
                    .zip(self.fft_ring.iter().zip(self.fft_window.iter()))
                {
                    *dst = src * win;
                }
                if let Some(ref fft) = self.fft_engine {
                    if fft
                        .process_with_scratch(
                            &mut self.fft_input,
                            &mut self.fft_output,
                            &mut self.fft_scratch,
                        )
                        .is_ok()
                    {
                        const SMOOTH_ALPHA: f32 = 0.8;
                        const SMOOTH_BETA: f32 = 1.0 - SMOOTH_ALPHA;
                        let scale = 2.0 / spectral::FFT_SIZE as f32;
                        for (smooth, bin) in self.fft_magnitude_smooth[..spectral::SPECTRUM_BINS]
                            .iter_mut()
                            .zip(self.fft_output[..spectral::SPECTRUM_BINS].iter())
                        {
                            let mag = bin.norm() * scale;
                            *smooth = *smooth * SMOOTH_ALPHA + mag * SMOOTH_BETA;
                        }
                        self.spectrum_data.write_from_slice(
                            &self.fft_magnitude_smooth[..spectral::SPECTRUM_BINS],
                        );

                        if self.learner.is_learning() {
                            for (i, ((main_dst, sc_dst), &win)) in self
                                .learn_main_input
                                .iter_mut()
                                .zip(self.sc_fft_input.iter_mut())
                                .zip(self.fft_window.iter())
                                .enumerate()
                            {
                                let ring_idx = (self.sc_ring_pos + i) % spectral::FFT_SIZE;
                                *main_dst = self.learn_main_ring[ring_idx] * win;
                                *sc_dst = self.sc_ring[ring_idx] * win;
                            }
                            let main_ok = fft
                                .process_with_scratch(
                                    &mut self.learn_main_input,
                                    &mut self.learn_main_output,
                                    &mut self.fft_scratch,
                                )
                                .is_ok();
                            let sc_ok = fft
                                .process_with_scratch(
                                    &mut self.sc_fft_input,
                                    &mut self.sc_fft_output,
                                    &mut self.fft_scratch,
                                )
                                .is_ok();
                            if main_ok && sc_ok {
                                self.learner
                                    .push_frame(&self.learn_main_output, &self.sc_fft_output);
                                self.analysis_result.set_progress(self.learner.progress());
                                if self.learner.is_finalizing() {
                                    self.analysis_result
                                        .set_status(spectral::AnalysisStatus::Finalizing);
                                }
                            }
                        }
                    }
                }
            }
        }

        if self.learner.is_finalizing() {
            let bands = self.dyneq_band_ranges();
            if let Some(outcome) = self.learner.finalize_step(&bands) {
                self.analysis_result
                    .publish(&outcome, self.learner.overlap_score());
            }
        }
    }

    #[cfg(feature = "haas")]
    fn process_module_haas(&mut self, buffer: &mut Buffer) {
        let samples = buffer.samples();
        let p = &self.params.haas;
        resume_smoothers(
            self.haas.is_running(),
            &[
                &p.haas_mid_gain,
                &p.haas_side_gain,
                &p.haas_comb_depth,
                &p.haas_mix,
            ],
        );
        let mid_gain = util::db_to_gain(block_smoothed(&self.params.haas.haas_mid_gain, samples));
        let side_gain = util::db_to_gain(block_smoothed(&self.params.haas.haas_side_gain, samples));
        self.haas.update_parameters(
            mid_gain,
            side_gain,
            block_smoothed(&self.params.haas.haas_comb_depth, samples),
            self.params.haas.haas_comb_time.value(),
            self.params.haas.haas_comb_mode.value(),
            block_smoothed(&self.params.haas.haas_mix, samples),
        );
        if !self.params.haas.haas_bypass.value() {
            self.haas.process(buffer);
        }
    }

    #[cfg(feature = "punch")]
    fn process_module_punch(&mut self, buffer: &mut Buffer) {
        self.punch.update_parameters(
            self.params.punch.punch_threshold.value(),
            self.params.punch.punch_clip_mode.value(),
            self.params.punch.punch_softness.value(),
            self.params.punch.punch_oversampling.value(),
            self.params.punch.punch_attack.value(),
            self.params.punch.punch_sustain.value(),
            self.params.punch.punch_attack_time.value(),
            self.params.punch.punch_release_time.value(),
            self.params.punch.punch_sensitivity.value(),
            self.params.punch.punch_input_gain.value(),
            self.params.punch.punch_output_gain.value(),
            self.params.punch.punch_mix.value(),
            self.params.punch.punch_wet_hpf_hz.value(),
        );
        // The true-peak meter only feeds the editor, so skip its work while the
        // editor is closed (and always in builds without a GUI).
        #[cfg(feature = "gui")]
        let editor_open = self.params.editor_state.is_open();
        #[cfg(not(feature = "gui"))]
        let editor_open = false;
        self.punch.set_true_peak_enabled(editor_open);
        if !self.params.punch.punch_bypass.value() {
            self.punch.process(buffer);
        } else {
            // See reset_true_peak_meter()'s doc comment for why.
            self.punch.reset_true_peak_meter();
            // Meter would otherwise freeze at its last reading (issue #22).
            self.punch.decay_gain_reduction_meter();
        }

        // Publish the true-peak meter reading to the GUI (Relaxed — display only).
        {
            use std::sync::atomic::Ordering;
            let (peak_l, peak_r) = self.punch.get_true_peak_db();
            self.true_peak_data.channels[0].store(peak_l.to_bits(), Ordering::Relaxed);
            self.true_peak_data.channels[1].store(peak_r.to_bits(), Ordering::Relaxed);
            let sat = self.punch.get_gain_reduction();
            self.punch_sat_data
                .value
                .store(sat.to_bits(), Ordering::Relaxed);
        }
    }

    /// Dispatch a single module by type, honoring feature flags.
    /// When a feature is disabled the corresponding arm is a no-op — the
    /// module_order_* params remain host-visible regardless of feature set,
    /// so out-of-feature selections silently pass the signal through.
    fn dispatch_module(&mut self, mt: ModuleType, buffer: &mut Buffer, aux: &mut AuxiliaryBuffers) {
        match mt {
            ModuleType::Api5500EQ => {
                #[cfg(feature = "api5500")]
                self.process_module_api5500(buffer);
                #[cfg(not(feature = "api5500"))]
                {
                    let _ = buffer;
                }
            }
            ModuleType::ButterComp2 => {
                #[cfg(feature = "buttercomp2")]
                self.process_module_buttercomp(buffer);
                #[cfg(not(feature = "buttercomp2"))]
                {
                    let _ = buffer;
                }
            }
            ModuleType::PultecEQ => {
                #[cfg(feature = "pultec")]
                self.process_module_pultec(buffer);
                #[cfg(not(feature = "pultec"))]
                {
                    let _ = buffer;
                }
            }
            ModuleType::Transformer => {
                #[cfg(feature = "transformer")]
                self.process_module_transformer(buffer);
                #[cfg(not(feature = "transformer"))]
                {
                    let _ = buffer;
                }
            }
            ModuleType::DynamicEQ => {
                #[cfg(feature = "dynamic_eq")]
                self.process_module_dynamic_eq(buffer, aux);
                #[cfg(not(feature = "dynamic_eq"))]
                {
                    let _ = (buffer, aux);
                }
            }
            ModuleType::Punch => {
                #[cfg(feature = "punch")]
                self.process_module_punch(buffer);
                #[cfg(not(feature = "punch"))]
                {
                    let _ = buffer;
                }
            }
            ModuleType::Haas => {
                #[cfg(feature = "haas")]
                self.process_module_haas(buffer);
                #[cfg(not(feature = "haas"))]
                {
                    let _ = buffer;
                }
            }
            // Empty slot: pass-through. No DSP runs, no buffers touched.
            ModuleType::Empty => {
                let _ = (buffer, aux);
            }
        }
    }
}

impl Plugin for BusChannelStrip {
    const NAME: &'static str = "Bus Channel Strip";
    const VENDOR: &'static str = "Francis Secada";
    const URL: &'static str = env!("CARGO_PKG_HOMEPAGE");
    const EMAIL: &'static str = "francis.secada@fjsservicesinc.com";

    /// Fill in parameters that did not exist when a state was saved, where keeping whatever
    /// is dialed in would change how it sounds: loading leaves missing IDs alone. Host
    /// sessions, host presets and the preset browser all pass through here.
    fn filter_state(state: &mut PluginState) {
        params::add_missing_params(&mut state.params);
    }

    // Version with build date suffix provided by build.rs
    const VERSION: &'static str = concat!(env!("CARGO_PKG_VERSION"), "-", env!("BUILD_DATE"));

    /// The sidechain layout must come first: nice-plug's VST3 wrapper exposes only the first
    /// layout's bus count and never switches to a layout with a different number of buses, so a
    /// sidechain layout listed later is unreachable in VST3 hosts. An unrouted sidechain arrives
    /// as silence and `process_module_dynamic_eq` handles that.
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(2),
            main_output_channels: NonZeroU32::new(2),
            aux_input_ports: &[new_nonzero_u32(2)],
            aux_output_ports: &[],
            names: PortNames::const_default(),
        },
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(2),
            main_output_channels: NonZeroU32::new(2),
            aux_input_ports: &[],
            aux_output_ports: &[],
            names: PortNames::const_default(),
        },
    ];

    const MIDI_INPUT: MidiConfig = MidiConfig::None;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::None;

    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    // If the plugin can send or receive SysEx messages, it can define a type to wrap around those
    // messages here. The type implements the `SysExMessage` trait, which allows conversion to and
    // from plain byte buffers.
    type SysExMessage = ();
    // More advanced plugins can use this to run expensive background tasks. See the field's
    // documentation for more information. `()` means that the plugin does not have any background
    // tasks.
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    #[cfg(feature = "gui")]
    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create(
            self.params.clone(),
            self.params.editor_state.clone(),
            self.spectrum_data.clone(),
            self.spectrum_sample_rate.clone(),
            self.analysis_requested.clone(),
            self.analysis_result.clone(),
            self.gr_data.clone(),
            self.true_peak_data.clone(),
            self.transformer_sat_data.clone(),
            self.punch_sat_data.clone(),
            self.sheen_sat_data.clone(),
            self.taps.clone(),
            self.meters.clone(),
        )
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        _buffer_config: &BufferConfig,
        _context: &mut impl InitContext<Self>,
    ) -> bool {
        // Reinitialize the API5500 EQ with real sample rate once context is available.
        // TODO: query actual sample rate from _context or BufferConfig
        // Reinitialize modules with the actual sample rate
        let sr = _buffer_config.sample_rate;
        self.trim_ramp_samples = (sr * TRIM_RAMP_SECONDS).round() as u32;
        self.spectrum_sample_rate
            .value
            .store(sr.to_bits(), std::sync::atomic::Ordering::Relaxed);
        #[cfg(feature = "api5500")]
        {
            self.eq_api5500 = Api5500::new(sr);
        }
        #[cfg(feature = "buttercomp2")]
        {
            self.compressor = ButterComp2::new(sr);
        }
        #[cfg(feature = "buttercomp2")]
        {
            self.fet_compressor = FetCompressor::new(sr);
        }
        #[cfg(feature = "buttercomp2")]
        {
            self.vca_compressor = VcaCompressor::new(sr);
        }
        #[cfg(feature = "buttercomp2")]
        {
            self.optical_compressor = OpticalCompressor::new(sr);
        }
        #[cfg(feature = "pultec")]
        {
            self.pultec = PultecEQ::new(sr);
        }
        #[cfg(feature = "dynamic_eq")]
        {
            self.dynamic_eq = DynamicEQ::new(sr);
        }
        #[cfg(feature = "transformer")]
        {
            self.transformer = TransformerModule::new(sr);
        }
        #[cfg(feature = "punch")]
        {
            self.punch = PunchModule::new(sr);
        }
        #[cfg(feature = "haas")]
        {
            self.haas = HaasModule::new(sr);
        }
        #[cfg(feature = "sheen")]
        {
            self.sheen = SheenModule::new(sr);
        }

        self.saturation_latency = saturation_latency(sr);
        self.pass_latency = oversampler::saturation_pass_latency(sr);

        // Report latency up front so the host's PDC is right from the first
        // block rather than one block late.
        self.reported_latency = u32::MAX; // force a report
        self.sync_latency(&mut |latency| {
            _context.set_latency_samples(latency);
        });

        // Initialize temporary buffers for module reordering
        let max_buffer_size = _buffer_config.max_buffer_size as usize;
        let num_channels = _audio_io_layout.main_output_channels.unwrap().get() as usize;

        // The longest the plugin or any one module can be.
        #[allow(unused_mut)]
        let mut max_delay = self.saturation_latency as usize;
        #[cfg(feature = "pultec")]
        {
            max_delay += pultec::LINEAR_PHASE_LATENCY;
        }
        #[cfg(feature = "punch")]
        {
            max_delay += punch::PUNCH_LATENCY_SAMPLES;
        }
        let aligned = || AlignedBypass::new(max_delay, max_buffer_size, sr);
        self.global_aligned = aligned();
        self.slot_aligned = std::array::from_fn(|_| aligned());
        self.auto_gain_input = DelayHistory::new(max_delay, max_buffer_size);
        self.comp_delay = DelayHistory::new(max_delay, max_buffer_size);
        self.comp_swap = Crossfade::new(sr);
        self.comp_swap_settle = (sr * COMP_SWAP_SETTLE_SECONDS) as usize;

        self.temp_buffer_1 = vec![vec![0.0; max_buffer_size]; num_channels];
        self.temp_buffer_2 = vec![vec![0.0; max_buffer_size]; num_channels];

        // Pre-allocate FFT buffers — must happen here so the audio thread never allocates.
        #[cfg(feature = "dynamic_eq")]
        {
            use realfft::RealFftPlanner;
            let mut planner = RealFftPlanner::<f32>::new();
            let fft = planner.plan_fft_forward(spectral::FFT_SIZE);
            self.fft_input = fft.make_input_vec();
            self.fft_output = fft.make_output_vec();
            self.fft_scratch = fft.make_scratch_vec();
            // Sidechain analysis buffers (same FFT size, separate allocation).
            self.sc_fft_input = fft.make_input_vec();
            self.sc_fft_output = fft.make_output_vec();
            self.learn_main_input = fft.make_input_vec();
            self.learn_main_output = fft.make_output_vec();
            self.fft_engine = Some(fft);
            self.fft_ring = vec![0.0_f32; spectral::FFT_SIZE];
            self.fft_ring_pos = 0;
            self.sc_ring = vec![0.0_f32; spectral::FFT_SIZE];
            self.learn_main_ring = vec![0.0_f32; spectral::FFT_SIZE];
            self.sc_ring_pos = 0;
            self.learner = spectral::MaskingLearner::new(sr);
            self.fft_window = shaping::hann_window(spectral::FFT_SIZE);
            self.fft_magnitude_smooth = vec![0.0_f32; spectral::SPECTRUM_BINS];
        }

        true
    }

    fn reset(&mut self) {
        self.reset_trims();
        // Reset buffers and envelopes here. This can be called from the audio thread and may not
        // allocate. You can remove this function if you do not need it.
        #[cfg(feature = "api5500")]
        {
            self.eq_api5500.reset();
        }
        #[cfg(feature = "buttercomp2")]
        {
            self.compressor.reset();
        }
        #[cfg(feature = "buttercomp2")]
        {
            self.fet_compressor.reset();
        }
        #[cfg(feature = "buttercomp2")]
        {
            self.vca_compressor.reset();
        }
        #[cfg(feature = "buttercomp2")]
        {
            self.optical_compressor.reset();
        }
        #[cfg(feature = "dynamic_eq")]
        {
            self.dynamic_eq.reset();
        }
        #[cfg(feature = "transformer")]
        {
            self.transformer.reset();
        }
        #[cfg(feature = "pultec")]
        {
            self.pultec.reset();
        }
        #[cfg(feature = "punch")]
        {
            self.punch.reset();
        }
        #[cfg(feature = "haas")]
        {
            self.haas.reset();
        }
        #[cfg(feature = "sheen")]
        {
            self.sheen.reset();
        }
        // The delays are empty now, so no bypass audio is left in them.
        self.bypass_tail = 0;
        self.global_aligned.reset();
        self.slot_aligned.iter_mut().for_each(AlignedBypass::reset);
        self.auto_gain_input.reset();
        self.comp_delay.reset();
        self.comp_swap.reset();
        self.auto_gain_ramp.reset();
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        // Each of the seven module_order_N params selects which module lands
        // in slot N. Read once up front for dispatch.
        let order = self.module_order();

        #[cfg(feature = "diagnostics")]
        {
            let probe = &self.spectrum_data.probe;
            let aux_channels = aux.inputs.first().map_or(0, |b| b.channels() as u32);
            if let Some(sc) = aux.inputs.first() {
                probe.note_stage_peak(
                    diagnostics::STAGES - 1,
                    diagnostics::peak(sc.as_slice_immutable()),
                );
            }
            probe.note_stage_peak(0, diagnostics::peak(buffer.as_slice_immutable()));
            let layout = ((self.params.global.global_bypass.value() as u32) << 31)
                | ((buffer.channels() as u32 & 0x7F) << 24)
                | ((aux.inputs.len() as u32 & 0xF) << 20)
                | ((aux_channels & 0xF) << 16)
                | (buffer.samples() as u32 & 0xFFFF);
            let order_bits = order.iter().enumerate().fold(0_u32, |acc, (i, &mt)| {
                acc | ((module_type_index(mt) as u32) << (3 * i))
            });
            probe.note_layout(layout, order_bits);
        }

        // Pultec linear-phase mode owes the host a fixed 512-sample delay and
        // an engaged Punch owes its oversampler alignment. Keep the report in
        // sync with the params every block (a no-op unless it changed), and
        // keep the delay in place through module removal and global bypass
        // so neither shifts the track against its neighbours.
        self.sync_latency(&mut |latency| {
            _context.set_latency_samples(latency);
        });

        #[cfg(feature = "gui")]
        let watch = self.watch();

        let latency = self.reported_latency as usize;
        // As for the slot modules: a linear-phase FIR needs its latency twice over.
        #[allow(unused_mut)]
        let mut settle = latency;
        #[cfg(feature = "pultec")]
        {
            settle += self.pultec.latency_samples() as usize;
        }
        self.global_aligned
            .aim(self.params.global.global_bypass.value(), settle);
        self.global_aligned.capture(buffer);

        // Global bypass — pass audio through untouched (bar the latency the
        // host has already been told about).
        if !self.global_aligned.stage_runs() {
            // Keep every module's delays fed, in the order the audio meets them, so that
            // they are current on return. What is heard is the untouched input, below.
            let mut seen = [false; 8];
            for mt in order {
                let idx = module_type_index(mt);
                if mt != ModuleType::Empty && !seen[idx] {
                    seen[idx] = true;
                    self.delay_module(mt, buffer);
                }
            }
            self.delay_absent_modules(&seen, buffer, false);
            #[cfg(feature = "sheen")]
            {
                self.capture_slot(params::SHEEN_TRIM, buffer);
                self.sheen.process_bypassed(buffer);
            }
            self.global_aligned.resolve(buffer, latency);
            // A module switched meanwhile is switched by the time the chain is heard again.
            for code in 0..params::TRIMMED {
                self.slot_aligned[code].settle(self.params.module_bypassed(code));
            }
            // The meters show what passes through.
            #[cfg(feature = "gui")]
            {
                self.meter_end(watch, false, buffer);
                self.meter_end(watch, true, buffer);
                self.watch_bypassed(watch, buffer.samples());
            }
            self.end_module_block(buffer.samples());
            self.bypass_tail = self.reported_latency as usize;
            self.reset_trims();
            // Both gains sit out global bypass; do not let them come back gliding.
            for gain in [&self.params.global.input_gain, &self.params.global.gain] {
                gain.smoothed.reset(gain.value());
            }
            return ProcessStatus::Normal;
        }

        // Input trim, ahead of the first module.
        for channel_samples in buffer.iter_samples() {
            let gain = self.params.global.input_gain.smoothed.next();
            for sample in channel_samples {
                *sample *= gain;
            }
        }

        #[cfg(feature = "gui")]
        self.meter_end(watch, false, buffer);

        // Auto-gain: RMS into the modules. The trim is left out of the measurement and
        // undone separately below, so the stored correction cannot go stale when it moves.
        let auto_gain_enabled = self.params.global.global_auto_gain.value();
        self.auto_gain_input.push(buffer.as_slice());
        let pre_rms = if auto_gain_enabled {
            // Everything reported except Sheen's pass lies ahead of the measurement.
            let ahead = latency.saturating_sub(self.slot_latency(params::SHEEN_TRIM));
            self.auto_gain_input
                .delayed_rms(buffer.channels(), buffer.samples(), ahead)
        } else {
            0.0
        };
        let bypass_tail = self.bypass_tail.min(buffer.samples());
        self.bypass_tail -= bypass_tail;

        // Dispatch modules in user-chosen order.
        // Duplicates are deduplicated: if the user puts API5500
        // in two slots, the module only runs once. Any slot whose feature
        // is disabled at build time becomes a no-op inside dispatch_module.
        // Sized to 8: indices 0..6 are real modules, index 7 is Empty.
        // Empties are skipped before the dedup check so the slot can be
        // unoccupied in any number of positions without losing pass-through.
        let mut seen = [false; 8];
        #[cfg_attr(not(feature = "diagnostics"), allow(unused_variables))]
        for (slot, mt) in order.into_iter().enumerate() {
            if mt == ModuleType::Empty {
                continue;
            }
            let idx = module_type_index(mt);
            if seen[idx] {
                continue;
            }
            seen[idx] = true;
            // The PRE meter shows what the module receives, the POST meter what it hands on.
            self.aim_slot(idx);
            self.retarget_trims(idx);
            self.capture_slot(idx, buffer);
            self.trim_ramps[idx].input.apply(buffer);
            #[cfg(feature = "gui")]
            self.watch_pre(watch, idx, buffer);
            self.dispatch_module(mt, buffer, aux);
            self.trim_ramps[idx].output.apply(buffer);
            self.resolve_slot(idx, buffer);
            #[cfg(feature = "gui")]
            self.watch_post(watch, idx, buffer);
            #[cfg(feature = "diagnostics")]
            self.spectrum_data
                .probe
                .note_stage_peak(slot + 1, diagnostics::peak(buffer.as_slice_immutable()));
        }

        // A module that is not in the rack comes back at its settings, without a glide.
        for (ramps, in_rack) in self
            .trim_ramps
            .iter_mut()
            .zip(seen)
            .take(params::SHEEN_TRIM)
        {
            if !in_rack {
                ramps.reset();
            }
        }

        self.delay_absent_modules(&seen, buffer, true);

        // 6.5) Auto-gain measurement. Taken before Sheen so the polish stage's lift is not
        // compensated away (ADR-0006). The correction is applied after Sheen, which leaves the
        // level that drives Sheen's WARMTH stage unaffected by Auto Gain.
        if auto_gain_enabled {
            let post_rms = rms_linear(buffer.as_slice());
            // A block that still carries bypass audio does not compare like with like.
            if post_rms > 1e-6 && bypass_tail == 0 {
                let target = (pre_rms / post_rms).clamp(AUTO_GAIN_MIN, AUTO_GAIN_MAX);
                self.auto_gain_correction = self.auto_gain_correction * AUTO_GAIN_SMOOTH
                    + target * (1.0 - AUTO_GAIN_SMOOTH);
            }
        } else {
            // Reset to unity so re-enabling starts smoothly from 1.0.
            self.auto_gain_correction = 1.0;
        }

        // 7) Sheen — pinned master-end polish coat. Always last in the
        // chain (post-Punch, pre-master-gain). Param state is forwarded once per
        // buffer; the module compares against its cache and only
        // regenerates filter coefficients when a slider actually moved.
        //
        // We use `.value()` not `.smoothed.next()` because `next()`
        // advances only ONE sample per call, and we call it once per
        // buffer — so the smoother takes ~240 buffers to reach a new
        // target (perceptually unresponsive). Filter biquad state acts
        // as the per-sample smoother; param-level snapping into a fresh
        // set of coefficients is fine for a slow user-drag rate.
        #[cfg(feature = "sheen")]
        {
            self.aim_slot(params::SHEEN_TRIM);
            self.sheen.update_parameters(
                self.module_off(params::SHEEN_TRIM),
                self.params.sheen.sheen_body_db.value(),
                self.params.sheen.sheen_body_bypass.value(),
                self.params.sheen.sheen_presence_db.value(),
                self.params.sheen.sheen_presence_bypass.value(),
                self.params.sheen.sheen_air_db.value(),
                self.params.sheen.sheen_air_bypass.value(),
                self.params.sheen.sheen_warmth.value(),
                self.params.sheen.sheen_warmth_bypass.value(),
                self.params.sheen.sheen_warmth_tape_mode.value(),
                self.params.sheen.sheen_width.value(),
                self.params.sheen.sheen_width_bypass.value(),
            );
            // Outside the Auto Gain measurement, so Sheen's trims stay audible.
            self.retarget_trims(params::SHEEN_TRIM);
            self.capture_slot(params::SHEEN_TRIM, buffer);
            self.trim_ramps[params::SHEEN_TRIM].input.apply(buffer);
            #[cfg(feature = "gui")]
            self.watch_pre(watch, metering::SHEEN_CODE, buffer);
            self.sheen.process(buffer);
            self.trim_ramps[params::SHEEN_TRIM].output.apply(buffer);
            self.resolve_slot(params::SHEEN_TRIM, buffer);
            #[cfg(feature = "gui")]
            self.watch_post(watch, metering::SHEEN_CODE, buffer);
            {
                use std::sync::atomic::Ordering;
                let level = self.sheen.get_warmth_saturation_level();
                self.sheen_sat_data
                    .value
                    .store(level.to_bits(), Ordering::Relaxed);
            }
        }

        // 8) Auto-gain correction (before master trim so it doesn't fight the user's gain knob).
        // Fed while off too, so that switching it ramps.
        let auto_gain = if auto_gain_enabled {
            let trim = self.params.global.input_gain.smoothed.previous_value();
            (self.auto_gain_correction / trim).clamp(AUTO_GAIN_MIN, AUTO_GAIN_MAX)
        } else {
            1.0
        };
        self.auto_gain_ramp.begin(auto_gain, buffer.samples());
        for channel_samples in buffer.iter_samples() {
            let gain = self.auto_gain_ramp.advance();
            for sample in channel_samples {
                *sample *= gain;
            }
        }
        self.auto_gain_ramp.finish();

        // 9) Master output trim (intentional user gain, always last).
        for channel_samples in buffer.iter_samples() {
            let gain = self.params.global.gain.smoothed.next();
            for sample in channel_samples {
                *sample *= gain;
            }
        }

        self.global_aligned.resolve(buffer, latency);

        #[cfg(feature = "gui")]
        self.meter_end(watch, true, buffer);

        #[cfg(feature = "diagnostics")]
        self.spectrum_data
            .probe
            .note_stage_peak(8, diagnostics::peak(buffer.as_slice_immutable()));

        self.end_module_block(buffer.samples());
        ProcessStatus::Normal
    }
}

impl ClapPlugin for BusChannelStrip {
    // FROZEN: this ID and `VST3_CLASS_ID` below shipped in v1.0.0 as placeholders. Hosts
    // identify the plugin by them, so changing either makes every saved session show the
    // plugin as missing. Leave them alone unless a breaking release is intended.
    const CLAP_ID: &'static str = "com.your-domain.your-plugin-name (use underscores)";
    const CLAP_DESCRIPTION: Option<&'static str> = Some(
        "Bus channel strip: EQ, compressor, Pultec EQ, dynamic EQ, transformer, Haas widener, Punch clipper, Sheen polish",
    );
    const CLAP_MANUAL_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_SUPPORT_URL: Option<&'static str> =
        Some("https://github.com/fsecada01/bus_channel_strip/issues");

    // Don't forget to change these features
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo];
}

impl Vst3Plugin for BusChannelStrip {
    const VST3_CLASS_ID: [u8; 16] = *b"Exactly16Chars!!";

    // And also don't forget to change these categories
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

nice_export_clap!(BusChannelStrip);
nice_export_vst3!(BusChannelStrip);
