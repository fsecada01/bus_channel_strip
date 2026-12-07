// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! A module's detailed view, in place of the rack: long trim faders, a large graph and every
//! control the module has, with larger knobs. A click on a module's name plate opens it; STRIP VIEW
//! or Esc goes back. The Dynamic EQ has a view of its own.

use nice_plug::prelude::*;
use vizia_plug::vizia::prelude::*;
use vizia_plug::vizia::vg;

use super::{
    module_type_name, module_type_subtitle, module_type_to_theme, unless_ears_only,
    usize_to_module_type, AppEvent, BackView, Data, LevelMeterBar,
};
use crate::components;
use crate::fader::{FaderCap, FaderShape};
use crate::icons::{Icon, IconKind};
use crate::knob::KnobKind;
use crate::metering;
use crate::module_graph::{self, GraphFeed};
use crate::{BusChannelStripParams, ModuleType};
use std::sync::Arc;

/// The graph takes what the header and the controls leave, and at least this.
const GRAPH_MIN_PX: f32 = 160.0;
/// A column of knobs, at most three high.
const COLUMN_PX: f32 = 112.0;
/// The view scrolls in a window shorter than this.
const VIEW: BackView = BackView {
    class: "module-view",
    min_height: 720.0,
};

type FloatMap = fn(&Arc<BusChannelStripParams>) -> &FloatParam;

/// A column `base_px` wide at 100 % zoom, wider when zoomed in.
fn zoomed(zoom: Signal<u8>, base_px: f32) -> Memo<Units> {
    Memo::new(move |_| {
        let factor = crate::window_sizing::scale_factor_for_zoom(zoom.get()) as f32;
        Pixels(base_px * factor.max(1.0))
    })
}

/// The ButterComp2 faceplate follows the model: FET, Optical, VCA. All false for other modules.
fn compressor_looks(cx: &mut Context, module: ModuleType) -> [Memo<bool>; 3] {
    [super::MODEL_FET, super::MODEL_OPTICAL, super::MODEL_VCA].map(|model| {
        super::param_memo(cx, move |params| {
            module == ModuleType::ButterComp2 && super::compressor_model_is(params, model)
        })
    })
}

/// Follows `module_view`, and is hidden while that is empty.
pub(super) fn build_module_view(cx: &mut Context) {
    let open = cx.data::<Data>().module_view;
    let shown = open.map(|module| {
        if usize_to_module_type(*module) == ModuleType::Empty {
            Display::None
        } else {
            Display::Flex
        }
    });
    super::build_back_view(cx, VIEW, shown, move |cx| {
        Binding::new(cx, open, move |cx| {
            let module = usize_to_module_type(open.get());
            if module != ModuleType::Empty {
                build_panel(cx, module);
            }
        });
    });
}

fn build_panel(cx: &mut Context, module: ModuleType) {
    let theme = module_type_to_theme(module);
    let accent = theme.accent_color();
    let code = crate::module_type_index(module);
    let looks = compressor_looks(cx, module);
    VStack::new(cx, move |cx| {
        build_header(cx, module, accent);
        super::trim::build_trims(cx, code, accent);
        build_graph(cx, module, accent);
        HStack::new(cx, move |cx| build_controls(cx, module))
            .height(Auto)
            .width(Stretch(1.0))
            .alignment(Alignment::TopCenter)
            .gap(Pixels(16.0));
    })
    .class("module-faceplate")
    .class(theme.class_name())
    .toggle_class("bc2-fet", looks[0])
    .toggle_class("bc2-optical", looks[1])
    .toggle_class("bc2-vca", looks[2])
    // Set here: the theme's own border would otherwise win.
    .border_width(Pixels(2.0))
    .border_color(accent)
    .background_color(Color::rgb(42, 42, 42))
    .padding(Pixels(12.0))
    .gap(Pixels(10.0))
    .width(Stretch(1.0))
    .height(Stretch(1.0));
}

// -- Header -------------------------------------------------------------------

