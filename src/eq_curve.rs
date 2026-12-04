// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! What an EQ's current settings do to the spectrum, for the card strips and the graphs.
//! Computed from parameter values alone, with no access to the audio thread's filters.

use crate::api5500::Api5500;
use crate::pultec::PultecEQ;
use crate::sheen::SheenModule;
use crate::{BusChannelStripParams, ModuleType};
use std::sync::Arc;

/// API5500 response at `hz`, dB.
pub fn api5500_db(params: &BusChannelStripParams, sample_rate: f32, hz: f32) -> f32 {
    let p = &params.api5500;
    Api5500::frequency_response_db(
        sample_rate,
        p.lf_freq.value(),
        p.lf_gain.value(),
        p.lmf_freq.value(),
        p.lmf_gain.value(),
        p.lmf_q.value(),
        p.mf_freq.value(),
        p.mf_gain.value(),
        p.mf_q.value(),
        p.hmf_freq.value(),
        p.hmf_gain.value(),
        p.hmf_q.value(),
        p.hf_freq.value(),
        p.hf_gain.value(),
        hz,
    )
}

/// Pultec EQ response at `hz`, dB. The tube stage is not part of it.
pub fn pultec_db(params: &BusChannelStripParams, sample_rate: f32, hz: f32) -> f32 {
    let p = &params.pultec;
    PultecEQ::frequency_response_db(
        sample_rate,
        p.pultec_lf_boost_freq.value(),
        p.pultec_lf_boost_gain.value(),
        p.pultec_lf_boost_bandwidth.value(),
        p.pultec_lf_cut_freq.value(),
        p.pultec_lf_cut_gain.value(),
        p.pultec_lf_cut_bandwidth.value(),
        p.pultec_hf_boost_freq.value(),
        p.pultec_hf_boost_gain.value(),
        p.pultec_hf_boost_bandwidth.value(),
        p.pultec_hf_cut_freq.value(),
        p.pultec_hf_cut_gain.value(),
        hz,
    )
}

/// Sheen's three EQ stages at `hz`, dB. WARMTH and WIDTH are not part of it.
pub fn sheen_db(params: &BusChannelStripParams, sample_rate: f32, hz: f32) -> f32 {
    let p = &params.sheen;
    SheenModule::frequency_response_db(
        sample_rate,
        p.sheen_body_db.value(),
        p.sheen_body_bypass.value(),
        p.sheen_presence_db.value(),
        p.sheen_presence_bypass.value(),
        p.sheen_air_db.value(),
        p.sheen_air_bypass.value(),
        hz,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Api5500,
    Pultec,
    Sheen,
}

/// The settings curve of one EQ module.
#[derive(Clone)]
pub struct EqCurve {
    kind: Kind,
    params: Arc<BusChannelStripParams>,
}

impl EqCurve {
    /// `None` for modules without an EQ curve.
    pub fn for_module(module: ModuleType, params: &Arc<BusChannelStripParams>) -> Option<Self> {
        let kind = match module {
            ModuleType::Api5500EQ => Kind::Api5500,
            ModuleType::PultecEQ => Kind::Pultec,
            _ => return None,
        };
        Some(Self {
            kind,
            params: params.clone(),
        })
    }

    /// The curve of the Sheen stage, which is not a rack module.
    pub fn sheen(params: &Arc<BusChannelStripParams>) -> Self {
        Self {
            kind: Kind::Sheen,
            params: params.clone(),
        }
    }

    /// dB from the zero line to the top of the graph. Fixed per module, so that turning a knob
    /// moves the curve and never the scale.
    pub fn range_db(&self) -> f32 {
        match self.kind {
            Kind::Api5500 => 18.0,
            Kind::Pultec => 24.0,
            Kind::Sheen => 6.0,
        }
    }

    /// False while the module is switched off.
    pub fn is_active(&self) -> bool {
        match self.kind {
            Kind::Api5500 => !self.params.api5500.eq_bypass.value(),
            Kind::Pultec => !self.params.pultec.pultec_bypass.value(),
            Kind::Sheen => !self.params.sheen.sheen_bypass.value(),
        }
    }

    /// Response at `hz`, dB.
    pub fn db(&self, sample_rate: f32, hz: f32) -> f32 {
        match self.kind {
            Kind::Api5500 => api5500_db(&self.params, sample_rate, hz),
            Kind::Pultec => pultec_db(&self.params, sample_rate, hz),
            Kind::Sheen => sheen_db(&self.params, sample_rate, hz),
        }
    }

    /// Height of `db` within the graph, 0.0 at the bottom, 0.5 at 0 dB and 1.0 at the top.
    pub fn height_frac(&self, db: f32) -> f32 {
        (0.5 + 0.5 * db / self.range_db()).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_equalisers_have_a_curve() {
        let params = Arc::new(BusChannelStripParams::default());
        assert!(EqCurve::for_module(ModuleType::Api5500EQ, &params).is_some());
        assert!(EqCurve::for_module(ModuleType::PultecEQ, &params).is_some());
        assert!(EqCurve::for_module(ModuleType::ButterComp2, &params).is_none());
    }

    #[test]
    fn zero_db_is_the_middle_and_the_range_is_the_edges() {
        let params = Arc::new(BusChannelStripParams::default());
        let curve = EqCurve::for_module(ModuleType::PultecEQ, &params).unwrap();
        assert_eq!(curve.height_frac(0.0), 0.5);
        assert_eq!(curve.height_frac(curve.range_db()), 1.0);
        assert_eq!(curve.height_frac(-100.0), 0.0);
    }
}
