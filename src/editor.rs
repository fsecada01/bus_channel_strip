// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
// src/editor.rs
// Vizia GUI implementation for Bus Channel Strip

use nice_plug::plugin::ParamValue;
use nice_plug::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Instant;
use vizia_plug::vizia::prelude::*;
use vizia_plug::vizia::vg;
use vizia_plug::widgets::{ParamButton, ParamButtonExt, RawParamEvent};
use vizia_plug::{create_vizia_editor, ViziaState, ViziaTheming};

mod module_view;
mod trim;

use crate::analyzer::SpectrumGraph;
use crate::components::{self, ModuleTheme};
use crate::eq_curve::EqCurve;
use crate::host_resize::{HostResizable, SavedSize, WindowSettings};
use crate::icons::{Icon, IconKind};
use crate::level_meter::StripMeter;
use crate::metering::{self, MeterScale, Meters, Taps, SHEEN_CODE, TAP_NONE};
use crate::presets::{self, Preset};
use crate::spectral;
use crate::styles::COMPONENT_STYLES;
use crate::{BusChannelStripParams, ModuleType};

// ============================================================================
// App Events
// ============================================================================

/// Drop-position relative to a target slot, computed from cursor X at
/// drop time. Drives swap-vs-insert semantics:
/// - `Onto` (middle third): swap source ↔ target
/// - `Before`/`After` (left/right third): remove source, insert before/after target
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropPos {
    Before,
    Onto,
    After,
}

#[derive(Debug, Clone)]
pub enum AppEvent {
    /// Shows or hides the meters of one module (a `metering` code).
    ToggleMeters(usize),
    /// Hides, or brings back, every meter and graph.
    ToggleEarsOnly,
    /// Next numbering of the IN and OUT meters.
    CycleMeterScale,
    /// Emitted from a slot's `on_drag` callback the moment vizia detects
    /// drag-start (cursor leaves source view with LMB held). Sets the
    /// reactive `drag_source` so eligible drop targets can light up.
    DragStarted(usize),
    /// Emitted from a slot's `on_drop` callback. `position` is computed
    /// from cursor X within the target slot's bounds at release time.
    /// Handler resolves the actual reorder against `drag_source`.
    DropOnSlot { target: usize, position: DropPos },
    /// Cancel any in-flight drag without committing. Wired to Esc and to
    /// a defensive `MouseLeave` on the chassis root (vizia#407 / baseview
    /// stuck-capture mitigation).
    DragCancel,
    /// The left button went up on a view that was being dragged. Ends a drag that no drop
    /// target picked up (one that stopped right after passing the drag distance has none),
    /// once any real drop has been handled.
    DragReleased,
    /// Live cursor-over-target update emitted from each slot's `on_mouse_move`
    /// while a drag is in flight. Drives the directional drop indicator
    /// (left bar / full ring / right bar) and lets the user see the resolved
    /// drop intent before releasing.
    DragHover { target: usize, position: DropPos },
    /// Assign a specific ModuleType to a slot. Used by the library picker
    /// (Empty slot → fill with chosen module) and the eject action
    /// (filled slot → ModuleType::Empty).
    SetSlotModule(usize, ModuleType),
    /// Load one of the stock chain presets — writes all 7 module_order_*
    /// params to the preset's prescribed order. Bypass states and per-module
    /// parameters are left untouched (intentional: presets are a routing
    /// shortcut, not a full plugin preset).
    LoadChain(usize),
    /// Library sidebar action: if `mt` is already in the rack, focus that
    /// slot; otherwise add it to the first empty slot. No-op if the rack
    /// is full of other modules and there's no empty slot.
    AddOrFocusModule(ModuleType),
    /// Exit focus mode entirely — every slot returns to its hide-flag-driven
    /// presentation. Wired to the chassis-header EXIT FOCUS button.
    ClearFocus,
    /// Open the full-screen DynEQ back view.
    OpenDynEq,
    /// Return from DynEQ back view to the strip front view.
    CloseDynEq,
    /// Open the Sheen back view (brass-plate click). Mutually exclusive
    /// with `OpenDynEq` — opening one closes the other.
    OpenSheen,
    /// Show a module's detailed view in place of the rack (name plate click).
    OpenModule(ModuleType),
    /// Return from a module's detailed view to the rack.
    CloseModule,
    /// Switch a module's trim faders between ±12 and ±24 dB.
    ToggleTrimRange(usize),
    /// Return from Sheen back view to the strip front view.
    CloseSheen,
    /// Restore every Sheen parameter to its factory default. Wired to the
    /// "RESTORE FACTORY" button on the Sheen back view. Implemented as a
    /// batch of `RawParamEvent::Set*` writes so the host sees the change
    /// as automation, not as a model-only state mutation.
    RestoreSheenFactory,
    /// Toggle the expand/collapse state of a DynEQ band (0–3). GUI-only state.
    ToggleDynEQBand(usize),
    /// Set the chassis zoom level (percentage: 75, 100, 125, 150, 200).
    /// Applied via toggle_class on the chassis root; CSS scales content widths.
    SetZoom(u8),
    /// Start a sidechain masking analysis (learned over `spectral::LEARN_SECONDS`).
    #[cfg(feature = "dynamic_eq")]
    RequestAnalysis,
    /// Apply one band's analysis suggestion (0–3) to that DynEQ band.
    #[cfg(feature = "dynamic_eq")]
    ApplySuggestion { band: usize },
    /// Apply every available analysis suggestion.
    #[cfg(feature = "dynamic_eq")]
    ApplyAllSuggestions,
    /// Show/hide the preset browser panel. Wired to the header's preset-name
    /// pill (issue #21) — distinct from `LoadChain`, which only rewrites
    /// routing: this loads a *full* plugin preset (all ~152 params).
    TogglePresetBrowser,
    /// Apply a full preset via `GuiContext::set_state` — a complete,
    /// deterministic reset of every parameter to the preset's stored values.
    LoadPreset(Arc<Preset>),
    /// Snapshot every current parameter value and save it as a new user
    /// preset under `~/Documents/Bus Channel Strip/Presets/`, named from
    /// `Data::preset_save_name`.
    SaveUserPreset,
    /// Live-updates `Data::preset_save_name` as the save-name textbox is edited.
    SetPresetSaveName(String),
    /// Flip between the "Studio" (dark) and "Daylight" (bright neutral) GUI
    /// themes (issue #24). Applied via toggle_class on the chassis root, same
    /// mechanism as `SetZoom`, and persisted to `BusChannelStripParams::theme_daylight`.
    ToggleTheme,
}

// ============================================================================
// Editor Data Model
// ============================================================================

pub struct Data {
    /// Not itself reactive — the `Arc` never changes identity, and its
    /// contents are automatable `Param`s whose live values are tracked by
    /// vizia-plug's own per-parameter `SyncSignal` registry (see
    /// `ParamWidgetBase::modulated_signal`), not by this model. Any GUI
    /// state *derived* from param values (module order, hide flags, model
    /// variant) depends on `params_gen` below to know when to re-derive.
    pub params: Arc<BusChannelStripParams>,
    /// Bumped whenever `RawParamEvent::ParametersChanged` arrives (host
    /// automation or our own GUI-driven param writes). `Memo`s derived from
    /// `params` values track this signal to know when to re-read them.
    pub params_gen: Signal<u32>,
    /// `Some(slot)` while a drag-drop is in flight from that source slot.
    /// Set by `AppEvent::DragStarted`, cleared on `DropOnSlot`/`DragCancel`.
    /// Drives the "eligible drop target" visual class on every other slot.
    pub drag_source: Signal<Option<usize>>,
    /// Resolved drop site while a drag is in flight: `(target_slot, position)`.
    /// Updated continuously by per-slot `on_mouse_move` so the rack can
    /// preview the drop visually before release. Cleared on drag end.
    pub drop_target: Signal<Option<(usize, DropPos)>>,
    /// Window-local cursor position, refreshed every `MouseMove` while a
    /// drag is in flight. Used to anchor the floating ghost label so the
    /// user always sees what they're dragging next to the cursor.
    pub cursor_x: Signal<f32>,
    pub cursor_y: Signal<f32>,
    /// When true, the DynEQ back view is shown instead of the strip.
    pub dyneq_open: Signal<bool>,
    /// When true, the Sheen back view is shown instead of the strip.
    /// Mutually exclusive with `dyneq_open` — handlers for either Open*
    /// event clear the other so the model never has two back views true.
    pub sheen_open: Signal<bool>,
    /// Taps feeding the graphs; the audio thread reads which module is selected.
    pub taps: Arc<Taps>,
    /// Levels from the audio thread.
    pub meters: Arc<Meters>,
    /// The saved meter switches, mirrored for the widgets. Bits as in `metering`.
    pub aids: Signal<u32>,
    /// The saved `metering::MeterScale` code, mirrored for the header button.
    pub meter_scale: Signal<u8>,
    /// GUI-only expand state for each of the 4 DynEQ bands. Never accessed from audio thread.
    pub dyneq_band_expand: Arc<[AtomicBool; 4]>,
    /// Incremented on every ToggleDynEQBand — used as a Memo dependency to trigger .display() re-evaluation.
    pub dyneq_expand_gen: Signal<u32>,
    /// Shared with the audio thread — GUI sets true to trigger a masking analysis.
    pub analysis_requested: Arc<AtomicBool>,
    /// Shared with the audio thread — read after analysis completes.
    pub analysis_result: Arc<spectral::AnalysisResult>,
    /// audio → GUI: Punch's true-peak (ITU-R BS.1770-4) meter reading.
    pub true_peak_data: Arc<spectral::TruePeakData>,
    /// audio → GUI: Transformer saturation level (issue #22 inline metering).
    pub transformer_sat_data: Arc<spectral::LevelMeterData>,
    /// audio → GUI: Punch saturation level (issue #22 inline metering).
    pub punch_sat_data: Arc<spectral::LevelMeterData>,
    /// audio → GUI: Sheen WARMTH saturation level (issue #22 inline metering).
    pub sheen_sat_data: Arc<spectral::LevelMeterData>,
    /// Current chassis zoom level as integer percentage. Valid: 75, 100, 125, 150, 200.
    /// Applied via toggle_class to the chassis root for live CSS rescaling, and also
    /// drives a real host window resize (see `AppEvent::SetZoom`).
    pub zoom_level: Signal<u8>,
    /// The window's saved size and zoom (issue #20). `SetZoom` writes the chosen zoom's scale
    /// factor here so it survives a session save/reload and sizes the real host window correctly
    /// the next time the editor is opened.
    pub(crate) window: WindowSettings,
    /// `true` while the "Daylight" theme is active (issue #24), seeded from
    /// the persisted `BusChannelStripParams::theme_daylight` at editor spawn.
    /// Applied via toggle_class to the chassis root, mirroring `zoom_level`.
    pub daylight_theme: Signal<bool>,
    /// When `Some(slot)`, the rack is in focus mode: that slot renders full
    /// and every other slot collapses to its narrow tab regardless of its
    /// per-module hide flag. Set only via keyboard `1..7`; click-to-focus
    /// was removed when the slot body became the drag source.
    pub focused_slot: Signal<Option<usize>>,
    /// The module whose detailed view is open (`module_type_to_usize`), `Empty` for the rack. Not
    /// saved. Mutually exclusive with the Dynamic EQ and Sheen views.
    pub module_view: Signal<usize>,
    /// The saved trim fader ranges, mirrored for the widgets: one bit per module code.
    trim_wide: Signal<u32>,
    /// The sample rate the audio thread is running at.
    sample_rate: Arc<spectral::LevelMeterData>,
    /// Host callback surface. `AppEvent::SetZoom` uses this to ask the host
    /// to actually resize the plugin window once the new size has been
    /// written into `window` (see `GuiContext::request_resize`).
    /// Also used by `AppEvent::LoadPreset` (`set_state`) to apply a full
    /// preset (issue #21).
    pub gui_context: Arc<dyn GuiContext>,
    /// The ~20 factory presets (issue #21). Computed once at editor spawn —
    /// never changes at runtime, so it's a plain `Arc`, not a `Signal`.
    pub factory_presets: Arc<Vec<Preset>>,
    /// Presets the user has saved, loaded from `presets::presets_dir()` at
    /// editor spawn and refreshed after every `SaveUserPreset`.
    pub user_presets: Signal<Vec<Preset>>,
    /// Whether the preset browser panel is visible.
    pub preset_browser_open: Signal<bool>,
    /// The preset currently applied to the plugin (if any) — drives the
    /// header's name display and the diverged-from-preset "dirty" dot.
    pub loaded_preset: Signal<Option<Arc<Preset>>>,
    /// Live text of the "save current as" textbox in the preset browser.
    pub preset_save_name: Signal<String>,
}

/// One host automation gesture setting `ptr` to `normalized`.
#[cfg(feature = "dynamic_eq")]
fn set_param_normalized(cx: &mut EventContext, ptr: ParamPtr, normalized: f32) {
    cx.emit(RawParamEvent::BeginSetParameter(ptr));
    cx.emit(RawParamEvent::SetParameterNormalized(ptr, normalized));
    cx.emit(RawParamEvent::EndSetParameter(ptr));
}

#[cfg(feature = "dynamic_eq")]
impl Data {
    /// Write the analysis suggestion of each band in `mask` (bit b = band b) to its FREQ, Q and
    /// THRESH, turn its DET LINK on, and mark it applied. Does nothing unless suggestions are
    /// showing (status Ready or Applied).
    fn apply_suggestions(&self, cx: &mut EventContext, mask: u8) {
        let result = &self.analysis_result;
        if !matches!(
            result.status(),
            spectral::AnalysisStatus::Ready | spectral::AnalysisStatus::Applied
        ) {
            return;
        }
        let p = &self.params.dynamic_eq;
        let bands = [
            (
                &p.dyneq_band1_freq,
                &p.dyneq_band1_q,
                &p.dyneq_band1_threshold,
                &p.dyneq_band1_detector_link,
            ),
            (
                &p.dyneq_band2_freq,
                &p.dyneq_band2_q,
                &p.dyneq_band2_threshold,
                &p.dyneq_band2_detector_link,
            ),
            (
                &p.dyneq_band3_freq,
                &p.dyneq_band3_q,
                &p.dyneq_band3_threshold,
                &p.dyneq_band3_detector_link,
            ),
            (
                &p.dyneq_band4_freq,
                &p.dyneq_band4_q,
                &p.dyneq_band4_threshold,
                &p.dyneq_band4_detector_link,
            ),
        ];
        let mut applied = 0_u8;
        for (b, ((freq, q, threshold, link), slot)) in
            bands.iter().zip(&result.suggestions).enumerate()
        {
            if mask & (1 << b) == 0 {
                continue;
            }
            let Some(s) = slot.load() else {
                continue;
            };
            set_param_normalized(cx, freq.as_ptr(), freq.preview_normalized(s.freq_hz));
            set_param_normalized(cx, q.as_ptr(), q.preview_normalized(s.q));
            set_param_normalized(
                cx,
                threshold.as_ptr(),
                threshold.preview_normalized(s.threshold_db),
            );
            set_param_normalized(cx, link.as_ptr(), 1.0);
            applied |= 1 << b;
        }
        if applied != 0 {
            result.applied_bands.fetch_or(applied, Ordering::Relaxed);
            result.set_status(spectral::AnalysisStatus::Applied);
        }
    }
}

impl Model for Data {
    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        // ── Window events: keyboard shortcuts + drag cancel ─────────────
        // Esc       — exit focus mode and cancel any in-flight drag
        // 1..7      — focus the corresponding real-module slot
        // MouseLeave at chassis root — defensive cancel for vizia#407
        //             baseview stuck-capture footgun (see synthesis report)
        //
        // A drop is handled by vizia's on_drop on the actually-hovered target. A drag that
        // never got one is ended by `end_drag_on_release`.
        event.map(|win: &WindowEvent, _| match win {
            WindowEvent::KeyDown(code, _) => match code {
                Code::Escape => {
                    self.focused_slot.set(None);
                    self.drag_source.set(None);
                    self.drop_target.set(None);
                    // Esc also closes any open back view so users have a
                    // single universal "get me back to the strip" key.
                    self.close_module();
                    self.dyneq_open.set(false);
                    self.sheen_open.set(false);
                }
                Code::Digit1 => self.focus_if_real(0),
                Code::Digit2 => self.focus_if_real(1),
                Code::Digit3 => self.focus_if_real(2),
                Code::Digit4 => self.focus_if_real(3),
                Code::Digit5 => self.focus_if_real(4),
                Code::Digit6 => self.focus_if_real(5),
                Code::Digit7 => self.focus_if_real(6),
                _ => {}
            },
            WindowEvent::MouseDown(MouseButton::Left) => {
                // Vizia starts a drag at this distance, in physical pixels; it follows the
                // window's scale, so the click test (`clicked_in_place`) and the drag agree.
                cx.emit(EnvironmentEvent::SetDragDistance(drag_distance(
                    cx.scale_factor(),
                )));
            }
            WindowEvent::MouseLeave => {
                // Cursor left the editor window. If a drag was in flight,
                // the OS may not deliver MouseUp back to us — drop the
                // session defensively so we don't leave drag_source stuck.
                if self.drag_source.get().is_some() {
                    cx.emit(AppEvent::DragCancel);
                }
            }
            WindowEvent::MouseMove(x, y) => {
                // Track cursor while dragging so the floating ghost label
                // can follow. Outside a drag we ignore (saves needless
                // signal updates since cursor_x/y feed only the ghost view).
                if self.drag_source.get().is_some() {
                    self.cursor_x.set(*x);
                    self.cursor_y.set(*y);
                }
            }
            _ => {}
        });

        event.map(|e: &RawParamEvent, _| {
            // Bump the "params changed" generation whenever automation (host
            // or our own GUI-driven writes) touches any parameter. Memos
            // derived from `params` values (module order, hide flags, model
            // variant selectors) key off this to know when to re-read them —
            // `params` itself is a plain `Arc`, not a tracked Signal.
            if matches!(e, RawParamEvent::ParametersChanged) {
                self.params_gen.update(|g| *g = g.wrapping_add(1));
                self.close_removed_module();
                self.sync_view_switches();
                // A state load can bring another zoom: keep the buttons and CSS with it.
                let level = crate::window_sizing::zoom_level_for_scale_factor(self.window.zoom());
                if self.zoom_level.get() != level {
                    self.zoom_level.set(level);
                }
            }
        });

        event.map(|e: &AppEvent, _| match e {
            AppEvent::ToggleMeters(code) => {
                self.set_aids(metering::toggle_meters(self.aids.get(), *code));
            }
            AppEvent::ToggleEarsOnly => {
                self.set_aids(self.aids.get() ^ metering::EARS_ONLY);
            }
            AppEvent::CycleMeterScale => {
                let next = MeterScale::from_code(self.meter_scale.get()).next();
                self.params
                    .meter_scale
                    .store(next.code(), Ordering::Relaxed);
                self.meter_scale.set(next.code());
            }
            AppEvent::OpenModule(mt) => self.open_module(*mt),

            AppEvent::CloseModule => self.close_module(),

            AppEvent::ToggleTrimRange(code) => {
                let wide = self.trim_wide.get() ^ (1 << *code);
                self.params.trim_wide.store(wide, Ordering::Relaxed);
                self.trim_wide.set(wide);
            }

            AppEvent::OpenDynEq => {
                self.close_module();
                self.dyneq_open.set(true);
                // Mutual exclusion with Sheen back view.
                self.sheen_open.set(false);
            }
            AppEvent::CloseDynEq => {
                self.dyneq_open.set(false);
            }
            AppEvent::OpenSheen => {
                self.close_module();
                self.sheen_open.set(true);
                // Mutual exclusion with DynEQ back view.
                self.dyneq_open.set(false);
            }
            AppEvent::CloseSheen => {
                self.sheen_open.set(false);
            }
            AppEvent::RestoreSheenFactory => {
                // Re-write every Sheen param to the factory default in one
                // event-frame batch. Values mirror ADR-0006 and the lib.rs
                // `Default for BusChannelStripParams` impl.
                let restore = |cx: &mut EventContext, ptr: ParamPtr, plain: f32| {
                    // SAFETY: ParamPtr is taken from `self.params` (Arc'd,
                    // outlives the editor). preview_normalized maps plain
                    // → 0..1 using the same range the param was built with.
                    let norm = unsafe { ptr.preview_normalized(plain) };
                    cx.emit(RawParamEvent::BeginSetParameter(ptr));
                    cx.emit(RawParamEvent::SetParameterNormalized(ptr, norm));
                    cx.emit(RawParamEvent::EndSetParameter(ptr));
                };
                let restore_bool = |cx: &mut EventContext, ptr: ParamPtr, val: bool| {
                    let plain: f32 = if val { 1.0 } else { 0.0 };
                    let norm = unsafe { ptr.preview_normalized(plain) };
                    cx.emit(RawParamEvent::BeginSetParameter(ptr));
                    cx.emit(RawParamEvent::SetParameterNormalized(ptr, norm));
                    cx.emit(RawParamEvent::EndSetParameter(ptr));
                };
                restore_bool(cx, self.params.sheen.sheen_bypass.as_ptr(), false);
                restore(cx, self.params.sheen.sheen_body_db.as_ptr(), 1.0);
                restore_bool(cx, self.params.sheen.sheen_body_bypass.as_ptr(), false);
                restore(cx, self.params.sheen.sheen_presence_db.as_ptr(), 0.0);
                restore_bool(cx, self.params.sheen.sheen_presence_bypass.as_ptr(), false);
                restore(cx, self.params.sheen.sheen_air_db.as_ptr(), 1.8);
                restore_bool(cx, self.params.sheen.sheen_air_bypass.as_ptr(), false);
                restore(cx, self.params.sheen.sheen_warmth.as_ptr(), 0.20);
                restore_bool(cx, self.params.sheen.sheen_warmth_bypass.as_ptr(), false);
                restore(cx, self.params.sheen.sheen_width.as_ptr(), 0.50);
                restore_bool(cx, self.params.sheen.sheen_width_bypass.as_ptr(), false);
            }

            AppEvent::ToggleDynEQBand(band) => {
                let band = *band;
                if band < 4 {
                    let current = self.dyneq_band_expand[band].load(Ordering::Relaxed);
                    self.dyneq_band_expand[band].store(!current, Ordering::Relaxed);
                    self.dyneq_expand_gen.update(|g| *g = g.wrapping_add(1));
                }
            }

            AppEvent::SetZoom(level) => {
                // Real, live host-window resize (issue #20). Three steps,
                // per vizia#701 + vizia-plug#21:
                //   1. Write the new scale into the window's `ViziaState` (a
                //      `#[persist]` field) — `Editor::size()` reads this via
                //      `scaled_logical_size()`, and it survives session
                //      save/reload so the window reopens at the right size.
                //   2. Call `GuiContext::request_resize()` so the host
                //      actually resizes the plugin's parent window to match
                //      (CLAP host-gui extension / VST3 `IPlugFrame::resizeView`,
                //      both real implementations in nice-plug). A size the host sets
                //      while being asked fits the window but is not saved.
                //   3. Have `ResizeGrip` give the embedded vizia_baseview window
                //      the new scale, so it reflows right now, in this session.
                let clamped = crate::window_sizing::clamp_zoom_level(*level);
                self.zoom_level.set(clamped);
                let factor = crate::window_sizing::scale_factor_for_zoom(clamped);
                self.window.state.set_user_scale_factor(factor);
                let gui_context = &self.gui_context;
                self.window.zoom_reply.ask(|| {
                    gui_context.request_resize();
                });
                // Step 3. `ResizeGrip` also fits the size to the host's answer, or undoes an
                // earlier fit.
                cx.emit_custom(
                    Event::new(RawParamEvent::ParametersChanged).propagate(Propagation::Subtree),
                );
            }

            AppEvent::ToggleTheme => {
                let daylight = !self.daylight_theme.get();
                self.daylight_theme.set(daylight);
                self.params
                    .theme_daylight
                    .store(daylight, Ordering::Relaxed);
            }

            #[cfg(feature = "dynamic_eq")]
            AppEvent::RequestAnalysis => {
                self.analysis_result
                    .set_status(spectral::AnalysisStatus::Pending);
                self.analysis_requested.store(true, Ordering::Relaxed);
            }

            #[cfg(feature = "dynamic_eq")]
            AppEvent::ApplySuggestion { band } => {
                self.apply_suggestions(cx, 1 << (*band).min(3));
            }

            #[cfg(feature = "dynamic_eq")]
            AppEvent::ApplyAllSuggestions => self.apply_suggestions(cx, 0b1111),

            AppEvent::AddOrFocusModule(mt) => {
                if let Some(slot) = slot_containing(&self.params, *mt) {
                    // Module is already in the rack — focus that slot.
                    self.focused_slot.set(Some(slot));
                } else if let Some(slot) = first_empty_slot(&self.params) {
                    // Add to the leftmost empty slot, then focus it so
                    // the user can immediately tweak the new module.
                    let ptr = slot_param_ptr(&self.params, slot);
                    let norm = slot_preview_normalized(&self.params, slot, *mt);
                    cx.emit(RawParamEvent::BeginSetParameter(ptr));
                    cx.emit(RawParamEvent::SetParameterNormalized(ptr, norm));
                    cx.emit(RawParamEvent::EndSetParameter(ptr));
                    self.focused_slot.set(Some(slot));
                } else {
                    // If no empty slot exists, silently no-op (the user
                    // would have to eject something first; baseview lacks
                    // a clean error-dialog primitive).
                }
            }

            AppEvent::ClearFocus => {
                self.close_module();
                self.focused_slot.set(None);
                self.drag_source.set(None);
                self.drop_target.set(None);
                self.dyneq_open.set(false);
                self.sheen_open.set(false);
            }

            AppEvent::LoadChain(idx) => {
                if let Some(preset) = CHAIN_PRESETS.get(*idx) {
                    // Write all seven slots in one batch so the host sees a
                    // coherent state change. Bypasses are intentionally not
                    // touched: presets define routing, not levels.
                    for (slot, &mt) in preset.chain.iter().enumerate() {
                        let ptr = slot_param_ptr(&self.params, slot);
                        let norm = slot_preview_normalized(&self.params, slot, mt);
                        cx.emit(RawParamEvent::BeginSetParameter(ptr));
                        cx.emit(RawParamEvent::SetParameterNormalized(ptr, norm));
                        cx.emit(RawParamEvent::EndSetParameter(ptr));
                    }
                    // Reset transient view state so the loaded chain shows
                    // as the overview instead of focused on whatever was
                    // there before.
                    self.drag_source.set(None);
                    self.drop_target.set(None);
                    self.focused_slot.set(None);
                }
            }

            AppEvent::SetSlotModule(slot, mt) => {
                // Direct param write — bypasses the swap logic so a slot can
                // become Empty (eject) or be filled from the library picker
                // without disturbing other slots. The audio dispatcher's
                // dedup loop tolerates duplicates harmlessly, but the picker
                // filters to prevent them at the UI level.
                let ptr = slot_param_ptr(&self.params, *slot);
                let norm = slot_preview_normalized(&self.params, *slot, *mt);
                cx.emit(RawParamEvent::BeginSetParameter(ptr));
                cx.emit(RawParamEvent::SetParameterNormalized(ptr, norm));
                cx.emit(RawParamEvent::EndSetParameter(ptr));
                // Clear any in-flight drag — replacing a slot's contents
                // while a swap is staged would be ambiguous.
                self.drag_source.set(None);
                self.drop_target.set(None);
            }

            AppEvent::DragStarted(idx) => {
                self.drag_source.set(Some(*idx));
                self.drop_target.set(None);
            }

            AppEvent::DragCancel => {
                self.drag_source.set(None);
                self.drop_target.set(None);
            }

            AppEvent::DragReleased => {
                // A drop is queued ahead of this event and, in turn, queues `DropOnSlot`, so
                // the cancel goes in behind it rather than being applied here.
                if self.drag_source.get().is_some() {
                    cx.emit(AppEvent::DragCancel);
                    cx.emit(WindowEvent::SetCursor(CursorIcon::Default));
                }
            }

            AppEvent::DragHover { target, position } => {
                // Only update if the cursor is over a different slot than
                // the drag source — self-hover is meaningless and would
                // light up the source as its own target.
                let drag_source = self.drag_source.get();
                if drag_source.is_some() && drag_source != Some(*target) {
                    let next = Some((*target, *position));
                    if self.drop_target.get() != next {
                        self.drop_target.set(next);
                    }
                }
            }

            AppEvent::DropOnSlot { target, position } => {
                // Resolve drop into a concrete reorder operation. If
                // drag_source is None (defensive — shouldn't happen because
                // on_drop only fires after a drag started), no-op.
                if let Some(src) = self.drag_source.get() {
                    self.reorder(cx, src, *target, *position);
                }
                self.drag_source.set(None);
                self.drop_target.set(None);
            }

            AppEvent::TogglePresetBrowser => {
                self.preset_browser_open.update(|open| *open = !*open);
            }

            AppEvent::LoadPreset(preset) => {
                // A complete, deterministic reset: nice-plug's own
                // `set_state()` writes every value in `preset.params` and
                // leaves the (deliberately omitted) `fields` map — and
                // therefore #[persist] GUI state like window zoom — alone.
                // The host rescan this triggers flows back to us as
                // `RawParamEvent::ParametersChanged`, which bumps
                // `params_gen` and refreshes every bound widget.
                // Filled here too: the "modified" dot compares against this copy.
                let mut preset = (**preset).clone();
                crate::params::add_missing_params(&mut preset.params);
                let preset = Arc::new(preset);
                let state = PluginState {
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    params: preset.params.clone(),
                    fields: BTreeMap::new(),
                };
                self.gui_context.set_state(state);
                self.loaded_preset.set(Some(preset));
            }

            AppEvent::SaveUserPreset => {
                let name = self.preset_save_name.get();
                let name = if name.trim().is_empty() {
                    "Untitled".to_string()
                } else {
                    name
                };
                let params = presets::extract_param_values(self.params.as_ref());
                let preset = Preset::new(name, "User", params);
                if presets::save_user_preset(&preset).is_ok() {
                    self.loaded_preset.set(Some(Arc::new(preset)));
                    if let Ok(mut saved) = presets::list_user_presets() {
                        saved.sort_by(|a, b| a.name.cmp(&b.name));
                        self.user_presets.set(saved);
                    }
                }
            }

            AppEvent::SetPresetSaveName(name) => {
                self.preset_save_name.set(name.clone());
            }
        });
    }
}