fn build_header(cx: &mut Context, module: ModuleType, accent: Color) {
    let code = crate::module_type_index(module);
    let aids = cx.data::<Data>().aids;
    HStack::new(cx, |cx| {
        components::attach_tooltip(
            Button::new(cx, |cx| {
                HStack::new(cx, |cx| {
                    Icon::new(
                        cx,
                        IconKind::ChevronLeft,
                        vg::Color::from_argb(255, 232, 236, 242),
                    )
                    .width(Pixels(11.0))
                    .height(Pixels(11.0));
                    Label::new(cx, "STRIP VIEW");
                })
                .alignment(Alignment::Center)
                .width(Auto)
                .height(Stretch(1.0))
                .gap(Pixels(6.0))
            })
            .on_press(|cx| cx.emit(AppEvent::CloseModule))
            .class("detail-chip")
            .cursor(CursorIcon::Hand),
            "module_view_back",
        );
        let name = Label::new(cx, module_type_name(module)).class("module-name");
        // ButterComp2's name colour comes from CSS so the light Optical plate can override it;
        // an inline colour would always win.
        if module != ModuleType::ButterComp2 {
            name.color(accent);
        }
        Label::new(cx, module_type_subtitle(module)).class("module-type");
        Element::new(cx).width(Stretch(1.0)).height(Pixels(1.0));
        build_readings(cx, module);
        Element::new(cx).width(Stretch(1.0)).height(Pixels(1.0));
        VStack::new(cx, |cx| build_active_button(cx, module))
            .width(Pixels(88.0))
            .height(Auto);
        components::attach_tooltip(
            Button::new(cx, |cx| Label::new(cx, "METERS"))
                .on_press(move |cx| cx.emit(AppEvent::ToggleMeters(code)))
                .class("detail-chip")
                .toggle_class(
                    "view-switch-on",
                    aids.map(move |switches| metering::meters_shown(*switches, code)),
                )
                .display(unless_ears_only(aids)),
            "meters_toggle",
        );
    })
    .class("detail-header")
    .width(Stretch(1.0))
    .height(Pixels(32.0))
    .alignment(Alignment::Left)
    .gap(Pixels(8.0));
}

fn build_active_button(cx: &mut Context, module: ModuleType) {
    let params = cx.data::<Data>().params.clone();
    match module {
        ModuleType::Api5500EQ => {
            components::create_active_led_button(cx, "eq_bypass", &params, |p| {
                &p.api5500.eq_bypass
            });
        }
        ModuleType::ButterComp2 => {
            components::create_active_led_button(cx, "comp_bypass", &params, |p| {
                &p.buttercomp2.comp_bypass
            });
        }
        ModuleType::PultecEQ => {
            components::create_active_led_button(cx, "pultec_bypass", &params, |p| {
                &p.pultec.pultec_bypass
            });
        }
        #[cfg(feature = "dynamic_eq")]
        ModuleType::DynamicEQ => {
            components::create_active_led_button(cx, "dyneq_bypass", &params, |p| {
                &p.dynamic_eq.dyneq_bypass
            });
        }
        ModuleType::Transformer => {
            components::create_active_led_button(cx, "transformer_bypass", &params, |p| {
                &p.transformer.transformer_bypass
            });
        }
        #[cfg(feature = "punch")]
        ModuleType::Punch => {
            components::create_active_led_button(cx, "punch_bypass", &params, |p| {
                &p.punch.punch_bypass
            });
        }
        #[cfg(feature = "haas")]
        ModuleType::Haas => {
            components::create_active_led_button(cx, "haas_bypass", &params, |p| {
                &p.haas.haas_bypass
            });
        }
        _ => {}
    }
}

// -- Readings and graph -------------------------------------------------------

