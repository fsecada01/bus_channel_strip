// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! The popover pictures of the modules that are not equalisers: what their settings do, drawn from
//! [`crate::preview`]. A picture is measured again only when the settings behind it change, and the
//! audio running through the module is shown on top where that says something.

use crate::level_meter::{fill, rgb, Pen};
use crate::metering::{Meters, Taps};
use crate::preview::{
    CompressorSettings, HaasPicture, HaasSettings, PunchPicture, PunchSettings, TransformerPicture,
    TransformerSettings, CLIP_MAX_DB, CLIP_MIN_DB, COMP_MIN_DB, HARMONIC_FLOOR_DB,
};
use crate::BusChannelStripParams;
use std::cell::RefCell;
use std::sync::Arc;
use vizia_plug::vizia::prelude::*;
use vizia_plug::vizia::vg;

/// Samples the live compressor dot is read from.
const DOT_SAMPLES: usize = 2048;
/// Top of the compressor's output axis, dBFS, leaving room for make-up gain.
const COMP_TOP_DB: f32 = 12.0;

/// A plot area inside the graph.
#[derive(Clone, Copy)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Area {
    fn point(self, x_frac: f32, y_frac: f32) -> (f32, f32) {
        (
            self.x + self.w * x_frac.clamp(0.0, 1.0),
            self.y + self.h * (1.0 - y_frac.clamp(0.0, 1.0)),
        )
    }
}

fn stroke(canvas: &Canvas, points: &[(f32, f32)], width: f32, color: vg::Color) {
    let Some((first, rest)) = points.split_first() else {
        return;
    };
    let mut path = vg::PathBuilder::new();
    path.move_to(*first);
    for &point in rest {
        path.line_to(point);
    }
    let mut paint = vg::Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(vg::PaintStyle::Stroke);
    paint.set_stroke_width(width);
    paint.set_color(color);
    canvas.draw_path(&path.detach(), &paint);
}

fn grid() -> vg::Color {
    vg::Color::from_argb(40, 255, 255, 255)
}

fn quiet_text() -> vg::Color {
    rgb(150, 160, 175)
}

fn off_color() -> vg::Color {
    vg::Color::from_argb(170, 140, 146, 156)
}

/// The module's colour, or grey while it is switched off.
fn line_color(accent: Color, active: bool) -> vg::Color {
    if active {
        rgb(accent.r(), accent.g(), accent.b())
    } else {
        off_color()
    }
}

/// Dark background; returns the whole graph area.
fn background(canvas: &Canvas, bounds: BoundingBox) -> Area {
    fill(
        canvas,
        bounds.x,
        bounds.y,
        bounds.w,
        bounds.h,
        rgb(10, 13, 18),
    );
    Area {
        x: bounds.x,
        y: bounds.y,
        w: bounds.w,
        h: bounds.h,
    }
}

/// Splits off a title line and returns the plot under it.
fn titled(canvas: &Canvas, pen: &Pen, area: Area, title: &str, s: f32) -> Area {
    pen.draw(
        canvas,
        title,
        (area.x + 4.0 * s, area.y + 11.0 * s),
        10.0 * s,
        0.0,
        quiet_text(),
    );
    Area {
        x: area.x + 6.0 * s,
        y: area.y + 16.0 * s,
        w: (area.w - 12.0 * s).max(1.0),
        h: (area.h - 20.0 * s).max(1.0),
    }
}

/// Keeps the last measurement and replaces it when the settings change.
struct Cache<S, P>(RefCell<Option<(S, P)>>);

impl<S: Copy + PartialEq, P> Cache<S, P> {
    fn new() -> Self {
        Self(RefCell::new(None))
    }

    fn with<R>(&self, settings: S, measure: impl FnOnce(S) -> P, draw: impl FnOnce(&P) -> R) -> R {
        let mut held = self.0.borrow_mut();
        let picture = match held.take() {
            Some((previous, picture)) if previous == settings => picture,
            _ => measure(settings),
        };
        let result = draw(&picture);
        *held = Some((settings, picture));
        result
    }
}

// -- Compressor ---------------------------------------------------------------

