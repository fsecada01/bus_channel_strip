// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Gain into and out of each module, and into and out of Sheen.

use nice_plug::prelude::*;

/// Both trims span plus and minus this.
pub const TRIM_RANGE_DB: f32 = 24.0;

/// One module's trims, nested once per module under that module's ID prefix.
#[derive(Params)]
pub struct TrimParams {
    #[id = "trim_in"]
    pub input: FloatParam,
    #[id = "trim_out"]
    pub output: FloatParam,
    /// Take the input trim back off at the output, so driving a module harder keeps its level.
    #[id = "trim_link"]
    pub link: BoolParam,
}

/// A trim stored in dB, with no smoother: `shaping::GainRamp` glides it.
fn trim_db(name: String) -> FloatParam {
    FloatParam::new(
        name,
        0.0,
        FloatRange::Linear {
            min: -TRIM_RANGE_DB,
            max: TRIM_RANGE_DB,
        },
    )
    .with_step_size(0.1)
    .with_unit(" dB")
}

impl TrimParams {
    /// `module` leads each parameter's name in the host.
    pub fn new(module: &str) -> Self {
        Self {
            input: trim_db(format!("{module} In Trim")),
            output: trim_db(format!("{module} Out Trim")),
            link: BoolParam::new(format!("{module} Trim Link"), true),
        }
    }

    /// The gains to apply ahead of and behind the module, in dB. A bypassed module sits at
    /// unity whatever its trims say.
    pub fn targets_db(&self, bypassed: bool) -> (f32, f32) {
        if bypassed {
            return (0.0, 0.0);
        }
        let input = self.input.value();
        let linked = if self.link.value() { input } else { 0.0 };
        (input, self.output.value() - linked)
    }
}
