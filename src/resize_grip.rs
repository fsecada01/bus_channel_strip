// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! The corner grip that resizes the plugin window, separately from the zoom. It also applies
//! sizes set by the host (see `host_resize`), being the one view that tracks the window size.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use nice_plug::prelude::GuiContext;
use vizia_plug::vizia::prelude::*;
use vizia_plug::widgets::RawParamEvent;

use crate::host_resize::ZoomReply;
use crate::window_sizing::dragged_size;

const GRIP_SIZE_PX: f32 = 18.0;

struct Drag {
    /// Pointer position at the press, in physical pixels.
    pointer: (f32, f32),
    size: (u32, u32),
}

pub(crate) struct ResizeGrip {
    width: Arc<AtomicU32>,
    height: Arc<AtomicU32>,
    gui_context: Arc<dyn GuiContext>,
    zoom_reply: Arc<ZoomReply>,
    drag: Option<Drag>,
    /// The size last given to the live window.
    applied: (u32, u32),
}

impl ResizeGrip {
    pub(crate) fn place(
        cx: &mut Context,
        width: Arc<AtomicU32>,
        height: Arc<AtomicU32>,
        gui_context: Arc<dyn GuiContext>,
        zoom_reply: Arc<ZoomReply>,
    ) {
        let applied = (
            width.load(Ordering::Relaxed),
            height.load(Ordering::Relaxed),
        );
        Self {
            applied,
            width,
            height,
            gui_context,
            zoom_reply,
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

    /// The size the window should have now: the saved one, unless it is fitted to the host's
    /// answer to a zoom request.
    fn live_size(&self) -> (u32, u32) {
        self.zoom_reply.live_size((
            self.width.load(Ordering::Relaxed),
            self.height.load(Ordering::Relaxed),
        ))
    }

    fn apply(&mut self, cx: &mut EventContext, (width, height): (u32, u32)) {
        if self.applied != (width, height) {
            self.applied = (width, height);
            cx.emit(WindowEvent::SetSize(WindowSize { width, height }));
        }
    }

    fn resize(&mut self, cx: &mut EventContext, size: (u32, u32)) {
        let gui_context = &self.gui_context;
        let granted = request_size(&self.width, &self.height, size, || {
            gui_context.request_resize()
        });
        if let Some(size) = granted {
            // After a refusal, the previous size may be one fitted to the host.
            let size = self.zoom_reply.live_size(size);
            self.apply(cx, size);
        }
    }
}

/// Stores `size` and asks the host for it through `request`. Returns the size the window should
/// now have: `size`, or the previous one, stored again, if the host refused. `None` if `size` is
/// already stored.
///
/// Only CLAP reports a refusal: the VST3 and standalone wrappers of `nice-plug` 0.1.10 always
/// return `true`.
fn request_size(
    width: &AtomicU32,
    height: &AtomicU32,
    size: (u32, u32),
    request: impl FnOnce() -> bool,
) -> Option<(u32, u32)> {
    let old = (
        width.swap(size.0, Ordering::Relaxed),
        height.swap(size.1, Ordering::Relaxed),
    );
    if old == size {
        return None;
    }
    // The size must be stored first: the host reads it back through `Editor::size`.
    if request() {
        Some(size)
    } else {
        width.store(old.0, Ordering::Relaxed);
        height.store(old.1, Ordering::Relaxed);
        Some(old)
    }
}

impl View for ResizeGrip {
    fn element(&self) -> Option<&'static str> {
        Some("resize-grip")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        // Sent to every view on the idle tick after `HostResizable::set_size` stores a size, after a
        // zoom change, and after a state load. No `request_resize` here: `nice-plug` already makes
        // one when it loads a state with the editor open.
        event.map(|param_event: &RawParamEvent, _| {
            if matches!(param_event, RawParamEvent::ParametersChanged) {
                let size = self.live_size();
                self.apply(cx, size);
            }
        });
        event.map(|window_event, meta| match window_event {
            WindowEvent::MouseDown(MouseButton::Left) => {
                self.drag = Some(Drag {
                    pointer: (cx.mouse().cursor_x, cx.mouse().cursor_y),
                    size: self.live_size(),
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
    use super::*;

    #[test]
    fn a_refused_size_is_not_kept() {
        let width = AtomicU32::new(1300);
        let height = AtomicU32::new(860);
        let stored = || {
            (
                width.load(Ordering::Relaxed),
                height.load(Ordering::Relaxed),
            )
        };
        // Asks for `size`, checking that the host can already read it back when asked.
        let ask = |size: (u32, u32), accept: bool| {
            request_size(&width, &height, size, || {
                assert_eq!(stored(), size);
                accept
            })
        };

        assert_eq!(ask((1400, 900), true), Some((1400, 900)));
        assert_eq!(stored(), (1400, 900));

        assert_eq!(ask((1500, 1000), false), Some((1400, 900)));
        assert_eq!(stored(), (1400, 900));

        let unchanged = request_size(&width, &height, (1400, 900), || panic!("asked again"));
        assert_eq!(unchanged, None);
    }
}
