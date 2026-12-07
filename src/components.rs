// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
// src/components.rs
// Reusable UI components for the Bus Channel Strip editor

use nice_plug::prelude::*;
use std::sync::Arc;
use vizia_plug::vizia::prelude::*;
use vizia_plug::vizia::vg;
use vizia_plug::widgets::*;

use crate::icons::{Icon, IconKind};
use crate::BusChannelStripParams;

// ── Layout constants ──────────────────────────────────────────────────────────
// In morphorm, height(Auto) on a leaf node (no children) resolves to 0, not
// text-content height. Labels inside Auto-height VStacks MUST use explicit
// Pixels heights to avoid collapsing to 0 and overflowing onto sibling views.
const PARAM_LABEL_H: f32 = 16.0; // height for all parameter labels (12px font + padding)

// ── Reusable structural helpers ───────────────────────────────────────────────

/// Horizontal row of parameter controls. Returns the Handle so callers can
/// chain layout modifiers (e.g. `.top(Stretch(1.0))` for dynamic spacing).
pub fn module_row(cx: &mut Context, builder: impl FnOnce(&mut Context)) -> Handle<'_, HStack> {
    HStack::new(cx, builder)
        .height(Auto)
        .width(Stretch(1.0))
        .gap(Pixels(6.0))
}

/// Titled section group: renders a section-label + vertical stack of controls.
/// Single point of failure for all labeled sections across all modules.
pub fn module_section(cx: &mut Context, title: &'static str, builder: impl FnOnce(&mut Context)) {
    VStack::new(cx, |cx| {
        Label::new(cx, title)
            .class("section-label")
            .height(Pixels(PARAM_LABEL_H))
            .width(Stretch(1.0));
        builder(cx);
    })
    .height(Auto)
    .width(Stretch(1.0))
    .gap(Pixels(4.0));
}

// Theme configuration for modules. `Empty` is the unoccupied-slot variant —
// rendered as a muted dashed placeholder with the library picker inside.
#[derive(Clone, Copy)]
pub enum ModuleTheme {
    Api5500,
    ButterComp2,
    Pultec,
    DynamicEq,
    Transformer,
    Punch,
    Haas,
    Empty,
}

impl ModuleTheme {
    pub fn class_name(self) -> &'static str {
        match self {
            Self::Api5500 => "api5500-theme",
            Self::ButterComp2 => "buttercomp2-theme",
            Self::Pultec => "pultec-theme",
            Self::DynamicEq => "dynamic-eq-theme",
            Self::Transformer => "transformer-theme",
            Self::Punch => "punch-theme",
            Self::Haas => "haas-theme",
            Self::Empty => "empty-theme",
        }
    }

    pub fn accent_color(self) -> Color {
        match self {
            Self::Api5500 => Color::rgb(64, 160, 208),     // #40a0d0
            Self::ButterComp2 => Color::rgb(255, 150, 64), // #ff9640
            Self::Pultec => Color::rgb(255, 215, 0),       // #ffd700
            Self::DynamicEq => Color::rgb(102, 204, 102),  // #66cc66
            Self::Transformer => Color::rgb(204, 102, 51), // #cc6633
            Self::Punch => Color::rgb(255, 51, 68),        // #ff3344 (red/orange per spec)
            Self::Haas => Color::rgb(140, 160, 210),       // #8ca0d2 (muted blue-lavender)
            Self::Empty => Color::rgb(110, 116, 128),      // #6e7480 (neutral steel)
        }
    }
}

/// Upper-bound estimate of `.param-drag-tooltip`'s rendered width (padding +
/// ~5 chars at 11px bold), used to clamp its position against the slider's
/// right edge in `param_slider_with_tooltip`.
const TOOLTIP_WIDTH_ESTIMATE_PX: f32 = 60.0;

