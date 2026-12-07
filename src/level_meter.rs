// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! The level meters on screen: the tall ones beside the IN and OUT faders and the small ones on the
//! module cards. Data and ballistics come from [`crate::metering`].

use crate::metering::{
    peak_db, peak_fall, rms_db, MeterData, MeterScale, Meters, PeakHold, METER_FLOOR_DB, SHEEN_CODE,
};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use vizia_plug::vizia::prelude::*;
use vizia_plug::vizia::vg;

/// How fast a reduction reading falls back, dB per second.
const REDUCTION_FALL_DB_PER_S: f32 = 20.0;
/// Full deflection of the reduction row, dB.
const GR_RANGE_DB: f32 = 24.0;
const CLIP_RANGE_DB: f32 = 12.0;

/// Height of one row of a card meter, logical px.
const ROW_PX: f32 = 11.0;

// -- Drawing helpers ----------------------------------------------------------

pub fn rgb(r: u8, g: u8, b: u8) -> vg::Color {
    vg::Color::from_argb(255, r, g, b)
}

pub fn fill(canvas: &Canvas, x: f32, y: f32, w: f32, h: f32, color: vg::Color) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut paint = vg::Paint::default();
    paint.set_style(vg::PaintStyle::Fill);
    paint.set_color(color);
    canvas.draw_rect(vg::Rect::from_xywh(x, y, w, h), &paint);
}

/// Small text for readouts and axis marks.
pub struct Pen {
    font: Option<vg::Font>,
}

impl Pen {
    pub fn new() -> Self {
        let font = vg::FontMgr::new()
            .legacy_make_typeface(None, vg::FontStyle::normal())
            .map(|face| vg::Font::from_typeface(face, 10.0));
        Self { font }
    }

    /// Draws `text` with its baseline at `y`. `anchor` is 0.0 to start at `x`, 0.5 to centre on it
    /// and 1.0 to end there.
    pub fn draw(
        &self,
        canvas: &Canvas,
        text: &str,
        (x, y): (f32, f32),
        size: f32,
        anchor: f32,
        color: vg::Color,
    ) {
        let Some(font) = &self.font else {
            return;
        };
        let mut font = font.clone();
        font.set_size(size);
        let mut paint = vg::Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(color);
        let width = font.measure_str(text, Some(&paint)).0;
        canvas.draw_str(text, (x - anchor * width, y), &font, &paint);
    }
}

fn zone_colors() -> [vg::Color; 3] {
    [rgb(80, 200, 140), rgb(232, 190, 60), rgb(232, 70, 60)]
}

/// Dimmed copy of a colour.
fn with_alpha(color: vg::Color, alpha: u8) -> vg::Color {
    vg::Color::from_argb(alpha, color.r(), color.g(), color.b())
}

/// The meters bring their own background, so their light text reads on every theme and faceplate.
fn backing(canvas: &Canvas, bounds: BoundingBox) {
    fill(
        canvas,
        bounds.x,
        bounds.y,
        bounds.w,
        bounds.h,
        rgb(14, 18, 24),
    );
}

/// Position of a level along a meter, 0.0 at the floor and 1.0 at full scale.
fn level_frac(db: f32) -> f32 {
    ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0)
}

fn readout(db: f32) -> String {
    if db <= METER_FLOOR_DB {
        "-inf".to_string()
    } else {
        format!("{db:+.1}")
    }
}

/// A meter that has not drawn for this long was off screen.
const OFF_SCREEN: Duration = Duration::from_millis(500);

/// Seconds since the last frame. `None` on the first frame and after the meter was off screen:
/// the peaks that piled up meanwhile are old news.
fn tick(last: &mut Option<Instant>, now: Instant) -> Option<f32> {
    let gap = now.duration_since(last.replace(now)?);
    (gap < OFF_SCREEN).then_some(gap.as_secs_f32())
}

// -- IN and OUT meters --------------------------------------------------------

/// Numbers marked beside the bars, per scale.
fn marks(scale: MeterScale) -> [f32; 7] {
    match scale {
        MeterScale::Dbfs => [0.0, -6.0, -12.0, -18.0, -24.0, -36.0, -48.0],
        MeterScale::K20 => [20.0, 12.0, 4.0, 0.0, -10.0, -20.0, -30.0],
        MeterScale::K14 => [14.0, 8.0, 4.0, 0.0, -10.0, -20.0, -30.0],
        MeterScale::K12 => [12.0, 8.0, 4.0, 0.0, -10.0, -20.0, -30.0],
    }
}

