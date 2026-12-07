// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! A module's IN and OUT trims: a level meter with a horizontal fader under it for each side, LINK
//! and the fader range. The rack cards and the full views share the block.

use std::sync::Arc;

use nice_plug::prelude::*;
use vizia_plug::vizia::prelude::*;
use vizia_plug::vizia::vg;
use vizia_plug::widgets::param_base::ParamWidgetBase;
use vizia_plug::widgets::util::ModifiersExt;
use vizia_plug::widgets::ParamButtonExt;

use super::{meter_aid, AppEvent, Data};
use crate::components;
use crate::level_meter::{fill, rgb, CardMeter, MeterRows};
use crate::metering;
use crate::params::TRIM_RANGE_DB;
use crate::value_entry::ValueEntry;
use crate::BusChannelStripParams;

/// The narrow fader range, dB either side of 0.
const NARROW_DB: f32 = 12.0;
/// Shift drags move this fraction of a normal drag.
const FINE: f32 = 0.1;
/// Height of a fader row and width of its handle.
const ROW_PX: f32 = 18.0;
const HANDLE_PX: f32 = 10.0;
/// The columns either side of a fader. They match the card meter's, so each fader sits under its bar.
const LABEL_PX: f32 = 32.0;
const VALUE_PX: f32 = 44.0;
/// Width of the LINK and range buttons.
const CHIP_PX: f32 = 36.0;

// -- Values -------------------------------------------------------------------

/// The dB either side of 0 a trim fader covers. A module with a trim beyond the narrow range shows
/// the wide one whatever the saved switch says.
fn shown_range(wide_bits: u32, code: usize, trims_db: [f32; 2]) -> f32 {
    if forced_wide(trims_db) || wide_bits & (1 << code) != 0 {
        TRIM_RANGE_DB
    } else {
        NARROW_DB
    }
}

fn forced_wide(trims_db: [f32; 2]) -> bool {
    trims_db.iter().any(|db| db.abs() > NARROW_DB)
}

/// Where `db` sits on a fader covering `range` either side of 0: 0.0 at the bottom, 1.0 at the top.
fn position(db: f32, range: f32) -> f32 {
    ((db + range) / (2.0 * range)).clamp(0.0, 1.0)
}

/// The level `moved` of the fader's length above `from_db`, kept on the fader.
fn moved_db(from_db: f32, moved: f32, range: f32) -> f32 {
    (from_db + moved * 2.0 * range).clamp(-range, range)
}

fn show_db(db: f32) -> String {
    if db.abs() < 0.05 {
        "0.0".to_string()
    } else {
        format!("{db:+.1}")
    }
}

fn trims_db(params: &BusChannelStripParams, code: usize) -> [f32; 2] {
    let trim = params.trim(code);
    [trim.input.value(), trim.output.value()]
}

fn trim_param(params: &BusChannelStripParams, code: usize, output: bool) -> &FloatParam {
    let trim = params.trim(code);
    if output {
        &trim.output
    } else {
        &trim.input
    }
}

fn tooltip_id(output: bool) -> &'static str {
    if output {
        "trim_out"
    } else {
        "trim_in"
    }
}

fn round_rect(canvas: &Canvas, x: f32, y: f32, w: f32, h: f32, radius: f32, color: vg::Color) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut paint = vg::Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(color);
    let rect = vg::Rect::from_xywh(x, y, w, h);
    canvas.draw_rrect(vg::RRect::new_rect_xy(rect, radius, radius), &paint);
}

/// Draws in logical pixels from the view's top-left corner. `paint` gets the width and height.
fn in_logical_pixels(cx: &mut DrawContext, canvas: &Canvas, paint: impl FnOnce(f32, f32)) {
    let bounds = cx.bounds();
    let scale = cx.scale_factor();
    if bounds.w < 1.0 || bounds.h < 1.0 {
        return;
    }
    canvas.save();
    canvas.translate((bounds.x, bounds.y));
    canvas.scale((scale, scale));
    paint(bounds.w / scale, bounds.h / scale);
    canvas.restore();
}