/// What a module reads besides the trim block's meters: saturation and true peak. METERS hides
/// them.
fn build_readings(cx: &mut Context, module: ModuleType) {
    let code = crate::module_type_index(module);
    let aids = cx.data::<Data>().aids;
    HStack::new(cx, move |cx| {
        let data = cx.data::<Data>();
        let (transformer_sat, punch_sat, true_peak) = (
            data.transformer_sat_data.clone(),
            data.punch_sat_data.clone(),
            data.true_peak_data.clone(),
        );
        match module {
            ModuleType::Transformer => {
                Label::new(cx, "SATURATION").class("section-label");
                LevelMeterBar::new(cx, transformer_sat, 0.0, 0.5, (220, 200, 80, 60))
                    .height(Pixels(14.0))
                    .width(Pixels(160.0));
            }
            #[cfg(feature = "punch")]
            ModuleType::Punch => {
                Label::new(cx, "TRUE PEAK").class("section-label");
                super::PunchTruePeakMeter::new(cx, true_peak)
                    .class("punch-true-peak-meter")
                    .height(Pixels(20.0))
                    .width(Pixels(150.0));
                // Punch's clip and transient activity.
                Label::new(cx, "SAT").class("section-label");
                LevelMeterBar::new(cx, punch_sat, 0.0, 1.0, (220, 0, 160, 255))
                    .height(Pixels(14.0))
                    .width(Pixels(100.0));
            }
            _ => {}
        }
        #[cfg(not(feature = "punch"))]
        let _ = (punch_sat, true_peak);
    })
    .display(aids.map(move |switches| {
        if metering::meters_shown(*switches, code) {
            Display::Flex
        } else {
            Display::None
        }
    }))
    .width(Auto)
    .height(Stretch(1.0))
    .alignment(Alignment::Center)
    .gap(Pixels(8.0));
}

/// The graph of what the settings do, hidden with EARS ONLY.
fn build_graph(cx: &mut Context, module: ModuleType, accent: Color) {
    let data = cx.data::<Data>();
    let aids = data.aids;
    let feed = GraphFeed {
        params: data.params.clone(),
        taps: data.taps.clone(),
        meters: data.meters.clone(),
        sample_rate: data.sample_rate.clone(),
    };
    let (legend, scale_note) = module_graph::captions(module);
    VStack::new(cx, |cx| {
        Label::new(cx, legend)
            .class("graph-legend")
            .height(Pixels(14.0))
            .width(Stretch(1.0));
        module_graph::build_graph(cx, module, accent, &feed);
        Label::new(cx, scale_note)
            .class("graph-legend")
            .height(Pixels(14.0))
            .width(Stretch(1.0));
    })
    .class("detail-graph")
    .display(unless_ears_only(aids))
    .width(Stretch(1.0))
    .height(Stretch(1.0))
    .min_height(Pixels(GRAPH_MIN_PX))
    .gap(Pixels(4.0));
}

// -- Controls -----------------------------------------------------------------

/// A titled column of controls, `width` wide at 100 % zoom.
fn column(cx: &mut Context, title: &'static str, width: f32, content: impl FnOnce(&mut Context)) {
    let zoom = cx.data::<Data>().zoom_level;
    VStack::new(cx, |cx| {
        Label::new(cx, title)
            .class("section-label")
            .height(Pixels(16.0))
            .width(Stretch(1.0));
        content(cx);
    })
    .width(zoomed(zoom, width))
    .height(Auto)
    .alignment(Alignment::TopCenter)
    .gap(Pixels(4.0));
}

fn knob(
    cx: &mut Context,
    label: &'static str,
    tooltip: &'static str,
    kind: KnobKind,
    param: FloatMap,
) {
    let params = cx.data::<Data>().params.clone();
    components::create_precise_knob(cx, label, tooltip, kind, &params, param);
}

fn build_controls(cx: &mut Context, module: ModuleType) {
    match module {
        ModuleType::Api5500EQ => api5500_columns(cx),
        ModuleType::ButterComp2 => compressor_columns(cx),
        ModuleType::PultecEQ => pultec_columns(cx),
        ModuleType::Transformer => transformer_columns(cx),
        ModuleType::Punch => punch_columns(cx),
        ModuleType::Haas => haas_columns(cx),
        // The Dynamic EQ opens its own view.
        ModuleType::DynamicEQ | ModuleType::Empty => {}
    }
}