struct StripState {
    shown_db: [f32; 2],
    hold: PeakHold,
    overs: u32,
    last: Option<Instant>,
}

/// Sample peak and RMS of the signal after the IN fader or after the OUT fader. A click on the bars
/// holds the highest peak; a click on the bottom line clears the over counter.
pub struct StripMeter {
    meters: Arc<Meters>,
    output: bool,
    scale: Arc<AtomicU8>,
    pen: Pen,
    state: RefCell<StripState>,
}

impl StripMeter {
    pub fn new(
        cx: &mut Context,
        meters: Arc<Meters>,
        output: bool,
        scale: Arc<AtomicU8>,
    ) -> Handle<'_, Self> {
        Self {
            meters,
            output,
            scale,
            pen: Pen::new(),
            state: RefCell::new(StripState {
                shown_db: [METER_FLOOR_DB; 2],
                hold: PeakHold::default(),
                overs: 0,
                last: None,
            }),
        }
        .build(cx, |_| {})
    }

    fn data(&self) -> &MeterData {
        if self.output {
            &self.meters.output
        } else {
            &self.meters.input
        }
    }
}

impl View for StripMeter {
    fn element(&self) -> Option<&'static str> {
        Some("strip-meter")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event: &WindowEvent, meta| {
            if matches!(window_event, WindowEvent::MouseDown(MouseButton::Left))
                && meta.target == cx.current()
            {
                let bounds = cx.bounds();
                let state = self.state.get_mut();
                if cx.mouse().cursor_y > bounds.y + bounds.h - 14.0 * cx.scale_factor() {
                    state.overs = 0;
                } else {
                    state.hold.click();
                }
            }
        });
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let bounds = cx.bounds();
        // Hidden: do no work and ask for no further frames.
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }
        let s = cx.scale_factor();
        let scale = MeterScale::from_code(self.scale.load(Ordering::Relaxed));
        let mut state = self.state.borrow_mut();

        let seconds = tick(&mut state.last, Instant::now()).unwrap_or_else(|| {
            // The over counter and a held-for-good peak survive: they last until clicked.
            self.data().take_peak();
            state.shown_db = [METER_FLOOR_DB; 2];
            if !state.hold.infinite {
                state.hold = PeakHold::default();
            }
            0.0
        });
        let peaks = self.data().take_peak().map(peak_db);
        for (shown, &peak) in state.shown_db.iter_mut().zip(&peaks) {
            *shown = peak_fall(*shown, peak, seconds);
        }
        state.hold.update(peaks[0].max(peaks[1]), seconds);
        state.overs += self.data().take_overs();
        let rms = self.data().mean_square().map(rms_db);
        backing(canvas, bounds);

        // Room above for the held peak and its gap to the top mark.
        let top = bounds.y + 22.0 * s;
        let height = (bounds.h - 38.0 * s).max(1.0);
        let y_of = |db: f32| top + height * (1.0 - level_frac(db));
        let bar_w = 6.0 * s;
        let bars_x = bounds.x + bounds.w - 2.0 * bar_w - 3.0 * s;
        let (loud, too_loud) = scale.zone_limits();
        let zones = [
            (METER_FLOOR_DB, loud),
            (loud, too_loud),
            (too_loud, 0.0_f32),
        ];

        for channel in 0..2 {
            let x = bars_x + channel as f32 * (bar_w + s);
            fill(canvas, x, top, bar_w, height, rgb(34, 44, 56));
            for (&(from, to), color) in zones.iter().zip(zone_colors()) {
                // Peak dim, RMS solid on top of it.
                for (value, color) in [
                    (state.shown_db[channel], with_alpha(color, 110)),
                    (rms[channel], color),
                ] {
                    let reach = value.min(to);
                    if reach > from {
                        fill(
                            canvas,
                            x,
                            y_of(reach),
                            bar_w,
                            y_of(from) - y_of(reach),
                            color,
                        );
                    }
                }
            }
        }

        for mark in marks(scale) {
            let db = mark + scale.zero_dbfs();
            let y = y_of(db);
            let zero = mark == 0.0;
            let color = if zero {
                rgb(240, 244, 248)
            } else {
                rgb(150, 160, 175)
            };
            fill(canvas, bars_x - 4.0 * s, y, 3.0 * s, s, color);
            self.pen.draw(
                canvas,
                &format!("{mark:.0}"),
                (bars_x - 5.0 * s, y + 3.0 * s),
                9.0 * s,
                1.0,
                color,
            );
        }

        if state.hold.db > METER_FLOOR_DB {
            fill(
                canvas,
                bars_x,
                y_of(state.hold.db),
                2.0 * bar_w + s,
                1.5 * s,
                rgb(240, 244, 248),
            );
        }

        let centre = bounds.x + bounds.w * 0.5;
        let hold_text = if state.hold.db <= METER_FLOOR_DB {
            "-inf".to_string()
        } else {
            format!("{:+.1}", scale.reading(state.hold.db))
        };
        let hold_color = if state.hold.infinite {
            rgb(232, 190, 60)
        } else {
            rgb(208, 216, 224)
        };
        self.pen.draw(
            canvas,
            &hold_text,
            (centre, bounds.y + 10.0 * s),
            10.0 * s,
            0.5,
            hold_color,
        );
        let over_color = if state.overs > 0 {
            rgb(232, 70, 60)
        } else {
            rgb(120, 128, 140)
        };
        self.pen.draw(
            canvas,
            &format!("OVR {}", state.overs.min(999)),
            (centre, bounds.y + bounds.h - 3.0 * s),
            9.0 * s,
            0.5,
            over_color,
        );

        cx.needs_redraw();
    }
}