fn set_db(base: &ParamWidgetBase, cx: &mut EventContext, db: f32) {
    // SAFETY: the pointer comes from a parameter that outlives the editor, as in the stock widgets.
    let normalized = unsafe { base.param_ptr().preview_normalized(db) };
    base.set_normalized_value(cx, normalized);
}

// -- Fader --------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Drag {
    x: f32,
    db: f32,
    /// The range when the drag began. It holds until release, so the handle never jumps.
    range: f32,
    fine: bool,
}

/// A level trim fader as wide as it is given. It drags, scrolls and resets as
/// [`crate::fader::ParamFader`] does, over ±12 or ±24 dB of the parameter.
struct TrimFader {
    param_base: ParamWidgetBase,
    params: Arc<BusChannelStripParams>,
    code: usize,
    output: bool,
    wide: Signal<u32>,
    accent: vg::Color,
    drag: Option<Drag>,
    scrolled_lines: f32,
}

impl TrimFader {
    fn new(cx: &mut Context, code: usize, output: bool, accent: vg::Color) -> Handle<'_, Self> {
        let data = cx.data::<Data>();
        let (params, wide, params_gen) = (data.params.clone(), data.trim_wide, data.params_gen);
        let param_base = ParamWidgetBase::new(cx, trim_param(&params, code, output));
        let value = param_base.unmodulated_signal(cx);
        Self {
            param_base,
            params,
            code,
            output,
            wide,
            accent,
            drag: None,
            scrolled_lines: 0.0,
        }
        .build(cx, |_| {})
        .bind(value, |mut handle| handle.needs_redraw())
        .bind(params_gen, |mut handle| handle.needs_redraw())
        .bind(wide, |mut handle| handle.needs_redraw())
        .cursor(CursorIcon::EwResize)
    }

    fn db(&self) -> f32 {
        trim_param(&self.params, self.code, self.output).value()
    }

    fn range(&self) -> f32 {
        self.drag.map_or_else(
            || {
                shown_range(
                    self.wide.get(),
                    self.code,
                    trims_db(&self.params, self.code),
                )
            },
            |drag| drag.range,
        )
    }

    fn reset(&self, cx: &mut EventContext) {
        self.param_base.begin_set_parameter(cx);
        self.param_base
            .set_normalized_value(cx, self.param_base.default_normalized_value());
        self.param_base.end_set_parameter(cx);
    }

    fn start_drag(&mut self, cx: &mut EventContext) {
        self.drag = Some(Drag {
            x: cx.mouse().cursor_x,
            db: self.db(),
            range: self.range(),
            fine: cx.modifiers().shift(),
        });
        cx.capture();
        cx.focus();
        cx.set_active(true);
        self.param_base.begin_set_parameter(cx);
    }

    fn drag_to(&mut self, cx: &mut EventContext, x: f32) {
        let Some(mut drag) = self.drag else { return };
        let fine = cx.modifiers().shift();
        if fine != drag.fine {
            drag = Drag {
                x,
                db: self.db(),
                fine,
                ..drag
            };
            self.drag = Some(drag);
        }
        let travel = (cx.bounds().w - HANDLE_PX * cx.scale_factor()).max(1.0);
        let moved = (x - drag.x) / travel * if fine { FINE } else { 1.0 };
        set_db(&self.param_base, cx, moved_db(drag.db, moved, drag.range));
    }

    fn scroll(&mut self, cx: &mut EventContext, notches: f32) {
        self.scrolled_lines += notches;
        if self.scrolled_lines.abs() < 1.0 {
            return;
        }
        let finer = cx.modifiers().shift();
        if self.drag.is_none() {
            self.param_base.begin_set_parameter(cx);
        }
        let mut value = self.param_base.unmodulated_normalized_value();
        while self.scrolled_lines >= 1.0 {
            value = self.param_base.next_normalized_step(value, finer);
            self.param_base.set_normalized_value(cx, value);
            self.scrolled_lines -= 1.0;
        }
        while self.scrolled_lines <= -1.0 {
            value = self.param_base.previous_normalized_step(value, finer);
            self.param_base.set_normalized_value(cx, value);
            self.scrolled_lines += 1.0;
        }
        if self.drag.is_none() {
            self.param_base.end_set_parameter(cx);
        }
    }
}

