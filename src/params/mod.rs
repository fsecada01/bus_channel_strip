// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Parameter definitions, split one file per DSP module (issue #21 / roadmap
//! §4.2, §5). Every leaf keeps its original `#[id = "..."]` string via a bare
//! `#[nested]` (no `id_prefix`, no `group`) so host automation and existing
//! DAW sessions are unaffected — see `nice_plug`'s `NestedParams::Inline`.

mod api5500;
mod buttercomp2;
mod dynamic_eq;
mod global;
mod haas;
mod pultec;
mod punch;
mod routing;
mod sheen;
mod transformer;

pub use api5500::Api5500Params;
pub use buttercomp2::ButterComp2Params;
pub use dynamic_eq::DynamicEqParams;
pub use global::{add_missing_params, GlobalParams};
pub use haas::HaasParams;
pub use pultec::PultecParams;
pub use punch::PunchParams;
pub use routing::RoutingParams;
pub use sheen::SheenParams;
pub use transformer::TransformerParams;

use nice_plug::prelude::*;
#[cfg(feature = "gui")]
use std::sync::atomic::AtomicBool;
#[cfg(feature = "gui")]
use std::sync::atomic::{AtomicU32, AtomicU8};
#[cfg(feature = "gui")]
use std::sync::Arc;
#[cfg(feature = "gui")]
use vizia_plug::ViziaState;

#[derive(Params)]
pub struct BusChannelStripParams {
    #[nested]
    pub global: GlobalParams,
    #[nested]
    pub api5500: Api5500Params,
    #[nested]
    pub buttercomp2: ButterComp2Params,
    #[nested]
    pub pultec: PultecParams,
    #[nested]
    pub dynamic_eq: DynamicEqParams,
    #[nested]
    pub transformer: TransformerParams,
    #[nested]
    pub punch: PunchParams,
    #[nested]
    pub haas: HaasParams,
    #[nested]
    pub sheen: SheenParams,
    #[nested]
    pub routing: RoutingParams,

    /// GUI window size / HiDPI zoom state. Persisted so the plugin reopens at
    /// the same zoom level across DAW sessions (issue #20).
    #[cfg(feature = "gui")]
    #[persist = "editor-state"]
    pub editor_state: Arc<ViziaState>,

    /// GUI theme: `false` = "Studio" (default dark), `true` = "Daylight"
    /// (bright neutral, issue #24). Persisted so the plugin reopens in the
    /// last-chosen theme across DAW sessions, same pattern as `editor_state`.
    #[cfg(feature = "gui")]
    #[persist = "ui-theme-daylight"]
    pub theme_daylight: Arc<AtomicBool>,

    /// Window size before the zoom factor, set by dragging the corner grip. `editor_state`
    /// reads these to size the window.
    #[cfg(feature = "gui")]
    #[persist = "ui-window-width"]
    pub window_width: Arc<AtomicU32>,
    #[cfg(feature = "gui")]
    #[persist = "ui-window-height"]
    pub window_height: Arc<AtomicU32>,

    /// Numbering of the IN and OUT meters, a `metering::MeterScale` code.
    #[cfg(feature = "gui")]
    #[persist = "ui-meter-scale"]
    pub meter_scale: Arc<AtomicU8>,

    /// Which meters are switched off, and EARS ONLY. Bits as in `metering`.
    #[cfg(feature = "gui")]
    #[persist = "ui-aids"]
    pub aids: Arc<AtomicU32>,
}

// Not derivable: the `gui` build seeds `editor_state` via `editor::default_state()`.
#[allow(clippy::derivable_impls)]
impl Default for BusChannelStripParams {
    fn default() -> Self {
        #[cfg(feature = "gui")]
        let window_width = Arc::new(AtomicU32::new(crate::window_sizing::BASE_WINDOW_WIDTH));
        #[cfg(feature = "gui")]
        let window_height = Arc::new(AtomicU32::new(crate::window_sizing::BASE_WINDOW_HEIGHT));
        Self {
            global: GlobalParams::default(),
            api5500: Api5500Params::default(),
            buttercomp2: ButterComp2Params::default(),
            pultec: PultecParams::default(),
            dynamic_eq: DynamicEqParams::default(),
            transformer: TransformerParams::default(),
            punch: PunchParams::default(),
            haas: HaasParams::default(),
            sheen: SheenParams::default(),
            routing: RoutingParams::default(),

            #[cfg(feature = "gui")]
            editor_state: crate::editor::default_state(window_width.clone(), window_height.clone()),
            #[cfg(feature = "gui")]
            theme_daylight: Arc::new(AtomicBool::new(false)),
            #[cfg(feature = "gui")]
            window_width,
            #[cfg(feature = "gui")]
            window_height,
            #[cfg(feature = "gui")]
            meter_scale: Arc::new(AtomicU8::new(0)),
            #[cfg(feature = "gui")]
            aids: Arc::new(AtomicU32::new(0)),
        }
    }
}

#[cfg(all(test, feature = "gui"))]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// New sessions (and DAW projects saved before issue #24) must open in
    /// the "Studio" theme, not "Daylight" — a silent default flip would
    /// change every existing user's plugin appearance on next load.
    #[test]
    fn default_theme_is_studio() {
        let params = BusChannelStripParams::default();
        assert!(!params.theme_daylight.load(Ordering::Relaxed));
    }
}