/// The five bands of the 550, low to high. The shelves have no Q.
fn api5500_columns(cx: &mut Context) {
    use KnobKind::{Freq, Gain, Q};
    column(cx, "LF SHELF", COLUMN_PX, |cx| {
        knob(cx, "FREQ", "lf_freq", Freq, |p| &p.api5500.lf_freq);
        knob(cx, "GAIN", "lf_gain", Gain, |p| &p.api5500.lf_gain);
    });
    column(cx, "LMF", COLUMN_PX, |cx| {
        knob(cx, "FREQ", "lmf_freq", Freq, |p| &p.api5500.lmf_freq);
        knob(cx, "GAIN", "lmf_gain", Gain, |p| &p.api5500.lmf_gain);
        knob(cx, "Q", "lmf_q", Q, |p| &p.api5500.lmf_q);
    });
    column(cx, "MF", COLUMN_PX, |cx| {
        knob(cx, "FREQ", "mf_freq", Freq, |p| &p.api5500.mf_freq);
        knob(cx, "GAIN", "mf_gain", Gain, |p| &p.api5500.mf_gain);
        knob(cx, "Q", "mf_q", Q, |p| &p.api5500.mf_q);
    });
    column(cx, "HMF", COLUMN_PX, |cx| {
        knob(cx, "FREQ", "hmf_freq", Freq, |p| &p.api5500.hmf_freq);
        knob(cx, "GAIN", "hmf_gain", Gain, |p| &p.api5500.hmf_gain);
        knob(cx, "Q", "hmf_q", Q, |p| &p.api5500.hmf_q);
    });
    column(cx, "HF SHELF", COLUMN_PX, |cx| {
        knob(cx, "FREQ", "hf_freq", Freq, |p| &p.api5500.hf_freq);
        knob(cx, "GAIN", "hf_gain", Gain, |p| &p.api5500.hf_gain);
    });
}

/// The EQP-1A's low boost and cut have their own frequencies: boost at 60 Hz and cut at 200 Hz
/// for tight lows.
fn pultec_columns(cx: &mut Context) {
    use KnobKind::{Brass, Chicken};
    column(cx, "LF BOOST", COLUMN_PX, |cx| {
        knob(cx, "FREQ", "pultec_lf_boost_freq", Chicken, |p| {
            &p.pultec.pultec_lf_boost_freq
        });
        knob(cx, "BOOST", "pultec_lf_boost_gain", Brass, |p| {
            &p.pultec.pultec_lf_boost_gain
        });
        knob(cx, "BW", "pultec_lf_bw", Brass, |p| {
            &p.pultec.pultec_lf_boost_bandwidth
        });
    });
    column(cx, "LF ATTEN", COLUMN_PX, |cx| {
        knob(cx, "FREQ", "pultec_lf_cut_freq", Chicken, |p| {
            &p.pultec.pultec_lf_cut_freq
        });
        knob(cx, "ATTEN", "pultec_lf_cut_gain", Brass, |p| {
            &p.pultec.pultec_lf_cut_gain
        });
        knob(cx, "BW", "pultec_lf_cut_bw", Brass, |p| {
            &p.pultec.pultec_lf_cut_bandwidth
        });
    });
    column(cx, "HF BOOST", COLUMN_PX, |cx| {
        knob(cx, "FREQ", "pultec_hf_boost_freq", Chicken, |p| {
            &p.pultec.pultec_hf_boost_freq
        });
        knob(cx, "BOOST", "pultec_hf_boost_gain", Brass, |p| {
            &p.pultec.pultec_hf_boost_gain
        });
        knob(cx, "BW", "pultec_hf_boost_bandwidth", Brass, |p| {
            &p.pultec.pultec_hf_boost_bandwidth
        });
    });
    column(cx, "HF ATTEN", COLUMN_PX, |cx| {
        knob(cx, "FREQ", "pultec_hf_cut_freq", Chicken, |p| {
            &p.pultec.pultec_hf_cut_freq
        });
        knob(cx, "ATTEN", "pultec_hf_cut_gain", Brass, |p| {
            &p.pultec.pultec_hf_cut_gain
        });
    });
    column(cx, "OUTPUT", COLUMN_PX, |cx| {
        knob(cx, "TUBE DRIVE", "pultec_tube_drive", Brass, |p| {
            &p.pultec.pultec_tube_drive
        });
        let params = cx.data::<Data>().params.clone();
        components::create_toggle_button(
            cx,
            "LIN PHASE",
            "pultec_linear_phase",
            "LINEAR",
            &params,
            |p| &p.pultec.pultec_linear_phase,
        );
    });
}

