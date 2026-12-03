// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Linear fader bound to a NIH-plug parameter (Phase 5, hardware look).
//!
//! The track is one pre-rendered sprite (slot, bezel and tick scale baked in) and the cap is a
//! second sprite offset along the track by the value. Sprites come from `scripts/render_controls.py`.
//!
//! Interaction mirrors [`crate::knob::ParamKnob`]:
//! - dragging along the track changes the value (up or right = more); Shift is 10x finer
//! - double click, right click or Ctrl+click reset to the default
//! - scroll wheel steps the value (Shift = finer steps)
//! - every change is wrapped in begin/end gestures so hosts record automation correctly

use nice_plug::prelude::Param;
use vizia_plug::vizia::prelude::*;
use vizia_plug::widgets::param_base::ParamWidgetBase;
use vizia_plug::widgets::util::ModifiersExt;

/// Fine (Shift) drags move this fraction of a normal drag.
const GRANULAR_DRAG_MULTIPLIER: f32 = 0.1;

/// Cap sprites are 56x84 px (28x42 css px); the track length minus the cap length is how far the
/// cap centre travels. Keep in sync with `CAP_W`/`CAP_H` in `scripts/render_controls.py`.
const CAP_LONG_PX: f32 = 42.0;
const CAP_SHORT_PX: f32 = 28.0;

/// Track sprite, which also fixes the orientation. Sizes are css px (the sprites are 2x).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaderShape {
    Tall,
    Short,
    Wide,
    /// Part of the rendered control kit; unused since the master fader became the OUT knob.
    #[allow(dead_code)]
    WideShort,
}

impl FaderShape {
    pub fn horizontal(self) -> bool {
        matches!(self, FaderShape::Wide | FaderShape::WideShort)
    }

    /// Track length along the travel axis, css px.
    pub fn length_px(self) -> f32 {
        match self {
            FaderShape::Tall | FaderShape::Wide => 176.0,
            FaderShape::Short | FaderShape::WideShort => 104.0,
        }
    }

    /// Track thickness across the travel axis, css px.
    pub fn thickness_px(self) -> f32 {
        28.0
    }

    /// Distance the cap centre moves from the first tick to the last, css px.
    pub fn travel_px(self) -> f32 {
        self.length_px() - CAP_LONG_PX
    }

    pub fn track_class(self) -> &'static str {
        match self {
            FaderShape::Tall => "fader-track-tall",
            FaderShape::Short => "fader-track-short",
            FaderShape::Wide => "fader-track-wide",
            FaderShape::WideShort => "fader-track-wshort",
        }
    }
}

/// Cap colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaderCap {
    Black,
    Ivory,
    /// Part of the rendered control kit; unused since the master fader became the OUT knob.
    #[allow(dead_code)]
    Red,
}

impl FaderCap {
    pub fn class_name(self, horizontal: bool) -> &'static str {
        match (self, horizontal) {
            (FaderCap::Black, false) => "fader-cap-black",
            (FaderCap::Ivory, false) => "fader-cap-ivory",
            (FaderCap::Red, false) => "fader-cap-red",
            (FaderCap::Black, true) => "fader-hcap-black",
            (FaderCap::Ivory, true) => "fader-hcap-ivory",
            (FaderCap::Red, true) => "fader-hcap-red",
        }
    }
}

/// Normalized change for a drag of `delta_px` along a track with `travel_px` of cap travel.
pub fn drag_delta(delta_px: f32, travel_px: f32, granular: bool) -> f32 {
    let multiplier = if granular {
        GRANULAR_DRAG_MULTIPLIER
    } else {
        1.0
    };
    delta_px / travel_px.max(1.0) * multiplier
}

#[derive(Clone, Copy)]
struct DragStart {
    x: f32,
    y: f32,
    value: f32,
}

pub struct ParamFader {
    param_base: ParamWidgetBase,
    shape: FaderShape,
    drag_active: bool,
    drag_start: Option<DragStart>,
    /// Shift state at the previous move; a change re-anchors the drag so it never jumps.
    last_granular: bool,
    scrolled_lines: f32,
}

impl ParamFader {
    /// Fader plus a value read-out underneath, bound to `param`.
    pub fn new<'c, 'p, P>(
        cx: &'c mut Context,
        param: &'p P,
        shape: FaderShape,
        cap: FaderCap,
    ) -> Handle<'c, Self>
    where
        'p: 'c,
        P: Param + 'static,
    {
        let param_base = ParamWidgetBase::new(cx, param);
        let unmodulated = param_base.unmodulated_signal(cx);
        let param_ptr = param_base.param_ptr();
        let horizontal = shape.horizontal();

        Self {
            param_base,
            shape,
            drag_active: false,
            drag_start: None,
            last_granular: false,
            scrolled_lines: 0.0,
        }
        .build(cx, move |cx| {
            // SAFETY: `param_ptr` comes from a live `&impl Param` at construction and the
            // parameter outlives the editor, same contract as the stock widgets.
            let display = Memo::new(move |_| unsafe {
                param_ptr.normalized_value_to_string(unmodulated.get(), true)
            });
            // Offset of the cap from the low-value end, css px.
            let travel = shape.travel_px();
            let offset = Memo::new(move |_| Pixels(unmodulated.get().clamp(0.0, 1.0) * travel));
            // Vertical faders run the other way: the high-value end is the top.
            let inverse =
                Memo::new(move |_| Pixels((1.0 - unmodulated.get().clamp(0.0, 1.0)) * travel));

            if horizontal {
                ZStack::new(cx, |cx| {
                    Element::new(cx)
                        .class(cap.class_name(true))
                        .hoverable(false)
                        .width(Pixels(CAP_LONG_PX))
                        .height(Pixels(CAP_SHORT_PX))
                        .position_type(PositionType::Absolute)
                        .left(offset)
                        .top(Pixels(0.0));
                })
                .class(shape.track_class())
                .hoverable(false)
                .width(Pixels(shape.length_px()))
                .height(Pixels(shape.thickness_px()));
            } else {
                ZStack::new(cx, |cx| {
                    // Vertical: the high-value side is the top.
                    Element::new(cx)
                        .class(cap.class_name(false))
                        .hoverable(false)
                        .width(Pixels(CAP_SHORT_PX))
                        .height(Pixels(CAP_LONG_PX))
                        .position_type(PositionType::Absolute)
                        .top(inverse)
                        .left(Pixels(0.0));
                })
                .class(shape.track_class())
                .hoverable(false)
                .width(Pixels(shape.thickness_px()))
                .height(Pixels(shape.length_px()));
            }
            Label::new(cx, display)
                .class("knob-value")
                .hoverable(false)
                .width(Stretch(1.0));
        })
    }