// -- Card meters --------------------------------------------------------------

/// What a card shows under its IN and OUT rows.
#[derive(Clone, Copy, PartialEq)]
enum Extra {
    Nothing,
    /// Gain or clip reduction.
    Reduction {
        label: &'static str,
        range_db: f32,
    },
    Correlation,
}

impl Extra {
    fn for_code(code: usize) -> Self {
        use crate::{module_type_index, ModuleType};
        if code == SHEEN_CODE {
            Self::Nothing
        } else if code == module_type_index(ModuleType::ButterComp2) {
            Self::Reduction {
                label: "GR",
                range_db: GR_RANGE_DB,
            }
        } else if code == module_type_index(ModuleType::Punch) {
            Self::Reduction {
                label: "CLIP",
                range_db: CLIP_RANGE_DB,
            }
        } else if code == module_type_index(ModuleType::Haas) {
            Self::Correlation
        } else {
            Self::Nothing
        }
    }
}

struct CardState {
    /// IN left and right, OUT left and right.
    shown_db: [f32; 4],
    holds: [PeakHold; 2],
    reduction: f32,
    reduction_hold: PeakHold,
    last: Option<Instant>,
}

impl Default for CardState {
    fn default() -> Self {
        Self {
            shown_db: [METER_FLOOR_DB; 4],
            holds: [PeakHold::default(); 2],
            reduction: 0.0,
            reduction_hold: PeakHold::default(),
            last: None,
        }
    }
}

/// Which row of a module's meter is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MeterRows {
    In,
    Out,
    /// Reduction or stereo correlation.
    Extra,
}

/// Peak levels into and out of one module, with its reduction or stereo correlation.
pub struct CardMeter {
    meters: Arc<Meters>,
    code: usize,
    extra: Extra,
    rows: MeterRows,
    pen: Pen,
    state: RefCell<CardState>,
}

impl CardMeter {
    /// Whether module `code` reads a reduction or a correlation besides its levels.
    pub fn has_extra(code: usize) -> bool {
        Extra::for_code(code) != Extra::Nothing
    }

    /// Builds one row of the meter of module `code`. It has no backing: its holder provides one.
    pub fn rows(
        cx: &mut Context,
        meters: Arc<Meters>,
        code: usize,
        rows: MeterRows,
    ) -> Handle<'_, Self> {
        Self {
            meters,
            code,
            extra: Extra::for_code(code),
            rows,
            pen: Pen::new(),
            state: RefCell::default(),
        }
        .build(cx, |_| {})
        .height(Pixels(ROW_PX))
        .width(Stretch(1.0))
    }
}