fn transformer_columns(cx: &mut Context) {
    use KnobKind::{Davies, Oxide};
    column(cx, "CORE", 124.0, |cx| {
        let params = cx.data::<Data>().params.clone();
        components::create_param_slider(cx, "MODEL", "transformer_model", &params, |p| {
            &p.transformer.transformer_model
        });
        knob(cx, "COMP", "transformer_compression", Oxide, |p| {
            &p.transformer.transformer_compression
        });
    });
    column(cx, "INPUT", COLUMN_PX, |cx| {
        knob(cx, "DRIVE", "transformer_input_drive", Davies, |p| {
            &p.transformer.transformer_input_drive
        });
        knob(cx, "SAT", "transformer_input_saturation", Davies, |p| {
            &p.transformer.transformer_input_saturation
        });
    });
    column(cx, "OUTPUT", COLUMN_PX, |cx| {
        knob(cx, "DRIVE", "transformer_output_drive", Davies, |p| {
            &p.transformer.transformer_output_drive
        });
        knob(cx, "SAT", "transformer_output_saturation", Davies, |p| {
            &p.transformer.transformer_output_saturation
        });
    });
    column(cx, "TONE", COLUMN_PX, |cx| {
        knob(cx, "LOW", "transformer_low_response", Oxide, |p| {
            &p.transformer.transformer_low_response
        });
        knob(cx, "HIGH", "transformer_high_response", Oxide, |p| {
            &p.transformer.transformer_high_response
        });
    });
}

#[cfg(feature = "punch")]
fn punch_columns(cx: &mut Context) {
    use KnobKind::{Crimson, Dual};
    column(cx, "CLIP", COLUMN_PX, |cx| {
        knob(cx, "THRESH", "punch_threshold", Crimson, |p| {
            &p.punch.punch_threshold
        });
        knob(cx, "SOFT", "punch_softness", Crimson, |p| {
            &p.punch.punch_softness
        });
    });
    column(cx, "SHAPE", 124.0, |cx| {
        let params = cx.data::<Data>().params.clone();
        components::create_param_slider(cx, "MODE", "punch_clip_mode", &params, |p| {
            &p.punch.punch_clip_mode
        });
        components::create_param_slider(cx, "OVSMP", "punch_oversampling", &params, |p| {
            &p.punch.punch_oversampling
        });
    });
    column(cx, "TRANSIENT", COLUMN_PX, |cx| {
        knob(cx, "ATTACK", "punch_attack", Crimson, |p| {
            &p.punch.punch_attack
        });
        knob(cx, "SUSTAIN", "punch_sustain", Crimson, |p| {
            &p.punch.punch_sustain
        });
        knob(cx, "SENS", "punch_sensitivity", Crimson, |p| {
            &p.punch.punch_sensitivity
        });
    });
    column(cx, "GAIN", COLUMN_PX, |cx| {
        knob(cx, "IN", "punch_input_gain", Dual, |p| {
            &p.punch.punch_input_gain
        });
        knob(cx, "OUT", "punch_output_gain", Dual, |p| {
            &p.punch.punch_output_gain
        });
    });
    column(cx, "BLEND", COLUMN_PX, |cx| {
        knob(cx, "MIX", "punch_mix", Dual, |p| &p.punch.punch_mix);
        knob(cx, "WET HPF", "punch_wet_hpf", Dual, |p| {
            &p.punch.punch_wet_hpf_hz
        });
    });
}