/// The compressor's module code, for its trims.
const COMPRESSOR_CODE: usize = 1;

/// Output level against input level, with a dot for the audio.
pub struct CompressorGraph {
    params: Arc<BusChannelStripParams>,
    taps: Arc<Taps>,
    accent: Color,
    pen: Pen,
    cache: Cache<CompressorSettings, Vec<(f32, f32)>>,
    samples: RefCell<Vec<f32>>,
    dot: RefCell<Option<(f32, f32)>>,
}

impl CompressorGraph {
    pub fn new(
        cx: &mut Context,
        params: Arc<BusChannelStripParams>,
        taps: Arc<Taps>,
        accent: Color,
    ) -> Handle<'_, Self> {
        Self {
            params,
            taps,
            accent,
            pen: Pen::new(),
            cache: Cache::new(),
            samples: RefCell::new(vec![0.0; DOT_SAMPLES]),
            dot: RefCell::new(None),
        }
        .build(cx, |_| {})
    }

    /// Peaks of the newest audio into and out of the compressor.
    fn read_dot(&self) {
        let mut samples = self.samples.borrow_mut();
        let peak_db = |samples: &[f32]| {
            20.0 * samples
                .iter()
                .fold(1e-6_f32, |peak, x| peak.max(x.abs()))
                .log10()
        };
        if !self.taps.latest_pre(&mut samples) {
            return;
        }
        let input = peak_db(&samples);
        if !self.taps.latest_post(&mut samples) {
            return;
        }
        // POST is taken after the OUT trim, and the curve is the compressor alone.
        let bypassed = self.params.module_bypassed(COMPRESSOR_CODE);
        let (_, trim) = self.params.trim(COMPRESSOR_CODE).targets_db(bypassed);
        let output = peak_db(&samples) - trim;
        *self.dot.borrow_mut() = (input > COMP_MIN_DB).then_some((input, output));
    }
}

impl View for CompressorGraph {
    fn element(&self) -> Option<&'static str> {
        Some("spectrum-graph")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let bounds = cx.bounds();
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }
        let s = cx.scale_factor();
        let whole = background(canvas, bounds);
        let area = Area {
            x: whole.x + 28.0 * s,
            y: whole.y + 6.0 * s,
            w: (whole.w - 36.0 * s).max(1.0),
            h: (whole.h - 20.0 * s).max(1.0),
        };
        let x_frac = |db: f32| (db - COMP_MIN_DB) / -COMP_MIN_DB;
        let y_frac = |db: f32| (db - COMP_MIN_DB) / (COMP_TOP_DB - COMP_MIN_DB);

        for mark in [-48.0, -36.0, -24.0, -12.0, 0.0] {
            let (x, bottom) = area.point(x_frac(mark), 0.0);
            stroke(canvas, &[(x, area.y), (x, bottom)], 1.0, grid());
            let (left, y) = area.point(0.0, y_frac(mark));
            stroke(canvas, &[(left, y), (left + area.w, y)], 1.0, grid());
            let label = format!("{mark:.0}");
            self.pen.draw(
                canvas,
                &label,
                (x, bottom + 11.0 * s),
                9.0 * s,
                0.5,
                quiet_text(),
            );
            self.pen.draw(
                canvas,
                &label,
                (left - 4.0 * s, y + 3.0 * s),
                9.0 * s,
                1.0,
                quiet_text(),
            );
        }
        // Where the curve would run if nothing happened.
        stroke(
            canvas,
            &[
                area.point(0.0, y_frac(COMP_MIN_DB)),
                area.point(1.0, y_frac(0.0)),
            ],
            s,
            vg::Color::from_argb(110, 255, 255, 255),
        );

        let active = !self.params.buttercomp2.comp_bypass.value();
        self.cache.with(
            CompressorSettings::read(&self.params),
            CompressorSettings::curve,
            |curve| {
                let points: Vec<_> = curve
                    .iter()
                    .map(|&(input, output)| area.point(x_frac(input), y_frac(output)))
                    .collect();
                stroke(canvas, &points, 2.5 * s, line_color(self.accent, active));
            },
        );

        self.read_dot();
        if let Some((input, output)) = *self.dot.borrow() {
            let mut paint = vg::Paint::default();
            paint.set_anti_alias(true);
            paint.set_color(rgb(240, 244, 248));
            canvas.draw_circle(area.point(x_frac(input), y_frac(output)), 4.0 * s, &paint);
        }

        cx.needs_redraw();
    }
}