impl Data {
    /// Saves the meter switches and updates the widgets that follow them.
    fn set_aids(&mut self, switches: u32) {
        self.params.aids.store(switches, Ordering::Relaxed);
        self.aids.set(switches);
    }

    /// A state load can bring other meter switches and another scale.
    fn sync_view_switches(&mut self) {
        let switches = self.params.aids.load(Ordering::Relaxed);
        if self.aids.get() != switches {
            self.aids.set(switches);
        }
        let wide = self.params.trim_wide.load(Ordering::Relaxed);
        if self.trim_wide.get() != wide {
            self.trim_wide.set(wide);
        }
        let scale = self.params.meter_scale.load(Ordering::Relaxed);
        if self.meter_scale.get() != scale {
            self.meter_scale.set(scale);
        }
    }

    /// Shows the detailed view of `module` and points the audio taps at it. The Dynamic EQ has
    /// its own view.
    fn open_module(&mut self, module: ModuleType) {
        if module == ModuleType::Empty {
            return;
        }
        self.close_module();
        self.sheen_open.set(false);
        let is_dyneq = module == ModuleType::DynamicEQ;
        self.dyneq_open.set(is_dyneq);
        if !is_dyneq {
            self.module_view.set(module_type_to_usize(module));
            self.taps.select(crate::module_type_index(module) as u8);
        }
    }

    /// Back to the rack from a module's detailed view, if one is open.
    fn close_module(&mut self) {
        if usize_to_module_type(self.module_view.get()) != ModuleType::Empty {
            self.module_view
                .set(module_type_to_usize(ModuleType::Empty));
            self.taps.select(TAP_NONE);
        }
    }

    /// Goes back to the rack if the module whose view is open has left it.
    fn close_removed_module(&mut self) {
        let open = usize_to_module_type(self.module_view.get());
        if open != ModuleType::Empty && slot_containing(&self.params, open).is_none() {
            self.close_module();
        }
    }

    /// Focus a slot ONLY if it holds a real module. Empty slots silently
    /// stay unfocused — focusing one would collapse every real slot via
    /// the "any-other-focused → collapsed" render rule, leaving nothing
    /// to inspect.
    fn focus_if_real(&mut self, idx: usize) {
        if slot_module_type(&self.params, idx) != ModuleType::Empty {
            self.close_module();
            self.focused_slot.set(Some(idx));
            self.drag_source.set(None);
            self.drop_target.set(None);
        }
    }

    /// Apply a reorder operation against the seven `module_order_*` params
    /// in one event frame. `position` decides semantics:
    ///   • `Onto`   → swap src ↔ tgt (two slots change)
    ///   • `Before` → remove src, insert before tgt (rotation; up to 7 change)
    ///   • `After`  → remove src, insert after tgt (rotation; up to 7 change)
    ///
    /// Reads the current order, computes the new order in-memory, then
    /// writes back any slot that actually changed. This minimises host
    /// preset diff size and avoids spurious automation events.
    fn reorder(&self, cx: &mut EventContext, src: usize, tgt: usize, position: DropPos) {
        if src == tgt && position == DropPos::Onto {
            return; // self-drop, nothing to do
        }

        let mut order: [ModuleType; 7] = [
            self.params.routing.module_order_1.value(),
            self.params.routing.module_order_2.value(),
            self.params.routing.module_order_3.value(),
            self.params.routing.module_order_4.value(),
            self.params.routing.module_order_5.value(),
            self.params.routing.module_order_6.value(),
            self.params.routing.module_order_7.value(),
        ];

        match position {
            DropPos::Onto => {
                order.swap(src, tgt);
            }
            DropPos::Before | DropPos::After => {
                let moving = order[src];
                // Remove src, then insert at the resolved index.
                // After removal, indices > src shift down by one — the
                // insert index must account for this.
                let raw_insert = match position {
                    DropPos::Before => tgt,
                    DropPos::After => tgt + 1,
                    DropPos::Onto => unreachable!(),
                };
                let mut tail: [ModuleType; 6] = [ModuleType::Empty; 6];
                let mut j = 0;
                for (i, &mt) in order.iter().enumerate() {
                    if i == src {
                        continue;
                    }
                    tail[j] = mt;
                    j += 1;
                }
                let insert = raw_insert
                    .min(6)
                    .saturating_sub(if raw_insert > src { 1 } else { 0 });
                let mut rebuilt = [ModuleType::Empty; 7];
                let mut k = 0;
                for (i, &mt) in tail.iter().enumerate() {
                    if i == insert {
                        rebuilt[k] = moving;
                        k += 1;
                    }
                    rebuilt[k] = mt;
                    k += 1;
                }
                if k < 7 {
                    rebuilt[k] = moving;
                }
                order = rebuilt;
            }
        }

        // Write back only the slots that actually changed.
        let before: [ModuleType; 7] = [
            self.params.routing.module_order_1.value(),
            self.params.routing.module_order_2.value(),
            self.params.routing.module_order_3.value(),
            self.params.routing.module_order_4.value(),
            self.params.routing.module_order_5.value(),
            self.params.routing.module_order_6.value(),
            self.params.routing.module_order_7.value(),
        ];
        for slot in 0..7usize {
            if before[slot] == order[slot] {
                continue;
            }
            let ptr = slot_param_ptr(&self.params, slot);
            let norm = slot_preview_normalized(&self.params, slot, order[slot]);
            cx.emit(RawParamEvent::BeginSetParameter(ptr));
            cx.emit(RawParamEvent::SetParameterNormalized(ptr, norm));
            cx.emit(RawParamEvent::EndSetParameter(ptr));
        }
    }
}

/// Hit-test cursor X within a slot's bounds → DropPos.
/// Left third → Before, middle third → Onto, right third → After.
fn hit_test_drop_pos(cursor_x: f32, bounds: BoundingBox) -> DropPos {
    if bounds.w <= 0.0 {
        return DropPos::Onto;
    }
    let rel = (cursor_x - bounds.x) / bounds.w;
    if rel < 0.33 {
        DropPos::Before
    } else if rel > 0.66 {
        DropPos::After
    } else {
        DropPos::Onto
    }
}

// ============================================================================
// Module Order Helpers
// ============================================================================

fn slot_module_type(params: &Arc<BusChannelStripParams>, slot: usize) -> ModuleType {
    match slot {
        0 => params.routing.module_order_1.value(),
        1 => params.routing.module_order_2.value(),
        2 => params.routing.module_order_3.value(),
        3 => params.routing.module_order_4.value(),
        4 => params.routing.module_order_5.value(),
        5 => params.routing.module_order_6.value(),
        _ => params.routing.module_order_7.value(),
    }
}

fn slot_param_ptr(params: &Arc<BusChannelStripParams>, slot: usize) -> ParamPtr {
    match slot {
        0 => params.routing.module_order_1.as_ptr(),
        1 => params.routing.module_order_2.as_ptr(),
        2 => params.routing.module_order_3.as_ptr(),
        3 => params.routing.module_order_4.as_ptr(),
        4 => params.routing.module_order_5.as_ptr(),
        5 => params.routing.module_order_6.as_ptr(),
        _ => params.routing.module_order_7.as_ptr(),
    }
}

/// Returns the index of the first slot whose `module_order_*` value is
/// `Empty`, or `None` if every slot is occupied.
fn first_empty_slot(params: &Arc<BusChannelStripParams>) -> Option<usize> {
    (0..7).find(|&s| slot_module_type(params, s) == ModuleType::Empty)
}

/// Returns the index of the first slot containing `mt`, or `None` if no
/// slot holds that module type. Only meaningful for non-Empty types.
fn slot_containing(params: &Arc<BusChannelStripParams>, mt: ModuleType) -> Option<usize> {
    (0..7).find(|&s| slot_module_type(params, s) == mt)
}

fn slot_preview_normalized(
    params: &Arc<BusChannelStripParams>,
    slot: usize,
    mt: ModuleType,
) -> f32 {
    // EnumParam::preview_normalized takes the enum variant directly (Plain = ModuleType)
    match slot {
        0 => params.routing.module_order_1.preview_normalized(mt),
        1 => params.routing.module_order_2.preview_normalized(mt),
        2 => params.routing.module_order_3.preview_normalized(mt),
        3 => params.routing.module_order_4.preview_normalized(mt),
        4 => params.routing.module_order_5.preview_normalized(mt),
        5 => params.routing.module_order_6.preview_normalized(mt),
        _ => params.routing.module_order_7.preview_normalized(mt),
    }
}

/// Converts ModuleType to usize for use as a vizia Binding lens target.
/// vizia's `Binding::new` requires `Target: Data`; usize satisfies that.
/// Empty maps to 7 to keep indices 0..6 stable for the seven real modules.
fn module_type_to_usize(mt: ModuleType) -> usize {
    match mt {
        ModuleType::Api5500EQ => 0,
        ModuleType::ButterComp2 => 1,
        ModuleType::PultecEQ => 2,
        ModuleType::DynamicEQ => 3,
        ModuleType::Transformer => 4,
        ModuleType::Punch => 5,
        ModuleType::Haas => 6,
        ModuleType::Empty => 7,
    }
}

fn usize_to_module_type(idx: usize) -> ModuleType {
    match idx {
        0 => ModuleType::Api5500EQ,
        1 => ModuleType::ButterComp2,
        2 => ModuleType::PultecEQ,
        3 => ModuleType::DynamicEQ,
        4 => ModuleType::Transformer,
        5 => ModuleType::Punch,
        6 => ModuleType::Haas,
        _ => ModuleType::Empty,
    }
}

/// Canonical list of real (non-Empty) modules in display order. Used by the
/// library picker and the duplicate repair pass.
const ALL_REAL_MODULES: [ModuleType; 7] = [
    ModuleType::Api5500EQ,
    ModuleType::ButterComp2,
    ModuleType::PultecEQ,
    ModuleType::DynamicEQ,
    ModuleType::Transformer,
    ModuleType::Punch,
    ModuleType::Haas,
];

// ============================================================================
// Chain Presets (a.k.a. "Dream Strips")
// ============================================================================

/// A named routing snapshot. Loading a chain rewrites every `module_order_*`
/// param to match `chain[N]`. Per-module parameters and bypass states are
/// intentionally left alone — the preset is a routing shortcut, not a full
/// plugin preset. Users layer their own tone/level adjustments on top.
struct ChainPreset {
    name: &'static str,
    /// Short tag used inside the compact selector button. Aim for 3–4 chars
    /// so the button row fits across the chassis header.
    tag: &'static str,
    /// One ModuleType per slot. Use `ModuleType::Empty` for unused slots.
    chain: [ModuleType; 7],
}

/// Stock chain presets. Order follows the design doc — first entry restores
/// the plugin's shipped default, last entry is a clean slate for users who
/// prefer to start from scratch.
const CHAIN_PRESETS: &[ChainPreset] = &[
    ChainPreset {
        name: "Default",
        tag: "DEF",
        chain: [
            ModuleType::Api5500EQ,
            ModuleType::ButterComp2,
            ModuleType::PultecEQ,
            ModuleType::Transformer,
            ModuleType::Haas,
            ModuleType::Punch,
            ModuleType::Empty,
        ],
    },
    ChainPreset {
        name: "Drum Bus",
        tag: "DRM",
        chain: [
            ModuleType::Transformer,
            ModuleType::Api5500EQ,
            ModuleType::ButterComp2,
            ModuleType::Punch,
            ModuleType::Empty,
            ModuleType::Empty,
            ModuleType::Empty,
        ],
    },
    ChainPreset {
        name: "Vocal Bus",
        tag: "VOX",
        chain: [
            ModuleType::PultecEQ,
            ModuleType::Api5500EQ,
            ModuleType::DynamicEQ,
            ModuleType::ButterComp2,
            ModuleType::Empty,
            ModuleType::Empty,
            ModuleType::Empty,
        ],
    },
    ChainPreset {
        name: "Mix Glue",
        tag: "GLU",
        chain: [
            ModuleType::Api5500EQ,
            ModuleType::ButterComp2,
            ModuleType::PultecEQ,
            ModuleType::Transformer,
            ModuleType::Empty,
            ModuleType::Empty,
            ModuleType::Empty,
        ],
    },
    ChainPreset {
        name: "Master",
        tag: "MST",
        chain: [
            ModuleType::DynamicEQ,
            ModuleType::PultecEQ,
            ModuleType::ButterComp2,
            ModuleType::Punch,
            ModuleType::Empty,
            ModuleType::Empty,
            ModuleType::Empty,
        ],
    },
    ChainPreset {
        name: "Wide Bus",
        tag: "WID",
        chain: [
            ModuleType::Api5500EQ,
            ModuleType::ButterComp2,
            ModuleType::Haas,
            ModuleType::Transformer,
            ModuleType::Empty,
            ModuleType::Empty,
            ModuleType::Empty,
        ],
    },
    ChainPreset {
        name: "Empty",
        tag: "—",
        chain: [ModuleType::Empty; 7],
    },
];

fn module_type_to_theme(mt: ModuleType) -> ModuleTheme {
    match mt {
        ModuleType::Api5500EQ => ModuleTheme::Api5500,
        ModuleType::ButterComp2 => ModuleTheme::ButterComp2,
        ModuleType::PultecEQ => ModuleTheme::Pultec,
        ModuleType::DynamicEQ => ModuleTheme::DynamicEq,
        ModuleType::Transformer => ModuleTheme::Transformer,
        ModuleType::Punch => ModuleTheme::Punch,
        ModuleType::Haas => ModuleTheme::Haas,
        ModuleType::Empty => ModuleTheme::Empty,
    }
}

fn module_type_name(mt: ModuleType) -> &'static str {
    match mt {
        ModuleType::Api5500EQ => "API 550A",
        ModuleType::ButterComp2 => "ButterComp2",
        ModuleType::PultecEQ => "Pultec EQP-1A",
        ModuleType::DynamicEQ => "Dynamic EQ",
        ModuleType::Transformer => "Console/Tape",
        ModuleType::Punch => "PUNCH",
        ModuleType::Haas => "HAAS",
        ModuleType::Empty => "EMPTY SLOT",
    }
}

/// Reads the per-module-type hide flag. Hide state is keyed by the module's
/// identity, not its slot position — so moving a module around preserves its
/// visibility setting.
fn is_module_hidden(params: &Arc<BusChannelStripParams>, mt: ModuleType) -> bool {
    match mt {
        ModuleType::Api5500EQ => params.routing.hide_api5500.value(),
        ModuleType::ButterComp2 => params.routing.hide_buttercomp2.value(),
        ModuleType::PultecEQ => params.routing.hide_pultec.value(),
        ModuleType::DynamicEQ => params.routing.hide_dynamic_eq.value(),
        ModuleType::Transformer => params.routing.hide_transformer.value(),
        ModuleType::Punch => params.routing.hide_punch.value(),
        ModuleType::Haas => params.routing.hide_haas.value(),
        // Empty slots are never collapsible: there is no module to hide and
        // the picker affordance must stay reachable.
        ModuleType::Empty => false,
    }
}

/// Short 3-char tag for the collapsed tab. Keeps the narrow strip legible
/// without overflowing the tab width.
fn module_type_short_name(mt: ModuleType) -> &'static str {
    match mt {
        ModuleType::Api5500EQ => "API",
        ModuleType::ButterComp2 => "BC2",
        ModuleType::PultecEQ => "PLT",
        ModuleType::DynamicEQ => "DYN",
        ModuleType::Transformer => "TRF",
        ModuleType::Punch => "PCH",
        ModuleType::Haas => "HAS",
        ModuleType::Empty => "—",
    }
}

/// Small "×" button in the module header that toggles the hide flag for this
/// module type. Bound via the same BoolParam used by the collapsed-tab expand
/// button, so clicking either one flips state in the expected direction.
fn build_hide_button_for_type(cx: &mut Context, mt: ModuleType) {
    match mt {
        ModuleType::Api5500EQ => {
            let params = cx.data::<Data>().params.clone();
            components::wheel_free_button(cx, &params.routing.hide_api5500)
                .with_label("\u{00d7}")
                .class("hide-btn");
        }
        ModuleType::ButterComp2 => {
            let params = cx.data::<Data>().params.clone();
            components::wheel_free_button(cx, &params.routing.hide_buttercomp2)
                .with_label("\u{00d7}")
                .class("hide-btn");
        }
        ModuleType::PultecEQ => {
            let params = cx.data::<Data>().params.clone();
            components::wheel_free_button(cx, &params.routing.hide_pultec)
                .with_label("\u{00d7}")
                .class("hide-btn");
        }
        ModuleType::DynamicEQ => {
            let params = cx.data::<Data>().params.clone();
            components::wheel_free_button(cx, &params.routing.hide_dynamic_eq)
                .with_label("\u{00d7}")
                .class("hide-btn");
        }
        ModuleType::Transformer => {
            let params = cx.data::<Data>().params.clone();
            components::wheel_free_button(cx, &params.routing.hide_transformer)
                .with_label("\u{00d7}")
                .class("hide-btn");
        }
        ModuleType::Punch => {
            let params = cx.data::<Data>().params.clone();
            components::wheel_free_button(cx, &params.routing.hide_punch)
                .with_label("\u{00d7}")
                .class("hide-btn");
        }
        ModuleType::Haas => {
            let params = cx.data::<Data>().params.clone();
            components::wheel_free_button(cx, &params.routing.hide_haas)
                .with_label("\u{00d7}")
                .class("hide-btn");
        }
        // Empty slots have nothing to hide.
        ModuleType::Empty => {}
    }
}

/// Full-tab button in the collapsed view — clicking anywhere on the tab
/// flips the same BoolParam back to false, restoring the normal slot.
fn build_expand_button_for_type(cx: &mut Context, mt: ModuleType) {
    match mt {
        ModuleType::Api5500EQ => {
            let params = cx.data::<Data>().params.clone();
            components::create_expand_button(cx, &params, |p| &p.routing.hide_api5500);
        }
        ModuleType::ButterComp2 => {
            let params = cx.data::<Data>().params.clone();
            components::create_expand_button(cx, &params, |p| &p.routing.hide_buttercomp2);
        }
        ModuleType::PultecEQ => {
            let params = cx.data::<Data>().params.clone();
            components::create_expand_button(cx, &params, |p| &p.routing.hide_pultec);
        }
        ModuleType::DynamicEQ => {
            let params = cx.data::<Data>().params.clone();
            components::create_expand_button(cx, &params, |p| &p.routing.hide_dynamic_eq);
        }
        ModuleType::Transformer => {
            let params = cx.data::<Data>().params.clone();
            components::create_expand_button(cx, &params, |p| &p.routing.hide_transformer);
        }
        ModuleType::Punch => {
            let params = cx.data::<Data>().params.clone();
            components::create_expand_button(cx, &params, |p| &p.routing.hide_punch);
        }
        ModuleType::Haas => {
            let params = cx.data::<Data>().params.clone();
            components::create_expand_button(cx, &params, |p| &p.routing.hide_haas);
        }
        // Empty slots are never collapsed (is_module_hidden returns false).
        ModuleType::Empty => {}
    }
}

/// Eject button — shown in the header of every filled slot. Clicking writes
/// `ModuleType::Empty` to the slot's `module_order_*` param, returning the
/// slot to the picker state. Distinct from the hide button (which only
/// collapses the visual presentation) because eject removes the module from
/// the audio chain entirely.
///
/// Wrapped in an HStack because vizia's `on_press` is reliably absorbed by
/// container views; bare Labels often pass pointer events through to their
/// parent, which would cause clicks to fall back to the drag handle row.
fn build_eject_button(cx: &mut Context, slot_idx: usize) {
    HStack::new(cx, |cx| {
        Icon::new(
            cx,
            IconKind::Close,
            vg::Color::from_argb(255, 216, 144, 144),
        )
        .class("eject-btn-glyph")
        .width(Pixels(11.0))
        .height(Pixels(11.0));
        Label::new(cx, "REMOVE").class("eject-btn-label");
    })
    .class("eject-btn")
    .on_press(move |cx| cx.emit(AppEvent::SetSlotModule(slot_idx, ModuleType::Empty)))
    .cursor(CursorIcon::Hand);
}

/// One-shot repair for saved sessions whose `module_order_*` values now collide
/// on a real module (e.g. older schema migrations). Walks slots 0..7, finds
/// duplicated *real* module types, and rewrites later duplicates to
/// `ModuleType::Empty`. Empty slots are valid in any position and are
/// skipped by the dedup check.
fn repair_module_order(cx: &mut Context, params: &Arc<BusChannelStripParams>) {
    let raw = [
        params.routing.module_order_1.value(),
        params.routing.module_order_2.value(),
        params.routing.module_order_3.value(),
        params.routing.module_order_4.value(),
        params.routing.module_order_5.value(),
        params.routing.module_order_6.value(),
        params.routing.module_order_7.value(),
    ];
    let mut seen = [false; 7]; // indices 0..6 cover real modules only
    let mut dupe_slots: Vec<usize> = Vec::new();
    for (i, mt) in raw.iter().enumerate() {
        if *mt == ModuleType::Empty {
            continue;
        }
        let idx = module_type_to_usize(*mt);
        if seen[idx] {
            dupe_slots.push(i);
        } else {
            seen[idx] = true;
        }
    }
    if dupe_slots.is_empty() {
        return;
    }

    // Replace duplicates with Empty — preserves the user's intent
    // (the first occurrence stays where it is) without inventing a new
    // module the user didn't explicitly choose.
    for dupe_slot in dupe_slots {
        let ptr = slot_param_ptr(params, dupe_slot);
        let norm = slot_preview_normalized(params, dupe_slot, ModuleType::Empty);
        cx.emit(RawParamEvent::BeginSetParameter(ptr));
        cx.emit(RawParamEvent::SetParameterNormalized(ptr, norm));
        cx.emit(RawParamEvent::EndSetParameter(ptr));
    }
}