/// Wraps a `ParamSlider` with a floating value tooltip that follows the
/// cursor during drag (roadmap v2.0 §4.4 "Knob micro-interactions"). This is
/// distinct from [`attach_tooltip`]'s hover-delay help text (#25) — the two
/// compose (see `create_param_slider` et al.): `attach_tooltip` wraps the
/// whole labeled control with a static hover explainer, while this wraps
/// just the slider with a tooltip that only appears, and only shows the
/// live value, while actively dragging.
/// `ParamSlider` is a sealed external widget (vizia_plug) with no override
/// hooks, so this observes `MouseMove` bubbling out of it rather than
/// hooking into its internal drag state — its own `WindowEvent::MouseMove`
/// handler never calls `meta.consume()`. Drag-vs-hover is inferred from the
/// left mouse button being held, since `ParamSlider` exposes no drag-state
/// API to read directly.
pub(crate) fn param_slider_with_tooltip<'c, 'p, P, F>(
    cx: &'c mut Context,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) -> Handle<'c, ZStack>
where
    'p: 'c,
    P: Param + 'static,
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &P,
{
    let tooltip_visible = SyncSignal::new(false);
    let tooltip_text: SyncSignal<String> = SyncSignal::new(String::new());
    let tooltip_x = SyncSignal::new(0.0_f32);
    let params_owned = params.clone();

    ZStack::new(cx, |cx| {
        ParamSlider::new(cx, param_map(params))
            // A wheel pan across the rack would switch models as they passed under the pointer.
            .disable_scroll_wheel()
            .height(Stretch(1.0))
            .width(Stretch(1.0));
        Label::new(cx, tooltip_text)
            .class("param-drag-tooltip")
            .position_type(PositionType::Absolute)
            .display(tooltip_visible.map(|v| if *v { Display::Flex } else { Display::None }))
            .left(tooltip_x.map(|x| Pixels(*x)))
            .hoverable(false);
    })
    .on_mouse_move(move |cx, x, _y| {
        if cx.mouse().left.state == MouseButtonState::Pressed {
            let bounds = cx.bounds();
            let p = param_map(&params_owned);
            let value_text = p.normalized_value_to_string(p.unmodulated_normalized_value(), true);
            tooltip_text.set(value_text);
            // Clamp against both edges so the tooltip never overflows past the
            // slider it's attached to; TOOLTIP_WIDTH_ESTIMATE_PX is a fixed
            // upper-bound estimate since the label's actual rendered width
            // isn't known from this event handler.
            let max_x = (bounds.w - TOOLTIP_WIDTH_ESTIMATE_PX).max(0.0);
            tooltip_x.set((x - bounds.x - 20.0).clamp(0.0, max_x));
            tooltip_visible.set(true);
        } else if tooltip_visible.get() {
            tooltip_visible.set(false);
        }
    })
    .height(Pixels(20.0))
    .width(Stretch(1.0))
}

/// Attaches the #25 hover-delay tooltip to `handle` when `tooltip_id` has a
/// matching entry in [`crate::tooltips`]. No-op (no tooltip rendered) for
/// [`crate::tooltips::NO_TOOLTIP`] or any ID outside the 7-module + Sheen
/// chain. The 800ms delay itself is set once, app-wide, in `editor::create`.
pub(crate) fn attach_tooltip<'a, V: View>(
    handle: Handle<'a, V>,
    tooltip_id: &'static str,
) -> Handle<'a, V> {
    match crate::tooltips::get(tooltip_id) {
        Some(text) => handle.tooltip(move |cx| {
            Tooltip::new(cx, move |cx| {
                Label::new(cx, text);
            })
        }),
        None => handle,
    }
}

// Enhanced parameter slider with consistent styling
pub fn create_param_slider<'c, 'p, P, F>(
    cx: &'c mut Context,
    label: &'static str,
    tooltip_id: &'static str,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    P: Param + 'static,
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &P,
{
    attach_tooltip(
        VStack::new(cx, |cx| {
            Label::new(cx, label)
                .class("param-label")
                .height(Pixels(PARAM_LABEL_H))
                .width(Stretch(1.0));

            param_slider_with_tooltip(cx, params, param_map);
        })
        .class("param-control")
        .width(Stretch(1.0))
        .height(Auto)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0)),
        tooltip_id,
    );
}

/// Shared body of [`create_knob`] and [`create_big_knob`].
/// Same tooltip and `.param-control` conventions as the slider helpers.
fn create_knob_impl<'c, 'p, P, F>(
    cx: &'c mut Context,
    label: &'static str,
    tooltip_id: &'static str,
    kind: crate::knob::KnobKind,
    (large, precise): (bool, bool),
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    P: Param + 'static,
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &P,
{
    attach_tooltip(
        VStack::new(cx, |cx| {
            Label::new(cx, label)
                .class("param-label")
                .height(Pixels(PARAM_LABEL_H))
                .width(Stretch(1.0));

            let knob = crate::knob::ParamKnob::new(cx, param_map(params), kind)
                .width(Stretch(1.0))
                .height(Auto)
                .alignment(Alignment::TopCenter);
            if precise {
                crate::knob::Precise::precise(knob);
            }
        })
        .class("param-control")
        .class("knob-control")
        .toggle_class("knob-large", large)
        .width(Stretch(1.0))
        .height(Auto)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0)),
        tooltip_id,
    );
}