// -- Punch --------------------------------------------------------------------

/// The clipping curve beside a drum hit before and after the module.
pub struct PunchGraph {
    params: Arc<BusChannelStripParams>,
    accent: Color,
    pen: Pen,
    cache: Cache<PunchSettings, PunchPicture>,
}

impl PunchGraph {
    pub fn new(
        cx: &mut Context,
        params: Arc<BusChannelStripParams>,
        accent: Color,
    ) -> Handle<'_, Self> {
        Self {
            params,
            accent,
            pen: Pen::new(),
            cache: Cache::new(),
        }
        .build(cx, |_| {})
    }
}

impl View for PunchGraph {
    fn element(&self) -> Option<&'static str> {
        Some("spectrum-graph")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let bounds = cx.bounds();
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }
        let s = cx.scale_factor();
        let whole = background(canvas, bounds);
        let left = Area {
            w: whole.w * 0.42,
            ..whole
        };
        let right = Area {
            x: whole.x + left.w,
            w: whole.w - left.w,
            ..whole
        };
        let curve = titled(canvas, &self.pen, left, "CLIP CURVE", s);
        let hit = titled(
            canvas,
            &self.pen,
            right,
            "DRUM HIT  \u{b7}  grey in, colour out",
            s,
        );

        let frac = |db: f32| (db - CLIP_MIN_DB) / (CLIP_MAX_DB - CLIP_MIN_DB);
        for mark in [-18.0, -12.0, -6.0, 0.0] {
            stroke(
                canvas,
                &[curve.point(frac(mark), 0.0), curve.point(frac(mark), 1.0)],
                1.0,
                grid(),
            );
            stroke(
                canvas,
                &[curve.point(0.0, frac(mark)), curve.point(1.0, frac(mark))],
                1.0,
                grid(),
            );
        }
        stroke(
            canvas,
            &[curve.point(0.0, 0.0), curve.point(1.0, 1.0)],
            s,
            vg::Color::from_argb(110, 255, 255, 255),
        );

        let active = !self.params.punch.punch_bypass.value();
        let color = line_color(self.accent, active);
        self.cache.with(
            PunchSettings::read(&self.params),
            PunchSettings::picture,
            |picture| {
                let points: Vec<_> = picture
                    .clip
                    .iter()
                    .map(|&(input, output)| curve.point(frac(input), frac(output)))
                    .collect();
                stroke(canvas, &points, 2.5 * s, color);

                // Both traces mirrored about the centre line, on one scale.
                let columns = picture.before.len().max(2) - 1;
                let trace = |envelope: &[f32], sign: f32| -> Vec<(f32, f32)> {
                    envelope
                        .iter()
                        .enumerate()
                        .map(|(i, &level)| {
                            hit.point(i as f32 / columns as f32, 0.5 + sign * level * 0.5)
                        })
                        .collect()
                };
                let mut body = vg::PathBuilder::new();
                body.move_to(hit.point(0.0, 0.5));
                for point in trace(&picture.after, 1.0) {
                    body.line_to(point);
                }
                for point in trace(&picture.after, -1.0).into_iter().rev() {
                    body.line_to(point);
                }
                body.close();
                let mut paint = vg::Paint::default();
                paint.set_anti_alias(true);
                paint.set_color(vg::Color::from_argb(150, color.r(), color.g(), color.b()));
                canvas.draw_path(&body.detach(), &paint);
                for sign in [1.0, -1.0] {
                    stroke(
                        canvas,
                        &trace(&picture.before, sign),
                        1.5 * s,
                        vg::Color::from_argb(210, 230, 236, 244),
                    );
                }
            },
        );

        cx.needs_redraw();
    }
}

// -- Transformer --------------------------------------------------------------

