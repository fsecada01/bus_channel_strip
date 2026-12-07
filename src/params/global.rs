// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
use nice_plug::plugin::ParamValue;
use nice_plug::prelude::*;
use std::collections::BTreeMap;

#[derive(Params)]
pub struct GlobalParams {
    /// Global bypass — passes audio through without touching any module.
    #[id = "global_bypass"]
    pub global_bypass: BoolParam,

    /// Global auto-gain — compensates for loudness changes introduced by the chain.
    #[id = "global_auto_gain"]
    pub global_auto_gain: BoolParam,

    /// Output trim, the last stage of the chain.
    #[id = "gain"]
    pub gain: FloatParam,

    /// Input trim, ahead of the first module. Auto Gain measures before it.
    #[id = "input_gain"]
    pub input_gain: FloatParam,
}

/// A -30 to +30 dB gain, stored linear.
fn trim_param(name: &str) -> FloatParam {
    // This gain is stored as linear gain. NIH-plug comes with useful conversion functions
    // to treat these kinds of parameters as if we were dealing with decibels. Storing this
    // as decibels is easier to work with, but requires a conversion for every sample.
    FloatParam::new(
        name,
        util::db_to_gain(0.0),
        FloatRange::Skewed {
            min: util::db_to_gain(-30.0),
            max: util::db_to_gain(30.0),
            // This makes the range appear as if it was linear when displaying the values as
            // decibels
            factor: FloatRange::gain_skew_factor(-30.0, 30.0),
        },
    )
    // Because the gain parameter is stored as linear gain instead of storing the value as
    // decibels, we need logarithmic smoothing
    .with_smoother(SmoothingStyle::Logarithmic(50.0))
    .with_unit(" dB")
    // There are many predefined formatters we can use here. If the gain was stored as
    // decibels instead of as a linear gain value, we could have also used the
    // `.with_step_size(0.1)` function to get internal rounding.
    .with_value_to_string(formatters::v2s_f32_gain_to_db(2))
    .with_string_to_value(formatters::s2v_f32_gain_to_db())
}

impl Default for GlobalParams {
    fn default() -> Self {
        Self {
            global_bypass: BoolParam::new("Bypass", false),
            global_auto_gain: BoolParam::new("Auto Gain", false),

            gain: trim_param("Gain"),
            input_gain: trim_param("Input Gain"),
        }
    }
}

/// The per-module trim IDs: input, output, link.
const TRIM_IDS: [[&str; 3]; super::TRIMMED] = [
    ["api5500_trim_in", "api5500_trim_out", "api5500_trim_link"],
    ["comp_trim_in", "comp_trim_out", "comp_trim_link"],
    ["pultec_trim_in", "pultec_trim_out", "pultec_trim_link"],
    ["dyneq_trim_in", "dyneq_trim_out", "dyneq_trim_link"],
    [
        "transformer_trim_in",
        "transformer_trim_out",
        "transformer_trim_link",
    ],
    ["punch_trim_in", "punch_trim_out", "punch_trim_link"],
    ["haas_trim_in", "haas_trim_out", "haas_trim_link"],
    ["sheen_trim_in", "sheen_trim_out", "sheen_trim_link"],
];

/// Fill in parameters that did not exist when a state or preset was saved, where keeping
/// whatever is dialed in would change how it sounds: loading leaves missing IDs alone.
pub fn add_missing_params(params: &mut BTreeMap<String, ParamValue>) {
    // This can run on the audio thread. Checked first, so only an old state allocates, once;
    // nice-plug applies state under `permit_alloc`.
    if !params.contains_key("input_gain") {
        // Linear gain: 0 dB.
        params.insert("input_gain".to_string(), ParamValue::F32(1.0));
    }
    for [input, output, link] in TRIM_IDS {
        let neutral = [
            (input, ParamValue::F32(0.0)),
            (output, ParamValue::F32(0.0)),
            (link, ParamValue::Bool(true)),
        ];
        for (id, value) in neutral {
            if !params.contains_key(id) {
                params.insert(id.to_string(), value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The IDs filled into old states must be the ones the trims are saved under.
    #[test]
    fn trim_ids_match_the_parameters_and_fill_in_neutral() {
        let params = super::super::BusChannelStripParams::default();
        let mut declared: Vec<String> = params
            .param_map()
            .into_iter()
            .map(|(id, _, _)| id)
            .filter(|id| id.contains("_trim_"))
            .collect();
        let mut filled: Vec<String> = TRIM_IDS.iter().flatten().map(|id| id.to_string()).collect();
        declared.sort();
        filled.sort();
        assert_eq!(declared, filled);

        let mut state = BTreeMap::new();
        add_missing_params(&mut state);
        for [input, output, link] in TRIM_IDS {
            assert!(matches!(state[input], ParamValue::F32(v) if v == 0.0));
            assert!(matches!(state[output], ParamValue::F32(v) if v == 0.0));
            assert!(matches!(state[link], ParamValue::Bool(true)));
        }
    }

    /// The editor compares the loaded preset with the live parameters by count and value, so
    /// an old preset needs the new IDs filled in or it reads as modified.
    #[test]
    fn missing_input_gain_is_filled_at_unity_and_a_saved_one_is_kept() {
        let mut params = BTreeMap::new();
        add_missing_params(&mut params);
        assert_eq!(params.len(), 1 + 3 * super::super::TRIMMED);
        assert!(matches!(
            params.get("input_gain"),
            Some(ParamValue::F32(v)) if *v == 1.0
        ));

        params.insert("input_gain".to_string(), ParamValue::F32(2.0));
        add_missing_params(&mut params);
        assert!(matches!(
            params.get("input_gain"),
            Some(ParamValue::F32(v)) if *v == 2.0
        ));
    }
}
