// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! The graph in a module's detailed view: the signal after the module filled, the signal before it as an
//! outline. The FFT runs here, on the GUI thread, from the tap rings in [`crate::metering`]. For an
//! EQ the audio is drawn grey and the curve of its settings goes on top.

use crate::eq_curve::EqCurve;
use crate::metering::Taps;
use crate::spectral;
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;
use vizia_plug::vizia::prelude::*;
use vizia_plug::vizia::vg;

/// Bottom and top of the display, dBFS.
const FLOOR_DB: f32 = -90.0;
const TOP_DB: f32 = 0.0;
/// Time constant of the display smoothing, seconds, so it does not change with the frame rate.
const SMOOTHING_S: f32 = 0.12;
/// Columns drawn across the graph.
const COLUMNS: usize = 160;
/// Frequencies marked with a vertical line.
const GRID_HZ: [f32; 3] = [100.0, 1_000.0, 10_000.0];

struct Analysis {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// Smoothed magnitudes, linear with 1.0 = a full-scale sine.
    pre: Vec<f32>,
    post: Vec<f32>,
    last_frame: Instant,
}

impl Analysis {
    fn new() -> Self {
        let size = spectral::FFT_SIZE;
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
        let window = (0..size)
            .map(|i| {
                let phase = std::f32::consts::TAU * i as f32 / size as f32;
                0.5 - 0.5 * phase.cos()
            })
            .collect();
        Self {
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            pre: vec![0.0; spectral::SPECTRUM_BINS],
            post: vec![0.0; spectral::SPECTRUM_BINS],
            last_frame: Instant::now(),
        }
    }

    /// Windows and transforms `self.input`, then moves the pre or post magnitudes towards the
    /// result by `blend`.
    fn transform(&mut self, post: bool, blend: f32) {
        for (sample, window) in self.input.iter_mut().zip(&self.window) {
            *sample *= window;
        }
        if self
            .fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
            .is_err()
        {
            return;
        }
        // A Hann-windowed sine of amplitude 1 peaks at size / 4.
        let scale = 4.0 / spectral::FFT_SIZE as f32;
        let smoothed = if post { &mut self.post } else { &mut self.pre };
        for (value, bin) in smoothed.iter_mut().zip(&self.output) {
            let magnitude = bin.norm() * scale;
            *value += (magnitude - *value) * blend;
        }
    }

    /// Takes the newest audio from the taps, if there is enough of it.
    fn update(&mut self, taps: &Taps) {
        let elapsed = self.last_frame.elapsed().as_secs_f32();
        self.last_frame = Instant::now();
        let blend = 1.0 - (-elapsed / SMOOTHING_S).exp();
        if taps.latest_pre(&mut self.input) {
            self.transform(false, blend);
        }
        if taps.latest_post(&mut self.input) {
            self.transform(true, blend);
        }
    }
}