fn module_type_subtitle(mt: ModuleType) -> &'static str {
    match mt {
        ModuleType::Api5500EQ => "3-BAND EQ",
        ModuleType::ButterComp2 => "COMPRESSOR",
        ModuleType::PultecEQ => "TUBE EQ",
        ModuleType::DynamicEQ => "DYN EQ",
        ModuleType::Transformer => "TRANSFORMER",
        ModuleType::Punch => "CLIP + TRANSIENT",
        ModuleType::Haas => "STEREO WIDENER",
        ModuleType::Empty => "PICK A MODULE",
    }
}

// ============================================================================
// Editor Entry Points
// ============================================================================

/// Chassis sizing constants.
///
/// Slot width is fixed at 280px per design (at zoom 100%). With exactly 4
/// slots visible + 4px gaps + paddings + the 72px library sidebar, the
/// default window fits four modules horizontally; the remaining three
/// scroll into view via the strip ScrollView.
///
/// Math (at zoom 100%):
///   4 slots × 280 px           = 1120
///   3 gaps between slots × 4px =   12
///   Library sidebar            =   72
///   Sidebar / strip gap        =    4
///   Strip horizontal padding   =   32  (16 + 16)
///   Chassis outer padding      =   28  (14 + 14, reactive: 14 × zoom/100)
///   Scrollbar gutter + margin  =   28  (scrollbar ~12 + safety 16)
///   Total                      ≈ 1296 px → rounded up to 1300
///
/// At higher zoom levels the slot width grows (BASE × zoom/100) and the
/// chassis padding grows linearly as well; the host window is resized to
/// match (see `AppEvent::SetZoom`) and the strip ScrollView reveals any
/// slots that still fall off-screen. Mini-map height (28 px) and chain-preset row height
/// bumped HEIGHT to 860 to keep the rack body roughly the same vertical
/// footprint as before the redesign.
///
/// These match `crate::window_sizing::BASE_WINDOW_{WIDTH,HEIGHT}` — the
/// zoom-level → real-window-size table anchors on this same base size.
pub(crate) fn default_state(width: Arc<AtomicU32>, height: Arc<AtomicU32>) -> Arc<ViziaState> {
    // The zoom factor and the dragged size are both persisted, so the window reopens as it was
    // left. `AppEvent::SetZoom` and the corner grip resize it live.
    ViziaState::new_with_default_scale_factor(
        move || {
            (
                width.load(Ordering::Relaxed),
                height.load(Ordering::Relaxed),
            )
        },
        1.0,
    )
}

// One shared handle per meter/analysis feed, passed once from `Plugin::editor()`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn create(
    params: Arc<BusChannelStripParams>,
    editor_state: Arc<ViziaState>,
    spectrum_data: Arc<spectral::SpectrumData>,
    spectrum_sample_rate: Arc<spectral::LevelMeterData>,
    analysis_requested: Arc<AtomicBool>,
    analysis_result: Arc<spectral::AnalysisResult>,
    gr_data: Arc<spectral::GainReductionData>,
    true_peak_data: Arc<spectral::TruePeakData>,
    transformer_sat_data: Arc<spectral::LevelMeterData>,
    punch_sat_data: Arc<spectral::LevelMeterData>,
    sheen_sat_data: Arc<spectral::LevelMeterData>,
    taps: Arc<Taps>,
    meters: Arc<Meters>,
) -> Option<Box<dyn Editor>> {
    let window = WindowSettings {
        saved: SavedSize {
            width: params.window_width.clone(),
            height: params.window_height.clone(),
        },
        state: editor_state.clone(),
        zoom_reply: Arc::default(),
    };
    let window_for_data = window.clone();
    create_vizia_editor(editor_state, ViziaTheming::Custom, move |cx, gui_cx| {
        // Runs each time the window opens: no graph is on screen yet, and old meter readings go.
        taps.select(TAP_NONE);
        meters.clear();

        cx.add_stylesheet(COMPONENT_STYLES)
            .expect("Failed to add stylesheet");

        // Phase 5: register the embedded raster assets (brass brand plate) that the
        // stylesheet refers to by key. Must happen before the first frame draws.
        crate::ui_assets::load_all(cx);

        // #25: shorten vizia's default 1500ms tooltip hover-delay to the
        // 800ms this issue's DoD specifies. Applies app-wide to every
        // `.tooltip(...)` attached via `components::attach_tooltip`.
        cx.emit(EnvironmentEvent::SetTooltipDelay(Duration::from_millis(
            800,
        )));

        // Restore the zoom buttons' selected state from the persisted scale
        // factor (issue #20) so it matches the real window size this editor
        // was just spawned at, instead of always starting at 100%.
        let initial_zoom =
            crate::window_sizing::zoom_level_for_scale_factor(window_for_data.zoom());

        Data {
            params: params.clone(),
            params_gen: Signal::new(0),
            drag_source: Signal::new(None),
            drop_target: Signal::new(None),
            cursor_x: Signal::new(0.0),
            cursor_y: Signal::new(0.0),
            dyneq_open: Signal::new(false),
            sheen_open: Signal::new(false),
            taps: taps.clone(),
            meters: meters.clone(),
            aids: Signal::new(params.aids.load(Ordering::Relaxed)),
            meter_scale: Signal::new(params.meter_scale.load(Ordering::Relaxed)),
            dyneq_band_expand: Arc::new([
                AtomicBool::new(false),
                AtomicBool::new(false),
                AtomicBool::new(false),
                AtomicBool::new(false),
            ]),
            dyneq_expand_gen: Signal::new(0),
            analysis_requested: analysis_requested.clone(),
            analysis_result: analysis_result.clone(),
            true_peak_data: true_peak_data.clone(),
            transformer_sat_data: transformer_sat_data.clone(),
            punch_sat_data: punch_sat_data.clone(),
            sheen_sat_data: sheen_sat_data.clone(),
            zoom_level: Signal::new(initial_zoom),
            window: window_for_data.clone(),
            daylight_theme: Signal::new(params.theme_daylight.load(Ordering::Relaxed)),
            focused_slot: Signal::new(None),
            module_view: Signal::new(module_type_to_usize(ModuleType::Empty)),
            trim_wide: Signal::new(params.trim_wide.load(Ordering::Relaxed)),
            sample_rate: spectrum_sample_rate.clone(),
            gui_context: gui_cx,
            factory_presets: Arc::new(presets::factory_presets()),
            user_presets: Signal::new({
                let mut saved = presets::list_user_presets().unwrap_or_default();
                saved.sort_by(|a, b| a.name.cmp(&b.name));
                saved
            }),
            preset_browser_open: Signal::new(false),
            loaded_preset: Signal::new(None),
            preset_save_name: Signal::new(String::new()),
        }
        .build(cx);

        let initial_scale = window_for_data.zoom();

        // Heal duplicate module_order_* assignments left over from sessions
        // saved under an older schema (fewer slots). When slot N defaults to
        // a type already occupied by an earlier slot, overwrite it with the
        // missing module type so every slot shows a unique module.
        repair_module_order(cx, &params);

        let zoom_level_signal = cx.data::<Data>().zoom_level;
        let daylight_theme_signal = cx.data::<Data>().daylight_theme;
        VStack::new(cx, |cx| {
            // ── Chassis header ──────────────────────────────────────────────
            // Three-zone band: brand title (left) | signal-flow hint (center,
            // flexible) | zoom + master (right). The inner pills share the
            // same translucent fill so the whole header reads as one gradient
            // surface rather than a row of clunky boxes.
            HStack::new(cx, |cx| {
                // Brass plate — the brand mark IS the front-panel surface
                // for the hidden Sheen module. Click anywhere on it to
                // flip the chassis to the Sheen back view. Active class
                // lights up while the back view is open so users know
                // how to flip back.
                //
                // Vizia routing note: `on_press` only fires when
                // `cx.current == meta.target`, and `meta.target` is the
                // deepest hovered view at click time. Since the two child
                // Labels fill the parent's content area, clicks land on a
                // Label (target=Label) and the parent's on_press never
                // fires. So we attach `on_press` to BOTH labels AND the
                // parent — wherever the click lands inside the plate it
                // emits OpenSheen.
                let sheen_open_signal = cx.data::<Data>().sheen_open;
                HStack::new(cx, |cx| {
                    Label::new(cx, "API")
                        .class("chassis-brand")
                        .on_press(|cx| cx.emit(AppEvent::OpenSheen))
                        .cursor(CursorIcon::Hand);
                    Label::new(cx, "Bus Channel Strip")
                        .class("chassis-title")
                        .on_press(|cx| cx.emit(AppEvent::OpenSheen))
                        .cursor(CursorIcon::Hand);
                })
                .class("brand-plate-brass")
                .toggle_class("brand-plate-active", sheen_open_signal.map(|s| *s))
                .on_press(|cx| cx.emit(AppEvent::OpenSheen))
                .cursor(CursorIcon::Hand)
                .width(Auto)
                .height(Auto)
                .gap(Pixels(12.0))
                .alignment(Alignment::Center);

                // EXIT FOCUS pill — only visible while a slot is focused.
                // Returns the rack to the all-slots overview. Sized small
                // because the rest of the header is already busy; positioned
                // next to the brand so users always know where to look.
                let focused_slot_signal = cx.data::<Data>().focused_slot;
                HStack::new(cx, |cx| {
                    // on_press is attached to the icon and label too, not
                    // just the parent HStack: vizia's on_press only fires
                    // when cx.current == meta.target, and the deepest
                    // hovered view at click time is whichever child the
                    // cursor landed on — so without this the pill only
                    // responds to clicks in the small gap around its
                    // children.
                    Icon::new(
                        cx,
                        IconKind::Close,
                        vg::Color::from_argb(255, 255, 176, 152),
                    )
                    .width(Pixels(10.0))
                    .height(Pixels(10.0))
                    .on_press(|cx| cx.emit(AppEvent::ClearFocus));
                    Label::new(cx, "EXIT FOCUS")
                        .class("exit-focus-label")
                        .on_press(|cx| cx.emit(AppEvent::ClearFocus));
                })
                .class("exit-focus-btn")
                .display(focused_slot_signal.map(|f| {
                    if f.is_some() {
                        Display::Flex
                    } else {
                        Display::None
                    }
                }))
                .on_press(|cx| cx.emit(AppEvent::ClearFocus))
                .cursor(CursorIcon::Hand)
                .height(Pixels(28.0))
                .width(Auto)
                .top(Pixels(0.0))
                .bottom(Pixels(0.0));

                // Preset name + diverged-from-preset dot + browser toggle
                // (issue #21). Distinct from the chain-preset selector below:
                // this loads/saves a *full* plugin preset (all ~152 params),
                // not just routing order.
                build_preset_header_pill(cx);

                // Chain preset selector — takes the header's remaining space, its buttons
                // shrinking toward CHAIN_PRESET_BTN_MIN_PX so the header fits the window.
                // One button per stock chain; clicking writes all 7
                // module_order_* params atomically.
                build_chain_preset_selector(cx);

                // Theme switcher — Studio (dark) / Daylight (bright neutral).
                create_theme_toggle(cx);

                // Zoom control band — discrete 75/100/125/150/200 buttons.
                create_zoom_controls(cx);

                create_master_section(cx);
            })
            .class("chassis-header")
            .height(Pixels(80.0))
            .width(Stretch(1.0));

            // ── Strip view ──────────────────────────────────────────────────
            // Library sidebar (left) + scrollable rack (right). The sidebar
            // is the SOLE add affordance: clicking an available (not-in-rack)
            // module drops it into the focused empty slot if there is one,
            // otherwise the first empty slot. Clicking an in-rack row
            // focuses that slot.
            let dyneq_open_signal = cx.data::<Data>().dyneq_open;
            let module_view_signal = cx.data::<Data>().module_view;
            let sheen_open_signal = cx.data::<Data>().sheen_open;
            HStack::new(cx, |cx| {
                build_library_sidebar(cx);

                build_gain_strip(cx, "IN", false, |p| &p.global.input_gain);

                crate::pan_row::PanRack::new(cx, |cx| {
                    ScrollView::new(cx, |cx| {
                        crate::pan_row::PanContent::new(cx, |cx| {
                            for slot_idx in 0..7_usize {
                                create_dynamic_module_slot(cx, slot_idx);
                            }
                        })
                        .class("lunchbox-slots")
                        .layout_type(LayoutType::Row)
                        // As tall as the tallest card needs, and never shorter than the rack,
                        // so the ScrollView sees what a short window leaves below.
                        .height(Auto)
                        .min_height(Percentage(100.0))
                        // Inner width is driven by the slot widths themselves
                        // (fixed 280px × N + gaps). Auto lets the row size to
                        // its children so ScrollView can detect overflow.
                        .width(Auto)
                        .gap(Pixels(4.0));
                    })
                    .class("strip-scroll")
                    .height(Stretch(1.0))
                    .width(Stretch(1.0));
                });

                build_gain_strip(cx, "OUT", true, |p| &p.global.gain);

                // Preset browser panel (issue #21) — right-hand column,
                // hidden by default. Toggled by the header's preset pill.
                build_preset_browser_panel(cx);
            })
            .height(Stretch(1.0))
            .width(Stretch(1.0))
            .gap(Pixels(4.0))
            // Strip view hides whenever EITHER back view (DynEQ or Sheen)
            // is open. `OrLens` short-circuits — no need for nested
            // Bindings or a derived state field.
            .display({
                Memo::<bool>::new(move |_| {
                    module_view_signal.get() != module_type_to_usize(ModuleType::Empty)
                        || dyneq_open_signal.get()
                        || sheen_open_signal.get()
                })
                .map(|open| if *open { Display::None } else { Display::Flex })
            });

            // ── DynEQ back view ─────────────────────────────────────────────
            build_dyneq_back_view(
                cx,
                spectrum_data.clone(),
                spectrum_sample_rate.clone(),
                analysis_result.clone(),
                gr_data.clone(),
            );

            // ── Sheen back view ─────────────────────────────────────────────
            // Pinned master-end polish coat. Brass plate in the chassis
            // header opens this; mutually exclusive with the DynEQ back view.
            module_view::build_module_view(cx);
            build_sheen_back_view(cx, spectrum_sample_rate.clone());

            {
                // Sheen's graph sits on its back view, so the view being open selects its taps.
                let sheen_open = cx.data::<Data>().sheen_open;
                let taps = cx.data::<Data>().taps.clone();
                Binding::new(cx, sheen_open, move |_| {
                    if sheen_open.get() {
                        taps.select(SHEEN_CODE as u8);
                    } else {
                        // Also runs when a closed view is closed again, with a module view open.
                        taps.release(SHEEN_CODE as u8);
                    }
                });
            }

            // ── Floating drag ghost ─────────────────────────────────────────
            // While a drag is in flight, render a small pill next to the
            // cursor showing the dragged module's tag. Position-type Absolute
            // takes it out of the layout flow; left/top track cursor_x/y
            // updated by the chassis MouseMove handler. Only built (Display:
            // Flex) when drag_source is Some.
            {
                let drag_source_signal = cx.data::<Data>().drag_source;
                let cursor_x_signal = cx.data::<Data>().cursor_x;
                let cursor_y_signal = cx.data::<Data>().cursor_y;
                Binding::new(cx, drag_source_signal, move |cx| {
                    let Some(slot) = drag_source_signal.get() else {
                        return;
                    };
                    let params = cx.data::<Data>().params.clone();
                    let mt = slot_module_type(&params, slot);
                    let tag = module_type_short_name(mt);
                    Label::new(cx, tag)
                        .class("drag-ghost")
                        .position_type(PositionType::Absolute)
                        .left(cursor_x_signal.map(|x| Pixels(*x + 14.0)))
                        .top(cursor_y_signal.map(|y| Pixels(*y + 14.0)));
                });
            }

            crate::resize_grip::ResizeGrip::place(
                cx,
                cx.data::<Data>().window.clone(),
                cx.data::<Data>().gui_context.clone(),
            );
        })
        .class("lunchbox-chassis")
        // Keyboard shortcuts (Esc, 1..7) are routed through
        // WindowEvent::KeyDown which vizia targets at `cx.focused`. By
        // making the chassis focusable AND seeding initial focus on it,
        // shortcuts work from the first frame — without this, KeyDown
        // events go to Entity::null() and never reach the Data model.
        // Subsequent clicks on Sliders/Buttons move focus into those
        // widgets, but events still bubble up through the chassis to
        // the model.
        .focusable(true)
        .focused(true)
        // vizia_baseview's first frame resizes the window to the unscaled base
        // size, ignoring the persisted user scale, so the chassis stays clipped
        // until the next resize. Its first layout lands after that frame, so
        // re-apply the scale there once. Not a timer (`start_timer` hangs with
        // the DynEQ poll running) and not `schedule_emit` (baseview never
        // drains scheduled events).
        .on_geo_changed({
            let scale_restored = AtomicBool::new(initial_scale == 1.0);
            move |cx, _| {
                if !scale_restored.swap(true, Ordering::Relaxed) {
                    cx.emit(WindowEvent::SetUserScale(initial_scale));
                }
            }
        })
        .toggle_class("zoom-75", zoom_level_signal.map(|z| *z == 75))
        .toggle_class("zoom-100", zoom_level_signal.map(|z| *z == 100))
        .toggle_class("zoom-125", zoom_level_signal.map(|z| *z == 125))
        .toggle_class("zoom-150", zoom_level_signal.map(|z| *z == 150))
        .toggle_class("zoom-200", zoom_level_signal.map(|z| *z == 200))
        .toggle_class("theme-daylight", daylight_theme_signal.map(|d| *d))
        .width(Stretch(1.0))
        .height(Stretch(1.0))
        .padding(
            zoom_level_signal
                .map(|z| Pixels(14.0 * crate::window_sizing::scale_factor_for_zoom(*z) as f32)),
        );
        // Real host-window resize (issue #20, see `AppEvent::SetZoom`): the
        // window itself is resized to `scale_factor_for_zoom(level)` — the
        // *clamped* scale, which only differs from `level/100` at the 75%
        // and 200% presets (see `window_sizing`'s min/max scale bounds).
        // This layout must scale by that same clamped factor, not the raw
        // `level/100`, or the two would compound and content would drift out
        // of sync with the window at the two extreme presets. Fonts still
        // scale via CSS zoom-N rules (toggled above), and the strip
        // ScrollView reveals off-screen slots when content grows past the
        // window width.
    })
    .map(|inner| Box::new(HostResizable { inner, window }) as Box<dyn Editor>)
}

/// Builds a `Memo` that re-derives `derive(&params)` whenever `params_gen`
/// bumps (on every `RawParamEvent::ParametersChanged`). `params` itself never
/// changes identity — only the atomics inside it mutate via host automation
/// or GUI writes — so every param-derived Memo in this file needs the same
/// `params_gen.get()` tracking read to know when to re-derive; centralizing
/// it here means a future param-derived Memo can't compile while silently
/// omitting that read (and going stale on automation).
fn param_memo<T, F>(cx: &mut Context, derive: F) -> Memo<T>
where
    T: Clone + PartialEq + 'static,
    F: Fn(&Arc<BusChannelStripParams>) -> T + 'static,
{
    let params_gen = cx.data::<Data>().params_gen;
    let params = cx.data::<Data>().params.clone();
    Memo::new(move |_| {
        params_gen.get();
        derive(&params)
    })
}

// Library sidebar — narrow vertical strip on the left edge of the rack
// area. Lists every real module with a status indicator (in rack vs
// available). Clicking an "available" row adds the module to the first
// empty slot; clicking an "in rack" row focuses the slot containing it.
//
// This is the global counterpart to the per-slot picker: that one
// answers "what can I put here?", this one answers "where is X / how
// do I get X into the rack?". Both stay because they serve different
// workflows — the per-slot picker is contextual, the sidebar is
// inventory-oriented.
fn build_library_sidebar(cx: &mut Context) {
    VStack::new(cx, |cx| {
        Label::new(cx, "LIBRARY").class("library-sidebar-header");

        // Reactive bitset of which module types are currently in the rack.
        // Rebuilds the row list whenever any slot's contents change.
        let in_rack_memo = param_memo(cx, |params| {
            let mut bits: u8 = 0;
            for s in 0..7 {
                let mt = slot_module_type(params, s);
                if mt != ModuleType::Empty {
                    bits |= 1u8 << module_type_to_usize(mt);
                }
            }
            bits
        });

        Binding::new(cx, in_rack_memo, move |cx| {
            let in_rack = in_rack_memo.get();
            for mt in ALL_REAL_MODULES {
                let theme = module_type_to_theme(mt);
                let bit = 1u8 << module_type_to_usize(mt);
                let present = in_rack & bit != 0;
                let tag = module_type_short_name(mt);

                HStack::new(cx, |cx| {
                    // Status dot — accent-colored if in rack, dim otherwise.
                    // on_press is attached to both child labels AND the
                    // parent row below: vizia's on_press only fires when
                    // cx.current == meta.target, and the deepest hovered
                    // view at click time is whichever label the cursor
                    // landed on — so without this the row only responds to
                    // clicks in the (tiny) unlabeled gap between/around the
                    // two labels.
                    Label::new(cx, if present { "\u{25CF}" } else { "\u{25CB}" })
                        .class("library-row-dot")
                        .color(if present {
                            theme.accent_color()
                        } else {
                            Color::rgb(90, 96, 108)
                        })
                        .on_press(move |cx| cx.emit(AppEvent::AddOrFocusModule(mt)));
                    Label::new(cx, tag)
                        .class("library-row-tag")
                        .color(if present {
                            theme.accent_color()
                        } else {
                            Color::rgb(140, 146, 158)
                        })
                        .on_press(move |cx| cx.emit(AppEvent::AddOrFocusModule(mt)));
                })
                .class("library-row")
                .toggle_class("library-row-in-rack", present)
                .on_press(move |cx| cx.emit(AppEvent::AddOrFocusModule(mt)))
                .cursor(CursorIcon::Hand)
                .height(Pixels(28.0))
                .width(Stretch(1.0))
                .gap(Pixels(4.0))
                .alignment(Alignment::Center);
            }
        });
    })
    .class("library-sidebar")
    .height(Stretch(1.0))
    .width(Pixels(72.0))
    .gap(Pixels(2.0));
}

// ============================================================================
// Preset Browser (issue #21)
// ============================================================================
//
// A *full* plugin preset — every ~152 automatable parameter, applied via
// `GuiContext::set_state()` — as opposed to the chain-preset selector above,
// which only rewrites the 7 `module_order_*` routing params. Two pieces:
//   - `build_preset_header_pill`: shows the loaded preset's name plus a
//     dot when the live params have diverged from it, and toggles the panel.
//   - `build_preset_browser_panel`: categorized factory list + a dynamic
//     user-preset list + a "save current as" row. Hidden by default.

/// Category display order for the factory library — must match every
/// category string used in `presets::factory_presets()`.
const FACTORY_PRESET_CATEGORIES: &[&str] =
    &["Drums", "Vocals", "Voice", "Mastering", "Instruments"];

/// True if `preset`'s stored values exactly match `current` (both keyed by
/// parameter id). Drives the header's diverged-from-preset dot.
fn preset_matches_current(preset: &Preset, current: &BTreeMap<String, ParamValue>) -> bool {
    preset.params.len() == current.len()
        && preset.params.iter().all(|(id, value)| {
            current
                .get(id)
                .is_some_and(|cur| presets::param_values_equal(value, cur))
        })
}

fn build_preset_header_pill(cx: &mut Context) {
    let loaded_preset_signal = cx.data::<Data>().loaded_preset;
    let params_gen_signal = cx.data::<Data>().params_gen;
    let params_for_diff = cx.data::<Data>().params.clone();

    let dirty_memo = Memo::<bool>::new(move |_| {
        params_gen_signal.get();
        match loaded_preset_signal.get() {
            Some(preset) => {
                let current = presets::extract_param_values(params_for_diff.as_ref());
                !preset_matches_current(&preset, &current)
            }
            None => false,
        }
    });
    let name_memo = loaded_preset_signal.map(|p| {
        p.as_ref()
            .map(|preset| preset.name.clone())
            .unwrap_or_else(|| "No Preset".to_string())
    });

    HStack::new(cx, |cx| {
        // on_press attached to both child labels: vizia's on_press only
        // fires on the deepest hovered view, so without this a click
        // landing on either label would be swallowed instead of reaching
        // the parent's handler.
        Label::new(cx, name_memo)
            .class("preset-name-label")
            .on_press(|cx| cx.emit(AppEvent::TogglePresetBrowser));
        Label::new(cx, "\u{25CF}")
            .class("preset-dirty-dot")
            .display(dirty_memo.map(|d| if *d { Display::Flex } else { Display::None }))
            .on_press(|cx| cx.emit(AppEvent::TogglePresetBrowser));
    })
    .class("preset-header-btn")
    .on_press(|cx| cx.emit(AppEvent::TogglePresetBrowser))
    .cursor(CursorIcon::Hand)
    .height(Pixels(28.0))
    .width(Auto)
    .gap(Pixels(4.0))
    .alignment(Alignment::Center);
}

/// One clickable row for a single preset — shared by the factory and user
/// sections below.
fn preset_row(cx: &mut Context, preset: Preset) {
    let preset = Arc::new(preset);
    let name = preset.name.clone();
    Label::new(cx, name)
        .class("preset-row")
        .on_press(move |cx| cx.emit(AppEvent::LoadPreset(preset.clone())))
        .cursor(CursorIcon::Hand)
        .height(Pixels(24.0))
        .width(Stretch(1.0));
}