impl View for CardMeter {
    fn element(&self) -> Option<&'static str> {
        Some("card-meter")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let bounds = cx.bounds();
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }
        let s = cx.scale_factor();
        let meter = &self.meters.modules[self.code.min(SHEEN_CODE)];
        let mut state = self.state.borrow_mut();
        let now = Instant::now();
        let rows = self.rows;
        let has_in = rows == MeterRows::In;
        let has_out = rows == MeterRows::Out;
        let has_extra = rows == MeterRows::Extra;
        // Each instance consumes only what it draws, so rows do not steal from one another.
        let seconds = tick(&mut state.last, now).unwrap_or_else(|| {
            if has_in {
                meter.pre.take_peak();
            }
            if has_out {
                meter.post.take_peak();
            }
            if has_extra {
                meter.reduction_db.take();
            }
            *state = CardState {
                last: Some(now),
                ..CardState::default()
            };
            0.0
        });

        let bar_x = bounds.x + 32.0 * s;
        let bar_w = (bounds.w - 76.0 * s).max(1.0);
        let text_x = bounds.x + bounds.w - 3.0 * s;
        let label_color = rgb(160, 170, 185);
        let value_color = rgb(208, 216, 224);
        let row_y = bounds.y;
        let label = |text: &str| {
            self.pen.draw(
                canvas,
                text,
                (bounds.x + 3.0 * s, row_y + 9.0 * s),
                9.0 * s,
                0.0,
                label_color,
            );
        };
        let value = |text: &str| {
            self.pen.draw(
                canvas,
                text,
                (text_x, row_y + 9.0 * s),
                10.0 * s,
                1.0,
                value_color,
            );
        };

        let [green, amber, red] = zone_colors();
        for (side, (name, data, wanted)) in
            [("IN", &meter.pre, has_in), ("OUT", &meter.post, has_out)]
                .into_iter()
                .enumerate()
        {
            if !wanted {
                continue;
            }
            let peaks = data.take_peak().map(peak_db);
            state.holds[side].update(peaks[0].max(peaks[1]), seconds);
            label(name);
            for (channel, &peak) in peaks.iter().enumerate() {
                let slot = side * 2 + channel;
                state.shown_db[slot] = peak_fall(state.shown_db[slot], peak, seconds);
                let shown = state.shown_db[slot];
                let y = row_y + (1.0 + channel as f32 * 5.0) * s;
                fill(canvas, bar_x, y, bar_w, 4.0 * s, rgb(34, 44, 56));
                let color = if shown > -0.1 {
                    red
                } else if shown > -6.0 {
                    amber
                } else {
                    green
                };
                fill(canvas, bar_x, y, bar_w * level_frac(shown), 4.0 * s, color);
            }
            let held = state.holds[side].db;
            let x = bar_x + bar_w * level_frac(held);
            if held > METER_FLOOR_DB {
                fill(canvas, x - s, row_y + s, s, 9.0 * s, value_color);
            }
            value(&readout(held));
        }

        let y = row_y + 2.0 * s;
        let extra = if has_extra {
            self.extra
        } else {
            Extra::Nothing
        };
        match extra {
            Extra::Nothing => {}
            Extra::Reduction {
                label: name,
                range_db,
            } => {
                let new = meter.reduction_db.take();
                state.reduction = new.max(state.reduction - REDUCTION_FALL_DB_PER_S * seconds);
                state.reduction = state.reduction.max(0.0);
                state.reduction_hold.update(new, seconds);
                label(name);
                fill(canvas, bar_x, y, bar_w, 7.0 * s, rgb(34, 44, 56));
                let frac = (state.reduction / range_db).clamp(0.0, 1.0);
                fill(canvas, bar_x, y, bar_w * frac, 7.0 * s, rgb(255, 140, 0));
                let held = state.reduction_hold.db.max(0.0);
                let x = bar_x + bar_w * (held / range_db).clamp(0.0, 1.0);
                if held > 0.05 {
                    fill(canvas, x - s, y - s, s, 9.0 * s, value_color);
                }
                value(&format!("{held:.1} dB"));
            }
            Extra::Correlation => {
                label("CORR");
                fill(canvas, bar_x, y, bar_w, 7.0 * s, rgb(34, 44, 56));
                let middle = bar_x + bar_w * 0.5;
                let correlation = self.meters.correlation();
                if let Some(correlation) = correlation {
                    let reach = bar_w * 0.5 * correlation;
                    let color = if correlation >= 0.0 { green } else { red };
                    fill(
                        canvas,
                        middle.min(middle + reach),
                        y,
                        reach.abs(),
                        7.0 * s,
                        color,
                    );
                }
                fill(canvas, middle, y - s, s, 9.0 * s, label_color);
                value(&correlation.map_or_else(|| "--".to_string(), |c| format!("{c:+.2}")));
            }
        }

        cx.needs_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meter_back_from_off_screen_starts_over() {
        let start = Instant::now();
        let mut last = None;
        assert_eq!(tick(&mut last, start), None, "first frame");
        let next = start + Duration::from_millis(16);
        assert_eq!(tick(&mut last, next), Some(0.016));
        assert_eq!(tick(&mut last, next + Duration::from_secs(3)), None);
    }
}
