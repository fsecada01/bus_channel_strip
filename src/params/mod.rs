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
mod trims;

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
pub use trims::TrimParams;
#[cfg(feature = "gui")]
pub use trims::TRIM_RANGE_DB;

/// Module codes with trims: the seven slot modules, then Sheen.
pub const TRIMMED: usize = 8;
/// Sheen's code. It is not a slot module.
pub const SHEEN_TRIM: usize = 7;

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

    // Gain into and out of each module and Sheen. The prefix gives each its own IDs.
    #[nested(id_prefix = "api5500")]
    pub trim_api5500: TrimParams,
    #[nested(id_prefix = "comp")]
    pub trim_comp: TrimParams,
    #[nested(id_prefix = "pultec")]
    pub trim_pultec: TrimParams,
    #[nested(id_prefix = "dyneq")]
    pub trim_dyneq: TrimParams,
    #[nested(id_prefix = "transformer")]
    pub trim_transformer: TrimParams,
    #[nested(id_prefix = "punch")]
    pub trim_punch: TrimParams,
    #[nested(id_prefix = "haas")]
    pub trim_haas: TrimParams,
    #[nested(id_prefix = "sheen")]
    pub trim_sheen: TrimParams,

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

    /// Which trim faders show their full ±24 dB rather than ±12 dB: one bit per module code.
    #[cfg(feature = "gui")]
    #[persist = "ui-trim-wide"]
    pub trim_wide: Arc<AtomicU32>,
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
            trim_api5500: TrimParams::new("API 5500"),
            trim_comp: TrimParams::new("Comp"),
            trim_pultec: TrimParams::new("Pultec"),
            trim_dyneq: TrimParams::new("Dyn EQ"),
            trim_transformer: TrimParams::new("Transformer"),
            trim_punch: TrimParams::new("Punch"),
            trim_haas: TrimParams::new("Haas"),
            trim_sheen: TrimParams::new("Sheen"),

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
            #[cfg(feature = "gui")]
            trim_wide: Arc::new(AtomicU32::new(0)),
        }
    }
}

impl BusChannelStripParams {
    /// The trims of module `code`: a slot module's index, or [`SHEEN_TRIM`].
    pub fn trim(&self, code: usize) -> &TrimParams {
        match code {
            0 => &self.trim_api5500,
            1 => &self.trim_comp,
            2 => &self.trim_pultec,
            3 => &self.trim_dyneq,
            4 => &self.trim_transformer,
            5 => &self.trim_punch,
            6 => &self.trim_haas,
            _ => &self.trim_sheen,
        }
    }

    /// Whether module `code` is switched off.
    pub fn module_bypassed(&self, code: usize) -> bool {
        match code {
            0 => self.api5500.eq_bypass.value(),
            1 => self.buttercomp2.comp_bypass.value(),
            2 => self.pultec.pultec_bypass.value(),
            3 => self.dynamic_eq.dyneq_bypass.value(),
            4 => self.transformer.transformer_bypass.value(),
            5 => self.punch.punch_bypass.value(),
            6 => self.haas.haas_bypass.value(),
            _ => self.sheen.sheen_bypass.value(),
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