fn build_preset_browser_panel(cx: &mut Context) {
    let open_signal = cx.data::<Data>().preset_browser_open;
    let factory_presets = cx.data::<Data>().factory_presets.clone();
    let user_presets_signal = cx.data::<Data>().user_presets;
    let save_name_signal = cx.data::<Data>().preset_save_name;

    ScrollView::new(cx, move |cx| {
        VStack::new(cx, |cx| {
            Label::new(cx, "PRESETS").class("preset-browser-header");

            // Save the current full param state as a new user preset.
            HStack::new(cx, |cx| {
                Textbox::new(cx, save_name_signal)
                    .on_edit(|cx, text| cx.emit(AppEvent::SetPresetSaveName(text)))
                    .width(Stretch(1.0));
                Label::new(cx, "SAVE")
                    .class("preset-save-btn")
                    .on_press(|cx| cx.emit(AppEvent::SaveUserPreset))
                    .cursor(CursorIcon::Hand);
            })
            .class("preset-save-row")
            .height(Pixels(28.0))
            .gap(Pixels(4.0));

            // Factory presets, grouped by category (single-click load).
            for category in FACTORY_PRESET_CATEGORIES {
                let rows: Vec<Preset> = factory_presets
                    .iter()
                    .filter(|p| p.category == *category)
                    .cloned()
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                Label::new(cx, *category).class("preset-category-label");
                for preset in rows {
                    preset_row(cx, preset);
                }
            }

            // User presets — dynamic, rebuilds on every save.
            Label::new(cx, "User").class("preset-category-label");
            Binding::new(cx, user_presets_signal, move |cx| {
                let user_presets = user_presets_signal.get();
                if user_presets.is_empty() {
                    Label::new(cx, "No saved presets yet").class("preset-empty-hint");
                } else {
                    for preset in user_presets {
                        preset_row(cx, preset);
                    }
                }
            });
        })
        .gap(Pixels(4.0))
        .width(Stretch(1.0));
    })
    .class("preset-browser-panel")
    .width(Pixels(220.0))
    .height(Stretch(1.0))
    .display(open_signal.map(|open| if *open { Display::Flex } else { Display::None }));
}

// Chain preset selector — horizontal row of compact buttons in the chassis
// header. Each button shows a 3-char tag and the full preset name; clicking
// emits AppEvent::LoadChain(idx) which rewrites module_order_*. Returns the
// outer Handle so the caller can attach layout modifiers (Stretch margins,
// etc.) at the call site.
fn build_chain_preset_selector(cx: &mut Context) -> Handle<'_, VStack> {
    VStack::new(cx, |cx| {
        Label::new(cx, "CHAIN PRESETS").class("signal-flow-label");
        HStack::new(cx, |cx| {
            for (i, preset) in CHAIN_PRESETS.iter().enumerate() {
                let preset_name = preset.name;
                VStack::new(cx, |cx| {
                    // on_press attached to both labels too — vizia's
                    // on_press only fires on the deepest hovered view, and
                    // these two labels fill the entire clickable area.
                    Label::new(cx, preset.tag)
                        .class("chain-preset-tag")
                        .on_press(move |cx| cx.emit(AppEvent::LoadChain(i)));
                    Label::new(cx, preset.name)
                        .class("chain-preset-name")
                        .on_press(move |cx| cx.emit(AppEvent::LoadChain(i)));
                })
                .class("chain-preset-btn")
                .on_press(move |cx| cx.emit(AppEvent::LoadChain(i)))
                .cursor(CursorIcon::Hand)
                .tooltip(move |cx| {
                    Tooltip::new(cx, move |cx| {
                        Label::new(cx, preset_name);
                    })
                })
                .width(Stretch(1.0))
                .min_width(Pixels(CHAIN_PRESET_BTN_MIN_PX))
                .max_width(Pixels(CHAIN_PRESET_BTN_MAX_PX))
                .height(Pixels(40.0))
                .top(Pixels(0.0))
                .bottom(Pixels(0.0));
            }
        })
        .gap(Pixels(CHAIN_PRESET_GAP_PX))
        .height(Pixels(40.0))
        .width(Stretch(1.0))
        .alignment(Alignment::Center)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));
    })
    .class("signal-flow-section")
    .height(Auto)
    .width(Stretch(1.0))
    .min_width(Pixels(chain_preset_selector_min_width()))
    .gap(Pixels(4.0))
}

const CHAIN_PRESET_BTN_MIN_PX: f32 = 36.0;
const CHAIN_PRESET_BTN_MAX_PX: f32 = 64.0;
const CHAIN_PRESET_GAP_PX: f32 = 4.0;

/// Narrowest the chain preset band can get before its buttons would overflow it:
/// every button at its minimum, the gaps, and `.signal-flow-section`'s 8 px side
/// padding plus its 1 px border.
fn chain_preset_selector_min_width() -> f32 {
    let count = CHAIN_PRESETS.len() as f32;
    count * CHAIN_PRESET_BTN_MIN_PX + (count - 1.0) * CHAIN_PRESET_GAP_PX + 2.0 * (8.0 + 1.0)
}

// Single toggle chip for the "Studio" / "Daylight" GUI theme (issue #24).
// Mirrors `create_zoom_controls`'s container chrome (reuses `.zoom-controls`
// / `.zoom-label`) but is its own button since it's a two-state toggle
// rather than a discrete set.
fn create_theme_toggle(cx: &mut Context) {
    VStack::new(cx, |cx| {
        Label::new(cx, "THEME").class("zoom-label");
        let daylight_signal = cx.data::<Data>().daylight_theme;
        HStack::new(cx, |cx| {
            // on_press attached to the label too — it fills the whole
            // clickable area, and vizia's on_press only fires on the
            // deepest hovered view.
            Label::new(
                cx,
                daylight_signal.map(|d| if *d { "DAYLIGHT" } else { "STUDIO" }),
            )
            .class("theme-toggle-label")
            .on_press(|cx| cx.emit(AppEvent::ToggleTheme));
        })
        .class("theme-toggle-btn")
        .on_press(|cx| cx.emit(AppEvent::ToggleTheme))
        .cursor(CursorIcon::Hand)
        .height(Pixels(24.0))
        .width(Auto)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));
    })
    .class("zoom-controls")
    .height(Auto)
    .width(Auto)
    .gap(Pixels(4.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

// Discrete zoom buttons (75/100/125/150/200%). Each button emits SetZoom on
// press; the active level is styled via a reactive `zoom-btn-active` class so
// users can see which step is current.
fn create_zoom_controls(cx: &mut Context) {
    VStack::new(cx, |cx| {
        Label::new(cx, "ZOOM").class("zoom-label");
        HStack::new(cx, |cx| {
            let zoom_level_signal = cx.data::<Data>().zoom_level;
            for &level in &[75_u8, 100, 125, 150, 200] {
                VStack::new(cx, |cx| {
                    // on_press attached to the label too — it fills the
                    // whole clickable area, and vizia's on_press only
                    // fires on the deepest hovered view.
                    Label::new(
                        cx,
                        match level {
                            75 => "75",
                            100 => "100",
                            125 => "125",
                            150 => "150",
                            _ => "200",
                        },
                    )
                    .class("zoom-btn-label")
                    .on_press(move |cx| cx.emit(AppEvent::SetZoom(level)));
                })
                .class("zoom-btn")
                .toggle_class(
                    "zoom-btn-active",
                    zoom_level_signal.map(move |z| *z == level),
                )
                .on_press(move |cx| cx.emit(AppEvent::SetZoom(level)))
                .cursor(CursorIcon::Hand)
                .width(Pixels(32.0))
                .height(Pixels(24.0))
                .top(Pixels(0.0))
                .bottom(Pixels(0.0));
            }
        })
        .gap(Pixels(2.0))
        .height(Pixels(24.0))
        .width(Auto)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));
    })
    .class("zoom-controls")
    .height(Auto)
    .width(Auto)
    .gap(Pixels(4.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

fn create_master_section(cx: &mut Context) {
    HStack::new(cx, |cx| {
        let params = cx.data::<Data>().params.clone();
        // Global BYPASS and AUTO GAIN stacked as compact toggles, so the pill stays
        // narrow enough for the header to fit the window.
        VStack::new(cx, |cx| {
            ParamButton::new(cx, &params.global.global_bypass)
                .with_label("BYPASS")
                .class("compact-toggle-button")
                .class("danger")
                .height(Pixels(22.0))
                .width(Stretch(1.0));
            ParamButton::new(cx, &params.global.global_auto_gain)
                .with_label("AUTO GAIN")
                .class("compact-toggle-button")
                .height(Pixels(22.0))
                .width(Stretch(1.0));
        })
        .height(Auto)
        .width(Pixels(88.0))
        .gap(Pixels(4.0))
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));
        build_view_switches(cx);
    })
    .class("master-controls")
    .width(Auto);
}

// ============================================================================
// Gain strips
// ============================================================================

/// Width of the fixed IN and OUT strips at the ends of the rack.
const GAIN_STRIP_WIDTH_PX: f32 = 104.0;
/// Width of the fader and of the level meter beside it.
const GAIN_FADER_WIDTH_PX: f32 = 50.0;
const STRIP_METER_WIDTH_PX: f32 = 40.0;

/// Shows a view only while the meters of module `code` are on.
fn meter_aid(cx: &mut Context, code: usize, builder: impl FnOnce(&mut Context)) {
    let aids = cx.data::<Data>().aids;
    VStack::new(cx, builder)
        .display(aids.map(move |switches| {
            if metering::meters_shown(*switches, code) {
                Display::Flex
            } else {
                Display::None
            }
        }))
        .height(Auto)
        .width(Stretch(1.0))
        .gap(Pixels(4.0))
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));
}

/// Hides a view while EARS ONLY is on.
fn unless_ears_only(aids: Signal<u32>) -> impl Res<Display> {
    aids.map(|switches| {
        if metering::ears_only(*switches) {
            Display::None
        } else {
            Display::Flex
        }
    })
}