/// Rotary knob with a title above and a value read-out below (Phase 5 hardware look).
pub fn create_knob<'c, 'p, P, F>(
    cx: &'c mut Context,
    label: &'static str,
    tooltip_id: &'static str,
    kind: crate::knob::KnobKind,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    P: Param + 'static,
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &P,
{
    create_knob_impl(
        cx,
        label,
        tooltip_id,
        kind,
        (false, false),
        params,
        param_map,
    );
}

/// Same as [`create_knob`] but drawn larger, for the primary controls of a module.
pub fn create_big_knob<'c, 'p, P, F>(
    cx: &'c mut Context,
    label: &'static str,
    tooltip_id: &'static str,
    kind: crate::knob::KnobKind,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    P: Param + 'static,
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &P,
{
    create_knob_impl(
        cx,
        label,
        tooltip_id,
        kind,
        (true, false),
        params,
        param_map,
    );
}

/// [`create_knob`] with twice the drag distance, for a module's own view.
pub fn create_precise_knob<'c, 'p, P, F>(
    cx: &'c mut Context,
    label: &'static str,
    tooltip_id: &'static str,
    kind: crate::knob::KnobKind,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    P: Param + 'static,
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &P,
{
    create_knob_impl(
        cx,
        label,
        tooltip_id,
        kind,
        (false, true),
        params,
        param_map,
    );
}

/// Fader with a title above and a value read-out below (Phase 5 hardware look).
pub fn create_fader<'c, 'p, P, F>(
    cx: &'c mut Context,
    label: &'static str,
    tooltip_id: &'static str,
    shape: crate::fader::FaderShape,
    cap: crate::fader::FaderCap,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    P: Param + 'static,
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &P,
{
    attach_tooltip(
        VStack::new(cx, |cx| {
            Label::new(cx, label)
                .class("param-label")
                .height(Pixels(PARAM_LABEL_H))
                .width(Stretch(1.0));
            crate::fader::ParamFader::new(cx, param_map(params), shape, cap)
                .width(Stretch(1.0))
                .height(Auto)
                .alignment(Alignment::TopCenter);
        })
        .class("param-control")
        .class("knob-control")
        .width(Stretch(1.0))
        .height(Auto)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0)),
        tooltip_id,
    );
}

/// Title above a row of push buttons bound to an enum parameter (Phase 5 hardware look).
pub fn create_choice_buttons<'c, 'p, P, F>(
    cx: &'c mut Context,
    label: &'static str,
    tooltip_id: &'static str,
    labels: &'static [&'static str],
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    P: Param + 'static,
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &P,
{
    attach_tooltip(
        VStack::new(cx, |cx| {
            Label::new(cx, label)
                .class("param-label")
                .height(Pixels(PARAM_LABEL_H))
                .width(Stretch(1.0));
            crate::choice_buttons::ParamChoiceButtons::new(cx, param_map(params), labels)
                .width(Stretch(1.0))
                .height(Auto);
        })
        .class("param-control")
        .class("knob-control")
        .width(Stretch(1.0))
        .height(Auto)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0)),
        tooltip_id,
    );
}

/// Title above a single push button bound to a bool parameter (Phase 5 hardware look).
pub fn create_toggle_button<'c, 'p, P, F>(
    cx: &'c mut Context,
    label: &'static str,
    tooltip_id: &'static str,
    button_text: &'static str,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    P: Param + 'static,
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &P,
{
    attach_tooltip(
        VStack::new(cx, |cx| {
            Label::new(cx, label)
                .class("param-label")
                .height(Pixels(PARAM_LABEL_H))
                .width(Stretch(1.0));
            crate::choice_buttons::ParamToggleButton::new(cx, param_map(params), button_text)
                .width(Pixels(48.0))
                .height(Pixels(30.0))
                .alignment(Alignment::Center);
        })
        .class("param-control")
        .class("knob-control")
        .alignment(Alignment::TopCenter)
        .width(Stretch(1.0))
        .height(Auto)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0)),
        tooltip_id,
    );
}

// The `ParamButton`s below, and those on the card headers in `editor`, sit in the rack. Their wheel
// handling is disabled: it would toggle them as a scroll or pan passed over, and keep the wheel
// from the rack.

