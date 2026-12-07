// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! A parameter's value, which a double click lets you type over. Enter takes the new value, Esc or
//! a click elsewhere leaves the old one.
//!
//! Not a vizia `Textbox`: its caret starts a timer, and starting a second vizia timer while the
//! Dynamic EQ view's poll is running can hang the host.

use nice_plug::prelude::Param;
use vizia_plug::vizia::prelude::*;
use vizia_plug::widgets::param_base::ParamWidgetBase;

/// Longest text that can be typed.
const LONGEST: usize = 8;

/// What to hand the parameter for what was typed, or `None` if it is not a number. A comma works
/// as the decimal point and a trailing k means thousands. `hz_range` is given for a frequency:
/// there a number below the range that fits it times 1000 is taken as kHz.
fn typed_number(text: &str, hz_range: Option<(f32, f32)>) -> Option<String> {
    let text = text.trim().replace(',', ".");
    let (digits, thousands) = match text.strip_suffix(['k', 'K']) {
        Some(digits) => (digits, true),
        None => (text.as_str(), false),
    };
    let value: f32 = digits.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let khz = hz_range.is_some_and(|(min, max)| value < min && value * 1000.0 <= max);
    let value = if thousands || khz {
        value * 1000.0
    } else {
        value
    };
    Some(value.to_string())
}

pub struct ValueEntry {
    param_base: ParamWidgetBase,
    /// What has been typed so far, while typing.
    typed: Signal<Option<String>>,
}

impl ValueEntry {
    /// The value of `param` as the parameter formats it, with its unit.
    pub fn new<'c, 'p, P>(cx: &'c mut Context, param: &'p P) -> Handle<'c, Self>
    where
        'p: 'c,
        P: Param + 'static,
    {
        Self::build_with(cx, param, None)
    }

    /// The value of `param` shown by `format`, which is given the plain value.
    pub fn formatted<'c, 'p, P>(
        cx: &'c mut Context,
        param: &'p P,
        format: fn(f32) -> String,
    ) -> Handle<'c, Self>
    where
        'p: 'c,
        P: Param + 'static,
    {
        Self::build_with(cx, param, Some(format))
    }

    fn build_with<'c, 'p, P>(
        cx: &'c mut Context,
        param: &'p P,
        format: Option<fn(f32) -> String>,
    ) -> Handle<'c, Self>
    where
        'p: 'c,
        P: Param + 'static,
    {
        let param_base = ParamWidgetBase::new(cx, param);
        let unmodulated = param_base.unmodulated_signal(cx);
        let ptr = param_base.param_ptr();
        let typed = Signal::new(None::<String>);

        Self { param_base, typed }
            .build(cx, move |cx| {
                let shown = Memo::new(move |_| {
                    let normalized = unmodulated.get();
                    match typed.get() {
                        Some(text) if !text.is_empty() => format!("{text}\u{2502}"),
                        // SAFETY: the pointer comes from a parameter that outlives the editor, as
                        // in the stock widgets.
                        _ => unsafe {
                            match format {
                                Some(format) => format(ptr.preview_plain(normalized)),
                                None => ptr.normalized_value_to_string(normalized, true),
                            }
                        },
                    }
                });
                Label::new(cx, shown)
                    .class("knob-value")
                    .hoverable(false)
                    .width(Stretch(1.0));
            })
            .toggle_class("value-typing", typed.map(|typed| typed.is_some()))
            .cursor(CursorIcon::Text)
            .width(Stretch(1.0))
            .height(Auto)
    }

    fn typing(&self) -> bool {
        self.typed.get().is_some()
    }

    fn start(&mut self, cx: &mut EventContext) {
        self.typed.set(Some(String::new()));
        cx.focus();
        cx.capture();
    }

    fn stop(&mut self, cx: &mut EventContext) {
        if self.typing() {
            self.typed.set(None);
            cx.release();
        }
    }

