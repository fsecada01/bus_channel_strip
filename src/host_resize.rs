// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Lets the host resize the plugin window, so the layout follows the host's window edges.
//!
//! `nice-plug` passes the host's size to `Editor::set_size`, but `vizia_plug`'s editor never
//! accepts it. Without this, a host window smaller than the plugin just cuts it off, corner grip
//! included.

use std::any::Any;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use nice_plug::prelude::*;
use vizia_plug::ViziaState;

use crate::window_sizing::size_from_host;

/// Wraps the `vizia_plug` editor, adding host resizing and forwarding everything else.
pub(crate) struct HostResizable {
    pub(crate) inner: Box<dyn Editor>,
    pub(crate) state: Arc<ViziaState>,
    /// The window size before the zoom factor, as read back by `state`.
    pub(crate) width: Arc<AtomicU32>,
    pub(crate) height: Arc<AtomicU32>,
}

impl Editor for HostResizable {
    fn spawn(
        &self,
        parent: ParentWindowHandle,
        context: Arc<dyn GuiContext>,
    ) -> Box<dyn Any + Send> {
        self.inner.spawn(parent, context)
    }

    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }

    fn set_scale_factor(&self, factor: f32) -> bool {
        self.inner.set_scale_factor(factor)
    }

    fn param_value_changed(&self, id: &str, normalized_value: f32) {
        self.inner.param_value_changed(id, normalized_value);
    }

    fn param_modulation_changed(&self, id: &str, modulation_offset: f32) {
        self.inner.param_modulation_changed(id, modulation_offset);
    }

    fn param_values_changed(&self) {
        self.inner.param_values_changed();
    }

    fn on_virtual_key_from_host(
        &self,
        key_code: VirtualKeyCode,
        is_down: bool,
        modifiers: Modifiers,
    ) -> bool {
        self.inner
            .on_virtual_key_from_host(key_code, is_down, modifiers)
    }

    fn resize_hint(&self) -> ResizeHint {
        ResizeHint::resizable()
    }

    fn set_size(&self, width: u32, height: u32) -> bool {
        let current = (
            self.width.load(Ordering::Relaxed),
            self.height.load(Ordering::Relaxed),
        );
        let size = size_from_host(current, (width, height), self.state.user_scale_factor());
        if size != current {
            self.width.store(size.0, Ordering::Relaxed);
            self.height.store(size.1, Ordering::Relaxed);
            // The live window can only be resized from the GUI thread's event loop. This makes
            // `vizia_plug` send `ParametersChanged` on its next idle tick, which `ResizeGrip`
            // listens for.
            self.inner.param_values_changed();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    struct Inner(Arc<AtomicUsize>);

    impl Editor for Inner {
        fn spawn(&self, _: ParentWindowHandle, _: Arc<dyn GuiContext>) -> Box<dyn Any + Send> {
            Box::new(())
        }
        fn size(&self) -> (u32, u32) {
            (0, 0)
        }
        fn set_scale_factor(&self, _: f32) -> bool {
            true
        }
        fn param_value_changed(&self, _: &str, _: f32) {}
        fn param_modulation_changed(&self, _: &str, _: f32) {}
        fn param_values_changed(&self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn host_size_is_stored_without_the_zoom_and_wakes_the_window_once() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let width = Arc::new(AtomicU32::new(1300));
        let height = Arc::new(AtomicU32::new(860));
        let editor = HostResizable {
            inner: Box::new(Inner(wakes.clone())),
            state: ViziaState::new_with_default_scale_factor(|| (0, 0), 1.5),
            width: width.clone(),
            height: height.clone(),
        };
        let stored = || {
            (
                width.load(Ordering::Relaxed),
                height.load(Ordering::Relaxed),
            )
        };

        assert!(editor.resize_hint().can_resize);

        // The host echoing the current size back changes nothing.
        assert!(editor.set_size(1950, 1290));
        assert_eq!(stored(), (1300, 860));
        assert_eq!(wakes.load(Ordering::Relaxed), 0);

        assert!(editor.set_size(1400, 783));
        assert_eq!(stored(), (933, 522));
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
    }
}