/// EARS ONLY and the numbering of the IN and OUT meters.
fn build_view_switches(cx: &mut Context) {
    let aids = cx.data::<Data>().aids;
    let meter_scale = cx.data::<Data>().meter_scale;
    VStack::new(cx, |cx| {
        Button::new(cx, |cx| Label::new(cx, "EARS ONLY"))
            .on_press(|cx| cx.emit(AppEvent::ToggleEarsOnly))
            .class("view-switch")
            .toggle_class(
                "view-switch-on",
                aids.map(|switches| metering::ears_only(*switches)),
            );
        Button::new(cx, |cx| {
            Label::new(
                cx,
                meter_scale.map(|code| MeterScale::from_code(*code).label()),
            )
        })
        .on_press(|cx| cx.emit(AppEvent::CycleMeterScale))
        .class("view-switch")
        .display(unless_ears_only(aids));
    })
    .height(Auto)
    .width(Pixels(80.0))
    .gap(Pixels(4.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

/// A fixed column at one end of the rack holding that end's gain trim. It sits outside the rack's
/// scroll view, so both trims stay in reach however far the rack is scrolled.
fn build_gain_strip<F>(cx: &mut Context, title: &'static str, output: bool, param_map: F)
where
    F: 'static + Clone + Copy + Send + Sync + Fn(&Arc<BusChannelStripParams>) -> &FloatParam,
{
    VStack::new(cx, move |cx| {
        let params = cx.data::<Data>().params.clone();
        let meters = cx.data::<Data>().meters.clone();
        let aids = cx.data::<Data>().aids;
        Label::new(cx, title).class("gain-strip-title");
        HStack::new(cx, move |cx| {
            VStack::new(cx, |cx| {
                components::create_fader(
                    cx,
                    "GAIN",
                    crate::tooltips::NO_TOOLTIP,
                    crate::fader::FaderShape::Tall,
                    crate::fader::FaderCap::Red,
                    &params,
                    param_map,
                );
            })
            .width(Pixels(GAIN_FADER_WIDTH_PX))
            .height(Auto);
            StripMeter::new(cx, meters, output, params.meter_scale.clone())
                .width(Pixels(STRIP_METER_WIDTH_PX))
                .height(Pixels(240.0))
                .display(unless_ears_only(aids));
        })
        .width(Stretch(1.0))
        .height(Auto)
        .alignment(Alignment::TopCenter)
        .gap(Pixels(4.0));
    })
    .class("gain-strip")
    .width(Pixels(GAIN_STRIP_WIDTH_PX))
    .height(Stretch(1.0));
}

// ============================================================================
// Dynamic Module Slot
// ============================================================================

/// Creates one 500-series slot that reactively renders whatever module is
/// currently assigned to `module_order_{slot_idx+1}`. Three layers of
/// `Binding` track independent inputs that affect what gets rendered:
///   1. `Data::focused_slot` — focus mode collapses every non-focused slot
///   2. `Data::params` (module type) — rebuild when a swap or library pick
///      changes which module lives here
///   3. `Data::params` (hide flag for that module) — collapse when hidden
///
/// The drag-source highlight is toggled separately via `toggle_class`
/// which reacts to `Data::drag_source` without a full rebuild.
fn create_dynamic_module_slot(cx: &mut Context, slot_idx: usize) {
    let focused_slot_signal = cx.data::<Data>().focused_slot;
    Binding::new(cx, focused_slot_signal, move |cx| {
        let focus = focused_slot_signal.get();
        let this_focused = focus == Some(slot_idx);
        let any_focused = focus.is_some();

        // usize is used as the Binding target because vizia requires
        // `T: Clone + PartialEq`, which our ModuleType enum itself also
        // satisfies, but staying consistent with the original encoding
        // avoids touching call sites below.
        let module_type_memo = param_memo(cx, move |params| {
            module_type_to_usize(slot_module_type(params, slot_idx))
        });

        Binding::new(cx, module_type_memo, move |cx| {
            let mt = usize_to_module_type(module_type_memo.get());
            let theme = module_type_to_theme(mt);

            // Inner binding watches the hide flag for this module type.
            // Render rule:
            //   • this_focused                       → full (focus wins)
            //   • any other slot is focused          → collapsed
            //   • nothing focused, hide flag set     → collapsed
            //   • nothing focused, not hidden        → full
            // Empty slots are ALWAYS rendered as a slim placeholder tab
            // regardless of focus or hide flags. There is no body to
            // expand — adding a module is now done via the global
            // library sidebar (which auto-targets the focused empty
            // slot when one exists, falling back to first-empty).
            if mt == ModuleType::Empty {
                build_empty_slot(cx, slot_idx);
                return;
            }

            let hide_memo = param_memo(cx, move |params| is_module_hidden(params, mt));
            Binding::new(cx, hide_memo, move |cx| {
                let hidden = hide_memo.get();
                let render_full = if this_focused {
                    true
                } else if any_focused {
                    false
                } else {
                    !hidden
                };
                if render_full {
                    build_full_slot(cx, slot_idx, mt, theme);
                } else {
                    build_collapsed_slot(cx, slot_idx, mt, theme);
                }
            });
        });
    });
}

/// Full expanded slot — module header, bypass LED, parameter controls.
/// The slot body itself is the drag source AND drop target (per VMR
/// convention — no separate `≡` handle). Vizia's `on_drag` fires when
/// the cursor leaves this view with LMB held; `on_drop` fires on a sibling
/// when MouseUp lands there with active `drop_data`.
fn build_full_slot(cx: &mut Context, slot_idx: usize, mt: ModuleType, theme: ModuleTheme) {
    let drag_source_signal = cx.data::<Data>().drag_source;
    let drop_target_signal = cx.data::<Data>().drop_target;
    let zoom_level_signal = cx.data::<Data>().zoom_level;
    let mut model_look = |model_index: usize| {
        param_memo(cx, move |params| {
            mt == ModuleType::ButterComp2 && compressor_model_is(params, model_index)
        })
    };
    let fet_look = model_look(MODEL_FET);
    let optical_look = model_look(MODEL_OPTICAL);
    let vca_look = model_look(MODEL_VCA);
    VStack::new(cx, |cx| {
        build_card_header(cx, slot_idx, mt, theme);

        HStack::new(cx, |cx| {
            VStack::new(cx, |cx| build_bypass_button_for_type(cx, mt))
                .width(Stretch(1.0))
                .height(Auto);
            // Dynamic EQ has neither: its meters and spectrum are on its back view.
            if !matches!(mt, ModuleType::Empty | ModuleType::DynamicEQ) {
                build_meters_button(cx, crate::module_type_index(mt));
            }
        })
        .height(Auto)
        .width(Stretch(1.0))
        .gap(Pixels(4.0));
        if mt != ModuleType::Empty {
            trim::build_trims(cx, crate::module_type_index(mt), theme.accent_color());
        }
        build_controls_for_type(cx, mt, slot_idx);
    })
    .alignment(Alignment::TopLeft)
    .gap(Pixels(4.0))
    .class("module-slot")
    .class(theme.class_name())
    // ButterComp2 swaps its faceplate with the selected model (1176 FET: black crinkle).
    .toggle_class("bc2-fet", fet_look)
    .toggle_class("bc2-optical", optical_look)
    .toggle_class("bc2-vca", vca_look)
    // Eligible-target class: lit on every slot OTHER than the drag source
    // while a drag is in flight. CSS pairs this with `:hover` to show the
    // active drop-target outline only on the slot the cursor is over.
    .toggle_class(
        "slot-eligible-target",
        drag_source_signal.map(move |ds| ds.is_some() && *ds != Some(slot_idx)),
    )
    // Source class: visual feedback that THIS slot is being dragged.
    .toggle_class(
        "slot-drag-source",
        drag_source_signal.map(move |ds| *ds == Some(slot_idx)),
    )
    // Live drop-position indicator: which third of THIS slot is the cursor
    // currently over? Drives the directional bar (left edge / full ring /
    // right edge) so the user previews swap-vs-insert before releasing.
    .toggle_class(
        "drop-pos-before",
        drop_target_signal.map(move |dt| *dt == Some((slot_idx, DropPos::Before))),
    )
    .toggle_class(
        "drop-pos-onto",
        drop_target_signal.map(move |dt| *dt == Some((slot_idx, DropPos::Onto))),
    )
    .toggle_class(
        "drop-pos-after",
        drop_target_signal.map(move |dt| *dt == Some((slot_idx, DropPos::After))),
    )
    // Drag-source: vizia auto-marks Abilities::DRAGGABLE; the closure
    // fires the moment the cursor leaves this view with LMB held.
    .on_drag(move |ex| {
        ex.set_drop_data(ex.current());
        ex.emit(AppEvent::DragStarted(slot_idx));
        ex.emit(WindowEvent::SetCursor(CursorIcon::Grabbing));
    })
    .on_mouse_up(end_drag_on_release)
    // Per-slot live cursor track. Fires while the cursor is inside this
    // slot's bounds, including during a drag. We compute DropPos from
    // window-x relative to slot bounds and emit DragHover; the model
    // gates on `drag_source.is_some()` so events outside a drag are no-ops.
    .on_mouse_move(move |ex, x, _y| {
        let bounds = ex.bounds();
        let pos = hit_test_drop_pos(x, bounds);
        ex.emit(AppEvent::DragHover {
            target: slot_idx,
            position: pos,
        });
    })
    // Drop target: hit-test cursor X within this slot's bounds at release
    // time → DropPos. Position decides swap vs insert-before vs insert-after.
    .on_drop(move |ex, _data| {
        let bounds = ex.bounds();
        let pos = hit_test_drop_pos(ex.mouse().cursor_x, bounds);
        ex.emit(AppEvent::DropOnSlot {
            target: slot_idx,
            position: pos,
        });
        ex.emit(WindowEvent::SetCursor(CursorIcon::Default));
    })
    .border_color(theme.accent_color())
    .width(zoom_level_signal.map(|z| {
        Pixels(BASE_SLOT_WIDTH_PX * crate::window_sizing::scale_factor_for_zoom(*z) as f32)
    }))
    .height(Stretch(1.0))
    .min_height(Auto)
    .border_width(Pixels(3.0))
    .background_color(Color::rgb(42, 42, 42))
    .padding(Pixels(12.0));
}

/// The card's remove, hide and status controls, and under them the module's name plate.
fn build_card_header(cx: &mut Context, slot_idx: usize, mt: ModuleType, theme: ModuleTheme) {
    HStack::new(cx, |cx| {
        Element::new(cx).width(Stretch(1.0)).height(Pixels(1.0));
        if mt != ModuleType::Empty {
            build_eject_button(cx, slot_idx);
        }
        build_hide_button_for_type(cx, mt);
        build_led_indicator_for_type(cx, mt);
    })
    .height(Auto)
    .width(Stretch(1.0))
    .gap(Pixels(6.0));

    if mt == ModuleType::Empty {
        // Nothing to open, so a plain heading.
        VStack::new(cx, |cx| {
            Label::new(cx, module_type_name(mt)).class("module-name");
            Label::new(cx, module_type_subtitle(mt)).class("module-type");
        })
        .class("module-header")
        .height(Auto)
        .width(Stretch(1.0));
    } else {
        build_name_plate(cx, slot_idx, mt, theme.accent_color());
    }
}

/// Name badge height, and the room its screws take at each end, css px at 100% zoom.
const BADGE_HEIGHT_PX: f32 = 48.0;
const BADGE_INSET_PX: f32 = 28.0;
/// The arrow is an icon drawn from a glyph, so it sits above the text type scale.
const BADGE_ARROW_PX: f32 = 34.0;

/// A screwed-on badge carrying the module's name. A click opens its detailed view; a drag from
/// it moves the module.
fn build_name_plate(cx: &mut Context, slot_idx: usize, mt: ModuleType, accent: Color) {
    let focused_slot = cx.data::<Data>().focused_slot;
    let zoom_level = cx.data::<Data>().zoom_level;
    // The badge art keeps its shape only if it grows with the card width.
    let zoomed = move |px: f32| {
        zoom_level.map(move |z| Pixels(px * crate::window_sizing::scale_factor_for_zoom(*z) as f32))
    };
    // Colours are set here so that no module theme's name colour can override them.
    let plate = HStack::new(cx, |cx| {
        // Nothing inside is hoverable, so a press lands on the badge itself.
        VStack::new(cx, |cx| {
            Label::new(cx, module_type_name(mt))
                .class("module-name")
                .color(accent)
                .hoverable(false);
            Label::new(cx, module_type_subtitle(mt))
                .class("module-type")
                .color(Color::rgb(196, 200, 208))
                .hoverable(false);
        })
        .height(Auto)
        .width(Stretch(1.0))
        .hoverable(false);
        Label::new(cx, "›")
            .class("name-plate-open")
            .color(accent)
            .font_size(BADGE_ARROW_PX)
            // The glyph sits low in its line box.
            .padding_bottom(Pixels(6.0))
            .hoverable(false);
    })
    .class("name-plate")
    .toggle_class(
        "name-plate-focused",
        focused_slot.map(move |fs| *fs == Some(slot_idx)),
    )
    .height(zoomed(BADGE_HEIGHT_PX))
    .width(Stretch(1.0))
    .padding_left(zoomed(BADGE_INSET_PX))
    .padding_right(zoomed(BADGE_INSET_PX))
    .alignment(Alignment::Left)
    .on_press(move |cx| {
        if clicked_in_place(cx) {
            cx.emit(AppEvent::OpenModule(mt));
        }
    })
    .on_drag(move |ex| {
        ex.set_drop_data(ex.current());
        ex.emit(AppEvent::DragStarted(slot_idx));
        ex.emit(WindowEvent::SetCursor(CursorIcon::Grabbing));
    })
    .on_mouse_up(end_drag_on_release)
    .cursor(CursorIcon::Hand);
    components::attach_tooltip(plate, "module_open");
}

/// Release handler of every draggable view. A drag captures the mouse, so the release reaches the
/// dragged view and nothing above it.
fn end_drag_on_release(cx: &mut EventContext, button: MouseButton) {
    if button == MouseButton::Left {
        cx.emit(AppEvent::DragReleased);
    }
}

/// How far the pointer may travel with the button held before a press is a drag, css px at 100%.
const DRAG_DISTANCE_PX: f32 = 6.0;

/// The drag distance for a window scale, in the physical pixels vizia measures in.
fn drag_distance(scale: f32) -> u32 {
    (DRAG_DISTANCE_PX * scale).round().max(1.0) as u32
}

/// Whether the pointer stayed inside the drag distance since the press, so this is a click and
/// not a drag. Vizia starts a drag at exactly that distance, so the two never both happen.
fn clicked_in_place(cx: &EventContext) -> bool {
    let mouse = cx.mouse();
    let (x, y) = mouse.left.pos_down;
    let (dx, dy) = (mouse.cursor_x - x, mouse.cursor_y - y);
    dx * dx + dy * dy < (drag_distance(cx.scale_factor()) as f32).powi(2)
}

/// Shows or hides this module's meters and curves.
fn build_meters_button(cx: &mut Context, code: usize) {
    let aids = cx.data::<Data>().aids;
    Button::new(cx, |cx| Label::new(cx, "METERS"))
        .on_press(move |cx| cx.emit(AppEvent::ToggleMeters(code)))
        .class("card-btn")
        .toggle_class(
            "view-switch-on",
            aids.map(move |switches| metering::meters_shown(*switches, code)),
        )
        .display(unless_ears_only(aids));
}

/// Narrow collapsed tab — shows the 3-char module tag plus an expand button
/// that toggles the hide flag back to false. Width is fixed regardless of
/// zoom so several collapsed tabs stack neatly next to full slots.
fn build_collapsed_slot(cx: &mut Context, slot_idx: usize, mt: ModuleType, theme: ModuleTheme) {
    let drag_source_signal = cx.data::<Data>().drag_source;
    let drop_target_signal = cx.data::<Data>().drop_target;
    VStack::new(cx, |cx| {
        Label::new(cx, module_type_short_name(mt))
            .class("collapsed-name")
            .color(theme.accent_color());
        build_expand_button_for_type(cx, mt);
    })
    .alignment(Alignment::Center)
    .gap(Pixels(6.0))
    .class("module-slot")
    .class("slot-collapsed")
    .class(theme.class_name())
    .toggle_class(
        "slot-eligible-target",
        drag_source_signal.map(move |ds| ds.is_some() && *ds != Some(slot_idx)),
    )
    .toggle_class(
        "slot-drag-source",
        drag_source_signal.map(move |ds| *ds == Some(slot_idx)),
    )
    .toggle_class(
        "drop-pos-before",
        drop_target_signal.map(move |dt| *dt == Some((slot_idx, DropPos::Before))),
    )
    .toggle_class(
        "drop-pos-onto",
        drop_target_signal.map(move |dt| *dt == Some((slot_idx, DropPos::Onto))),
    )
    .toggle_class(
        "drop-pos-after",
        drop_target_signal.map(move |dt| *dt == Some((slot_idx, DropPos::After))),
    )
    .on_drag(move |ex| {
        ex.set_drop_data(ex.current());
        ex.emit(AppEvent::DragStarted(slot_idx));
        ex.emit(WindowEvent::SetCursor(CursorIcon::Grabbing));
    })
    .on_mouse_up(end_drag_on_release)
    .on_mouse_move(move |ex, x, _y| {
        let bounds = ex.bounds();
        let pos = hit_test_drop_pos(x, bounds);
        ex.emit(AppEvent::DragHover {
            target: slot_idx,
            position: pos,
        });
    })
    .on_drop(move |ex, _data| {
        let bounds = ex.bounds();
        let pos = hit_test_drop_pos(ex.mouse().cursor_x, bounds);
        ex.emit(AppEvent::DropOnSlot {
            target: slot_idx,
            position: pos,
        });
        ex.emit(WindowEvent::SetCursor(CursorIcon::Default));
    })
    .border_color(theme.accent_color())
    .width(Pixels(56.0))
    .height(Stretch(1.0))
    .min_height(Auto)
    .border_width(Pixels(3.0))
    .background_color(Color::rgb(42, 42, 42))
    .padding(Pixels(6.0));
}

/// Base slot width at 100% zoom, in logical pixels. All other zoom levels are
/// derived as `BASE_SLOT_WIDTH_PX * zoom_level / 100` via a reactive lens.
pub const BASE_SLOT_WIDTH_PX: f32 = 280.0;

// ============================================================================
// Bypass Buttons — dispatched by module type
// ============================================================================

fn build_led_indicator_for_type(cx: &mut Context, mt: ModuleType) {
    match mt {
        ModuleType::Api5500EQ => {
            let params = cx.data::<Data>().params.clone();
            components::attach_tooltip(
                components::wheel_free_button(cx, &params.api5500.eq_bypass)
                    .with_label("")
                    .class("module-led-indicator"),
                "eq_bypass",
            );
        }
        ModuleType::ButterComp2 => {
            let params = cx.data::<Data>().params.clone();
            components::attach_tooltip(
                components::wheel_free_button(cx, &params.buttercomp2.comp_bypass)
                    .with_label("")
                    .class("module-led-indicator"),
                "comp_bypass",
            );
        }
        ModuleType::PultecEQ => {
            let params = cx.data::<Data>().params.clone();
            components::attach_tooltip(
                components::wheel_free_button(cx, &params.pultec.pultec_bypass)
                    .with_label("")
                    .class("module-led-indicator"),
                "pultec_bypass",
            );
        }
        ModuleType::DynamicEQ => {
            #[cfg(feature = "dynamic_eq")]
            {
                let params = cx.data::<Data>().params.clone();
                components::attach_tooltip(
                    components::wheel_free_button(cx, &params.dynamic_eq.dyneq_bypass)
                        .with_label("")
                        .class("module-led-indicator"),
                    "dyneq_bypass",
                );
            }
        }
        ModuleType::Transformer => {
            let params = cx.data::<Data>().params.clone();
            components::attach_tooltip(
                components::wheel_free_button(cx, &params.transformer.transformer_bypass)
                    .with_label("")
                    .class("module-led-indicator"),
                "transformer_bypass",
            );
        }
        ModuleType::Punch => {
            #[cfg(feature = "punch")]
            {
                let params = cx.data::<Data>().params.clone();
                components::attach_tooltip(
                    components::wheel_free_button(cx, &params.punch.punch_bypass)
                        .with_label("")
                        .class("module-led-indicator"),
                    "punch_bypass",
                );
            }
        }
        ModuleType::Haas => {
            #[cfg(feature = "haas")]
            {
                let params = cx.data::<Data>().params.clone();
                components::attach_tooltip(
                    components::wheel_free_button(cx, &params.haas.haas_bypass)
                        .with_label("")
                        .class("module-led-indicator"),
                    "haas_bypass",
                );
            }
        }
        // No LED for empty slots — there is nothing to indicate.
        ModuleType::Empty => {}
    }
}

fn build_bypass_button_for_type(cx: &mut Context, mt: ModuleType) {
    let params = cx.data::<Data>().params.clone();
    match mt {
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
        ModuleType::DynamicEQ => {
            #[cfg(feature = "dynamic_eq")]
            components::create_active_led_button(cx, "dyneq_bypass", &params, |p| {
                &p.dynamic_eq.dyneq_bypass
            });
        }
        ModuleType::Transformer => {
            components::create_active_led_button(cx, "transformer_bypass", &params, |p| {
                &p.transformer.transformer_bypass
            });
        }
        ModuleType::Punch => {
            #[cfg(feature = "punch")]
            components::create_active_led_button(cx, "punch_bypass", &params, |p| {
                &p.punch.punch_bypass
            });
        }
        ModuleType::Haas => {
            #[cfg(feature = "haas")]
            components::create_active_led_button(cx, "haas_bypass", &params, |p| {
                &p.haas.haas_bypass
            });
        }
        // No bypass for empty slots — pass-through is unconditional.
        ModuleType::Empty => {}
    }
}

// ============================================================================
// Parameter Controls — dispatched by module type
// ============================================================================

fn build_controls_for_type(cx: &mut Context, mt: ModuleType, slot_idx: usize) {
    let _ = slot_idx;
    match mt {
        ModuleType::Api5500EQ => build_api5500_controls(cx),
        ModuleType::ButterComp2 => build_buttercomp2_controls(cx),
        ModuleType::PultecEQ => build_pultec_controls(cx),
        ModuleType::DynamicEQ => build_dynamic_eq_controls(cx),
        ModuleType::Transformer => build_transformer_controls(cx),
        ModuleType::Punch => build_punch_controls(cx),
        ModuleType::Haas => build_haas_controls(cx),
        // Empty slots short-circuit before reaching this dispatcher
        // (see create_dynamic_module_slot — Empty renders build_empty_slot
        // directly). This arm is unreachable in practice.
        ModuleType::Empty => {}
    }
}

// ============================================================================
// Empty slot placeholder — slim dashed tab, sole add path is the sidebar
// ============================================================================

/// Renders an empty rack slot as a narrow dashed-outline tab the same width
/// as a collapsed module tab. Adding a module is done via the global library
/// sidebar. Empty slots are valid drop targets — dropping a real module here
/// is the same as inserting between the surrounding slots.
fn build_empty_slot(cx: &mut Context, slot_idx: usize) {
    let theme = ModuleTheme::Empty;
    let drag_source_signal = cx.data::<Data>().drag_source;
    let drop_target_signal = cx.data::<Data>().drop_target;
    VStack::new(cx, |cx| {
        Label::new(cx, "+").class("empty-slot-glyph");
        Label::new(cx, format!("SLOT {}", slot_idx + 1)).class("empty-slot-label");
    })
    .alignment(Alignment::Center)
    .gap(Pixels(2.0))
    .class("module-slot")
    .class("slot-collapsed")
    .class("slot-empty")
    .class(theme.class_name())
    .toggle_class(
        "slot-eligible-target",
        drag_source_signal.map(move |ds| ds.is_some() && *ds != Some(slot_idx)),
    )
    .toggle_class(
        "drop-pos-before",
        drop_target_signal.map(move |dt| *dt == Some((slot_idx, DropPos::Before))),
    )
    .toggle_class(
        "drop-pos-onto",
        drop_target_signal.map(move |dt| *dt == Some((slot_idx, DropPos::Onto))),
    )
    .toggle_class(
        "drop-pos-after",
        drop_target_signal.map(move |dt| *dt == Some((slot_idx, DropPos::After))),
    )
    .on_mouse_move(move |ex, x, _y| {
        let bounds = ex.bounds();
        let pos = hit_test_drop_pos(x, bounds);
        ex.emit(AppEvent::DragHover {
            target: slot_idx,
            position: pos,
        });
    })
    .on_drop(move |ex, _data| {
        let bounds = ex.bounds();
        let pos = hit_test_drop_pos(ex.mouse().cursor_x, bounds);
        ex.emit(AppEvent::DropOnSlot {
            target: slot_idx,
            position: pos,
        });
        ex.emit(WindowEvent::SetCursor(CursorIcon::Default));
    })
    .border_color(theme.accent_color())
    .width(Pixels(56.0))
    .height(Stretch(1.0))
    .min_height(Auto)
    .border_width(Pixels(2.0))
    .background_color(Color::rgb(36, 36, 38))
    .padding(Pixels(6.0));
}

fn build_api5500_controls(cx: &mut Context) {
    use crate::knob::KnobKind;
    VStack::new(cx, |cx| {
        // ── Inline spectrum strip (issue #22) ────────────────────────────────
        meter_aid(cx, crate::module_type_index(ModuleType::Api5500EQ), |cx| {
            Api5500ResponseStrip::new(cx, cx.data::<Data>().params.clone())
                .height(Pixels(32.0))
                .width(Stretch(1.0));
        });

        // ── Shelf bands: LF and HF side-by-side, FREQ + GAIN knobs each ──────
        HStack::new(cx, |cx| {
            VStack::new(cx, |cx| {
                Label::new(cx, "LF SHELF")
                    .class("section-label")
                    .height(Pixels(16.0))
                    .width(Stretch(1.0));
                HStack::new(cx, |cx| {
                    let params = cx.data::<Data>().params.clone();
                    components::create_knob(cx, "FREQ", "lf_freq", KnobKind::Freq, &params, |p| {
                        &p.api5500.lf_freq
                    });
                    components::create_knob(cx, "GAIN", "lf_gain", KnobKind::Gain, &params, |p| {
                        &p.api5500.lf_gain
                    });
                })
                .gap(Pixels(2.0))
                .height(Auto)
                .width(Stretch(1.0));
            })
            .gap(Pixels(4.0))
            .height(Auto)
            .width(Stretch(1.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0));

            VStack::new(cx, |cx| {
                Label::new(cx, "HF SHELF")
                    .class("section-label")
                    .height(Pixels(16.0))
                    .width(Stretch(1.0));
                HStack::new(cx, |cx| {
                    let params = cx.data::<Data>().params.clone();
                    components::create_knob(cx, "FREQ", "hf_freq", KnobKind::Freq, &params, |p| {
                        &p.api5500.hf_freq
                    });
                    components::create_knob(cx, "GAIN", "hf_gain", KnobKind::Gain, &params, |p| {
                        &p.api5500.hf_gain
                    });
                })
                .gap(Pixels(2.0))
                .height(Auto)
                .width(Stretch(1.0));
            })
            .gap(Pixels(4.0))
            .height(Auto)
            .width(Stretch(1.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0));
        })
        .gap(Pixels(8.0))
        .height(Auto)
        .width(Stretch(1.0))
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));

        // ── Parametric bands: LMF → MF → HMF (low to high), FREQ/GAIN/Q ──────
        api5500_parametric_band(
            cx,
            "LMF",
            ["lmf_freq", "lmf_gain", "lmf_q"],
            |p| &p.api5500.lmf_freq,
            |p| &p.api5500.lmf_gain,
            |p| &p.api5500.lmf_q,
        );
        api5500_parametric_band(
            cx,
            "MF",
            ["mf_freq", "mf_gain", "mf_q"],
            |p| &p.api5500.mf_freq,
            |p| &p.api5500.mf_gain,
            |p| &p.api5500.mf_q,
        );
        api5500_parametric_band(
            cx,
            "HMF",
            ["hmf_freq", "hmf_gain", "hmf_q"],
            |p| &p.api5500.hmf_freq,
            |p| &p.api5500.hmf_gain,
            |p| &p.api5500.hmf_q,
        );
    })
    .gap(Pixels(10.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

/// One parametric band of the 550: a heading and three knobs (frequency, gain, Q).
fn api5500_parametric_band(
    cx: &mut Context,
    title: &'static str,
    tooltip_ids: [&'static str; 3],
    freq: fn(&Arc<BusChannelStripParams>) -> &FloatParam,
    gain: fn(&Arc<BusChannelStripParams>) -> &FloatParam,
    q: fn(&Arc<BusChannelStripParams>) -> &FloatParam,
) {
    use crate::knob::KnobKind;
    VStack::new(cx, |cx| {
        Label::new(cx, title)
            .class("section-label")
            .height(Pixels(16.0))
            .width(Stretch(1.0));
        HStack::new(cx, |cx| {
            let params = cx.data::<Data>().params.clone();
            components::create_knob(cx, "FREQ", tooltip_ids[0], KnobKind::Freq, &params, freq);
            components::create_knob(cx, "GAIN", tooltip_ids[1], KnobKind::Gain, &params, gain);
            components::create_knob(cx, "Q", tooltip_ids[2], KnobKind::Q, &params, q);
        })
        .gap(Pixels(2.0))
        .height(Auto)
        .width(Stretch(1.0));
    })
    .gap(Pixels(4.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

fn build_buttercomp2_controls(cx: &mut Context) {
    VStack::new(cx, |cx| {
        // Model selector — always visible above the reactive control surface.
        #[cfg(feature = "buttercomp2")]
        components::create_param_slider(
            cx,
            "MODEL",
            "comp_model",
            &cx.data::<Data>().params.clone(),
            |p| &p.buttercomp2.comp_model,
        );

        // Reactive control surface — rebuilds when model enum changes.
        // Map the EnumParam value to usize so Binding gets a `Clone + PartialEq` target.
        #[cfg(feature = "buttercomp2")]
        {
            let model_memo =
                param_memo(cx, |params| params.buttercomp2.comp_model.value() as usize);
            Binding::new(cx, model_memo, move |cx| {
                let model_idx = model_memo.get();
                match model_idx {
                    1 => build_optical_controls(cx), // ButterComp2Model::Optical as usize == 1
                    2 => build_vca_controls(cx),     // ButterComp2Model::Vca    as usize == 2
                    3 => build_fet_controls(cx),     // ButterComp2Model::Fet    as usize == 3
                    _ => build_classic_controls(cx), // 0 = Classic; also safe fallback
                }
            });
        }

        // Fallback when buttercomp2 feature is disabled — render classic controls directly.
        #[cfg(not(feature = "buttercomp2"))]
        build_classic_controls(cx);
    })
    .gap(Pixels(6.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

/// Classic ButterComp2 control surface — Compress, Output, SC HP, Dry/Wet.
fn build_classic_controls(cx: &mut Context) {
    VStack::new(cx, |cx| {
        components::module_row(cx, |cx| {
            components::create_big_knob(
                cx,
                "COMPRESS",
                "comp_compress",
                crate::knob::KnobKind::Gain,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_compress,
            );
            components::create_big_knob(
                cx,
                "OUTPUT",
                "comp_output",
                crate::knob::KnobKind::Gain,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_output,
            );
        });
        components::module_row(cx, |cx| {
            components::create_knob(
                cx,
                "SC HP",
                "comp_sc_hp",
                crate::knob::KnobKind::Gain,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_sc_hp_freq,
            );
            components::create_knob(
                cx,
                "DRY/WET",
                "comp_dry_wet",
                crate::knob::KnobKind::Gain,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_dry_wet,
            );
        });
    })
    .gap(Pixels(6.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

/// VCA model control surface — Threshold, Ratio, Attack, Release, Mix.
fn build_vca_controls(cx: &mut Context) {
    VStack::new(cx, |cx| {
        components::module_row(cx, |cx| {
            components::create_big_knob(
                cx,
                "THRESH",
                "comp_vca_thresh",
                crate::knob::KnobKind::Hex,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.vca_thresh,
            );
            components::create_big_knob(
                cx,
                "RATIO",
                "comp_vca_ratio",
                crate::knob::KnobKind::Hex,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.vca_ratio,
            );
        });
        components::module_row(cx, |cx| {
            components::create_knob(
                cx,
                "ATTACK",
                "comp_vca_atk",
                crate::knob::KnobKind::Hex,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.vca_atk,
            );
            components::create_knob(
                cx,
                "RELEASE",
                "comp_vca_rel",
                crate::knob::KnobKind::Hex,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.vca_rel,
            );
        });
        components::module_row(cx, |cx| {
            components::create_knob(
                cx,
                "SC HP",
                "comp_sc_hp",
                crate::knob::KnobKind::Hex,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_sc_hp_freq,
            );
            components::create_knob(
                cx,
                "MIX",
                "comp_dry_wet",
                crate::knob::KnobKind::Hex,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_dry_wet,
            );
        });
    })
    .gap(Pixels(6.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

/// Optical model control surface — Threshold, Character, Speed, SC HP, Mix.
fn build_optical_controls(cx: &mut Context) {
    VStack::new(cx, |cx| {
        components::module_row(cx, |cx| {
            components::create_big_knob(
                cx,
                "THRESH",
                "comp_opt_thresh",
                crate::knob::KnobKind::Davies,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.opt_thresh,
            );
            components::create_big_knob(
                cx,
                "SPEED",
                "comp_opt_speed",
                crate::knob::KnobKind::Davies,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.opt_speed,
            );
        });
        components::module_row(cx, |cx| {
            components::create_knob(
                cx,
                "CHAR %",
                "comp_opt_char",
                crate::knob::KnobKind::Bakelite,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.opt_char,
            );
            components::create_knob(
                cx,
                "SC HP",
                "comp_sc_hp",
                crate::knob::KnobKind::Bakelite,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_sc_hp_freq,
            );
            components::create_knob(
                cx,
                "MIX",
                "comp_dry_wet",
                crate::knob::KnobKind::Bakelite,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_dry_wet,
            );
        });
    })
    .gap(Pixels(6.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

/// 1176-style FET compressor control surface — Input, Output, Attack, Release, Ratio, Auto-Release, Mix.
#[cfg(feature = "buttercomp2")]
/// `ButterComp2Model` discriminants, matching the `comp_model` switch in `build_controls_for_type`.
const MODEL_OPTICAL: usize = 1;
const MODEL_VCA: usize = 2;
const MODEL_FET: usize = 3;

/// True when the ButterComp2 slot is set to the model with discriminant `model_index`
/// (drives the per-model faceplate swap).
#[cfg(feature = "buttercomp2")]
fn compressor_model_is(params: &Arc<BusChannelStripParams>, model_index: usize) -> bool {
    params.buttercomp2.comp_model.value() as usize == model_index
}

#[cfg(not(feature = "buttercomp2"))]
fn compressor_model_is(_params: &Arc<BusChannelStripParams>, _model_index: usize) -> bool {
    false
}

fn build_fet_controls(cx: &mut Context) {
    use crate::knob::KnobKind::Fluted;
    VStack::new(cx, |cx| {
        // Layout follows the 1176 front panel: input and output on top, then attack and
        // release, then the ratio buttons.
        components::module_row(cx, |cx| {
            components::create_big_knob(
                cx,
                "INPUT",
                "comp_fet_input",
                Fluted,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.fet_input_db,
            );
            components::create_big_knob(
                cx,
                "OUTPUT",
                "comp_fet_output",
                Fluted,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.fet_output_db,
            );
        });
        components::module_row(cx, |cx| {
            components::create_knob(
                cx,
                "ATTACK",
                "comp_fet_atk",
                Fluted,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.fet_attack_ms,
            );
            components::create_knob(
                cx,
                "RELEASE",
                "comp_fet_rel",
                Fluted,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.fet_release_ms,
            );
        });
        components::create_choice_buttons(
            cx,
            "RATIO",
            "comp_fet_ratio",
            &["4", "8", "12", "20", "ALL"],
            &cx.data::<Data>().params.clone(),
            |p| &p.buttercomp2.fet_ratio,
        );
        components::module_row(cx, |cx| {
            components::create_knob(
                cx,
                "SC HP",
                "comp_sc_hp",
                Fluted,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_sc_hp_freq,
            );
            components::create_knob(
                cx,
                "MIX",
                "comp_dry_wet",
                Fluted,
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.comp_dry_wet,
            );
            components::create_toggle_button(
                cx,
                "AUTO REL",
                "comp_fet_auto",
                "AUTO",
                &cx.data::<Data>().params.clone(),
                |p| &p.buttercomp2.fet_auto_release,
            );
        });
    })
    .gap(Pixels(6.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

fn build_pultec_controls(cx: &mut Context) {
    VStack::new(cx, |cx| {
        // ── Inline spectrum strip (issue #22) ────────────────────────────────
        meter_aid(cx, crate::module_type_index(ModuleType::PultecEQ), |cx| {
            PultecResponseStrip::new(cx, cx.data::<Data>().params.clone())
                .height(Pixels(32.0))
                .width(Stretch(1.0));
        });

        // LOW FREQUENCY: boost freq/gain on top row, independent cut
        // freq/gain on bottom row. Independent cut freq enables the classic
        // EQP-1A boost+cut trick (boost at 60 Hz, cut at 200 Hz → tight lows).
        components::module_section(cx, "LOW FREQUENCY", |cx| {
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "FREQ",
                    "pultec_lf_boost_freq",
                    crate::knob::KnobKind::Chicken,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_lf_boost_freq,
                );
                components::create_knob(
                    cx,
                    "BOOST",
                    "pultec_lf_boost_gain",
                    crate::knob::KnobKind::Brass,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_lf_boost_gain,
                );
                components::create_knob(
                    cx,
                    "BW",
                    "pultec_lf_bw",
                    crate::knob::KnobKind::Brass,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_lf_boost_bandwidth,
                );
            });
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "ATTEN",
                    "pultec_lf_cut_freq",
                    crate::knob::KnobKind::Chicken,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_lf_cut_freq,
                );
                components::create_knob(
                    cx,
                    "ATTEN",
                    "pultec_lf_cut_gain",
                    crate::knob::KnobKind::Brass,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_lf_cut_gain,
                );
                components::create_knob(
                    cx,
                    "BW",
                    "pultec_lf_cut_bw",
                    crate::knob::KnobKind::Brass,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_lf_cut_bandwidth,
                );
            });
        });
        // HIGH FREQUENCY: boost and cut each on their own row (freq + gain/bw)
        components::module_section(cx, "HIGH FREQUENCY", |cx| {
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "FREQ",
                    "pultec_hf_boost_freq",
                    crate::knob::KnobKind::Chicken,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_hf_boost_freq,
                );
                components::create_knob(
                    cx,
                    "BOOST",
                    "pultec_hf_boost_gain",
                    crate::knob::KnobKind::Brass,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_hf_boost_gain,
                );
                components::create_knob(
                    cx,
                    "BW",
                    "pultec_hf_boost_bandwidth",
                    crate::knob::KnobKind::Brass,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_hf_boost_bandwidth,
                );
            });
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "ATTEN",
                    "pultec_hf_cut_freq",
                    crate::knob::KnobKind::Chicken,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_hf_cut_freq,
                );
                components::create_knob(
                    cx,
                    "ATTEN",
                    "pultec_hf_cut_gain",
                    crate::knob::KnobKind::Brass,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.pultec.pultec_hf_cut_gain,
                );
            });
        });
        // OUTPUT: tube drive separate from the EQ bands
        components::module_section(cx, "OUTPUT", |cx| {
            components::create_knob(
                cx,
                "TUBE DRIVE",
                "pultec_tube_drive",
                crate::knob::KnobKind::Brass,
                &cx.data::<Data>().params.clone(),
                |p| &p.pultec.pultec_tube_drive,
            );
        });
    })
    .gap(Pixels(4.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

/// Compact DynEQ card shown inside the strip slot.
/// All 4 bands are edited in the full back view — click OPEN to flip.
fn build_dynamic_eq_controls(cx: &mut Context) {
    VStack::new(cx, |cx| {
        Label::new(cx, "4-band dynamic equalizer")
            .class("dyneq-card-hint")
            .height(Pixels(16.0))
            .width(Stretch(1.0));
        Label::new(
            cx,
            "Real-time frequency-dependent compression with per-band threshold control",
        )
        .class("dyneq-card-desc")
        .height(Auto)
        .width(Stretch(1.0));
        // OPEN button — flips to the full DynEQ back view.
        // Uses Button::new (not VStack) so the full 40px hit area is reliably clickable;
        // VStack + on_press can have dead zones where child labels shadow parent events.
        Button::new(cx, |cx| {
            HStack::new(cx, |cx| {
                Label::new(cx, "OPEN EDITOR").class("dyneq-open-label");
                Icon::new(
                    cx,
                    IconKind::ChevronRight,
                    vg::Color::from_argb(255, 102, 204, 102),
                )
                .width(Pixels(12.0))
                .height(Pixels(12.0));
            })
            .alignment(Alignment::Center)
            .width(Stretch(1.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0))
        })
        .class("dyneq-open-btn")
        .on_press(|cx| cx.emit(AppEvent::OpenDynEq))
        .cursor(CursorIcon::Hand)
        .height(Pixels(40.0))
        .width(Stretch(1.0))
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));
    })
    .gap(Pixels(10.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

// ============================================================================
// Spectrum Canvas — real-time lock-free spectrum display
// ============================================================================

/// Live DynEQ band settings overlaid on the analyzer.
#[derive(Clone, Copy, Default)]
struct BandMarker {
    enabled: bool,
    freq_hz: f32,
    q: f32,
    detector_hz: f32,
    detector_linked: bool,
    threshold_db: f32,
}

#[cfg(feature = "dynamic_eq")]
fn dyneq_band_markers(params: &BusChannelStripParams) -> [BandMarker; 4] {
    let p = &params.dynamic_eq;
    [
        BandMarker {
            enabled: p.dyneq_band1_enabled.value(),
            freq_hz: p.dyneq_band1_freq.value(),
            q: p.dyneq_band1_q.value(),
            detector_hz: p.dyneq_band1_detector_freq.value(),
            detector_linked: p.dyneq_band1_detector_link.value(),
            threshold_db: p.dyneq_band1_threshold.value(),
        },
        BandMarker {
            enabled: p.dyneq_band2_enabled.value(),
            freq_hz: p.dyneq_band2_freq.value(),
            q: p.dyneq_band2_q.value(),
            detector_hz: p.dyneq_band2_detector_freq.value(),
            detector_linked: p.dyneq_band2_detector_link.value(),
            threshold_db: p.dyneq_band2_threshold.value(),
        },
        BandMarker {
            enabled: p.dyneq_band3_enabled.value(),
            freq_hz: p.dyneq_band3_freq.value(),
            q: p.dyneq_band3_q.value(),
            detector_hz: p.dyneq_band3_detector_freq.value(),
            detector_linked: p.dyneq_band3_detector_link.value(),
            threshold_db: p.dyneq_band3_threshold.value(),
        },
        BandMarker {
            enabled: p.dyneq_band4_enabled.value(),
            freq_hz: p.dyneq_band4_freq.value(),
            q: p.dyneq_band4_q.value(),
            detector_hz: p.dyneq_band4_detector_freq.value(),
            detector_linked: p.dyneq_band4_detector_link.value(),
            threshold_db: p.dyneq_band4_threshold.value(),
        },
    ]
}

#[cfg(not(feature = "dynamic_eq"))]
fn dyneq_band_markers(_params: &BusChannelStripParams) -> [BandMarker; 4] {
    [BandMarker::default(); 4]
}

fn draw_vline(canvas: &Canvas, x: f32, top: f32, bottom: f32, paint: &vg::Paint) {
    let mut path = vg::PathBuilder::new();
    path.move_to((x, top));
    path.line_to((x, bottom));
    canvas.draw_path(&path.detach(), paint);
}

/// Vertical dashed line at `x` from `top` to `bottom`.
fn draw_dashed_vline(canvas: &Canvas, x: f32, top: f32, bottom: f32, paint: &vg::Paint) {
    const DASH_PX: f32 = 4.0;
    const DASH_GAP_PX: f32 = 3.0;
    let mut dashes = vg::PathBuilder::new();
    let mut y = top;
    while y < bottom {
        dashes.move_to((x, y));
        dashes.line_to((x, (y + DASH_PX).min(bottom)));
        y += DASH_PX + DASH_GAP_PX;
    }
    canvas.draw_path(&dashes.detach(), paint);
}

/// Reads magnitude bins from the audio thread's lock-free `SpectrumData` and
/// redraws each frame on a log-frequency axis, with each enabled DynEQ band's
/// freq/Q region, centre and detector frequency drawn from the live params.
/// Also overlays the sidechain masking analysis when available.
/// Both `display_bins` and `display_overlap` are GUI-thread-only RefCells.
struct SpectrumCanvas {
    params: Arc<BusChannelStripParams>,
    spectrum_data: Arc<spectral::SpectrumData>,
    sample_rate: Arc<spectral::LevelMeterData>,
    display_bins: RefCell<Vec<f32>>,
    analysis_result: Arc<spectral::AnalysisResult>,
    display_overlap: RefCell<Vec<f32>>,
    gr_data: Arc<spectral::GainReductionData>,
    #[cfg(feature = "diagnostics")]
    diag_draws: std::cell::Cell<u64>,
    #[cfg(feature = "diagnostics")]
    diag_new_frames: std::cell::Cell<u64>,
    #[cfg(feature = "diagnostics")]
    diag_last_log: std::cell::Cell<Instant>,
}

impl SpectrumCanvas {
    fn new(
        cx: &mut Context,
        params: Arc<BusChannelStripParams>,
        spectrum_data: Arc<spectral::SpectrumData>,
        sample_rate: Arc<spectral::LevelMeterData>,
        analysis_result: Arc<spectral::AnalysisResult>,
        gr_data: Arc<spectral::GainReductionData>,
    ) -> Handle<'_, Self> {
        Self {
            params,
            spectrum_data,
            sample_rate,
            display_bins: RefCell::new(vec![0.0_f32; spectral::SPECTRUM_BINS]),
            analysis_result,
            display_overlap: RefCell::new(vec![0.0_f32; spectral::SPECTRUM_BINS]),
            gr_data,
            #[cfg(feature = "diagnostics")]
            diag_draws: std::cell::Cell::new(0),
            #[cfg(feature = "diagnostics")]
            diag_new_frames: std::cell::Cell::new(0),
            #[cfg(feature = "diagnostics")]
            diag_last_log: std::cell::Cell::new(Instant::now()),
        }
        .build(cx, |_cx| {})
    }
}

impl View for SpectrumCanvas {
    fn element(&self) -> Option<&'static str> {
        Some("spectrum-canvas")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        // Early-out when the canvas is hidden (display:none gives zero bounds).
        // Without this guard, cx.needs_redraw() at the end would spin the render loop
        // at 60 fps even when the DynEQ view is closed, competing with event processing
        // for all other interactions (model switching, drag handles, etc.).
        let bounds = cx.bounds();
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }

        // Pull latest audio-thread data. Returns true if new bins arrived this frame.
        let has_new_data = {
            let mut bins = self.display_bins.borrow_mut();
            self.spectrum_data.read_into_slice(&mut bins)
        };
        // Pull overlap bins from the last analysis (Relaxed — display-only, staleness is fine).
        {
            let mut overlap = self.display_overlap.borrow_mut();
            for (i, slot) in self
                .analysis_result
                .overlap_bins
                .iter()
                .enumerate()
                .take(spectral::SPECTRUM_BINS)
            {
                overlap[i] = f32::from_bits(slot.load(Ordering::Relaxed));
            }
        }

        let bins = self.display_bins.borrow();
        let overlap = self.display_overlap.borrow();

        // Every 2 s append the probe counters and per-stage levels to %TEMP%\bcs_diag.log.
        #[cfg(feature = "diagnostics")]
        {
            self.diag_draws.set(self.diag_draws.get() + 1);
            if has_new_data {
                self.diag_new_frames.set(self.diag_new_frames.get() + 1);
            }
            let now = Instant::now();
            if now.duration_since(self.diag_last_log.get()).as_secs_f32() >= 2.0 {
                self.diag_last_log.set(now);
                let (blocks, frames_written, peak, non_finite_blocks) =
                    self.spectrum_data.probe.take_counters();
                let max_bin = bins.iter().copied().fold(0.0_f32, f32::max);
                let line = format!(
                    "draws={} new_frames_read={} audio_blocks={} fft_frames_written={} \
                 non_finite_blocks={} post_dyneq_peak_dbfs={:.1} max_display_bin_db={:.1} \
                 bounds={:.0}x{:.0} sr={}\n",
                    self.diag_draws.get(),
                    self.diag_new_frames.get(),
                    blocks,
                    frames_written,
                    non_finite_blocks,
                    20.0 * peak.max(1e-9).log10(),
                    20.0 * max_bin.max(1e-9).log10(),
                    bounds.w,
                    bounds.h,
                    f32::from_bits(self.sample_rate.value.load(Ordering::Relaxed)),
                );
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(std::env::temp_dir().join("bcs_diag.log"))
                {
                    use std::io::Write;
                    let _ = f.write_all(line.as_bytes());
                    let (stages, layout, order) = self.spectrum_data.probe.take_stages();
                    let db = |p: f32| {
                        if p == crate::diagnostics::STAGE_NOT_RUN {
                            "skip".to_string()
                        } else {
                            format!("{:.1}", 20.0 * p.max(1e-9).log10())
                        }
                    };
                    let order_digits = (0..7)
                        .map(|i| ((order >> (3 * i)) & 7).to_string())
                        .collect::<Vec<_>>()
                        .join(",");
                    let stage_line = format!(
                    "  host_in={} s1={} s2={} s3={} s4={} s5={} s6={} s7={} plugin_out={} sc_in={} \
                     main_ch={} aux_buses={} aux_ch={} samples={} global_bypass={} order={}\n",
                    db(stages[0]),
                    db(stages[1]),
                    db(stages[2]),
                    db(stages[3]),
                    db(stages[4]),
                    db(stages[5]),
                    db(stages[6]),
                    db(stages[7]),
                    db(stages[8]),
                    db(stages[9]),
                    (layout >> 24) & 0x7F,
                    (layout >> 20) & 0xF,
                    (layout >> 16) & 0xF,
                    layout & 0xFFFF,
                    layout >> 31,
                    order_digits,
                );
                    let _ = f.write_all(stage_line.as_bytes());
                }
            }
        }

        // ── Background ──────────────────────────────────────────────────────
        let bg_rect = vg::Rect::from_xywh(bounds.x, bounds.y, bounds.w, bounds.h);
        let mut bg_paint = vg::Paint::default();
        bg_paint.set_color(vg::Color::from_argb(255, 18, 25, 31));
        bg_paint.set_style(vg::PaintStyle::Fill);
        canvas.draw_rect(bg_rect, &bg_paint);

        let n = bins.len();
        if n == 0 {
            // No data yet — request one more frame in case audio starts soon.
            cx.needs_redraw();
            return;
        }

        let sample_rate = spectral::display_sample_rate(f32::from_bits(
            self.sample_rate.value.load(Ordering::Relaxed),
        ));
        let bottom = bounds.y + bounds.h;
        let x_of =
            |freq_hz: f32| bounds.x + spectral::freq_to_x_frac(freq_hz, sample_rate) * bounds.w;
        let columns = (bounds.w.round() as usize).max(1);
        let column_hz = |c: usize| spectral::x_frac_to_freq(c as f32 / columns as f32, sample_rate);
        let column_x = |c: usize| bounds.x + (c as f32 + 0.5) * bounds.w / columns as f32;

        // ── Frequency grid: 100 Hz, 1 kHz, 10 kHz ───────────────────────────
        let mut grid_paint = vg::Paint::default();
        grid_paint.set_color(vg::Color::from_argb(40, 220, 220, 220));
        grid_paint.set_style(vg::PaintStyle::Stroke);
        grid_paint.set_stroke_width(1.0);
        grid_paint.set_anti_alias(false);
        for grid_hz in [100.0_f32, 1000.0, 10_000.0] {
            if grid_hz < spectral::display_top_hz(sample_rate) {
                draw_vline(canvas, x_of(grid_hz), bounds.y, bottom, &grid_paint);
            }
        }

        // ── DynEQ band regions (freq/Q bandwidth) + GR bars ──────────────────
        // LOW=green, LOW-MID=sky-blue, HIGH-MID=purple, HIGH=amber
        const BAND_RGB: [(u8, u8, u8); 4] = [
            (80, 200, 110),
            (60, 150, 220),
            (150, 90, 220),
            (220, 150, 50),
        ];
        const MAX_GR_DB: f32 = 24.0;
        const MAX_BAR_H: f32 = 18.0;
        let bands = dyneq_band_markers(&self.params);
        for (b, band) in bands.iter().enumerate().filter(|(_, band)| band.enabled) {
            let (r, g, bl) = BAND_RGB[b];
            let (lo_hz, hi_hz) = spectral::bell_band_edges_hz(band.freq_hz, band.q);
            let left = x_of(lo_hz);
            let width = (x_of(hi_hz) - left).max(1.0);

            let mut tint = vg::Paint::default();
            tint.set_color(vg::Color::from_argb(40, r, g, bl));
            tint.set_style(vg::PaintStyle::Fill);
            canvas.draw_rect(vg::Rect::from_xywh(left, bounds.y, width, bounds.h), &tint);

            let gr =
                f32::from_bits(self.gr_data.bands[b].load(Ordering::Relaxed)).clamp(0.0, MAX_GR_DB);
            if gr > 0.1 {
                // Alpha 220 matches `LevelMeterBar`'s fill convention (issue #22).
                let mut gr_paint = vg::Paint::default();
                gr_paint.set_color(vg::Color::from_argb(220, r, g, bl));
                gr_paint.set_style(vg::PaintStyle::Fill);
                canvas.draw_rect(
                    vg::Rect::from_xywh(left, bounds.y, width, gr / MAX_GR_DB * MAX_BAR_H),
                    &gr_paint,
                );
            }
        }

        // ── Overlap overlay (orange), normalised to its own peak ─────────────
        let max_overlap = overlap.iter().copied().fold(0.0_f32, f32::max);
        if max_overlap > f32::MIN_POSITIVE * 2.0 {
            let mut ovl_builder = vg::PathBuilder::new();
            ovl_builder.move_to((bounds.x, bottom));
            for c in 0..columns {
                let mag = spectral::column_magnitude(
                    &overlap,
                    column_hz(c),
                    column_hz(c + 1),
                    sample_rate,
                );
                let norm = (mag / max_overlap).clamp(0.0, 1.0);
                ovl_builder.line_to((column_x(c), bottom - norm * bounds.h));
            }
            ovl_builder.line_to((bounds.x + bounds.w, bottom));
            ovl_builder.close();
            let mut ovl_paint = vg::Paint::default();
            ovl_paint.set_color(vg::Color::from_argb(90, 255, 110, 20));
            ovl_paint.set_style(vg::PaintStyle::Fill);
            ovl_paint.set_anti_alias(true);
            canvas.draw_path(&ovl_builder.detach(), &ovl_paint);
        }

        // ── Spectrum fill + stroke (dBFS: −90 dB → bottom, 0 dB → top) ──────
        let mut fill_builder = vg::PathBuilder::new();
        let mut line_builder = vg::PathBuilder::new();
        fill_builder.move_to((bounds.x, bottom));
        for c in 0..columns {
            let mag =
                spectral::column_magnitude(&bins, column_hz(c), column_hz(c + 1), sample_rate);
            let db = 20.0 * mag.max(1e-9_f32).log10();
            let norm = ((db + 90.0) / 90.0).clamp(0.0, 1.0);
            let point = (column_x(c), bottom - norm * bounds.h);
            fill_builder.line_to(point);
            if c == 0 {
                line_builder.move_to(point);
            } else {
                line_builder.line_to(point);
            }
        }
        fill_builder.line_to((bounds.x + bounds.w, bottom));
        fill_builder.close();
        let mut fill_paint = vg::Paint::default();
        fill_paint.set_color(vg::Color::from_argb(60, 50, 180, 150));
        fill_paint.set_style(vg::PaintStyle::Fill);
        fill_paint.set_anti_alias(true);
        canvas.draw_path(&fill_builder.detach(), &fill_paint);

        let mut stroke_paint = vg::Paint::default();
        stroke_paint.set_color(vg::Color::from_argb(200, 80, 220, 180));
        stroke_paint.set_style(vg::PaintStyle::Stroke);
        stroke_paint.set_stroke_width(1.5);
        stroke_paint.set_anti_alias(true);
        canvas.draw_path(&line_builder.detach(), &stroke_paint);

        // ── Band centre (solid) and detector frequency (dashed) markers ──────
        for (b, band) in bands.iter().enumerate().filter(|(_, band)| band.enabled) {
            let (r, g, bl) = BAND_RGB[b];
            let mut marker = vg::Paint::default();
            marker.set_color(vg::Color::from_argb(220, r, g, bl));
            marker.set_style(vg::PaintStyle::Stroke);
            marker.set_stroke_width(1.0);
            marker.set_anti_alias(false);
            let centre_x = x_of(band.freq_hz);
            draw_vline(canvas, centre_x, bounds.y, bottom, &marker);

            let detector_x = x_of(band.detector_hz);
            if !band.detector_linked && (detector_x - centre_x).abs() >= 2.0 {
                marker.set_color(vg::Color::from_argb(150, r, g, bl));
                draw_dashed_vline(canvas, detector_x, bounds.y, bottom, &marker);
            }
        }

        // ── Sidechain-analysis suggestions: dashed edges of each region ──────
        if matches!(
            self.analysis_result.status(),
            spectral::AnalysisStatus::Ready | spectral::AnalysisStatus::Applied
        ) {
            for (b, slot) in self.analysis_result.suggestions.iter().enumerate() {
                let Some(suggestion) = slot.load() else {
                    continue;
                };
                let (r, g, bl) = BAND_RGB[b];
                let mut edge = vg::Paint::default();
                edge.set_color(vg::Color::from_argb(190, r, g, bl));
                edge.set_style(vg::PaintStyle::Stroke);
                edge.set_stroke_width(1.0);
                edge.set_anti_alias(false);
                let (lo_hz, hi_hz) = spectral::bell_band_edges_hz(suggestion.freq_hz, suggestion.q);
                for hz in [lo_hz, hi_hz] {
                    draw_dashed_vline(canvas, x_of(hz), bounds.y, bottom, &edge);
                }
            }
        }

        // Always request the next frame when visible. The bounds guard above prevents
        // redraws when hidden. The has_new_data flag only tells us if the audio thread
        // wrote this frame — but skipping redraws on false would permanently stall the
        // spectrum if the GUI polls faster than the audio thread writes (which happens
        // regularly at 60fps vs ~86 buffers/sec with variable timing).
        let _ = has_new_data;
        cx.needs_redraw();
    }
}

// ============================================================================
// Punch True-Peak Meter
// ============================================================================

const TRUE_PEAK_METER_FLOOR_DB: f32 = -24.0;
const TRUE_PEAK_METER_CEILING_DB: f32 = 3.0;
const TRUE_PEAK_WARN_DB: f32 = -1.0;

/// Attack/release time constants for the true-peak meter's display-layer
/// ballistics (roadmap v2.0 §4.4 "smooth needle ballistics") — see
/// `spectral::meter_ballistics_step`. Fast attack so real peaks are still
/// caught promptly; slower release for a readable, non-flickering meter.
const TRUE_PEAK_METER_ATTACK_TC_S: f32 = 0.02;
const TRUE_PEAK_METER_RELEASE_TC_S: f32 = 0.3;

/// Horizontal-bar meter for Punch's ITU-R BS.1770-4 true-peak reading;
/// follows `SpectrumCanvas`'s lock-free-atomic draw() pattern.
struct PunchTruePeakMeter {
    true_peak_data: Arc<spectral::TruePeakData>,
    /// Display-layer ballistics state — smooths the raw per-frame reading
    /// independent of whatever hold/decay the DSP detector already applies.
    displayed_db: RefCell<[f32; 2]>,
    last_frame: RefCell<Instant>,
    /// Cached gradient shader, keyed on `(bounds.x, bounds.w)`. Colors and
    /// stops are fixed, so the shader only needs rebuilding when the
    /// meter's horizontal bounds change (e.g. a window resize) — a linear
    /// gradient's color mapping along its axis doesn't depend on the
    /// y-coordinate of its defining points, so one shader serves both
    /// channel bars.
    cached_gradient: RefCell<Option<((f32, f32), vg::Shader)>>,
}

impl PunchTruePeakMeter {
    fn new(cx: &mut Context, true_peak_data: Arc<spectral::TruePeakData>) -> Handle<'_, Self> {
        Self {
            true_peak_data,
            displayed_db: RefCell::new([spectral::TRUE_PEAK_FLOOR_DB; 2]),
            last_frame: RefCell::new(Instant::now()),
            cached_gradient: RefCell::new(None),
        }
        .build(cx, |_cx| {})
    }
}

impl View for PunchTruePeakMeter {
    fn element(&self) -> Option<&'static str> {
        Some("true-peak-meter")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let bounds = cx.bounds();
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }

        let target_db = [
            f32::from_bits(self.true_peak_data.channels[0].load(Ordering::Relaxed)),
            f32::from_bits(self.true_peak_data.channels[1].load(Ordering::Relaxed)),
        ];

        let now = Instant::now();
        let dt = now
            .duration_since(*self.last_frame.borrow())
            .as_secs_f32()
            .min(0.1);
        *self.last_frame.borrow_mut() = now;

        let db = {
            let mut displayed = self.displayed_db.borrow_mut();
            for (d, &target) in displayed.iter_mut().zip(target_db.iter()) {
                *d = spectral::meter_ballistics_step(
                    *d,
                    target,
                    dt,
                    TRUE_PEAK_METER_ATTACK_TC_S,
                    TRUE_PEAK_METER_RELEASE_TC_S,
                );
            }
            *displayed
        };

        let mut bg_paint = vg::Paint::default();
        bg_paint.set_color(vg::Color::from_argb(255, 18, 25, 31));
        bg_paint.set_style(vg::PaintStyle::Fill);
        canvas.draw_rect(
            vg::Rect::from_xywh(bounds.x, bounds.y, bounds.w, bounds.h),
            &bg_paint,
        );

        // Fixed green→amber→red gradient spanning the meter's full width —
        // the filled bar is a window into it, so a bar's own color shifts
        // as it grows, rather than snapping between two flat colors at the
        // warn threshold.
        const BOUNDS_EPSILON: f32 = 0.5;
        let gradient_key = (bounds.x, bounds.w);
        let shader = {
            let mut cache = self.cached_gradient.borrow_mut();
            let stale = match &*cache {
                Some((key, _)) => {
                    (key.0 - gradient_key.0).abs() > BOUNDS_EPSILON
                        || (key.1 - gradient_key.1).abs() > BOUNDS_EPSILON
                }
                None => true,
            };
            if stale {
                let warn_frac = ((TRUE_PEAK_WARN_DB - TRUE_PEAK_METER_FLOOR_DB)
                    / (TRUE_PEAK_METER_CEILING_DB - TRUE_PEAK_METER_FLOOR_DB))
                    .clamp(0.0, 1.0);
                let gradient_colors: [vg::Color4f; 3] = [
                    vg::Color::from_argb(220, 90, 200, 160).into(),
                    vg::Color::from_argb(220, 230, 190, 60).into(),
                    vg::Color::from_argb(220, 230, 60, 60).into(),
                ];
                let gradient_stops = [0.0_f32, warn_frac, 1.0_f32];
                let gradient_spec = vg::gradient::Gradient::new(
                    vg::gradient::Colors::new(
                        &gradient_colors,
                        Some(&gradient_stops),
                        vg::TileMode::Clamp,
                        None,
                    ),
                    vg::gradient::Interpolation::default(),
                );
                *cache = vg::gradient::shaders::linear_gradient(
                    ((bounds.x, bounds.y), (bounds.x + bounds.w, bounds.y)),
                    &gradient_spec,
                    None,
                )
                .map(|s| (gradient_key, s));
            }
            cache.as_ref().map(|(_, s)| s.clone())
        };

        let bar_h = (bounds.h - 2.0) / 2.0;
        for (i, &ch_db) in db.iter().enumerate() {
            let norm = ((ch_db - TRUE_PEAK_METER_FLOOR_DB)
                / (TRUE_PEAK_METER_CEILING_DB - TRUE_PEAK_METER_FLOOR_DB))
                .clamp(0.0, 1.0);
            let y = bounds.y + i as f32 * (bar_h + 2.0);
            let w = norm * bounds.w;

            let mut bar_paint = vg::Paint::default();
            bar_paint.set_style(vg::PaintStyle::Fill);
            bar_paint.set_anti_alias(true);
            match &shader {
                Some(shader) => {
                    bar_paint.set_shader(shader.clone());
                }
                None => {
                    bar_paint.set_color(vg::Color::from_argb(220, 90, 200, 160));
                }
            }
            if w > 0.5 {
                canvas.draw_rect(vg::Rect::from_xywh(bounds.x, y, w, bar_h), &bar_paint);
            }
        }

        cx.needs_redraw();
    }
}

// ============================================================================
// Level Meter Bar — generic inline scalar meter (issue #22)
// ============================================================================

/// Single horizontal-bar meter reading a `LevelMeterData` scalar; follows
/// `PunchTruePeakMeter`'s lock-free-atomic draw() pattern. Reused for
/// ButterComp2's gain reduction and the Transformer/Punch/Sheen saturation
/// meters — `floor`/`ceiling` map the raw reading to the 0..1 bar fill and
/// `bar_argb` is the module's own accent color (ADR-0009).
struct LevelMeterBar {
    data: Arc<spectral::LevelMeterData>,
    floor: f32,
    ceiling: f32,
    bar_argb: (u8, u8, u8, u8),
}

impl LevelMeterBar {
    fn new(
        cx: &mut Context,
        data: Arc<spectral::LevelMeterData>,
        floor: f32,
        ceiling: f32,
        bar_argb: (u8, u8, u8, u8),
    ) -> Handle<'_, Self> {
        Self {
            data,
            floor,
            ceiling,
            bar_argb,
        }
        .build(cx, |_cx| {})
    }
}

impl View for LevelMeterBar {
    fn element(&self) -> Option<&'static str> {
        Some("level-meter-bar")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        use vizia_plug::vizia::vg;

        let bounds = cx.bounds();
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }

        let value = f32::from_bits(self.data.value.load(Ordering::Relaxed));
        let norm = ((value - self.floor) / (self.ceiling - self.floor)).clamp(0.0, 1.0);

        let mut bg_paint = vg::Paint::default();
        bg_paint.set_color(vg::Color::from_argb(255, 18, 25, 31));
        bg_paint.set_style(vg::PaintStyle::Fill);
        canvas.draw_rect(
            vg::Rect::from_xywh(bounds.x, bounds.y, bounds.w, bounds.h),
            &bg_paint,
        );

        let w = norm * bounds.w;
        if w > 0.5 {
            let (a, r, g, b) = self.bar_argb;
            let mut bar_paint = vg::Paint::default();
            bar_paint.set_color(vg::Color::from_argb(a, r, g, b));
            bar_paint.set_style(vg::PaintStyle::Fill);
            canvas.draw_rect(
                vg::Rect::from_xywh(bounds.x, bounds.y, w, bounds.h),
                &bar_paint,
            );
        }

        cx.needs_redraw();
    }
}

/// Scale of [`DynEqTriggerBar`], matching the THRESH slider above it.
#[cfg(feature = "dynamic_eq")]
const TRIGGER_BAR_FLOOR_DB: f32 = -60.0;
#[cfg(feature = "dynamic_eq")]
const TRIGGER_BAR_CEILING_DB: f32 = 0.0;
/// Fall rate of the held reading: the full −60…0 dB scale in 1.5 s.
#[cfg(feature = "dynamic_eq")]
const TRIGGER_BAR_FALL_DB_PER_S: f32 = 40.0;

/// Live detector level under a DynEQ band's THRESH slider. The fill is the
/// loudest recent detector reading, held and falling at
/// [`TRIGGER_BAR_FALL_DB_PER_S`]; it turns amber once it crosses the
/// threshold, which is drawn as a tick.
#[cfg(feature = "dynamic_eq")]
struct DynEqTriggerBar {
    gr_data: Arc<spectral::GainReductionData>,
    params: Arc<BusChannelStripParams>,
    band: usize,
    held_db: std::cell::Cell<f32>,
    last_frame: std::cell::Cell<Instant>,
}

#[cfg(feature = "dynamic_eq")]
impl DynEqTriggerBar {
    fn new(
        cx: &mut Context,
        gr_data: Arc<spectral::GainReductionData>,
        params: Arc<BusChannelStripParams>,
        band: usize,
    ) -> Handle<'_, Self> {
        Self {
            gr_data,
            params,
            band,
            held_db: std::cell::Cell::new(spectral::DYNEQ_TRIGGER_FLOOR_DB),
            last_frame: std::cell::Cell::new(Instant::now()),
        }
        .build(cx, |_cx| {})
    }
}

#[cfg(feature = "dynamic_eq")]
impl View for DynEqTriggerBar {
    fn element(&self) -> Option<&'static str> {
        Some("dyneq-trigger-bar")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        let bounds = cx.bounds();
        if bounds.w < 1.0 || bounds.h < 1.0 {
            return;
        }

        let now = Instant::now();
        let dt = now.duration_since(self.last_frame.get()).as_secs_f32();
        self.last_frame.set(now);
        let live_db = f32::from_bits(self.gr_data.trigger_db[self.band].load(Ordering::Relaxed));
        let held_db = live_db.max(self.held_db.get() - TRIGGER_BAR_FALL_DB_PER_S * dt);
        self.held_db.set(held_db);

        let frac = |db: f32| {
            ((db - TRIGGER_BAR_FLOOR_DB) / (TRIGGER_BAR_CEILING_DB - TRIGGER_BAR_FLOOR_DB))
                .clamp(0.0, 1.0)
        };
        let threshold_db = dyneq_band_markers(&self.params)[self.band].threshold_db;

        let mut paint = vg::Paint::default();
        paint.set_style(vg::PaintStyle::Fill);
        paint.set_color(vg::Color::from_argb(255, 18, 25, 31));
        canvas.draw_rect(
            vg::Rect::from_xywh(bounds.x, bounds.y, bounds.w, bounds.h),
            &paint,
        );

        let fill_w = frac(held_db) * bounds.w;
        if fill_w > 0.5 {
            paint.set_color(if held_db >= threshold_db {
                vg::Color::from_argb(220, 220, 150, 50)
            } else {
                vg::Color::from_argb(220, 102, 204, 102)
            });
            canvas.draw_rect(
                vg::Rect::from_xywh(bounds.x, bounds.y, fill_w, bounds.h),
                &paint,
            );
        }

        let tick_x = bounds.x + frac(threshold_db) * bounds.w;
        paint.set_color(vg::Color::from_argb(230, 235, 235, 235));
        canvas.draw_rect(
            vg::Rect::from_xywh(tick_x - 0.5, bounds.y, 1.0, bounds.h),
            &paint,
        );

        cx.needs_redraw();
    }
}

// ============================================================================
// Frequency Response Strip — inline EQ curve display (issue #22)
// ============================================================================

// Display-only — the visual curve doesn't need to track the plugin's actual
// sample rate (same approximation `SpectrumCanvas` makes for its band guides).
const RESPONSE_STRIP_SAMPLE_RATE: f32 = 48000.0;
const RESPONSE_STRIP_MIN_HZ: f32 = 20.0;
const RESPONSE_STRIP_MAX_HZ: f32 = 20000.0;
const RESPONSE_STRIP_PROBES: usize = 48;
const RESPONSE_STRIP_FLOOR_DB: f32 = -15.0;
const RESPONSE_STRIP_CEILING_DB: f32 = 15.0;

/// Shared curve renderer for the per-module frequency-response strips.
/// `db_fn` is sampled once per probe point (log-spaced 20 Hz – 20 kHz) and
/// must be a pure function of the module's current parameter values — see
/// each module's `frequency_response_db` associated function.
fn draw_frequency_response_curve(
    cx: &mut DrawContext,
    canvas: &Canvas,
    db_fn: impl Fn(f32) -> f32,
    line_argb: (u8, u8, u8, u8),
    fill_argb: (u8, u8, u8, u8),
) {
    use vizia_plug::vizia::vg;

    let bounds = cx.bounds();
    if bounds.w < 1.0 || bounds.h < 1.0 {
        return;
    }

    let mut bg_paint = vg::Paint::default();
    bg_paint.set_color(vg::Color::from_argb(255, 18, 25, 31));
    bg_paint.set_style(vg::PaintStyle::Fill);
    canvas.draw_rect(
        vg::Rect::from_xywh(bounds.x, bounds.y, bounds.w, bounds.h),
        &bg_paint,
    );

    // 0 dB reference line.
    let zero_norm =
        (0.0 - RESPONSE_STRIP_FLOOR_DB) / (RESPONSE_STRIP_CEILING_DB - RESPONSE_STRIP_FLOOR_DB);
    let zero_y = bounds.y + bounds.h - zero_norm * bounds.h;
    let mut zero_paint = vg::Paint::default();
    zero_paint.set_color(vg::Color::from_argb(80, 220, 220, 220));
    zero_paint.set_style(vg::PaintStyle::Stroke);
    zero_paint.set_stroke_width(1.0);
    let mut zero_builder = vg::PathBuilder::new();
    zero_builder.move_to((bounds.x, zero_y));
    zero_builder.line_to((bounds.x + bounds.w, zero_y));
    canvas.draw_path(&zero_builder.detach(), &zero_paint);

    let log_min = RESPONSE_STRIP_MIN_HZ.ln();
    let log_max = RESPONSE_STRIP_MAX_HZ.ln();

    let mut fill_builder = vg::PathBuilder::new();
    let mut line_builder = vg::PathBuilder::new();
    for i in 0..RESPONSE_STRIP_PROBES {
        let t = i as f32 / (RESPONSE_STRIP_PROBES - 1) as f32;
        let hz = (log_min + t * (log_max - log_min)).exp();
        let db = db_fn(hz).clamp(RESPONSE_STRIP_FLOOR_DB, RESPONSE_STRIP_CEILING_DB);
        let norm =
            (db - RESPONSE_STRIP_FLOOR_DB) / (RESPONSE_STRIP_CEILING_DB - RESPONSE_STRIP_FLOOR_DB);
        let x = bounds.x + t * bounds.w;
        let y = bounds.y + bounds.h - norm * bounds.h;
        if i == 0 {
            fill_builder.move_to((x, y));
            line_builder.move_to((x, y));
        } else {
            fill_builder.line_to((x, y));
            line_builder.line_to((x, y));
        }
    }
    fill_builder.line_to((bounds.x + bounds.w, bounds.y + bounds.h));
    fill_builder.line_to((bounds.x, bounds.y + bounds.h));
    fill_builder.close();

    let (fa, fr, fg, fb) = fill_argb;
    let mut fill_paint = vg::Paint::default();
    fill_paint.set_color(vg::Color::from_argb(fa, fr, fg, fb));
    fill_paint.set_style(vg::PaintStyle::Fill);
    fill_paint.set_anti_alias(true);
    canvas.draw_path(&fill_builder.detach(), &fill_paint);

    let (la, lr, lg, lb) = line_argb;
    let mut line_paint = vg::Paint::default();
    line_paint.set_color(vg::Color::from_argb(la, lr, lg, lb));
    line_paint.set_style(vg::PaintStyle::Stroke);
    line_paint.set_stroke_width(1.5);
    line_paint.set_anti_alias(true);
    canvas.draw_path(&line_builder.detach(), &line_paint);

    cx.needs_redraw();
}

/// API5500 inline spectrum strip. Cyan accent per ADR-0009.
struct Api5500ResponseStrip {
    params: Arc<BusChannelStripParams>,
}

impl Api5500ResponseStrip {
    fn new(cx: &mut Context, params: Arc<BusChannelStripParams>) -> Handle<'_, Self> {
        Self { params }.build(cx, |_cx| {})
    }
}

impl View for Api5500ResponseStrip {
    fn element(&self) -> Option<&'static str> {
        Some("response-strip")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        draw_frequency_response_curve(
            cx,
            canvas,
            |hz| crate::eq_curve::api5500_db(&self.params, RESPONSE_STRIP_SAMPLE_RATE, hz),
            (220, 0, 200, 255),
            (60, 0, 200, 255),
        );
    }
}

/// Pultec inline spectrum strip. Gold accent per ADR-0009.
struct PultecResponseStrip {
    params: Arc<BusChannelStripParams>,
}

impl PultecResponseStrip {
    fn new(cx: &mut Context, params: Arc<BusChannelStripParams>) -> Handle<'_, Self> {
        Self { params }.build(cx, |_cx| {})
    }
}

impl View for PultecResponseStrip {
    fn element(&self) -> Option<&'static str> {
        Some("response-strip")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &Canvas) {
        draw_frequency_response_curve(
            cx,
            canvas,
            |hz| crate::eq_curve::pultec_db(&self.params, RESPONSE_STRIP_SAMPLE_RATE, hz),
            (220, 255, 215, 0),
            (60, 255, 215, 0),
        );
    }
}

// ============================================================================
// DynEQ Band Column — macro-based component
// ============================================================================
//
// Each of the 4 band columns has identical layout (title, ON/SOLO, 8 sliders)
// differing only in which parameter field is accessed. Because each closure
// `|p| &p.dynamic_eq.dyneq_band1_freq` is a distinct concrete type, we cannot unify them
// through generics without 10 type parameters. A macro gives us a single layout
// definition that expands per band at compile time.
//
// Sizing: band columns are height(Auto) with fixed gaps, so a column grows when
// its Tier 2 controls are expanded and the spectrum canvas (the only Stretch
// item in the back view) gives up the space. A fixed Stretch share for the
// band row clipped expanded bands off the bottom of the window.
//
// dyneq_slider! inlines a compact (13px label / 16px slider) param row without
// the fixed top/bottom Pixels(0.0) that shared helpers impose. It shares the
// same .param-control class for hover styling but uses .dyneq-param-label for
// the smaller font.
//
// Usage:
//   dyneq_band_col!(cx, "BAND N — NAME",
//       band_N_enabled, band_N_solo,
//       band_N_freq, band_N_threshold, band_N_ratio,
//       band_N_q, band_N_mode, band_N_attack, band_N_release, band_N_gain);
macro_rules! dyneq_slider {
    // #25: `$tooltip_id` is always band 1's param ID for the given field
    // type (e.g. "dyneq_band1_freq"). All 4 bands share identical tooltip
    // text in `src/tooltips.rs` (matched by OR-pattern across band numbers),
    // so a single representative ID per field type is correct regardless of
    // which band this macro expansion actually renders.
    ($cx:expr, $label:literal, $tooltip_id:literal, $pf:expr) => {{
        VStack::new($cx, |cx| {
            Label::new(cx, $label)
                .class("dyneq-param-label")
                .height(Pixels(13.0))
                .width(Stretch(1.0));
            {
                let params = cx.data::<Data>().params.clone();
                components::attach_tooltip(
                    components::param_slider_with_tooltip(cx, &params, $pf).height(Pixels(16.0)),
                    $tooltip_id,
                );
            }
        })
        .class("param-control")
        .width(Stretch(1.0))
        .height(Auto)
        .top(Pixels(0.0))
        .bottom(Pixels(0.0))
    }};
}

/// Vertical gap between rows inside a DynEQ band column.
const DYNEQ_ROW_GAP_PX: f32 = 4.0;

macro_rules! dyneq_band_col {
    ($cx:expr, $title:literal,
     $enabled:ident, $solo:ident,
     $freq:ident, $thresh:ident, $ratio:ident,
     $q:ident, $mode:ident, $atk:ident, $rel:ident, $gain:ident,
     $range:ident, $link:ident, $det_freq:ident,
     $gr_data:expr, $suggestion:expr, $band_idx:literal) => {
        VStack::new($cx, |cx| {
            // Band header: chevron expand toggle + title, then ON/SOLO on their own row so
            // the title never shares width with the buttons and wraps.
            HStack::new(cx, |cx| {
                // Chevron toggle button — reactive label via dyneq_expand_gen signal
                {
                    let expand_arc_chevron = cx.data::<Data>().dyneq_band_expand.clone();
                    let dyneq_expand_gen_signal = cx.data::<Data>().dyneq_expand_gen;
                    Button::new(cx, |cx| {
                        HStack::new(cx, |cx| {
                            Binding::new(cx, dyneq_expand_gen_signal, move |cx| {
                                let kind = if expand_arc_chevron[$band_idx].load(Ordering::Relaxed)
                                {
                                    IconKind::ChevronDown
                                } else {
                                    IconKind::ChevronRight
                                };
                                Icon::new(cx, kind, vg::Color::from_argb(255, 136, 153, 170))
                                    .width(Pixels(14.0))
                                    .height(Pixels(14.0));
                            });
                        })
                        .width(Pixels(14.0))
                        .height(Pixels(14.0))
                    })
                    .on_press(|cx| cx.emit(AppEvent::ToggleDynEQBand($band_idx)))
                    .class("dyneq-chevron")
                    .width(Pixels(24.0))
                    .height(Auto)
                    .top(Pixels(0.0))
                    .bottom(Pixels(0.0));
                }
                Label::new(cx, $title)
                    .class("dyneq-band-title")
                    .text_wrap(false)
                    .height(Pixels(16.0))
                    .width(Stretch(1.0))
                    .top(Pixels(0.0))
                    .bottom(Pixels(0.0));
            })
            .top(Pixels(0.0))
            .bottom(Pixels(0.0))
            .width(Stretch(1.0))
            .height(Auto)
            .gap(Pixels(4.0));
            HStack::new(cx, |cx| {
                let params = cx.data::<Data>().params.clone();
                components::create_on_button(cx, "dyneq_band1_enabled", &params, |p| {
                    &p.dynamic_eq.$enabled
                });
                components::create_solo_button(cx, "dyneq_band1_solo", &params, |p| {
                    &p.dynamic_eq.$solo
                });
            })
            .top(Pixels(0.0))
            .bottom(Pixels(0.0))
            .width(Stretch(1.0))
            .height(Auto)
            .gap(Pixels(6.0));

            // Sidechain-analysis suggestion strip, built only while this
            // band has a suggestion waiting to be applied.
            {
                let suggestion = $suggestion;
                Binding::new(cx, suggestion, move |cx| {
                    let Some(s) = suggestion.get() else {
                        return;
                    };
                    HStack::new(cx, |cx| {
                        Label::new(cx, spectral::suggestion_text(&s))
                            .class("dyneq-suggestion-text")
                            .height(Pixels(16.0))
                            .width(Stretch(1.0))
                            .top(Pixels(0.0))
                            .bottom(Pixels(0.0));
                        VStack::new(cx, |cx| {
                            Label::new(cx, "USE")
                                .class("dyneq-use-btn-label")
                                .height(Pixels(12.0))
                                .width(Stretch(1.0))
                                .on_press(|cx| {
                                    cx.emit(AppEvent::ApplySuggestion { band: $band_idx })
                                });
                        })
                        .class("dyneq-use-btn")
                        .on_press(|cx| cx.emit(AppEvent::ApplySuggestion { band: $band_idx }))
                        .cursor(CursorIcon::Hand)
                        .width(Pixels(40.0))
                        .height(Pixels(16.0))
                        .top(Pixels(0.0))
                        .bottom(Pixels(0.0));
                    })
                    .class("dyneq-suggestion-strip")
                    .width(Stretch(1.0))
                    .height(Auto)
                    .gap(Pixels(6.0))
                    .top(Pixels(0.0))
                    .bottom(Pixels(0.0));
                });
            }

            // Tier 1 — always visible: MODE, then FREQ / THRESH / GAIN knobs
            dyneq_slider!(cx, "MODE", "dyneq_band1_mode", |p| &p.dynamic_eq.$mode);
            components::module_row(cx, |cx| {
                let params = cx.data::<Data>().params.clone();
                components::create_fader(
                    cx,
                    "THRESH",
                    "dyneq_band1_threshold",
                    crate::fader::FaderShape::Short,
                    crate::fader::FaderCap::Black,
                    &params,
                    |p| &p.dynamic_eq.$thresh,
                );
                components::create_knob(
                    cx,
                    "FREQ",
                    "dyneq_band1_freq",
                    crate::knob::KnobKind::Teal,
                    &params,
                    |p| &p.dynamic_eq.$freq,
                );
                components::create_fader(
                    cx,
                    "GAIN",
                    "dyneq_band1_gain",
                    crate::fader::FaderShape::Short,
                    crate::fader::FaderCap::Black,
                    &params,
                    |p| &p.dynamic_eq.$gain,
                );
            });
            {
                let params = cx.data::<Data>().params.clone();
                let aids = cx.data::<Data>().aids;
                DynEqTriggerBar::new(cx, $gr_data.clone(), params, $band_idx)
                    .height(Pixels(3.0))
                    .width(Stretch(1.0))
                    .top(Pixels(2.0))
                    .bottom(Pixels(0.0))
                    .display(unless_ears_only(aids));
            }

            // Tier 2 — conditionally built when band is expanded.
            // Uses Binding::new rather than .display() because .display(lens.map(...))
            // reliably shows elements but does not reliably re-hide them in vizia 0.3.
            // Binding destroys and rebuilds its subtree on every gen change, guaranteeing
            // the correct show/hide state in both directions.
            {
                let expand_arc_tier2 = cx.data::<Data>().dyneq_band_expand.clone();
                let dyneq_expand_gen_signal = cx.data::<Data>().dyneq_expand_gen;
                let params_gen_signal = cx.data::<Data>().params_gen;
                let link_params = cx.data::<Data>().params.clone();
                let linked = Memo::<bool>::new(move |_| {
                    params_gen_signal.get();
                    link_params.dynamic_eq.$link.value()
                });
                Binding::new(cx, dyneq_expand_gen_signal, move |cx| {
                    if expand_arc_tier2[$band_idx].load(Ordering::Relaxed) {
                        VStack::new(cx, |cx| {
                            components::module_row(cx, |cx| {
                                let params = cx.data::<Data>().params.clone();
                                components::create_knob(
                                    cx,
                                    "RATIO",
                                    "dyneq_band1_ratio",
                                    crate::knob::KnobKind::Hex,
                                    &params,
                                    |p| &p.dynamic_eq.$ratio,
                                );
                                components::create_knob(
                                    cx,
                                    "Q",
                                    "dyneq_band1_q",
                                    crate::knob::KnobKind::Hex,
                                    &params,
                                    |p| &p.dynamic_eq.$q,
                                );
                                components::create_knob(
                                    cx,
                                    "RANGE",
                                    "dyneq_band1_range",
                                    crate::knob::KnobKind::Hex,
                                    &params,
                                    |p| &p.dynamic_eq.$range,
                                );
                            });
                            components::module_row(cx, |cx| {
                                let params = cx.data::<Data>().params.clone();
                                components::create_knob(
                                    cx,
                                    "ATTACK",
                                    "dyneq_band1_attack",
                                    crate::knob::KnobKind::Hex,
                                    &params,
                                    |p| &p.dynamic_eq.$atk,
                                );
                                components::create_knob(
                                    cx,
                                    "RELEASE",
                                    "dyneq_band1_release",
                                    crate::knob::KnobKind::Hex,
                                    &params,
                                    |p| &p.dynamic_eq.$rel,
                                );
                                VStack::new(cx, |cx| {
                                    components::create_knob(
                                        cx,
                                        "DET FREQ",
                                        "dyneq_band1_detector_freq",
                                        crate::knob::KnobKind::Hex,
                                        &params,
                                        |p| &p.dynamic_eq.$det_freq,
                                    );
                                })
                                .width(Stretch(1.0))
                                .height(Auto)
                                .top(Pixels(0.0))
                                .bottom(Pixels(0.0))
                                .toggle_class("dyneq-dimmed", linked.map(|l| *l));
                            });
                            VStack::new(cx, |cx| {
                                let params = cx.data::<Data>().params.clone();
                                components::create_dyneq_bool_button(
                                    cx,
                                    "LINK",
                                    "dyneq_band1_detector_link",
                                    &params,
                                    |p| &p.dynamic_eq.$link,
                                );
                            })
                            .width(Pixels(44.0))
                            .height(Auto)
                            .top(Pixels(0.0))
                            .bottom(Pixels(0.0));
                        })
                        .width(Stretch(1.0))
                        .height(Auto)
                        .gap(Pixels(DYNEQ_ROW_GAP_PX))
                        .top(Pixels(0.0))
                        .bottom(Pixels(0.0));
                    }
                });
            }
        })
        .class("dyneq-band-col")
        .height(Auto)
        .width(Stretch(1.0))
        .gap(Pixels(DYNEQ_ROW_GAP_PX))
        .top(Pixels(0.0))
        .bottom(Pixels(0.0))
    };
}

// ============================================================================

/// Full-screen DynEQ back view: real-time spectral analyzer + horizontal 4-band editor.
/// Clicking "◀ STRIP VIEW" flips back to the front.
fn build_dyneq_back_view(
    cx: &mut Context,
    spectrum_data: Arc<spectral::SpectrumData>,
    spectrum_sample_rate: Arc<spectral::LevelMeterData>,
    analysis_result: Arc<spectral::AnalysisResult>,
    gr_data: Arc<spectral::GainReductionData>,
) {
    let dyneq_open_signal = cx.data::<Data>().dyneq_open;
    let shown = dyneq_open_signal.map(|o| if *o { Display::Flex } else { Display::None });
    build_back_view(cx, DYNEQ_VIEW, shown, move |cx| {
        // Per-band analysis suggestion still waiting to be applied; set by the header's poll
        // timer, read by each band column's suggestion strip.
        #[cfg(feature = "dynamic_eq")]
        let suggestion_signals: [Signal<Option<spectral::BandSuggestion>>; 4] =
            std::array::from_fn(|_| Signal::new(None));

        // ── Back-view header ──────────────────────────────────────────────────
        HStack::new(cx, |cx| {
            // Back button
            VStack::new(cx, |cx| {
                HStack::new(cx, |cx| {
                    // on_press attached to the icon and label too — vizia's
                    // on_press only fires on the deepest hovered view.
                    Icon::new(
                        cx,
                        IconKind::ChevronLeft,
                        vg::Color::from_argb(255, 102, 204, 102),
                    )
                    .width(Pixels(11.0))
                    .height(Pixels(11.0))
                    .on_press(|cx| cx.emit(AppEvent::CloseDynEq));
                    Label::new(cx, "STRIP VIEW")
                        .class("dyneq-back-btn-label")
                        .on_press(|cx| cx.emit(AppEvent::CloseDynEq));
                })
                .alignment(Alignment::Center)
                .height(Pixels(16.0))
                .width(Stretch(1.0));
            })
            .class("dyneq-back-btn")
            .on_press(|cx| cx.emit(AppEvent::CloseDynEq))
            .cursor(CursorIcon::Hand)
            .height(Pixels(32.0))
            .width(Pixels(140.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0));

            Label::new(cx, "DYNAMIC EQ")
                .class("dyneq-back-title")
                .height(Pixels(28.0))
                .top(Pixels(0.0))
                .bottom(Pixels(0.0));

            #[cfg(feature = "dynamic_eq")]
            {
                // Same LED convention as the front-panel module strip:
                // green = active, dark = bypassed.
                let params = cx.data::<Data>().params.clone();
                components::create_active_led_button(cx, "dyneq_bypass", &params, |p| {
                    &p.dynamic_eq.dyneq_bypass
                });

                // Band EQ and SOLO are silent while bypassed — say so.
                let params_gen_signal = cx.data::<Data>().params_gen;
                let bypassed = Memo::<bool>::new(move |_| {
                    params_gen_signal.get();
                    params.dynamic_eq.dyneq_bypass.value()
                });
                Label::new(cx, "BYPASSED — CLICK ACTIVE TO HEAR BANDS / SOLO")
                    .class("dyneq-bypassed-badge")
                    .height(Pixels(28.0))
                    .top(Pixels(0.0))
                    .bottom(Pixels(0.0))
                    .display(bypassed.map(|b| if *b { Display::Flex } else { Display::None }));
            }

            // ── Sidechain masking analysis controls ──────────────────────────
            // ANALYZE SC starts a learning window on the audio thread; APPLY
            // ALL programs every suggested band (each band column also has
            // its own USE). A polling timer mirrors the shared status into
            // the status line, the button classes and the per-band
            // suggestion signals. It must stay the editor's only vizia
            // timer: `start_timer` hangs the host when another timer runs.
            #[cfg(feature = "dynamic_eq")]
            {
                const POLL_INTERVAL: Duration = Duration::from_millis(100);
                const TIMEOUT_TICKS: u32 = 20;

                let status_text = Signal::new(spectral::analysis_status_text(
                    spectral::AnalysisStatus::Idle,
                    false,
                    0.0,
                    0,
                    0,
                ));
                let apply_ready = Signal::new(false);
                let learning = Signal::new(false);
                let poll_result = analysis_result.clone();
                let pending_ticks = std::cell::Cell::new(0_u32);
                let poll = cx.add_timer(POLL_INTERVAL, None, move |_, action| {
                    if !matches!(action, TimerAction::Tick(_)) {
                        return;
                    }
                    let status = poll_result.status();
                    pending_ticks.set(if status == spectral::AnalysisStatus::Pending {
                        pending_ticks.get().saturating_add(1)
                    } else {
                        0
                    });
                    let timed_out = pending_ticks.get() > TIMEOUT_TICKS;
                    let applied = poll_result.applied_bands.load(Ordering::Relaxed);
                    let showing = matches!(
                        status,
                        spectral::AnalysisStatus::Ready | spectral::AnalysisStatus::Applied
                    );
                    let (mut suggested, mut unapplied) = (0_usize, 0_usize);
                    for (b, (signal, slot)) in suggestion_signals
                        .iter()
                        .zip(&poll_result.suggestions)
                        .enumerate()
                    {
                        let suggestion = slot.load().filter(|_| showing);
                        suggested += usize::from(suggestion.is_some());
                        let waiting = suggestion.filter(|_| applied & (1 << b) == 0);
                        unapplied += usize::from(waiting.is_some());
                        if signal.get() != waiting {
                            signal.set(waiting);
                        }
                    }
                    let text = spectral::analysis_status_text(
                        status,
                        timed_out,
                        poll_result.progress(),
                        suggested,
                        applied,
                    );
                    if status_text.get() != text {
                        status_text.set(text);
                    }
                    let ready = unapplied > 0;
                    if apply_ready.get() != ready {
                        apply_ready.set(ready);
                    }
                    let busy = !timed_out
                        && matches!(
                            status,
                            spectral::AnalysisStatus::Pending
                                | spectral::AnalysisStatus::Learning
                                | spectral::AnalysisStatus::Finalizing
                        );
                    if learning.get() != busy {
                        learning.set(busy);
                    }
                });
                cx.start_timer(poll);

                dyneq_slider!(cx, "DETECT", "dyneq_detect_mode", |p| &p
                    .dynamic_eq
                    .dyneq_detect_mode)
                .width(Pixels(90.0));

                // on_press is attached to both the label and the parent
                // VStack: vizia's on_press only fires on the deepest hovered
                // view, and the label fills the whole clickable area.
                VStack::new(cx, |cx| {
                    Label::new(cx, "ANALYZE SC")
                        .class("dyneq-auto-btn-label")
                        .height(Pixels(14.0))
                        .width(Stretch(1.0))
                        .on_press(|cx| cx.emit(AppEvent::RequestAnalysis));
                })
                .class("dyneq-auto-btn")
                .toggle_class("learning", learning.map(|l| *l))
                .on_press(|cx| cx.emit(AppEvent::RequestAnalysis))
                .cursor(CursorIcon::Hand)
                .height(Pixels(32.0))
                .width(Pixels(110.0))
                .top(Pixels(0.0))
                .bottom(Pixels(0.0));

                VStack::new(cx, |cx| {
                    Label::new(cx, "APPLY ALL")
                        .class("dyneq-apply-btn-label")
                        .height(Pixels(14.0))
                        .width(Stretch(1.0))
                        .on_press(|cx| cx.emit(AppEvent::ApplyAllSuggestions));
                })
                .class("dyneq-apply-btn")
                .toggle_class("ready", apply_ready.map(|r| *r))
                .on_press(|cx| cx.emit(AppEvent::ApplyAllSuggestions))
                .cursor(CursorIcon::Hand)
                .height(Pixels(32.0))
                .width(Pixels(120.0))
                .top(Pixels(0.0))
                .bottom(Pixels(0.0));

                Label::new(cx, status_text.map(|t| t.clone()))
                    .class("dyneq-analysis-status")
                    .height(Pixels(32.0))
                    .width(Stretch(1.0))
                    .top(Pixels(0.0))
                    .bottom(Pixels(0.0));
            }
        })
        .height(Auto)
        .width(Stretch(1.0))
        .gap(Pixels(12.0))
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));

        #[cfg(feature = "dynamic_eq")]
        trim::build_trims(
            cx,
            crate::module_type_index(ModuleType::DynamicEQ),
            module_type_to_theme(ModuleType::DynamicEQ).accent_color(),
        );

        // ── Real-time spectral analyzer with masking overlay ──────────────────
        // The only Stretch item in the back view: it takes whatever height the
        // header and the content-sized band row leave, shrinking when bands
        // are expanded. SpectrumCanvas::draw reads cx.bounds() every frame.
        // min_height guards against the canvas disappearing on very short
        // windows.
        #[cfg(feature = "dynamic_eq")]
        let band_gr_data = gr_data.clone();
        let params = cx.data::<Data>().params.clone();
        let aids = cx.data::<Data>().aids;
        SpectrumCanvas::new(
            cx,
            params,
            spectrum_data,
            spectrum_sample_rate,
            analysis_result,
            gr_data,
        )
        .class("dyneq-spectrum")
        .display(unless_ears_only(aids))
        .height(Stretch(1.0))
        .min_height(Pixels(180.0))
        .width(Stretch(1.0))
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));

        // ── 4-band horizontal editor ──────────────────────────────────────────
        #[cfg(feature = "dynamic_eq")]
        // height(Auto): the row is as tall as its tallest (possibly expanded)
        // band column; columns top-align so collapsed bands don't float.
        HStack::new(cx, |cx| {
            dyneq_band_col!(
                cx,
                "BAND 1 — LOW",
                dyneq_band1_enabled,
                dyneq_band1_solo,
                dyneq_band1_freq,
                dyneq_band1_threshold,
                dyneq_band1_ratio,
                dyneq_band1_q,
                dyneq_band1_mode,
                dyneq_band1_attack,
                dyneq_band1_release,
                dyneq_band1_gain,
                dyneq_band1_range,
                dyneq_band1_detector_link,
                dyneq_band1_detector_freq,
                band_gr_data,
                suggestion_signals[0],
                0
            );

            dyneq_band_col!(
                cx,
                "BAND 2 — LOW MID",
                dyneq_band2_enabled,
                dyneq_band2_solo,
                dyneq_band2_freq,
                dyneq_band2_threshold,
                dyneq_band2_ratio,
                dyneq_band2_q,
                dyneq_band2_mode,
                dyneq_band2_attack,
                dyneq_band2_release,
                dyneq_band2_gain,
                dyneq_band2_range,
                dyneq_band2_detector_link,
                dyneq_band2_detector_freq,
                band_gr_data,
                suggestion_signals[1],
                1
            );

            dyneq_band_col!(
                cx,
                "BAND 3 — HIGH MID",
                dyneq_band3_enabled,
                dyneq_band3_solo,
                dyneq_band3_freq,
                dyneq_band3_threshold,
                dyneq_band3_ratio,
                dyneq_band3_q,
                dyneq_band3_mode,
                dyneq_band3_attack,
                dyneq_band3_release,
                dyneq_band3_gain,
                dyneq_band3_range,
                dyneq_band3_detector_link,
                dyneq_band3_detector_freq,
                band_gr_data,
                suggestion_signals[2],
                2
            );

            dyneq_band_col!(
                cx,
                "BAND 4 — HIGH",
                dyneq_band4_enabled,
                dyneq_band4_solo,
                dyneq_band4_freq,
                dyneq_band4_threshold,
                dyneq_band4_ratio,
                dyneq_band4_q,
                dyneq_band4_mode,
                dyneq_band4_attack,
                dyneq_band4_release,
                dyneq_band4_gain,
                dyneq_band4_range,
                dyneq_band4_detector_link,
                dyneq_band4_detector_freq,
                band_gr_data,
                suggestion_signals[3],
                3
            );
        })
        .height(Auto)
        .width(Stretch(1.0))
        .alignment(Alignment::TopLeft)
        .gap(Pixels(12.0))
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));

        #[cfg(not(feature = "dynamic_eq"))]
        Label::new(cx, "enable dynamic_eq feature to use this module").class("module-type");
    });
}