    fn submit(&mut self, cx: &mut EventContext) {
        let ptr = self.param_base.param_ptr();
        let current = self.param_base.unmodulated_normalized_value();
        // SAFETY: as above.
        let normalized = self.typed.get().and_then(|text| unsafe {
            let hz_range = ptr
                .normalized_value_to_string(current, true)
                .ends_with("Hz")
                .then(|| (ptr.preview_plain(0.0), ptr.preview_plain(1.0)));
            ptr.string_to_normalized_value(&typed_number(&text, hz_range)?)
        });
        if let Some(normalized) = normalized {
            self.param_base.begin_set_parameter(cx);
            self.param_base
                .set_normalized_value(cx, normalized.clamp(0.0, 1.0));
            self.param_base.end_set_parameter(cx);
        }
        self.stop(cx);
    }

    fn type_char(&mut self, c: char) {
        let Some(mut text) = self.typed.get() else {
            return;
        };
        if (c.is_ascii_digit() || "+-.,kK".contains(c)) && text.len() < LONGEST {
            text.push(c);
            self.typed.set(Some(text));
        }
    }

    fn key(&mut self, cx: &mut EventContext, code: Code) {
        match code {
            Code::Enter | Code::NumpadEnter => self.submit(cx),
            Code::Escape => self.stop(cx),
            Code::Backspace => {
                if let Some(mut text) = self.typed.get() {
                    text.pop();
                    self.typed.set(Some(text));
                }
            }
            _ => {}
        }
    }

    fn pointer_is_outside(cx: &EventContext) -> bool {
        let bounds = cx.bounds();
        let (x, y) = (cx.mouse().cursor_x, cx.mouse().cursor_y);
        x < bounds.x || x > bounds.x + bounds.w || y < bounds.y || y > bounds.y + bounds.h
    }
}

impl View for ValueEntry {
    fn element(&self) -> Option<&'static str> {
        Some("value-entry")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| match window_event {
            // Kept from the control around it, which would start a drag or reset the value.
            WindowEvent::MouseDown(_) => {
                if self.typing() && Self::pointer_is_outside(cx) {
                    self.stop(cx);
                }
                meta.consume();
            }
            WindowEvent::MouseDoubleClick(MouseButton::Left) => {
                if !self.typing() {
                    self.start(cx);
                }
                meta.consume();
            }
            // While typing, the digits and Esc belong to this view and not to the editor's keys.
            WindowEvent::CharInput(c) if self.typing() => {
                self.type_char(*c);
                meta.consume();
            }
            WindowEvent::KeyDown(code, _) if self.typing() => {
                self.key(cx, *code);
                meta.consume();
            }
            WindowEvent::FocusOut => self.stop(cx),
            _ => {}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(text: &str, hz_range: Option<(f32, f32)>) -> Option<f32> {
        typed_number(text, hz_range).and_then(|n| n.parse().ok())
    }

    #[test]
    fn typed_numbers() {
        assert_eq!(number("4", None), Some(4.0));
        assert_eq!(number("+4.5", None), Some(4.5));
        assert_eq!(number("-2,5", None), Some(-2.5));
        assert_eq!(number("1.5k", None), Some(1500.0));
        assert_eq!(number("-", None), None);
        assert_eq!(number("", None), None);
        assert_eq!(number("k", None), None);
        assert_eq!(number("nan", None), None);
    }

    #[test]
    fn a_small_number_for_a_frequency_is_in_khz() {
        let mf = Some((400.0, 5000.0));
        assert_eq!(number("2.5", mf), Some(2500.0));
        assert_eq!(number("2500", mf), Some(2500.0));
        assert_eq!(number("400", mf), Some(400.0));
        assert_eq!(
            number("100", mf),
            Some(100.0),
            "100 kHz is out of range, so it is Hz and the parameter clamps it"
        );
        assert_eq!(
            number("30", Some((20.0, 400.0))),
            Some(30.0),
            "already in range"
        );
    }
}
