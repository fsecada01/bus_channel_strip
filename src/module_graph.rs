// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! The graph of one module, shown in its detailed view.

use crate::analyzer::SpectrumGraph;
use crate::eq_curve::EqCurve;
use crate::metering::{Meters, Taps};
use crate::settings_graph::{CompressorGraph, HaasGraph, PunchGraph, TransformerGraph};
use crate::spectral;
use crate::{BusChannelStripParams, ModuleType};
use std::sync::Arc;
use vizia_plug::vizia::prelude::*;

/// What a module's graph reads from.
#[derive(Clone)]
pub struct GraphFeed {
    pub params: Arc<BusChannelStripParams>,
    pub taps: Arc<Taps>,
    pub meters: Arc<Meters>,
    pub sample_rate: Arc<spectral::LevelMeterData>,
}

/// The lines above and below the graph.
pub fn captions(module: ModuleType) -> (&'static str, &'static str) {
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
pub fn build_graph(cx: &mut Context, module: ModuleType, accent: Color, feed: &GraphFeed) {
    let params = feed.params.clone();
    match module {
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