#[cfg(not(feature = "punch"))]
fn punch_columns(_cx: &mut Context) {}

#[cfg(feature = "haas")]
fn haas_columns(cx: &mut Context) {
    use KnobKind::Indigo;
    column(cx, "M/S GAIN", 140.0, |cx| {
        components::module_row(cx, |cx| {
            let params = cx.data::<Data>().params.clone();
            components::create_fader(
                cx,
                "MID",
                "haas_mid_gain",
                FaderShape::Tall,
                FaderCap::Black,
                &params,
                |p| &p.haas.haas_mid_gain,
            );
            components::create_fader(
                cx,
                "SIDE",
                "haas_side_gain",
                FaderShape::Tall,
                FaderCap::Ivory,
                &params,
                |p| &p.haas.haas_side_gain,
            );
        });
    });
    column(cx, "COMB", 124.0, |cx| {
        knob(cx, "DEPTH", "haas_comb_depth", Indigo, |p| {
            &p.haas.haas_comb_depth
        });
        knob(cx, "TIME", "haas_comb_time", Indigo, |p| {
            &p.haas.haas_comb_time
        });
        let params = cx.data::<Data>().params.clone();
        components::create_param_slider(cx, "MODE", "haas_comb_mode", &params, |p| {
            &p.haas.haas_comb_mode
        });
    });
    column(cx, "OUTPUT", 200.0, |cx| {
        let params = cx.data::<Data>().params.clone();
        components::create_fader(
            cx,
            "MIX",
            "haas_mix",
            FaderShape::Wide,
            FaderCap::Black,
            &params,
            |p| &p.haas.haas_mix,
        );
    });
}

#[cfg(not(feature = "haas"))]
fn haas_columns(_cx: &mut Context) {
    let _ = (FaderShape::Tall, FaderCap::Black);
}

// -- Compressor ---------------------------------------------------------------

/// Rebuilt when the model changes: each has its own controls.
fn compressor_columns(cx: &mut Context) {
    #[cfg(feature = "buttercomp2")]
    {
        let model = super::param_memo(cx, |params| params.buttercomp2.comp_model.value() as usize);
        Binding::new(cx, model, move |cx| match model.get() {
            super::MODEL_OPTICAL => optical_columns(cx),
            super::MODEL_VCA => vca_columns(cx),
            super::MODEL_FET => fet_columns(cx),
            _ => classic_columns(cx),
        });
    }
    #[cfg(not(feature = "buttercomp2"))]
    classic_columns(cx);
}

/// The model switch tops the first column of every model.
fn model_column(cx: &mut Context, content: impl FnOnce(&mut Context)) {
    column(cx, "MAIN", 124.0, |cx| {
        #[cfg(feature = "buttercomp2")]
        {
            let params = cx.data::<Data>().params.clone();
            components::create_param_slider(cx, "MODEL", "comp_model", &params, |p| {
                &p.buttercomp2.comp_model
            });
        }
        content(cx);
    });
}

fn classic_columns(cx: &mut Context) {
    use KnobKind::Gain;
    model_column(cx, |cx| {
        knob(cx, "COMPRESS", "comp_compress", Gain, |p| {
            &p.buttercomp2.comp_compress
        });
        knob(cx, "OUTPUT", "comp_output", Gain, |p| {
            &p.buttercomp2.comp_output
        });
    });
    column(cx, "BLEND", COLUMN_PX, |cx| {
        knob(cx, "SC HP", "comp_sc_hp", Gain, |p| {
            &p.buttercomp2.comp_sc_hp_freq
        });
        knob(cx, "DRY/WET", "comp_dry_wet", Gain, |p| {
            &p.buttercomp2.comp_dry_wet
        });
    });
}

