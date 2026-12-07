// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Rotary knob bound to a NIH-plug parameter (Phase 5, hardware look).
//!
//! The face is a pre-rendered sprite (see `scripts/render_api550_assets.py`), identical in every
//! rotation, with the tick ring and drop shadow baked in. A second, transparent sprite carries
//! the indicator line and is rotated by vizia. Lighting therefore stays fixed while the knob
//! turns, as it does on a real one.
//!
//! Interaction mirrors the stock `ParamSlider` where it can:
//! - vertical drag changes the value (up = more); Shift while dragging is 10x finer
//! - double click, right click or Ctrl+click reset to the default
//! - double click on the value read-out types a new value (see [`crate::value_entry`])
//! - scroll wheel steps the value (Shift = finer steps)
//! - every change is wrapped in begin/end gestures so hosts record automation correctly

use nice_plug::prelude::Param;
use vizia_plug::vizia::prelude::*;
use vizia_plug::widgets::param_base::ParamWidgetBase;
use vizia_plug::widgets::util::ModifiersExt;

use crate::value_entry::ValueEntry;

/// Pointer sweep either side of straight up. Must match `SWEEP_DEG` in the Blender script,
/// which prints the tick ring for the same arc.
const SWEEP_DEG: f32 = 135.0;

/// Drag distance (css pixels) that covers the whole range.
const DRAG_RANGE_PX: f32 = 160.0;

/// A precise knob, as in a module's own view, takes this many times the distance.
const PRECISE_DRAG: f32 = 2.0;

/// Fine (Shift) drags move this fraction of a normal drag.
const GRANULAR_DRAG_MULTIPLIER: f32 = 0.1;

/// Which sprite set the knob wears. Colour coding follows the label colours already used by the
/// sliders: frequency blue, gain orange, everything else neutral.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnobKind {
    Gain,
    Freq,
    Q,
    /// Pultec.
    Brass,
    /// Transformer.
    Oxide,
    /// Punch.
    Crimson,
    /// Haas.
    Indigo,
    /// ButterComp2 in LA-2A (optical) mode.
    Bakelite,
    /// Dynamic EQ.
    Teal,
    /// Vintage pointer knob (Pultec frequency selectors).
    Chicken,
    /// Scalloped aluminium (ButterComp2 FET).
    Fluted,
    /// Numbered black knob (ButterComp2 Optical, Transformer).
    Davies,
    /// Silver ring around an inner knob (Punch).
    Dual,
    /// Six-sided black grip (ButterComp2 VCA, Dynamic EQ trims).
    Hex,
}

impl KnobKind {
    pub fn class_name(self) -> &'static str {
        match self {
            KnobKind::Gain => "knob-gain",
            KnobKind::Freq => "knob-freq",
            KnobKind::Q => "knob-q",
            KnobKind::Brass => "knob-brass",
            KnobKind::Oxide => "knob-oxide",
            KnobKind::Crimson => "knob-crimson",
            KnobKind::Indigo => "knob-indigo",
            KnobKind::Bakelite => "knob-bakelite",
            KnobKind::Teal => "knob-teal",
            KnobKind::Chicken => "knob-chicken",
            KnobKind::Fluted => "knob-fluted",
            KnobKind::Davies => "knob-davies",
            KnobKind::Dual => "knob-dual",
            KnobKind::Hex => "knob-hex",
        }
    }

    /// Extra pointer class for styles whose indicator is not the shared white line.
    pub fn pointer_class(self) -> Option<&'static str> {
        match self {
            KnobKind::Chicken => Some("knob-pointer-chicken"),
            KnobKind::Davies => Some("knob-pointer-davies"),
            KnobKind::Dual => Some("knob-pointer-dual"),
            _ => None,
        }
    }

    /// Styles rendered with a wider camera (to fit a printed scale) get a larger sprite box so
    /// the knob itself stays the same size as the others.
    pub fn scale_class(self) -> Option<&'static str> {
        match self {
            KnobKind::Davies => Some("knob-scale-davies"),
            _ => None,
        }
    }
}

/// Pointer angle in degrees for a normalized parameter value: -135 (min) .. +135 (max).
pub fn pointer_angle_deg(normalized: f32) -> f32 {
    -SWEEP_DEG + 2.0 * SWEEP_DEG * normalized.clamp(0.0, 1.0)
}

#[derive(Clone, Copy)]
struct DragStart {
    y: f32,
    value: f32,
}

pub struct ParamKnob {
    param_base: ParamWidgetBase,
    drag_active: bool,
    drag_start: Option<DragStart>,
    /// Shift state at the previous move; a change re-anchors the drag so it never jumps.
    last_granular: bool,
    scrolled_lines: f32,
    /// Drag distance (css pixels) that covers the whole range.
    drag_range_px: f32,
}