impl View for TrimFader {
    fn element(&self) -> Option<&'static str> {
        Some("trim-fader")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| match window_event {
            WindowEvent::MouseDown(MouseButton::Left)
            | WindowEvent::MouseTripleClick(MouseButton::Left) => {
                if cx.modifiers().command() {
                    self.reset(cx);
                } else {
                    self.start_drag(cx);
                }
                meta.consume();
            }
            WindowEvent::MouseDoubleClick(MouseButton::Left)
            | WindowEvent::MouseDown(MouseButton::Right)
            | WindowEvent::MouseDoubleClick(MouseButton::Right)
            | WindowEvent::MouseTripleClick(MouseButton::Right) => {
                self.reset(cx);
                meta.consume();
            }
            WindowEvent::MouseUp(MouseButton::Left) => {
                if self.drag.take().is_some() {
                    cx.release();
                    cx.set_active(false);
                    self.param_base.end_set_parameter(cx);
                    cx.needs_redraw();
                    meta.consume();
                }
            }
            WindowEvent::MouseMove(x, _) => self.drag_to(cx, *x),
            // A sideways scroll, or any during a rack pan, is left unconsumed for the rack.
            WindowEvent::MouseScroll(_, scroll_y)
                if crate::pan_row::control_takes_wheel(cx, *scroll_y) =>
            {
                self.scroll(cx, *scroll_y);
                meta.consume();
            }
            _ => {}
        });
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let at_position = position(self.db(), self.range());
        in_logical_pixels(cx, canvas, |w, h| {
            let middle = h * 0.5;
            let travel = w - HANDLE_PX;
            let centre = HANDLE_PX * 0.5 + travel * 0.5;
            let at = HANDLE_PX * 0.5 + travel * at_position;
            round_rect(canvas, 0.0, middle - 2.0, w, 4.0, 2.0, rgb(34, 44, 56));
            fill(
                canvas,
                centre.min(at),
                middle - 1.5,
                (at - centre).abs(),
                3.0,
                self.accent,
            );
            fill(
                canvas,
                centre - 0.5,
                middle - 5.0,
                1.0,
                10.0,
                vg::Color::from_argb(130, 255, 255, 255),
            );
            // A dark rim, so the handle stands out over the accent fill.
            let left = at - HANDLE_PX * 0.5;
            round_rect(
                canvas,
                left - 1.0,
                1.0,
                HANDLE_PX + 2.0,
                h - 2.0,
                3.0,
                rgb(10, 13, 18),
            );
            round_rect(
                canvas,
                left,
                2.0,
                HANDLE_PX,
                h - 4.0,
                2.0,
                rgb(224, 230, 238),
            );
            fill(canvas, at - 0.5, 4.0, 1.0, h - 8.0, rgb(60, 66, 76));
        });
    }
}

// -- The block ----------------------------------------------------------------

fn vg_color(color: Color) -> vg::Color {
    vg::Color::from_argb(255, color.r(), color.g(), color.b())
}

/// One meter row, hidden with the module's meters.
fn build_meter(cx: &mut Context, code: usize, rows: MeterRows) {
    let meters = cx.data::<Data>().meters.clone();
    meter_aid(cx, code, move |cx| {
        CardMeter::rows(cx, meters, code, rows);
    });
}

/// The fader and number of one side, under its meter row.
fn build_row(cx: &mut Context, code: usize, output: bool, accent: vg::Color) {
    let data = cx.data::<Data>();
    let (params, aids) = (data.params.clone(), data.aids);
    HStack::new(cx, move |cx| {
        // The side is named by the meter above; without meters the fader names itself.
        Label::new(cx, if output { "OUT" } else { "IN" })
            .class("trim-side")
            .visibility(aids.map(move |switches| !metering::meters_shown(*switches, code)))
            .width(Pixels(LABEL_PX))
            .height(Pixels(ROW_PX));
        components::attach_tooltip(
            TrimFader::new(cx, code, output, accent)
                .width(Stretch(1.0))
                .height(Pixels(ROW_PX)),
            tooltip_id(output),
        );
        ValueEntry::formatted(cx, trim_param(&params, code, output), show_db)
            .class("trim-value")
            .width(Pixels(VALUE_PX))
            .height(Pixels(ROW_PX))
            .alignment(Alignment::Center);
    })
    .height(Pixels(ROW_PX))
    .width(Stretch(1.0));
}