fn vca_columns(cx: &mut Context) {
    use KnobKind::Hex;
    model_column(cx, |cx| {
        knob(cx, "THRESH", "comp_vca_thresh", Hex, |p| {
            &p.buttercomp2.vca_thresh
        });
        knob(cx, "RATIO", "comp_vca_ratio", Hex, |p| {
            &p.buttercomp2.vca_ratio
        });
    });
    column(cx, "TIMING", COLUMN_PX, |cx| {
        knob(cx, "ATTACK", "comp_vca_atk", Hex, |p| {
            &p.buttercomp2.vca_atk
        });
        knob(cx, "RELEASE", "comp_vca_rel", Hex, |p| {
            &p.buttercomp2.vca_rel
        });
    });
    column(cx, "BLEND", COLUMN_PX, |cx| {
        knob(cx, "SC HP", "comp_sc_hp", Hex, |p| {
            &p.buttercomp2.comp_sc_hp_freq
        });
        knob(cx, "MIX", "comp_dry_wet", Hex, |p| {
            &p.buttercomp2.comp_dry_wet
        });
    });
}

fn optical_columns(cx: &mut Context) {
    use KnobKind::{Bakelite, Davies};
    model_column(cx, |cx| {
        knob(cx, "THRESH", "comp_opt_thresh", Davies, |p| {
            &p.buttercomp2.opt_thresh
        });
        knob(cx, "SPEED", "comp_opt_speed", Davies, |p| {
            &p.buttercomp2.opt_speed
        });
    });
    column(cx, "BLEND", COLUMN_PX, |cx| {
        knob(cx, "CHAR %", "comp_opt_char", Bakelite, |p| {
            &p.buttercomp2.opt_char
        });
        knob(cx, "SC HP", "comp_sc_hp", Bakelite, |p| {
            &p.buttercomp2.comp_sc_hp_freq
        });
        knob(cx, "MIX", "comp_dry_wet", Bakelite, |p| {
            &p.buttercomp2.comp_dry_wet
        });
    });
}

/// Laid out as the 1176's front panel: input and output, attack and release, then the ratios.
fn fet_columns(cx: &mut Context) {
    use KnobKind::Fluted;
    model_column(cx, |cx| {
        knob(cx, "INPUT", "comp_fet_input", Fluted, |p| {
            &p.buttercomp2.fet_input_db
        });
        knob(cx, "OUTPUT", "comp_fet_output", Fluted, |p| {
            &p.buttercomp2.fet_output_db
        });
    });
    column(cx, "TIMING", COLUMN_PX, |cx| {
        knob(cx, "ATTACK", "comp_fet_atk", Fluted, |p| {
            &p.buttercomp2.fet_attack_ms
        });
        knob(cx, "RELEASE", "comp_fet_rel", Fluted, |p| {
            &p.buttercomp2.fet_release_ms
        });
    });
    column(cx, "SWITCHES", 190.0, |cx| {
        let params = cx.data::<Data>().params.clone();
        components::create_choice_buttons(
            cx,
            "RATIO",
            "comp_fet_ratio",
            &["4", "8", "12", "20", "ALL"],
            &params,
            |p| &p.buttercomp2.fet_ratio,
        );
        components::create_toggle_button(cx, "AUTO REL", "comp_fet_auto", "AUTO", &params, |p| {
            &p.buttercomp2.fet_auto_release
        });
    });
    column(cx, "BLEND", COLUMN_PX, |cx| {
        knob(cx, "SC HP", "comp_sc_hp", Fluted, |p| {
            &p.buttercomp2.comp_sc_hp_freq
        });
        knob(cx, "MIX", "comp_dry_wet", Fluted, |p| {
            &p.buttercomp2.comp_dry_wet
        });
    });
}