impl ParamKnob {
    /// Knob plus a value read-out underneath, bound to `param`.
    pub fn new<'c, 'p, P>(cx: &'c mut Context, param: &'p P, kind: KnobKind) -> Handle<'c, Self>
    where
        'p: 'c,
        P: Param + 'static,
    {
        let param_base = ParamWidgetBase::new(cx, param);
        let unmodulated = param_base.unmodulated_signal(cx);

        Self {
            param_base,
            drag_active: false,
            drag_start: None,
            last_granular: false,
            scrolled_lines: 0.0,
            drag_range_px: DRAG_RANGE_PX,
        }
        .build(cx, move |cx| {
            let angle = Memo::new(move |_| Angle::Deg(pointer_angle_deg(unmodulated.get())));
            // Face and pointer share one stack so the pointer overlays the face exactly.
            let stack = ZStack::new(cx, |cx| {
                Element::new(cx)
                    .class("knob-face")
                    .class(kind.class_name())
                    .hoverable(false)
                    .size(Stretch(1.0));
                let pointer = Element::new(cx)
                    .class("knob-pointer")
                    .hoverable(false)
                    .size(Stretch(1.0))
                    .rotate(angle);
                if let Some(class) = kind.pointer_class() {
                    pointer.class(class);
                }
            })
            .class("knob-stack")
            .hoverable(false);
            if let Some(class) = kind.scale_class() {
                stack.class(class);
            }
            ValueEntry::new(cx, param);
        })
    }

    fn set_from_drag(&self, cx: &mut EventContext, y: f32) {
        let Some(start) = self.drag_start else { return };
        let multiplier = if cx.modifiers().shift() {
            GRANULAR_DRAG_MULTIPLIER
        } else {
            1.0
        };
        let delta = (start.y - y) / (self.drag_range_px * cx.scale_factor()) * multiplier;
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

/// Makes a knob take twice the drag distance, for finer settings.
pub trait Precise {
    fn precise(self) -> Self;
}

impl Precise for Handle<'_, ParamKnob> {
    fn precise(self) -> Self {
        self.modify(|knob| knob.drag_range_px = DRAG_RANGE_PX * PRECISE_DRAG)
    }
}

impl View for ParamKnob {
    fn element(&self) -> Option<&'static str> {
        Some("param-knob")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| match window_event {
            // The third click of a rapid sequence arrives as a triple click; treating it as a
            // plain press keeps double-click-then-drag working (same as ParamSlider).
            WindowEvent::MouseDown(MouseButton::Left)
            | WindowEvent::MouseTripleClick(MouseButton::Left) => {
                if cx.modifiers().command() {
                    self.reset(cx);
                } else {
                    self.drag_active = true;
                    self.last_granular = cx.modifiers().shift();
                    self.drag_start = Some(DragStart {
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
            WindowEvent::MouseMove(_x, y) => {
                if self.drag_active {
                    // Re-anchor when Shift is pressed or released mid-drag: the value at the
                    // moment of the switch becomes the new origin.
                    let granular = cx.modifiers().shift();
                    if granular != self.last_granular {
                        self.last_granular = granular;
                        self.drag_start = Some(DragStart {
                            y: *y,
                            value: self.param_base.unmodulated_normalized_value(),
                        });
                    }
                    self.set_from_drag(cx, *y);
                }
            }
            // A sideways scroll, or any during a rack pan, is left unconsumed for the rack.
            WindowEvent::MouseScroll(_x, scroll_y)
                if crate::pan_row::control_takes_wheel(cx, *scroll_y) =>
            {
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
    fn pointer_sweeps_the_full_arc() {
        assert_eq!(pointer_angle_deg(0.0), -135.0);
        assert_eq!(pointer_angle_deg(0.5), 0.0);
        assert_eq!(pointer_angle_deg(1.0), 135.0);
    }

    #[test]
    fn pointer_angle_clamps_out_of_range_values() {
        assert_eq!(pointer_angle_deg(-0.3), -135.0);
        assert_eq!(pointer_angle_deg(1.7), 135.0);
    }

    #[test]
    fn every_kind_has_a_distinct_css_class() {
        let kinds = [
            KnobKind::Gain,
            KnobKind::Freq,
            KnobKind::Q,
            KnobKind::Brass,
            KnobKind::Oxide,
            KnobKind::Crimson,
            KnobKind::Indigo,
            KnobKind::Bakelite,
            KnobKind::Teal,
            KnobKind::Chicken,
            KnobKind::Fluted,
            KnobKind::Davies,
            KnobKind::Dual,
            KnobKind::Hex,
        ];
        for (i, a) in kinds.iter().enumerate() {
            for b in &kinds[i + 1..] {
                assert_ne!(a.class_name(), b.class_name());
            }
        }
    }
}
