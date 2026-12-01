// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Row of mutually exclusive push buttons bound to an enum parameter (Phase 5, hardware look).
//!
//! Used for the 1176 ratio selector: one button per variant, the selected one drawn pressed and
//! lit. Sprites are `ratio_btn_off` / `ratio_btn_on` from `scripts/render_api550_assets.py`.
//!
//! Variant `i` of `n` has normalized value `i / (n - 1)`, which is how NIH-plug maps an enum onto
//! `0..=1`; `tests::normalized_mapping_matches_the_enum` pins that against the real parameter.

use nice_plug::prelude::Param;
use vizia_plug::vizia::prelude::*;
use vizia_plug::widgets::param_base::ParamWidgetBase;

/// Normalized value of variant `index` among `count` variants.
pub fn variant_normalized(index: usize, count: usize) -> f32 {
    if count < 2 {
        0.0
    } else {
        index as f32 / (count - 1) as f32
    }
}

/// Variant index nearest to a normalized value.
pub fn variant_index(normalized: f32, count: usize) -> usize {
    if count < 2 {
        0
    } else {
        ((normalized.clamp(0.0, 1.0) * (count - 1) as f32).round() as usize).min(count - 1)
    }
}

enum ChoiceEvent {
    Select(usize),
}

pub struct ParamChoiceButtons {
    param_base: ParamWidgetBase,
    count: usize,
}

impl ParamChoiceButtons {
    /// One button per entry in `labels`, in variant order.
    pub fn new<'c, 'p, P>(
        cx: &'c mut Context,
        param: &'p P,
        labels: &'static [&'static str],
    ) -> Handle<'c, Self>
    where
        'p: 'c,
        P: Param + 'static,
    {
        let param_base = ParamWidgetBase::new(cx, param);
        let unmodulated = param_base.unmodulated_signal(cx);
        let count = labels.len();

        Self { param_base, count }.build(cx, move |cx| {
            HStack::new(cx, |cx| {
                for (i, label) in labels.iter().enumerate() {
                    let selected = Memo::new(move |_| variant_index(unmodulated.get(), count) == i);
                    Label::new(cx, *label)
                        .class("choice-btn")
                        .toggle_class("choice-btn-on", selected)
                        .width(Stretch(1.0))
                        .on_press(move |ex| ex.emit(ChoiceEvent::Select(i)))
                        .cursor(CursorIcon::Hand);
                }
            })
            .class("choice-row")
            .gap(Pixels(3.0))
            .width(Stretch(1.0))
            .height(Auto);
        })
    }
}

impl View for ParamChoiceButtons {
    fn element(&self) -> Option<&'static str> {
        Some("param-choice-buttons")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|choice, meta| match choice {
            ChoiceEvent::Select(i) => {
                self.param_base.begin_set_parameter(cx);
                self.param_base
                    .set_normalized_value(cx, variant_normalized(*i, self.count));
                self.param_base.end_set_parameter(cx);
                meta.consume();
            }
        });
    }
}

enum ToggleEvent {
    Flip,
}

/// One push button bound to a bool parameter: lit and pressed while the parameter is on.
pub struct ParamToggleButton {
    param_base: ParamWidgetBase,
}

impl ParamToggleButton {
    pub fn new<'c, 'p, P>(
        cx: &'c mut Context,
        param: &'p P,
        label: &'static str,
    ) -> Handle<'c, Self>
    where
        'p: 'c,
        P: Param + 'static,
    {
        let param_base = ParamWidgetBase::new(cx, param);
        let unmodulated = param_base.unmodulated_signal(cx);
        Self { param_base }.build(cx, move |cx| {
            let on = Memo::new(move |_| unmodulated.get() > 0.5);
            Label::new(cx, label)
                .class("choice-btn")
                .toggle_class("choice-btn-on", on)
                .size(Stretch(1.0))
                .on_press(|ex| ex.emit(ToggleEvent::Flip))
                .cursor(CursorIcon::Hand);
        })
    }
}

impl View for ParamToggleButton {
    fn element(&self) -> Option<&'static str> {
        Some("param-toggle-button")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|toggle, meta| match toggle {
            ToggleEvent::Flip => {
                let next = if self.param_base.unmodulated_normalized_value() > 0.5 {
                    0.0
                } else {
                    1.0
                };
                self.param_base.begin_set_parameter(cx);
                self.param_base.set_normalized_value(cx, next);
                self.param_base.end_set_parameter(cx);
                meta.consume();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buttercomp2::FetRatio;
    use nice_plug::prelude::EnumParam;

    #[test]
    fn index_and_normalized_round_trip() {
        for n in 2..=8 {
            for i in 0..n {
                assert_eq!(variant_index(variant_normalized(i, n), n), i);
            }
        }
    }

    #[test]
    fn out_of_range_values_clamp() {
        assert_eq!(variant_index(-1.0, 5), 0);
        assert_eq!(variant_index(2.0, 5), 4);
    }

    #[test]
    fn normalized_mapping_matches_the_enum() {
        let p = EnumParam::new("ratio", FetRatio::R4);
        let all = [
            FetRatio::R4,
            FetRatio::R8,
            FetRatio::R12,
            FetRatio::R20,
            FetRatio::All,
        ];
        for (i, expect) in all.iter().enumerate() {
            assert_eq!(p.preview_plain(variant_normalized(i, all.len())), *expect);
        }
    }
}