/// The saturation shape beside the harmonics it adds to a tone.
pub struct TransformerGraph {
    params: Arc<BusChannelStripParams>,
    accent: Color,
    pen: Pen,
    cache: Cache<TransformerSettings, TransformerPicture>,
}

impl TransformerGraph {
    pub fn new(
        cx: &mut Context,
        params: Arc<BusChannelStripParams>,
        accent: Color,
    ) -> Handle<'_, Self> {
        Self {
            params,
            accent,
            pen: Pen::new(),
            cache: Cache::new(),
        }
        .build(cx, |_| {})
    }
}

impl View for TransformerGraph {
    fn element(&self) -> Option<&'static str> {
        Some("spectrum-graph")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let bounds = cx.bounds();
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }
        let s = cx.scale_factor();
        let whole = background(canvas, bounds);
        let left = Area {
            w: whole.w * 0.48,
            ..whole
        };
        let right = Area {
            x: whole.x + left.w,
            w: whole.w - left.w,
            ..whole
        };
        let shape = titled(canvas, &self.pen, left, "SHAPE  \u{b7}  in \u{2192} out", s);
        let mut bars = titled(canvas, &self.pen, right, "ADDED HARMONICS, dB", s);
        // Room for the harmonic numbers under the bars.
        bars.h = (bars.h - 12.0 * s).max(1.0);

        // Input runs -1 to 1; output to 1.5 either side, so added level still fits.
        let x_frac = |v: f32| 0.5 + v * 0.5;
        let y_frac = |v: f32| 0.5 + v / 3.0;
        stroke(
            canvas,
            &[shape.point(0.5, 0.0), shape.point(0.5, 1.0)],
            1.0,
            grid(),
        );
        stroke(
            canvas,
            &[shape.point(0.0, 0.5), shape.point(1.0, 0.5)],
            1.0,
            grid(),
        );
        stroke(
            canvas,
            &[
                shape.point(0.0, y_frac(-1.0)),
                shape.point(1.0, y_frac(1.0)),
            ],
            s,
            vg::Color::from_argb(110, 255, 255, 255),
        );

        let level = |db: f32| (db - HARMONIC_FLOOR_DB) / -HARMONIC_FLOOR_DB;
        for mark in [-80.0, -60.0, -40.0, -20.0] {
            stroke(
                canvas,
                &[bars.point(0.0, level(mark)), bars.point(1.0, level(mark))],
                1.0,
                grid(),
            );
            let (x, y) = bars.point(1.0, level(mark));
            self.pen.draw(
                canvas,
                &format!("{mark:.0}"),
                (x, y - 2.0 * s),
                8.0 * s,
                1.0,
                quiet_text(),
            );
        }

        let active = !self.params.transformer.transformer_bypass.value();
        let color = line_color(self.accent, active);
        self.cache.with(
            TransformerSettings::read(&self.params),
            TransformerSettings::picture,
            |picture| {
                let points: Vec<_> = picture
                    .shape
                    .iter()
                    .map(|&(input, output)| shape.point(x_frac(input), y_frac(output)))
                    .collect();
                stroke(canvas, &points, 2.5 * s, color);

                let slot = bars.w / picture.harmonics_db.len() as f32;
                for (i, &db) in picture.harmonics_db.iter().enumerate() {
                    let x = bars.x + i as f32 * slot;
                    let (_, top) = bars.point(0.0, level(db));
                    fill(
                        canvas,
                        x + slot * 0.2,
                        top,
                        slot * 0.5,
                        bars.y + bars.h - top,
                        color,
                    );
                    self.pen.draw(
                        canvas,
                        &format!("{}", i + 2),
                        (x + slot * 0.45, bars.y + bars.h + 11.0 * s),
                        9.0 * s,
                        0.5,
                        quiet_text(),
                    );
                }
            },
        );

        cx.needs_redraw();
    }
}

// -- Haas ---------------------------------------------------------------------

/// Bottom and top of the width curve, side level relative to mid, dB.
const WIDTH_MIN_DB: f32 = -30.0;
const WIDTH_MAX_DB: f32 = 18.0;

/// How wide each frequency comes out, and the live stereo correlation.
pub struct HaasGraph {
    params: Arc<BusChannelStripParams>,
    meters: Arc<Meters>,
    accent: Color,
    pen: Pen,
    cache: Cache<HaasSettings, HaasPicture>,
}

