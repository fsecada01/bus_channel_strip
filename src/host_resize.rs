// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Lets the host resize the plugin window, so the layout follows the host's window edges.
//!
//! `nice-plug` passes the host's size to `Editor::set_size`, but `vizia_plug`'s editor never
//! accepts it. Without this, a host window smaller than the plugin just cuts it off, corner grip
//! included.

use std::any::Any;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nice_plug::prelude::*;
use vizia_plug::ViziaState;

use crate::window_sizing::size_from_host;

/// The host's answer to a zoom request. The window has to fit it, but it must not be saved: the
/// size before zoom is the user's, set with the corner grip or by dragging the host window.
///
/// Only an answer given during the request can be told apart. One that arrives later looks like
/// any host resize, and is saved.
#[derive(Default)]
pub(crate) struct ZoomReply(Mutex<ZoomState>);

#[derive(Default)]
struct ZoomState {
    asking: bool,
    reply: Option<Reply>,
}

#[derive(Clone, Copy)]
struct Reply {
    /// The size the host set, including the zoom.
    host: (u32, u32),
    /// The saved size at that time. The reply lapses once the saved size changes.
    saved: (u32, u32),
    /// The size that fits `host`, before the zoom.
    live: (u32, u32),
}

impl ZoomReply {
    fn lock(&self) -> MutexGuard<'_, ZoomState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `request`, taking a size the host sets during it as the answer.
    pub(crate) fn ask(&self, request: impl FnOnce()) {
        *self.lock() = ZoomState {
            asking: true,
            reply: None,
        };
        // Not locked here: the host may call `set_size` from inside the request.
        request();
        self.lock().asking = false;
    }

    /// Whether `host` answers a zoom request, or repeats the answer, and so is not to be saved.
    fn takes(&self, saved: (u32, u32), host: (u32, u32), zoom: f64) -> bool {
        let mut state = self.lock();
        if state.asking {
            let live = size_from_host(saved, host, zoom);
            state.reply = Some(Reply { host, saved, live });
            return true;
        }
        state
            .reply
            .is_some_and(|reply| reply.host == host && reply.saved == saved)
    }

    /// Drops the answer, returning whether there was one.
    fn forget(&self) -> bool {
        self.lock().reply.take().is_some()
    }

    /// The size the live window should have, before the zoom, when `saved` is the saved size.
    pub(crate) fn live_size(&self, saved: (u32, u32)) -> (u32, u32) {
        self.lock()
            .reply
            .filter(|reply| reply.saved == saved)
            .map_or(saved, |reply| reply.live)
    }
}

/// Wraps the `vizia_plug` editor, adding host resizing and forwarding everything else.
pub(crate) struct HostResizable {
    pub(crate) inner: Box<dyn Editor>,
    pub(crate) state: Arc<ViziaState>,
    /// The window size before the zoom factor, as read back by `state`.
    pub(crate) width: Arc<AtomicU32>,
    pub(crate) height: Arc<AtomicU32>,
    pub(crate) zoom_reply: Arc<ZoomReply>,
}

impl Editor for HostResizable {
    fn spawn(
        &self,
        parent: ParentWindowHandle,
        context: Arc<dyn GuiContext>,
    ) -> Box<dyn Any + Send> {
        // A new window opens at the saved size.
        self.zoom_reply.forget();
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
        let zoom = self.state.user_scale_factor();
        if self.zoom_reply.takes(current, (width, height), zoom) {
            return true;
        }
        // The live window may have been fitted to an earlier answer.
        let fitted = self.zoom_reply.forget();
        let size = size_from_host(current, (width, height), zoom);
        if size != current {
            self.width.store(size.0, Ordering::Relaxed);
            self.height.store(size.1, Ordering::Relaxed);
        }
        if size != current || fitted {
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
            zoom_reply: Arc::default(),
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

    #[test]
    fn the_answer_to_a_zoom_request_is_fitted_but_not_saved() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let width = Arc::new(AtomicU32::new(1300));
        let height = Arc::new(AtomicU32::new(860));
        let zoom_reply = Arc::new(ZoomReply::default());
        let editor = HostResizable {
            inner: Box::new(Inner(wakes.clone())),
            state: ViziaState::new_with_default_scale_factor(|| (0, 0), 1.5),
            width: width.clone(),
            height: height.clone(),
            zoom_reply: zoom_reply.clone(),
        };
        let stored = || {
            (
                width.load(Ordering::Relaxed),
                height.load(Ordering::Relaxed),
            )
        };
        let live = || zoom_reply.live_size(stored());

        // The host clamps the zoomed window while being asked, then repeats itself.
        zoom_reply.ask(|| assert!(editor.set_size(1600, 900)));
        assert!(editor.set_size(1600, 900));
        assert_eq!(stored(), (1300, 860));
        assert_eq!(live(), (1067, 600));
        assert_eq!(wakes.load(Ordering::Relaxed), 0);

        // A different size afterwards is the user's, and is saved.
        assert!(editor.set_size(1500, 900));
        assert_eq!(stored(), (1000, 600));
        assert_eq!(live(), stored());
        assert_eq!(wakes.load(Ordering::Relaxed), 1);

        // The host answers with its old size, then grants the zoomed one after all.
        zoom_reply.ask(|| assert!(editor.set_size(1200, 750)));
        assert_eq!(live(), (800, 500));
        assert!(editor.set_size(1500, 900));
        assert_eq!(stored(), (1000, 600));
        assert_eq!(live(), stored());
        assert_eq!(wakes.load(Ordering::Relaxed), 2);

        // An answer lapses when the saved size changes under it, as on a state load.
        zoom_reply.ask(|| assert!(editor.set_size(1200, 750)));
        width.store(1100, Ordering::Relaxed);
        assert_eq!(live(), (1100, 600));
    }
}