/// A `ParamButton` that leaves the wheel to the scroll around it. Left alone, a button takes a
/// wheel turn as a press, so scrolling past one would switch its parameter.
pub(crate) fn wheel_free_button<'c, 'p, P>(
    cx: &'c mut Context,
    param: &'p P,
) -> Handle<'c, ParamButton>
where
    'p: 'c,
    P: Param + 'static,
{
    ParamButton::new(cx, param).disable_scroll_wheel()
}

/// Hardware-LED-style bypass button. Visual convention is inverted from the
/// underlying BoolParam: when the module is ACTIVE (bypass=false) the button
/// is lit green; when BYPASSED (bypass=true, i.e. ParamButton :checked) it
/// appears dark/off. Label reads "ACTIVE" in both states — users read the
/// color, not the text, matching how outboard gear works.
pub fn create_active_led_button<'c, 'p, F>(
    cx: &'c mut Context,
    tooltip_id: &'static str,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    F: 'static + Clone + Copy + Fn(&Arc<BusChannelStripParams>) -> &BoolParam,
{
    attach_tooltip(
        wheel_free_button(cx, param_map(params))
            .with_label("ACTIVE")
            .class("active-led-button")
            .height(Pixels(28.0))
            .width(Stretch(1.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0)),
        tooltip_id,
    );
}

/// Band enable button labelled "ON": green-outlined when enabled (:checked),
/// red-tinted when disabled.
pub fn create_on_button<'c, 'p, F>(
    cx: &'c mut Context,
    tooltip_id: &'static str,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    F: 'static + Clone + Copy + Fn(&Arc<BusChannelStripParams>) -> &BoolParam,
{
    attach_tooltip(
        wheel_free_button(cx, param_map(params))
            .with_label("ON")
            .class("on-button")
            .height(Pixels(28.0))
            .width(Stretch(1.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0)),
        tooltip_id,
    );
}

/// Band solo button labelled "SOLO": neutral when off, lit amber when soloed.
pub fn create_solo_button<'c, 'p, F>(
    cx: &'c mut Context,
    tooltip_id: &'static str,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    F: 'static + Clone + Copy + Fn(&Arc<BusChannelStripParams>) -> &BoolParam,
{
    attach_tooltip(
        wheel_free_button(cx, param_map(params))
            .with_label("SOLO")
            .class("solo-button")
            .height(Pixels(28.0))
            .width(Stretch(1.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0)),
        tooltip_id,
    );
}

/// Toggle sized to sit beside `dyneq_slider!` rows in a DynEQ band column: a
/// 13 px spacer where the sliders' label row is, then a 16 px button that
/// carries `label` itself.
pub fn create_dyneq_bool_button<'c, 'p, F>(
    cx: &'c mut Context,
    label: &'static str,
    tooltip_id: &'static str,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    F: 'static + Clone + Copy + Fn(&Arc<BusChannelStripParams>) -> &BoolParam,
{
    attach_tooltip(
        VStack::new(cx, |cx| {
            Element::new(cx).height(Pixels(13.0)).width(Stretch(1.0));
            wheel_free_button(cx, param_map(params))
                .with_label(label)
                .class("compact-toggle-button")
                .height(Pixels(16.0))
                .width(Stretch(1.0));
        })
        .class("param-control")
        .width(Stretch(1.0))
        .height(Auto)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0)),
        tooltip_id,
    );
}

/// Collapsed-tab expand button: a full-size clickable `ParamButton` (empty
/// label) with a `ChevronRight` [`Icon`] overlaid on top. Replaces the
/// previous `"\u{25B6}"` glyph label — see `docs/adr` and roadmap v2.0 §4.4.
pub fn create_expand_button<'c, 'p, F>(
    cx: &'c mut Context,
    params: &'p Arc<BusChannelStripParams>,
    param_map: F,
) where
    'p: 'c,
    F: 'static + Clone + Copy + Fn(&Arc<BusChannelStripParams>) -> &BoolParam,
{
    ZStack::new(cx, |cx| {
        wheel_free_button(cx, param_map(params))
            .with_label("")
            .width(Stretch(1.0))
            .height(Stretch(1.0));
        Icon::new(
            cx,
            IconKind::ChevronRight,
            vg::Color::from_argb(255, 224, 224, 224),
        )
        .hoverable(false)
        .width(Pixels(12.0))
        .height(Pixels(12.0));
    })
    .class("expand-btn")
    .alignment(Alignment::Center);
}

// Specialized components for common parameter types
