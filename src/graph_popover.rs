// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! The popover that shows one module's graph beside its card, and when it closes.
//!
//! It floats beside its own card, so that card's controls stay usable while the graph runs. It
//! closes when focus moves to another module, and when anything makes its card move.

use crate::analyzer::SpectrumGraph;
use crate::eq_curve::EqCurve;
use crate::metering::{Meters, Taps};
use crate::settings_graph::{CompressorGraph, HaasGraph, PunchGraph, TransformerGraph};
use crate::spectral;
use crate::{BusChannelStripParams, ModuleType};
use std::sync::Arc;
use vizia_plug::vizia::prelude::*;

/// Popover size, logical px.
const WIDTH: f32 = 420.0;
const HEIGHT: f32 = 260.0;
/// Space between the popover and its card, logical px.
const GAP: f32 = 6.0;
/// Card border and padding outside the row that holds the GRAPH button, logical px.
const CARD_INSET: f32 = 15.0;

/// Where the open popover sits and which module it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphPanel {
    pub slot: usize,
    pub module: ModuleType,
    pub accent: Color,
    /// Top-left corner, logical px.
    left: f32,
    top: f32,
    /// Horizontal extent of the module's card, physical px.
    card: (f32, f32),
}

impl GraphPanel {
    /// Places the popover beside the card whose GRAPH button has these bounds: to the right, or to
    /// the left when there is no room. `card_width` is logical; the bounds are physical.
    pub fn beside(
        slot: usize,
        module: ModuleType,
        accent: Color,
        button: BoundingBox,
        window: BoundingBox,
        card_width: f32,
        scale: f32,
    ) -> Self {
        let scale = scale.max(0.1);
        let card_right = button.x + button.w + CARD_INSET * scale;
        let card_left = card_right - card_width * scale;
        let (window_width, window_height) = (window.w / scale, window.h / scale);
        let mut left = card_right / scale + GAP;
        if left + WIDTH > window_width {
            left = (card_left / scale - GAP - WIDTH).max(0.0);
        }
        let top = ((button.y + button.h) / scale + GAP)
            .min(window_height - HEIGHT - GAP)
            .max(0.0);
        Self {
            slot,
            module,
            accent,
            left,
            top,
            card: (card_left, card_right),
        }
    }

    /// Whether a press at this point, physical px, moves focus to another module. `rack` holds the
    /// cards; presses outside it (header, library, gain faders) leave the graph open.
    pub fn is_left_by_press(&self, x: f32, y: f32, rack: BoundingBox, scale: f32) -> bool {
        let inside = |left: f32, top: f32, width: f32, height: f32| {
            x >= left && x <= left + width && y >= top && y <= top + height
        };
        if inside(
            self.left * scale,
            self.top * scale,
            WIDTH * scale,
            HEIGHT * scale,
        ) {
            return false;
        }
        inside(rack.x, rack.y, rack.w, rack.h) && !(self.card.0..=self.card.1).contains(&x)
    }
}

/// What a popover's graph reads from.
#[derive(Clone)]
pub struct GraphFeed {
    pub params: Arc<BusChannelStripParams>,
    pub taps: Arc<Taps>,
    pub meters: Arc<Meters>,
    pub sample_rate: Arc<spectral::LevelMeterData>,
}

/// Whether the rack has changed size or moved since a popover was placed. Layout rounding can shift
/// it by a pixel, which does not count.
pub fn rack_resized(placed: BoundingBox, now: BoundingBox) -> bool {
    [
        placed.x - now.x,
        placed.y - now.y,
        placed.w - now.w,
        placed.h - now.h,
    ]
    .iter()
    .any(|change| change.abs() > 2.0)
}

/// The line under the title and the line under the graph.
fn captions(module: ModuleType) -> (&'static str, &'static str) {
    match module {
        ModuleType::Api5500EQ | ModuleType::PultecEQ => (
            "colour: settings  \u{b7}  grey: audio",
            "lines at 100 Hz, 1 kHz, 10 kHz  \u{b7}  6 dB apart",
        ),
        ModuleType::ButterComp2 => (
            "level out for level in  \u{b7}  dot: audio",
            "steady tone, dBFS: attack and release do not show",
        ),
        ModuleType::Punch => (
            "what the settings do",
            "left: clipper alone, dBFS  \u{b7}  right: whole module",
        ),
        ModuleType::Transformer => (
            "what the settings do",
            "measured with a 1 kHz tone at -6 dBFS",
        ),
        ModuleType::Haas => (
            "colour: settings  \u{b7}  bar: audio",
            "lines at 100 Hz, 1 kHz, 10 kHz  \u{b7}  12 dB apart",
        ),
        _ => (
            "line: in  \u{b7}  fill: out",
            "lines at 100 Hz, 1 kHz, 10 kHz  \u{b7}  18 dB apart",
        ),
    }
}