/// A back view's style class, and the shortest it lays out. In a window too short for that, it
/// scrolls.
struct BackView {
    class: &'static str,
    min_height: f32,
}

const DYNEQ_VIEW: BackView = BackView {
    class: "dyneq-back-view",
    min_height: 710.0,
};

/// Taller than the Dynamic EQ view: its graph and meters sit above the fader columns.
const SHEEN_VIEW: BackView = BackView {
    class: "sheen-back-view",
    min_height: 760.0,
};

/// A full-screen view that covers the rack while `shown`.
fn build_back_view(
    cx: &mut Context,
    view: BackView,
    shown: impl Res<Display> + 'static,
    content: impl FnOnce(&mut Context) + 'static,
) {
    ScrollView::new(cx, move |cx| {
        crate::pan_row::PanContent::new(cx, content)
            .class(view.class)
            .height(Stretch(1.0))
            .min_height(Pixels(view.min_height))
            .width(Stretch(1.0))
            .gap(Pixels(12.0))
            .padding(Pixels(16.0));
    })
    .class("back-scroll")
    .height(Stretch(1.0))
    .width(Stretch(1.0))
    .display(shown);
}

// ============================================================================
// Sheen Back View — five sliders behind the brass plate
// ============================================================================

/// Sheen back view. Header (BACK pill + brass SHEEN wordmark + master
/// bypass + RESTORE FACTORY) sits above five vertical slider columns
/// (BODY / PRESENCE / AIR / WARMTH / WIDTH), each with its own per-stage
/// bypass. Brass theme throughout to match the front-panel plate.
fn build_sheen_back_view(cx: &mut Context, sample_rate: Arc<spectral::LevelMeterData>) {
    let sheen_open_signal = cx.data::<Data>().sheen_open;
    let shown = sheen_open_signal.map(|o| if *o { Display::Flex } else { Display::None });
    build_back_view(cx, SHEEN_VIEW, shown, move |cx| {
        // ── Header row: back button + wordmark ─────────────────────────
        HStack::new(cx, |cx| {
            VStack::new(cx, |cx| {
                HStack::new(cx, |cx| {
                    // on_press attached to the icon and label too — vizia's
                    // on_press only fires on the deepest hovered view.
                    Icon::new(
                        cx,
                        IconKind::ChevronLeft,
                        vg::Color::from_argb(255, 232, 200, 120),
                    )
                    .width(Pixels(11.0))
                    .height(Pixels(11.0))
                    .on_press(|cx| cx.emit(AppEvent::CloseSheen));
                    Label::new(cx, "STRIP VIEW")
                        .class("sheen-back-btn-label")
                        .on_press(|cx| cx.emit(AppEvent::CloseSheen));
                })
                .alignment(Alignment::Center)
                .height(Pixels(16.0))
                .width(Stretch(1.0));
            })
            .class("sheen-back-btn")
            .on_press(|cx| cx.emit(AppEvent::CloseSheen))
            .cursor(CursorIcon::Hand)
            .height(Pixels(32.0))
            .width(Pixels(140.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0));

            Label::new(cx, "SHEEN")
                .class("sheen-back-title")
                .height(Pixels(28.0))
                .top(Pixels(0.0))
                .bottom(Pixels(0.0));

            // Right-side spacer — pushes the master strip below it.
            Label::new(cx, "").width(Stretch(1.0)).height(Pixels(1.0));
        })
        .height(Pixels(40.0))
        .width(Stretch(1.0))
        .gap(Pixels(12.0))
        .alignment(Alignment::Center);

        // ── Master strip: bypass + restore ─────────────────────────────
        HStack::new(cx, |cx| {
            VStack::new(cx, |cx| {
                Label::new(cx, "MASTER BYPASS")
                    .class("param-label")
                    .height(Pixels(14.0))
                    .width(Stretch(1.0));
                let params = cx.data::<Data>().params.clone();
                components::attach_tooltip(
                    components::wheel_free_button(cx, &params.sheen.sheen_bypass)
                        .class("sheen-master-bypass")
                        .height(Pixels(32.0))
                        .width(Stretch(1.0)),
                    "sheen_bypass",
                );
            })
            .height(Auto)
            .width(Pixels(180.0))
            .gap(Pixels(4.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0));

            // Spacer takes the rest so RESTORE FACTORY sits at the right.
            Label::new(cx, "").width(Stretch(1.0)).height(Pixels(1.0));

            VStack::new(cx, |cx| {
                Label::new(cx, "")
                    .class("param-label")
                    .height(Pixels(14.0))
                    .width(Stretch(1.0));
                HStack::new(cx, |cx| {
                    // on_press attached to the icon and label too — vizia's
                    // on_press only fires on the deepest hovered view.
                    Icon::new(
                        cx,
                        IconKind::Restore,
                        vg::Color::from_argb(255, 200, 160, 74),
                    )
                    .width(Pixels(12.0))
                    .height(Pixels(12.0))
                    .on_press(|cx| cx.emit(AppEvent::RestoreSheenFactory));
                    Label::new(cx, "RESTORE FACTORY")
                        .class("sheen-restore-label")
                        .on_press(|cx| cx.emit(AppEvent::RestoreSheenFactory));
                })
                .class("sheen-restore-btn")
                .alignment(Alignment::Center)
                .gap(Pixels(6.0))
                .height(Pixels(32.0))
                .width(Stretch(1.0));
            })
            .on_press(|cx| cx.emit(AppEvent::RestoreSheenFactory))
            .cursor(CursorIcon::Hand)
            .height(Auto)
            .width(Pixels(180.0))
            .gap(Pixels(4.0))
            .top(Pixels(0.0))
            .bottom(Pixels(0.0));
        })
        .height(Auto)
        .width(Stretch(1.0))
        .gap(Pixels(12.0))
        .alignment(Alignment::Center);

        // ── Graph: the BODY/PRESENCE/AIR curve over the audio through ───
        // Sheen. WARMTH has its own saturation meter in its column below.
        meter_aid(cx, SHEEN_CODE, |cx| {
            let data = cx.data::<Data>();
            let (params, taps) = (data.params.clone(), data.taps.clone());
            let curve = EqCurve::sheen(&params);
            SpectrumGraph::new(
                cx,
                taps,
                sample_rate.clone(),
                Color::rgb(200, 160, 74),
                Some(curve),
            )
            .height(Pixels(170.0))
            .width(Stretch(1.0));
            Label::new(
                cx,
                "colour: settings  \u{b7}  grey: audio  \u{b7}  lines 6 dB apart",
            )
            .class("graph-legend")
            .height(Pixels(14.0))
            .width(Stretch(1.0));
        });
        trim::build_trims(cx, SHEEN_CODE, Color::rgb(200, 160, 74));

        // ── Five slider columns ────────────────────────────────────────
        // Each column shares the same vertical layout: stage label →
        // ParamSlider → per-stage bypass. ParamSlider in this version
        // renders horizontally; we lay them out in their own rows so the
        // visual grouping per stage stays cohesive even though the slider
        // glyph itself is horizontal.
        HStack::new(cx, |cx| {
            sheen_stage_column(cx, "BODY", "100 Hz", true);
            sheen_stage_column(cx, "PRESENCE", "3 kHz", false);
            sheen_stage_column(cx, "AIR", "14 kHz", false);
            sheen_stage_column(cx, "WARMTH", "Inflator", false);
            sheen_stage_column(cx, "WIDTH", "M/S", false);
        })
        .height(Stretch(1.0))
        .width(Stretch(1.0))
        .gap(Pixels(12.0))
        .top(Pixels(0.0))
        .bottom(Pixels(0.0));
    });
}