/// Height of a magnitude within the graph, 0.0 at the floor and 1.0 at the top.
fn level_frac(magnitude: f32) -> f32 {
    let db = 20.0 * magnitude.max(1e-9).log10();
    ((db - FLOOR_DB) / (TOP_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

pub struct SpectrumGraph {
    taps: Arc<Taps>,
    sample_rate: Arc<spectral::LevelMeterData>,
    accent: Color,
    curve: Option<EqCurve>,
    analysis: RefCell<Analysis>,
}

impl SpectrumGraph {
    pub fn new(
        cx: &mut Context,
        taps: Arc<Taps>,
        sample_rate: Arc<spectral::LevelMeterData>,
        accent: Color,
        curve: Option<EqCurve>,
    ) -> Handle<'_, Self> {
        Self {
            taps,
            sample_rate,
            accent,
            curve,
            analysis: RefCell::new(Analysis::new()),
        }
        .build(cx, |_| {})
    }
}

impl View for SpectrumGraph {
    fn element(&self) -> Option<&'static str> {
        Some("spectrum-graph")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let bounds = cx.bounds();
        // Hidden: do no work and ask for no further frames.
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }
        let mut analysis = self.analysis.borrow_mut();
        analysis.update(&self.taps);

        let sample_rate = spectral::display_sample_rate(f32::from_bits(
            self.sample_rate.value.load(Ordering::Relaxed),
        ));

        let mut paint = vg::Paint::default();
        paint.set_anti_alias(true);
        paint.set_style(vg::PaintStyle::Fill);
        paint.set_color(vg::Color::from_argb(255, 10, 13, 18));
        canvas.draw_rect(
            vg::Rect::from_xywh(bounds.x, bounds.y, bounds.w, bounds.h),
            &paint,
        );

        paint.set_style(vg::PaintStyle::Stroke);
        paint.set_stroke_width(1.0);
        paint.set_color(vg::Color::from_argb(40, 255, 255, 255));
        for hz in GRID_HZ {
            let x = bounds.x + spectral::freq_to_x_frac(hz, sample_rate) * bounds.w;
            canvas.draw_line((x, bounds.y), (x, bounds.y + bounds.h), &paint);
        }
        // With a curve, a line every 6 dB of EQ gain; without, every 18 dB below full scale.
        let steps = self
            .curve
            .as_ref()
            .map_or(5, |curve| (curve.range_db() / 3.0) as usize);
        for step in 1..steps {
            let y = bounds.y + bounds.h * step as f32 / steps as f32;
            canvas.draw_line((bounds.x, y), (bounds.x + bounds.w, y), &paint);
        }

        let column_point = |bins: &[f32], column: usize| {
            let frac = column as f32 / COLUMNS as f32;
            let next = (column + 1) as f32 / COLUMNS as f32;
            let magnitude = spectral::column_magnitude(
                bins,
                spectral::x_frac_to_freq(frac, sample_rate),
                spectral::x_frac_to_freq(next.min(1.0), sample_rate),
                sample_rate,
            );
            (
                bounds.x + frac * bounds.w,
                bounds.y + bounds.h * (1.0 - level_frac(magnitude)),
            )
        };

        // After the module: filled.
        let mut fill = vg::PathBuilder::new();
        fill.move_to((bounds.x, bounds.y + bounds.h));
        for column in 0..=COLUMNS {
            fill.line_to(column_point(&analysis.post, column));
        }
        fill.line_to((bounds.x + bounds.w, bounds.y + bounds.h));
        fill.close();
        paint.set_style(vg::PaintStyle::Fill);
        let accent =
            |alpha| vg::Color::from_argb(alpha, self.accent.r(), self.accent.g(), self.accent.b());
        paint.set_color(match self.curve {
            Some(_) => vg::Color::from_argb(45, 200, 208, 220),
            None => accent(120),
        });
        canvas.draw_path(&fill.detach(), &paint);

        // Before the module: outline.
        let mut outline = vg::PathBuilder::new();
        outline.move_to(column_point(&analysis.pre, 0));
        for column in 1..=COLUMNS {
            outline.line_to(column_point(&analysis.pre, column));
        }
        paint.set_style(vg::PaintStyle::Stroke);
        paint.set_stroke_width(1.5 * cx.scale_factor());
        let outline_alpha = if self.curve.is_some() { 70 } else { 230 };
        paint.set_color(vg::Color::from_argb(outline_alpha, 230, 236, 244));
        canvas.draw_path(&outline.detach(), &paint);

        if let Some(curve) = &self.curve {
            let zero_y = bounds.y + bounds.h * 0.5;
            let point = |column: usize| {
                let frac = column as f32 / COLUMNS as f32;
                let hz = spectral::x_frac_to_freq(frac, sample_rate);
                let height = curve.height_frac(curve.db(sample_rate, hz));
                (
                    bounds.x + frac * bounds.w,
                    bounds.y + bounds.h * (1.0 - height),
                )
            };
            let mut area = vg::PathBuilder::new();
            let mut line = vg::PathBuilder::new();
            area.move_to((bounds.x, zero_y));
            for column in 0..=COLUMNS {
                let at = point(column);
                area.line_to(at);
                if column == 0 {
                    line.move_to(at);
                } else {
                    line.line_to(at);
                }
            }
            area.line_to((bounds.x + bounds.w, zero_y));
            area.close();

            paint.set_stroke_width(1.0);
            paint.set_color(vg::Color::from_argb(90, 255, 255, 255));
            canvas.draw_line((bounds.x, zero_y), (bounds.x + bounds.w, zero_y), &paint);

            // A switched-off EQ keeps its shape, in grey, with nothing filled.
            if curve.is_active() {
                paint.set_style(vg::PaintStyle::Fill);
                paint.set_color(accent(70));
                canvas.draw_path(&area.detach(), &paint);
                paint.set_color(accent(255));
            } else {
                paint.set_color(vg::Color::from_argb(150, 140, 146, 156));
            }
            paint.set_style(vg::PaintStyle::Stroke);
            paint.set_stroke_width(2.5 * cx.scale_factor());
            canvas.draw_path(&line.detach(), &paint);
        }

        cx.needs_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_scale_sine_reads_at_the_top_of_the_graph() {
        let mut analysis = Analysis::new();
        let bin = 64.0;
        for (i, sample) in analysis.input.iter_mut().enumerate() {
            *sample = (std::f32::consts::TAU * bin * i as f32 / spectral::FFT_SIZE as f32).sin();
        }
        analysis.transform(true, 1.0);
        let peak = analysis.post.iter().copied().fold(0.0_f32, f32::max);
        assert!((peak - 1.0).abs() < 0.01, "peak {peak}");
        assert!((level_frac(peak) - 1.0).abs() < 0.01);
    }

    #[test]
    fn silence_sits_on_the_floor() {
        assert_eq!(level_frac(0.0), 0.0);
    }
}