/// The button that switches a module's trim faders between ±12 and ±24 dB.
fn build_range_button(cx: &mut Context, code: usize) {
    let data = cx.data::<Data>();
    let (params, wide, params_gen) = (data.params.clone(), data.trim_wide, data.params_gen);
    let forced = {
        let params = params.clone();
        Memo::new(move |_| {
            params_gen.get();
            forced_wide(trims_db(&params, code))
        })
    };
    let range = Memo::new(move |_| {
        params_gen.get();
        shown_range(wide.get(), code, trims_db(&params, code))
    });
    components::attach_tooltip(
        Button::new(cx, move |cx| {
            Label::new(cx, range.map(|db| format!("\u{b1}{db:.0}"))).hoverable(false)
        })
        .on_press(move |cx| cx.emit(AppEvent::ToggleTrimRange(code)))
        .class("trim-chip")
        .toggle_class("trim-chip-forced", forced)
        .width(Pixels(CHIP_PX))
        .height(Pixels(ROW_PX)),
        "trim_range",
    );
}

/// The meters and trims of module `code`, as wide as it is given.
pub(super) fn build_trims(cx: &mut Context, code: usize, accent: Color) -> Handle<'_, HStack> {
    let accent = vg_color(accent);
    HStack::new(cx, move |cx| {
        VStack::new(cx, move |cx| {
            build_meter(cx, code, MeterRows::In);
            build_row(cx, code, false, accent);
            build_meter(cx, code, MeterRows::Out);
            build_row(cx, code, true, accent);
            if CardMeter::has_extra(code) {
                build_meter(cx, code, MeterRows::Extra);
            }
        })
        .width(Stretch(1.0))
        .height(Auto)
        .gap(Pixels(2.0));
        VStack::new(cx, move |cx| {
            let params = cx.data::<Data>().params.clone();
            components::attach_tooltip(
                components::wheel_free_button(cx, &params.trim(code).link)
                    .with_label("LINK")
                    .class("trim-chip")
                    .width(Pixels(CHIP_PX))
                    .height(Pixels(ROW_PX)),
                "trim_link",
            );
            build_range_button(cx, code);
        })
        .width(Pixels(CHIP_PX))
        .height(Auto)
        .gap(Pixels(4.0));
    })
    .class("trim-block")
    .height(Auto)
    .width(Stretch(1.0))
    .padding(Pixels(4.0))
    .gap(Pixels(4.0))
    .alignment(Alignment::Center)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fader_shows_12_db_until_switched_or_a_trim_is_beyond_it() {
        assert_eq!(shown_range(0, 1, [0.0, 12.0]), 12.0);
        assert_eq!(shown_range(1 << 1, 1, [0.0, 0.0]), 24.0);
        assert_eq!(shown_range(1 << 1, 2, [0.0, 0.0]), 12.0, "another module");
        assert_eq!(shown_range(0, 1, [-12.1, 0.0]), 24.0);
        assert_eq!(shown_range(0, 1, [0.0, 18.0]), 24.0);
    }

    #[test]
    fn positions_run_from_the_bottom_of_the_shown_range_to_its_top() {
        assert_eq!(position(0.0, 12.0), 0.5);
        assert_eq!(position(12.0, 12.0), 1.0);
        assert_eq!(position(-12.0, 24.0), 0.25);
        assert_eq!(position(18.0, 12.0), 1.0, "kept on the fader");
    }

    #[test]
    fn a_drag_covers_the_shown_range_and_no_more() {
        assert_eq!(moved_db(-12.0, 1.0, 12.0), 12.0);
        assert_eq!(moved_db(0.0, 0.25, 24.0), 12.0);
        assert_eq!(moved_db(6.0, 1.0, 12.0), 12.0);
    }

    #[test]
    fn zero_has_no_sign() {
        assert_eq!(show_db(-0.0), "0.0");
        assert_eq!(show_db(4.0), "+4.0");
        assert_eq!(show_db(-2.5), "-2.5");
    }
}