/// One vertical column for a Sheen stage. The `is_first` flag decides which
/// concrete param accessors to bind — Rust closures can't be polymorphic
/// over field selectors so we dispatch by string match. Adding a stage
/// later means adding a branch here, not refactoring the whole layout.
fn sheen_stage_column(cx: &mut Context, name: &'static str, sub: &'static str, _is_first: bool) {
    VStack::new(cx, |cx| {
        // Stage header: large brass-typography name + small unit hint.
        Label::new(cx, name)
            .class("sheen-stage-name")
            .height(Pixels(22.0))
            .width(Stretch(1.0));
        Label::new(cx, sub)
            .class("sheen-stage-sub")
            .height(Pixels(14.0))
            .width(Stretch(1.0));

        // Param slider + per-stage bypass — branched by stage name. Each
        // branch wires both the value param and the corresponding bypass
        // param so the two sliders below stay in sync visually.
        let params = cx.data::<Data>().params.clone();
        match name {
            "BODY" => {
                components::create_fader(
                    cx,
                    "GAIN",
                    "sheen_body_db",
                    crate::fader::FaderShape::Tall,
                    crate::fader::FaderCap::Ivory,
                    &params,
                    |p| &p.sheen.sheen_body_db,
                );
                components::attach_tooltip(
                    components::wheel_free_button(cx, &params.sheen.sheen_body_bypass)
                        .class("sheen-stage-bypass")
                        .height(Pixels(24.0))
                        .width(Stretch(1.0)),
                    "sheen_body_bypass",
                );
            }
            "PRESENCE" => {
                components::create_fader(
                    cx,
                    "GAIN",
                    "sheen_presence_db",
                    crate::fader::FaderShape::Tall,
                    crate::fader::FaderCap::Ivory,
                    &params,
                    |p| &p.sheen.sheen_presence_db,
                );
                components::attach_tooltip(
                    components::wheel_free_button(cx, &params.sheen.sheen_presence_bypass)
                        .class("sheen-stage-bypass")
                        .height(Pixels(24.0))
                        .width(Stretch(1.0)),
                    "sheen_presence_bypass",
                );
            }
            "AIR" => {
                components::create_fader(
                    cx,
                    "GAIN",
                    "sheen_air_db",
                    crate::fader::FaderShape::Tall,
                    crate::fader::FaderCap::Ivory,
                    &params,
                    |p| &p.sheen.sheen_air_db,
                );
                components::attach_tooltip(
                    components::wheel_free_button(cx, &params.sheen.sheen_air_bypass)
                        .class("sheen-stage-bypass")
                        .height(Pixels(24.0))
                        .width(Stretch(1.0)),
                    "sheen_air_bypass",
                );
            }
            "WARMTH" => {
                components::create_fader(
                    cx,
                    "AMOUNT",
                    "sheen_warmth",
                    crate::fader::FaderShape::Tall,
                    crate::fader::FaderCap::Ivory,
                    &params,
                    |p| &p.sheen.sheen_warmth,
                );
                components::attach_tooltip(
                    components::wheel_free_button(cx, &params.sheen.sheen_warmth_bypass)
                        .class("sheen-stage-bypass")
                        .height(Pixels(24.0))
                        .width(Stretch(1.0)),
                    "sheen_warmth_bypass",
                );
                // Inline saturation meter (issue #22).
                meter_aid(cx, SHEEN_CODE, |cx| {
                    LevelMeterBar::new(
                        cx,
                        cx.data::<Data>().sheen_sat_data.clone(),
                        0.0,
                        0.5,
                        (220, 232, 200, 120),
                    )
                    .height(Pixels(14.0))
                    .width(Stretch(1.0));
                });
            }
            "WIDTH" => {
                components::create_fader(
                    cx,
                    "AMOUNT",
                    "sheen_width",
                    crate::fader::FaderShape::Tall,
                    crate::fader::FaderCap::Ivory,
                    &params,
                    |p| &p.sheen.sheen_width,
                );
                components::attach_tooltip(
                    components::wheel_free_button(cx, &params.sheen.sheen_width_bypass)
                        .class("sheen-stage-bypass")
                        .height(Pixels(24.0))
                        .width(Stretch(1.0)),
                    "sheen_width_bypass",
                );
            }
            _ => {}
        }
    })
    .class("sheen-stage-column")
    .height(Stretch(1.0))
    .width(Stretch(1.0))
    .gap(Pixels(8.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

fn build_transformer_controls(cx: &mut Context) {
    VStack::new(cx, |cx| {
        // ── Inline saturation meter (issue #22) ──────────────────────────────
        meter_aid(
            cx,
            crate::module_type_index(ModuleType::Transformer),
            |cx| {
                components::module_section(cx, "SATURATION", |cx| {
                    LevelMeterBar::new(
                        cx,
                        cx.data::<Data>().transformer_sat_data.clone(),
                        0.0,
                        0.5,
                        (220, 200, 80, 60),
                    )
                    .height(Pixels(14.0))
                    .width(Stretch(1.0));
                });
            },
        );
        // Model + compression on one row
        components::module_row(cx, |cx| {
            components::create_param_slider(
                cx,
                "MODEL",
                "transformer_model",
                &cx.data::<Data>().params.clone(),
                |p| &p.transformer.transformer_model,
            );
            components::create_knob(
                cx,
                "COMP",
                "transformer_compression",
                crate::knob::KnobKind::Oxide,
                &cx.data::<Data>().params.clone(),
                |p| &p.transformer.transformer_compression,
            );
        });
        // Input stage: drive + saturation paired
        components::module_section(cx, "INPUT", |cx| {
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "DRIVE",
                    "transformer_input_drive",
                    crate::knob::KnobKind::Davies,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.transformer.transformer_input_drive,
                );
                components::create_knob(
                    cx,
                    "SAT",
                    "transformer_input_saturation",
                    crate::knob::KnobKind::Davies,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.transformer.transformer_input_saturation,
                );
            });
        });
        // Output stage: drive + saturation paired
        components::module_section(cx, "OUTPUT", |cx| {
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "DRIVE",
                    "transformer_output_drive",
                    crate::knob::KnobKind::Davies,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.transformer.transformer_output_drive,
                );
                components::create_knob(
                    cx,
                    "SAT",
                    "transformer_output_saturation",
                    crate::knob::KnobKind::Davies,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.transformer.transformer_output_saturation,
                );
            });
        });
        // Tone shaping: low/high response
        components::module_section(cx, "TONE", |cx| {
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "LOW",
                    "transformer_low_response",
                    crate::knob::KnobKind::Oxide,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.transformer.transformer_low_response,
                );
                components::create_knob(
                    cx,
                    "HIGH",
                    "transformer_high_response",
                    crate::knob::KnobKind::Oxide,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.transformer.transformer_high_response,
                );
            });
        });
    })
    .gap(Pixels(4.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

fn build_punch_controls(cx: &mut Context) {
    #[cfg(feature = "punch")]
    VStack::new(cx, |cx| {
        meter_aid(cx, crate::module_type_index(ModuleType::Punch), |cx| {
            components::module_section(cx, "TRUE PEAK", |cx| {
                let true_peak_data = cx.data::<Data>().true_peak_data.clone();
                PunchTruePeakMeter::new(cx, true_peak_data)
                    .class("punch-true-peak-meter")
                    .height(Pixels(20.0))
                    .width(Stretch(1.0));
            });
            // ── Inline saturation meter (issue #22) — Punch's clip/transient ────
            // activity proxy, reused per the DoD's Punch saturation-meter mapping.
            components::module_section(cx, "SATURATION", |cx| {
                LevelMeterBar::new(
                    cx,
                    cx.data::<Data>().punch_sat_data.clone(),
                    0.0,
                    1.0,
                    (220, 0, 160, 255),
                )
                .height(Pixels(14.0))
                .width(Stretch(1.0));
            });
        });
        components::module_section(cx, "CLIPPER", |cx| {
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "THRESH",
                    "punch_threshold",
                    crate::knob::KnobKind::Crimson,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_threshold,
                );
                components::create_knob(
                    cx,
                    "SOFT",
                    "punch_softness",
                    crate::knob::KnobKind::Crimson,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_softness,
                );
            });
            components::module_row(cx, |cx| {
                components::create_param_slider(
                    cx,
                    "MODE",
                    "punch_clip_mode",
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_clip_mode,
                );
                components::create_param_slider(
                    cx,
                    "OVSMP",
                    "punch_oversampling",
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_oversampling,
                );
            });
        });
        components::module_section(cx, "TRANSIENTS", |cx| {
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "ATTACK",
                    "punch_attack",
                    crate::knob::KnobKind::Crimson,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_attack,
                );
                components::create_knob(
                    cx,
                    "SUSTAIN",
                    "punch_sustain",
                    crate::knob::KnobKind::Crimson,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_sustain,
                );
                components::create_knob(
                    cx,
                    "SENS",
                    "punch_sensitivity",
                    crate::knob::KnobKind::Crimson,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_sensitivity,
                );
            });
        });
        components::module_section(cx, "OUTPUT", |cx| {
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "IN",
                    "punch_input_gain",
                    crate::knob::KnobKind::Dual,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_input_gain,
                );
                components::create_knob(
                    cx,
                    "OUT",
                    "punch_output_gain",
                    crate::knob::KnobKind::Dual,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_output_gain,
                );
                components::create_knob(
                    cx,
                    "MIX",
                    "punch_mix",
                    crate::knob::KnobKind::Dual,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_mix,
                );
                components::create_knob(
                    cx,
                    "WET HPF",
                    "punch_wet_hpf",
                    crate::knob::KnobKind::Dual,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.punch.punch_wet_hpf_hz,
                );
            });
        });
    })
    .gap(Pixels(4.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

fn build_haas_controls(cx: &mut Context) {
    #[cfg(feature = "haas")]
    VStack::new(cx, |cx| {
        components::module_section(cx, "M/S GAIN", |cx| {
            components::module_row(cx, |cx| {
                components::create_fader(
                    cx,
                    "MID",
                    "haas_mid_gain",
                    crate::fader::FaderShape::Tall,
                    crate::fader::FaderCap::Black,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.haas.haas_mid_gain,
                );
                components::create_fader(
                    cx,
                    "SIDE",
                    "haas_side_gain",
                    crate::fader::FaderShape::Tall,
                    crate::fader::FaderCap::Ivory,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.haas.haas_side_gain,
                );
            });
        });
        components::module_section(cx, "COMB", |cx| {
            components::module_row(cx, |cx| {
                components::create_knob(
                    cx,
                    "DEPTH",
                    "haas_comb_depth",
                    crate::knob::KnobKind::Indigo,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.haas.haas_comb_depth,
                );
                components::create_knob(
                    cx,
                    "TIME",
                    "haas_comb_time",
                    crate::knob::KnobKind::Indigo,
                    &cx.data::<Data>().params.clone(),
                    |p| &p.haas.haas_comb_time,
                );
            });
            components::create_param_slider(
                cx,
                "MODE",
                "haas_comb_mode",
                &cx.data::<Data>().params.clone(),
                |p| &p.haas.haas_comb_mode,
            );
        });
        components::module_section(cx, "OUTPUT", |cx| {
            components::create_fader(
                cx,
                "MIX",
                "haas_mix",
                crate::fader::FaderShape::Wide,
                crate::fader::FaderCap::Black,
                &cx.data::<Data>().params.clone(),
                |p| &p.haas.haas_mix,
            );
        });
    })
    .gap(Pixels(4.0))
    .height(Auto)
    .width(Stretch(1.0))
    .top(Pixels(0.0))
    .bottom(Pixels(0.0));
}

#[cfg(test)]
mod drag_distance_tests {
    use super::{drag_distance, DRAG_DISTANCE_PX};

    #[test]
    fn drag_distance_follows_the_window_scale() {
        assert_eq!(drag_distance(1.0), DRAG_DISTANCE_PX as u32);
        assert_eq!(drag_distance(1.5), 9);
        assert_eq!(drag_distance(2.0), 12);
    }

    #[test]
    fn drag_distance_is_never_zero() {
        // A zero distance would make every press a drag.
        assert!(drag_distance(0.0) >= 1);
        assert!(drag_distance(0.05) >= 1);
    }
}
