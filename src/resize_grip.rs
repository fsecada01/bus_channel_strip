// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! The corner grip that resizes the plugin window, separately from the zoom.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use nice_plug::prelude::GuiContext;
use vizia_plug::vizia::prelude::*;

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
    drag: Option<Drag>,
}

impl ResizeGrip {
    pub(crate) fn place(
        cx: &mut Context,
        width: Arc<AtomicU32>,
        height: Arc<AtomicU32>,
        gui_context: Arc<dyn GuiContext>,
    ) {
        Self {
            width,
            height,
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

    fn resize(&self, cx: &mut EventContext, (width, height): (u32, u32)) {
        let old = (
            self.width.swap(width, Ordering::Relaxed),
            self.height.swap(height, Ordering::Relaxed),
        );
        if old == (width, height) {
            return;
        }
        // The size must be stored first: the host reads it back through `Editor::size`.
        cx.emit(WindowEvent::SetSize(WindowSize { width, height }));
        self.gui_context.request_resize();
    }
}

impl View for ResizeGrip {
    fn element(&self) -> Option<&'static str> {
        Some("resize-grip")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| match window_event {
            WindowEvent::MouseDown(MouseButton::Left) => {
                self.drag = Some(Drag {
                    pointer: (cx.mouse().cursor_x, cx.mouse().cursor_y),
                    size: (
                        self.width.load(Ordering::Relaxed),
                        self.height.load(Ordering::Relaxed),
                    ),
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
                    self.resize(cx, size);
                }
            }
            _ => {}
        });
    }
}