impl HaasGraph {
    pub fn new(
        cx: &mut Context,
        params: Arc<BusChannelStripParams>,
        meters: Arc<Meters>,
        accent: Color,
    ) -> Handle<'_, Self> {
        Self {
            params,
            meters,
            accent,
            pen: Pen::new(),
            cache: Cache::new(),
        }
        .build(cx, |_| {})
    }
}

impl View for HaasGraph {
    fn element(&self) -> Option<&'static str> {
        Some("spectrum-graph")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let bounds = cx.bounds();
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }
        let s = cx.scale_factor();
        let whole = background(canvas, bounds);
        let top = Area {
            h: whole.h - 30.0 * s,
            ..whole
        };
        let curve = titled(
            canvas,
            &self.pen,
            top,
            "WIDTH BY FREQUENCY  \u{b7}  higher is wider, grey line is what goes in",
            s,
        );
        let y_frac = |db: f32| (db - WIDTH_MIN_DB) / (WIDTH_MAX_DB - WIDTH_MIN_DB);

        for hz in [100.0, 1_000.0, 10_000.0] {
            let x = crate::spectral::freq_to_x_frac(hz, 48_000.0);
            stroke(
                canvas,
                &[curve.point(x, 0.0), curve.point(x, 1.0)],
                1.0,
                grid(),
            );
        }
        for mark in [-24.0, -12.0, 0.0, 12.0] {
            stroke(
                canvas,
                &[
                    curve.point(0.0, y_frac(mark)),
                    curve.point(1.0, y_frac(mark)),
                ],
                1.0,
                grid(),
            );
        }

        let active = !self.params.haas.haas_bypass.value();
        let color = line_color(self.accent, active);
        self.cache.with(
            HaasSettings::read(&self.params),
            HaasSettings::picture,
            |picture| {
                stroke(
                    canvas,
                    &[
                        curve.point(0.0, y_frac(picture.input_db)),
                        curve.point(1.0, y_frac(picture.input_db)),
                    ],
                    s,
                    vg::Color::from_argb(130, 255, 255, 255),
                );
                let columns = picture.side_over_mid_db.len().max(2) - 1;
                let points: Vec<_> = picture
                    .side_over_mid_db
                    .iter()
                    .enumerate()
                    .map(|(i, &db)| curve.point(i as f32 / columns as f32, y_frac(db)))
                    .collect();
                stroke(canvas, &points, 2.0 * s, color);
            },
        );

        // Live correlation along the bottom.
        let y = whole.y + whole.h - 20.0 * s;
        let x = whole.x + 76.0 * s;
        let width = (whole.w - 126.0 * s).max(1.0);
        let middle = x + width * 0.5;
        self.pen.draw(
            canvas,
            "CORRELATION",
            (whole.x + 4.0 * s, y + 9.0 * s),
            9.0 * s,
            0.0,
            quiet_text(),
        );
        fill(canvas, x, y, width, 10.0 * s, rgb(24, 32, 42));
        let correlation = self.meters.correlation();
        if let Some(value) = correlation {
            let reach = width * 0.5 * value;
            let color = if value >= 0.0 {
                rgb(80, 200, 140)
            } else {
                rgb(232, 70, 60)
            };
            fill(
                canvas,
                middle.min(middle + reach),
                y,
                reach.abs(),
                10.0 * s,
                color,
            );
        }
        fill(canvas, middle, y - 2.0 * s, s, 14.0 * s, quiet_text());
        for (text, at) in [("-1", x), ("0", middle), ("+1", x + width)] {
            self.pen
                .draw(canvas, text, (at, y + 19.0 * s), 8.0 * s, 0.5, quiet_text());
        }
        self.pen.draw(
            canvas,
            &correlation.map_or_else(|| "--".to_string(), |c| format!("{c:+.2}")),
            (whole.x + whole.w - 4.0 * s, y + 9.0 * s),
            10.0 * s,
            1.0,
            rgb(208, 216, 224),
        );

        cx.needs_redraw();
    }
}