/// The graph that shows what this module's settings do.
fn build_graph(cx: &mut Context, panel: GraphPanel, feed: &GraphFeed) {
    let params = feed.params.clone();
    let accent = panel.accent;
    match panel.module {
        ModuleType::ButterComp2 => {
            CompressorGraph::new(cx, params, feed.taps.clone(), accent)
                .width(Stretch(1.0))
                .height(Stretch(1.0));
        }
        ModuleType::Punch => {
            PunchGraph::new(cx, params, accent)
                .width(Stretch(1.0))
                .height(Stretch(1.0));
        }
        ModuleType::Transformer => {
            TransformerGraph::new(cx, params, accent)
                .width(Stretch(1.0))
                .height(Stretch(1.0));
        }
        ModuleType::Haas => {
            HaasGraph::new(cx, params, feed.meters.clone(), accent)
                .width(Stretch(1.0))
                .height(Stretch(1.0));
        }
        module => {
            let curve = EqCurve::for_module(module, &params);
            SpectrumGraph::new(
                cx,
                feed.taps.clone(),
                feed.sample_rate.clone(),
                accent,
                curve,
            )
            .width(Stretch(1.0))
            .height(Stretch(1.0));
        }
    }
}

/// Builds the popover for `panel`. `close` runs when its close button is pressed.
pub fn build(
    cx: &mut Context,
    panel: GraphPanel,
    title: &'static str,
    feed: GraphFeed,
    close: impl 'static + Fn(&mut EventContext) + Send + Sync,
) {
    let (legend, scale_note) = captions(panel.module);
    VStack::new(cx, |cx| {
        HStack::new(cx, |cx| {
            Label::new(cx, title)
                .class("graph-title")
                .color(panel.accent);
            Label::new(cx, legend)
                .class("graph-legend")
                .width(Stretch(1.0));
            Button::new(cx, |cx| Label::new(cx, "×"))
                .on_press(close)
                .class("graph-close");
        })
        .height(Pixels(22.0))
        .width(Stretch(1.0))
        .alignment(Alignment::Left)
        .gap(Pixels(8.0));

        build_graph(cx, panel, &feed);

        Label::new(cx, scale_note)
            .class("graph-legend")
            .height(Pixels(14.0))
            .width(Stretch(1.0));
    })
    .class("graph-popover")
    .position_type(PositionType::Absolute)
    .left(Pixels(panel.left))
    .top(Pixels(panel.top))
    .width(Pixels(WIDTH))
    .height(Pixels(HEIGHT))
    .gap(Pixels(4.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(x: f32, y: f32, w: f32, h: f32) -> BoundingBox {
        BoundingBox { x, y, w, h }
    }

    fn panel(button_x: f32, scale: f32) -> GraphPanel {
        GraphPanel::beside(
            0,
            ModuleType::PultecEQ,
            Color::rgb(0, 0, 0),
            bounds(button_x * scale, 200.0 * scale, 60.0 * scale, 24.0 * scale),
            bounds(0.0, 0.0, 1300.0 * scale, 860.0 * scale),
            280.0,
            scale,
        )
    }

    #[test]
    fn a_pixel_of_rounding_is_not_a_resize() {
        let placed = bounds(198.0, 94.0, 980.0, 752.0);
        assert!(!rack_resized(placed, bounds(198.0, 94.0, 981.0, 753.0)));
        assert!(rack_resized(placed, bounds(198.0, 94.0, 930.0, 752.0)));
        assert!(rack_resized(placed, bounds(198.0, 94.0, 980.0, 702.0)));
    }

    #[test]
    fn it_opens_to_the_right_of_the_card_or_the_left_when_there_is_no_room() {
        // Card spans 85 + 15 - 280 = 180 to 460.
        let right = panel(385.0, 1.0);
        assert_eq!(right.left, 460.0 + GAP);
        let left = panel(985.0, 1.0);
        assert_eq!(left.left, 1060.0 - 280.0 - GAP - WIDTH);
    }

    #[test]
    fn placement_does_not_depend_on_the_scale() {
        assert_eq!(panel(385.0, 1.0).left, panel(385.0, 1.5).left);
        assert_eq!(panel(385.0, 1.0).top, panel(385.0, 1.5).top);
    }

    #[test]
    fn only_a_press_on_another_card_leaves_it() {
        let open = panel(385.0, 1.0);
        let rack = bounds(150.0, 120.0, 1000.0, 700.0);
        assert!(!open.is_left_by_press(300.0, 400.0, rack, 1.0), "own card");
        assert!(!open.is_left_by_press(600.0, 300.0, rack, 1.0), "popover");
        assert!(open.is_left_by_press(900.0, 700.0, rack, 1.0), "other card");
        assert!(!open.is_left_by_press(100.0, 400.0, rack, 1.0), "IN fader");
        assert!(!open.is_left_by_press(600.0, 60.0, rack, 1.0), "header");
    }
}
