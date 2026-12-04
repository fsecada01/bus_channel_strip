// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! The corner grip that resizes the plugin window, separately from the zoom. It also applies
//! sizes set by the host (see `host_resize`), being the one view that tracks the window size.

use std::sync::Arc;

use nice_plug::prelude::GuiContext;
use vizia_plug::vizia::prelude::*;
use vizia_plug::widgets::RawParamEvent;

use crate::host_resize::{SavedSize, WindowSettings};
use crate::window_sizing::dragged_size;

const GRIP_SIZE_PX: f32 = 18.0;

struct Drag {
    /// Pointer position at the press, in physical pixels.
    pointer: (f32, f32),
    size: (u32, u32),
}

pub(crate) struct ResizeGrip {
    window: WindowSettings,
    gui_context: Arc<dyn GuiContext>,
    drag: Option<Drag>,
    /// The size and zoom last given to the live window.
    applied: (u32, u32),
    applied_zoom: f64,
}

impl ResizeGrip {
    pub(crate) fn place(
        cx: &mut Context,
        window: WindowSettings,
        gui_context: Arc<dyn GuiContext>,
    ) {
        Self {
            applied: window.saved.load(),
            applied_zoom: window.zoom(),
            window,
            gui_context,
            drag: None,
        }
        .build(cx, |_| {})
        // Pinned to the bottom-right corner, outside the layout flow.
        .position_type(PositionType::Absolute)
        .left(Stretch(1.0))
        .top(Stretch(1.0))
        .right(Pixels(2.0))
        .bottom(Pixels(2.0))
        .width(Pixels(GRIP_SIZE_PX))
        .height(Pixels(GRIP_SIZE_PX))
        .background_color(Color::rgba(200, 200, 200, 150))
        .cursor(CursorIcon::NwseResize);
    }

    /// Gives the live window `size` and the zoom, where they differ from what it last got.
    /// This is the one place that does, so a zoom from a state load reaches the window too.
    fn apply(&mut self, cx: &mut EventContext, (width, height): (u32, u32)) {
        let zoom = self.window.zoom();
        if self.applied_zoom != zoom {
            self.applied_zoom = zoom;
            cx.emit(WindowEvent::SetUserScale(zoom));
        }
        if self.applied != (width, height) {
            self.applied = (width, height);
            cx.emit(WindowEvent::SetSize(WindowSize { width, height }));
        }
    }

    fn resize(&mut self, cx: &mut EventContext, size: (u32, u32)) {
        let gui_context = &self.gui_context;
        if request_size(&self.window.saved, size, || gui_context.request_resize()) {
            // After a refusal, the previous size may be one fitted to the host.
            let size = self.window.live_size();
            self.apply(cx, size);
        }
    }
}

/// Stores `size` and asks the host for it through `request`, storing the previous size again if
/// the host refuses. Returns `false`, without asking, if `size` is already stored.
///
/// Only CLAP reports a refusal: the VST3 and standalone wrappers of `nice-plug` 0.1.10 always
/// return `true`.
fn request_size(saved: &SavedSize, size: (u32, u32), request: impl FnOnce() -> bool) -> bool {
    // The size must be stored first: the host reads it back through `Editor::size`.
    let old = saved.swap(size);
    if old == size {
        return false;
    }
    if !request() {
        saved.swap(old);
    }
    true
}

impl View for ResizeGrip {
    fn element(&self) -> Option<&'static str> {
        Some("resize-grip")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        // Sent to every view on the idle tick after `HostResizable::set_size` stores a size, after a
        // zoom change, and after a state load. No `request_resize` here: `nice-plug` already makes
        // one when it loads a state with the editor open, and `AppEvent::SetZoom` makes its own.
        event.map(|param_event: &RawParamEvent, _| {
            if matches!(param_event, RawParamEvent::ParametersChanged) {
                let size = self.window.live_size();
                self.apply(cx, size);
            }
        });
        event.map(|window_event, meta| match window_event {
            WindowEvent::MouseDown(MouseButton::Left) => {
                self.drag = Some(Drag {
                    pointer: (cx.mouse().cursor_x, cx.mouse().cursor_y),
                    size: self.window.live_size(),
                });
                cx.capture();
                meta.consume();
            }
            WindowEvent::MouseUp(MouseButton::Left) => {
                if self.drag.take().is_some() {
                    cx.release();
                    meta.consume();
                }
            }
            WindowEvent::MouseMove(x, y) => {
                if let Some(drag) = &self.drag {
                    // The window grows from its top-left corner, so pointer positions stay
                    // comparable while it resizes.
                    let scale = cx.scale_factor();
                    let delta = ((x - drag.pointer.0) / scale, (y - drag.pointer.1) / scale);
                    let size = dragged_size(drag.size, delta);
                    // A still pointer must not save a size that was only fitted to the host.
                    if size != self.applied {
                        self.resize(cx, size);
                    }
                }
            }
            _ => {}
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use super::*;

    #[test]
    fn a_refused_size_is_not_kept() {
        let saved = SavedSize {
            width: Arc::new(AtomicU32::new(1300)),
            height: Arc::new(AtomicU32::new(860)),
        };
        // Asks for `size`, checking that the host can already read it back when asked.
        let ask = |size: (u32, u32), accept: bool| {
            request_size(&saved, size, || {
                assert_eq!(saved.load(), size);
                accept
            })
        };

        assert!(ask((1400, 900), true));
        assert_eq!(saved.load(), (1400, 900));

        assert!(ask((1500, 1000), false));
        assert_eq!(saved.load(), (1400, 900));

        assert!(!request_size(&saved, (1400, 900), || panic!("asked again")));
    }
}