    fn set_from_drag(&self, cx: &mut EventContext, x: f32, y: f32) {
        let Some(start) = self.drag_start else { return };
        let along = if self.shape.horizontal() {
            x - start.x
        } else {
            start.y - y
        };
        let delta = drag_delta(
            along / cx.scale_factor(),
            self.shape.travel_px(),
            cx.modifiers().shift(),
        );
        self.param_base
            .set_normalized_value(cx, (start.value + delta).clamp(0.0, 1.0));
    }

    fn reset(&self, cx: &mut EventContext) {
        self.param_base.begin_set_parameter(cx);
        self.param_base
            .set_normalized_value(cx, self.param_base.default_normalized_value());
        self.param_base.end_set_parameter(cx);
    }
}

impl View for ParamFader {
    fn element(&self) -> Option<&'static str> {
        Some("param-fader")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| match window_event {
            WindowEvent::MouseDown(MouseButton::Left)
            | WindowEvent::MouseTripleClick(MouseButton::Left) => {
                if cx.modifiers().command() {
                    self.reset(cx);
                } else {
                    self.drag_active = true;
                    self.last_granular = cx.modifiers().shift();
                    self.drag_start = Some(DragStart {
                        x: cx.mouse().cursor_x,
                        y: cx.mouse().cursor_y,
                        value: self.param_base.unmodulated_normalized_value(),
                    });
                    cx.capture();
                    cx.focus();
                    cx.set_active(true);
                    self.param_base.begin_set_parameter(cx);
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
                if self.drag_active {
                    self.drag_active = false;
                    self.drag_start = None;
                    cx.release();
                    cx.set_active(false);
                    self.param_base.end_set_parameter(cx);
                    meta.consume();
                }
            }
            WindowEvent::MouseMove(x, y) => {
                if self.drag_active {
                    let granular = cx.modifiers().shift();
                    if granular != self.last_granular {
                        self.last_granular = granular;
                        self.drag_start = Some(DragStart {
                            x: *x,
                            y: *y,
                            value: self.param_base.unmodulated_normalized_value(),
                        });
                    }
                    self.set_from_drag(cx, *x, *y);
                }
            }
            // Left unconsumed during a rack pan, so the pan carries on past this control.
            WindowEvent::MouseScroll(_x, scroll_y) if !crate::pan_row::is_panning(cx) => {
                self.scrolled_lines += scroll_y;
                if self.scrolled_lines.abs() >= 1.0 {
                    let finer = cx.modifiers().shift();
                    if !self.drag_active {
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
                    if !self.drag_active {
                        self.param_base.end_set_parameter(cx);
                    }
                }
                meta.consume();
            }
            _ => {}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_travel_drag_covers_the_whole_range() {
        let travel = FaderShape::Tall.travel_px();
        assert!((drag_delta(travel, travel, false) - 1.0).abs() < 1e-6);
        assert!((drag_delta(-travel, travel, false) + 1.0).abs() < 1e-6);
    }

    #[test]
    fn shift_drags_are_ten_times_finer() {
        let coarse = drag_delta(20.0, 134.0, false);
        let fine = drag_delta(20.0, 134.0, true);
        assert!((coarse / fine - 10.0).abs() < 1e-4);
    }

    #[test]
    fn travel_is_track_length_minus_the_cap() {
        assert_eq!(FaderShape::Tall.travel_px(), 134.0);
        assert_eq!(FaderShape::Short.travel_px(), 62.0);
        assert_eq!(FaderShape::Wide.travel_px(), 134.0);
        assert_eq!(FaderShape::WideShort.travel_px(), 62.0);
    }

    #[test]
    fn every_cap_and_shape_has_its_own_css_class() {
        let shapes = [
            FaderShape::Tall,
            FaderShape::Short,
            FaderShape::Wide,
            FaderShape::WideShort,
        ];
        let mut classes: Vec<&str> = shapes.iter().map(|s| s.track_class()).collect();
        for cap in [FaderCap::Black, FaderCap::Ivory, FaderCap::Red] {
            classes.push(cap.class_name(false));
            classes.push(cap.class_name(true));
        }
        let mut sorted = classes.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), classes.len());
    }
}
