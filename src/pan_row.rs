// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! The rack's row of cards. A mouse wheel over it pans the rack sideways, which `ScrollView`
//! otherwise only does with Shift held. Knobs and faders consume the wheel to adjust their value,
//! so a pan starts from anywhere else on a card. From then on they let the wheel by until the
//! pointer moves (see [`is_panning`]): the cards slide under a still pointer, and a knob arriving
//! there must not be turned by the same gesture.

use std::cell::Cell;
use std::time::{Duration, Instant};

use vizia_plug::vizia::prelude::*;

/// `ScrollView` moves 20 px a notch, which is slow going across cards at high zoom.
const WHEEL_SPEED: f32 = 3.0;

/// A pan ends once the pointer moves this far, in physical pixels, or the wheel rests this long.
const PAN_SLACK_PX: f32 = 4.0;
const PAN_REST: Duration = Duration::from_millis(1500);

/// When the wheel last panned, and where the pointer was.
type Pan = Option<(Instant, (f32, f32))>;

thread_local! {
    static LAST_PAN: Cell<Pan> = const { Cell::new(None) };
}

/// Whether a wheel pan is under way, in which case a control must not take the wheel.
pub(crate) fn is_panning(cx: &EventContext) -> bool {
    holds(LAST_PAN.get(), Instant::now(), pointer(cx))
}

fn pointer(cx: &EventContext) -> (f32, f32) {
    (cx.mouse().cursor_x, cx.mouse().cursor_y)
}

fn holds(last: Pan, now: Instant, (x, y): (f32, f32)) -> bool {
    last.is_some_and(|(at, from)| {
        now.duration_since(at) < PAN_REST
            && (x - from.0).abs() <= PAN_SLACK_PX
            && (y - from.1).abs() <= PAN_SLACK_PX
    })
}

pub(crate) struct PanRow;

impl PanRow {
    pub(crate) fn new(cx: &mut Context, content: impl FnOnce(&mut Context)) -> Handle<'_, Self> {
        Self.build(cx, content).layout_type(LayoutType::Row)
    }
}

impl View for PanRow {
    fn element(&self) -> Option<&'static str> {
        Some("pan-row")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| {
            if let WindowEvent::MouseScroll(x, y) = *window_event {
                if x == 0.0 && y != 0.0 {
                    LAST_PAN.set(Some((Instant::now(), pointer(cx))));
                    // With Shift held, `ScrollView` already swaps the axes itself.
                    if !cx.modifiers().shift() {
                        // Sent on up to the `ScrollView` as a sideways turn. It passes back
                        // through here first, where the non-zero `x` lets it by.
                        cx.emit(WindowEvent::MouseScroll(y * WHEEL_SPEED, 0.0));
                        meta.consume();
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pan_holds_until_the_pointer_moves_or_the_wheel_rests() {
        let start = Instant::now();
        let from = (600.0, 400.0);
        let last = Some((start, from));
        assert!(!holds(None, start, from));
        assert!(holds(last, start, from));
        assert!(holds(last, start + PAN_REST / 2, (603.0, 397.0)));
        assert!(!holds(last, start, (610.0, 400.0)));
        assert!(!holds(last, start, (600.0, 390.0)));
        assert!(!holds(last, start + PAN_REST, from));
    }
}
