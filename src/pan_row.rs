// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Mouse wheel handling for the rack and the back views. When the cards are taller than the rack the wheel scrolls up
//! and down (`ScrollView` does that, and sideways with Shift). When they are not, it pans sideways.
//!
//! Knobs and faders consume a vertical wheel turn to adjust their value, and let a sideways scroll
//! by. Once a scroll reaches the rack they let every wheel event by until the pointer moves (see
//! [`control_takes_wheel`]): the cards slide under a still pointer, and a knob arriving there must
//! not be turned by the same gesture. Buttons and sliders in the rack and the back views take no
//! wheel events at all.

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

/// Whether a knob or fader takes a wheel event with this vertical part. If not, it must leave the
/// event unconsumed.
pub(crate) fn control_takes_wheel(cx: &EventContext, y: f32) -> bool {
    takes(y, LAST_PAN.get(), Instant::now(), pointer(cx))
}

/// A scroll with no vertical part is for the rack, and so is any scroll during a pan.
fn takes(y: f32, last: Pan, now: Instant, pointer: (f32, f32)) -> bool {
    y != 0.0 && !holds(last, now, pointer)
}

/// The pan after a scroll reaches the row. Any direction counts: sideways, diagonal (trackpad) and
/// tilt wheel scrolls slide the cards too.
fn noted(last: Pan, (x, y): (f32, f32), now: Instant, pointer: (f32, f32)) -> Pan {
    if x != 0.0 || y != 0.0 {
        Some((now, pointer))
    } else {
        last
    }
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

/// The content of a `ScrollView`: the rack's cards, or a back view. Notes that a wheel scroll has
/// begun.
pub(crate) struct PanContent;

impl PanContent {
    pub(crate) fn new(cx: &mut Context, content: impl FnOnce(&mut Context)) -> Handle<'_, Self> {
        Self.build(cx, content)
    }
}

impl View for PanContent {
    fn element(&self) -> Option<&'static str> {
        Some("pan-content")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, _| {
            if let WindowEvent::MouseScroll(x, y) = *window_event {
                LAST_PAN.set(noted(LAST_PAN.get(), (x, y), Instant::now(), pointer(cx)));
            }
        });
    }
}

/// Wraps the rack's `ScrollView`. A wheel turn reaches it only when the `ScrollView` had nothing to
/// scroll up or down, and is sent back as a sideways one.
pub(crate) struct PanRack;

impl PanRack {
    /// `content` must build the `ScrollView` and nothing else.
    pub(crate) fn new(cx: &mut Context, content: impl FnOnce(&mut Context)) -> Handle<'_, Self> {
        Self.build(cx, content)
            .height(Stretch(1.0))
            .width(Stretch(1.0))
    }
}

impl View for PanRack {
    fn element(&self) -> Option<&'static str> {
        Some("pan-rack")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| {
            if let WindowEvent::MouseScroll(x, y) = *window_event {
                // The turn sent below comes back here with a non-zero `x` if there was nothing to
                // pan either, and is let by.
                if x == 0.0 && y != 0.0 && !cx.modifiers().shift() {
                    if let Some(scroll_view) = cx.nth_child(0) {
                        cx.emit_to(scroll_view, WindowEvent::MouseScroll(y * WHEEL_SPEED, 0.0));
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

    #[test]
    fn a_scroll_in_any_direction_pans_and_controls_only_take_a_vertical_one() {
        let now = Instant::now();
        let at = (600.0, 400.0);
        assert_eq!(noted(None, (0.0, 0.0), now, at), None);
        assert!(takes(1.0, None, now, at));
        assert!(takes(-1.0, None, now, at));
        // Left for the rack even before a pan has begun.
        assert!(!takes(0.0, None, now, at));
        for scroll in [(0.0, -1.0), (1.0, 0.0), (-1.0, 1.0)] {
            let pan = noted(None, scroll, now, at);
            assert!(!takes(1.0, pan, now, at), "{scroll:?} did not pan");
        }
    }
}
