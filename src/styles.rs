// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
// src/styles.rs
// CSS styling for reusable components
//
// Type scale (roadmap v2.0 §4.4): headline/label roles use the primary
// scale `12 / 14 / 16 / 20 / 24px`; compact, information-dense roles (DynEQ
// band columns, sidebar rows, badges) use the micro scale `9 / 10 / 11px`
// where dropping below 12px is necessary to avoid overflow. Letter-spacing
// follows `0.5 / 0.8 / 1 / 1.5 / 2px`. The spacing grid is
// `4 / 8 / 12 / 16 / 24px`. `style_scale_tests` below enforces all three
// against every non-zoom-tier rule. The `.zoom-*` overrides are a separate,
// already-tuned display-scaling system and are intentionally exempt.

pub const COMPONENT_STYLES: &str = r#"

/* ── Base & root ───────────────────────────────────────────────────────────
   Depth-layered surface model:
     • Desktop (deepest): #070a0e              — sits behind chassis
     • Chassis outer:     #0d1014 → #141820   — frames the whole plugin
     • Strip/scroll rail: #10141a → #161a22   — inset mid-tone rail
     • Module card:       tinted per-theme     — raised above the rail
     • Control backing:   #0f1319 inset        — reads as recessed

   vizia CSS does NOT reliably support: box-shadow, margin-bottom,
   transform:translateY(). Apparent "lighting" therefore comes from
   layered gradients, border-color tints, and contrast between adjacent
   surfaces. Darker inner + lighter outer = looks recessed; lighter inner
   + darker surround = looks raised. */

:root {
    font-family: "Noto Sans";
    background-color: #070a0e;
    color: #ffffff;
}

/* Lunchbox chassis styling — outermost frame */
.lunchbox-chassis {
    background-color: transparent;
    background-image: linear-gradient(160deg, #0f131a, #181d27 60%, #101418);
    border: 2px solid #2a2f38;
    border-radius: 10px;
}

.chassis-header {
    background-color: transparent;
    background-image: linear-gradient(180deg, #2d323c 0%, #24282f 35%, #1b1f27 75%, #151922 100%);
    border-bottom: 2px solid #373c46;
    border-top: 1px solid #4a5162;
    padding: 12px 12px;
    border-radius: 8px 8px 0 0;
    gap: 8px;
    alignment: center;
}

/* Brass plate — the brand mark IS the front-panel surface for the hidden
   Sheen module. The face is a raster image (src/ui_assets.rs, registered under
   the keys used below) stretched to the plate; `background-color` stays as the
   fallback if an image ever fails to decode. :hover swaps in the brighter
   variant; .brand-plate-active keeps the darker variant plus a bright border
   while the back view is open so users always know how to flip back.

   Padding MUST be the four longhands. With the `padding: 8px 12px` shorthand
   on this rule vizia painted nothing at all (no fill, border or image), so the
   plate was invisible; confirmed by toggling just that line in the standalone
   build. Cause unknown; other rules using the shorthand render fine. */
.brand-plate-brass {
    background-color: #c8a04a;
    background-image: url("brand_plate");
    background-size: 100% 100%;
    border: 2px solid #806020;
    border-radius: 4px;
    padding-top: 8px;
    padding-bottom: 8px;
    padding-left: 12px;
    padding-right: 12px;
}

.brand-plate-brass:hover {
    background-color: #e8c878;
    background-image: url("brand_plate_hover");
    border-color: #ffd870;
}

.brand-plate-active {
    background-color: #b89040;
    background-image: url("brand_plate_active");
    border-color: #ffd870;
}

/* Near-white so the brand name stays legible against the dark chassis
   background, not just against the brass fill (see commit history for
   the near-black color this replaced). */
.chassis-brand {
    font-size: 24px;
    font-weight: 800;
    color: #f0ead6;
    letter-spacing: 2px;
}

.chassis-title {
    font-size: 16px;
    font-weight: 700;
    color: #f0ead6;
}

.master-controls {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(20, 24, 32, 0.55), rgba(14, 17, 22, 0.6));
    padding: 8px 12px;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.04);
    alignment: center;
}

.master-label {
    font-size: 12px;
    font-weight: 600;
    color: #d0d8e0;
    text-transform: uppercase;
    letter-spacing: 1px;
    text-align: center;
}

/* Fixed IN / OUT gain columns at the two ends of the rack. */
.gain-strip {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(20, 23, 30, 0.6), rgba(14, 16, 22, 0.7));
    border: 1px solid rgba(255, 255, 255, 0.04);
    border-radius: 6px;
    padding: 8px 4px;
    gap: 8px;
}

.gain-strip-title {
    font-size: 12px;
    font-weight: 800;
    color: #d0d8e0;
    letter-spacing: 1.5px;
    text-align: center;
    height: 16px;
    width: 1s;
}

/* Strip scroll container — mid-tone rail between chassis and modules.
   Slight inset gradient + darker border reads as "recessed" beneath the
   raised modules above. */
.strip-scroll {
    background-color: transparent;
    background-image: linear-gradient(180deg, #0c0f14, #141821 60%, #191e27);
    border: 1px solid #252a32;
    border-radius: 8px;
}

/* vizia hides the handle until the rack is hovered and paints the track light,
   which reads as a dead bar with nothing to drag. */
.strip-scroll > scrollbar.horizontal {
    height: 12px;
    background-color: #0c0f14;
}

.strip-scroll > scrollbar.vertical,
.back-scroll > scrollbar.vertical {
    width: 12px;
    background-color: #0c0f14;
}

.strip-scroll > scrollbar > .thumb,
.back-scroll > scrollbar > .thumb {
    opacity: 1;
    background-color: #66748a;
}

/* vizia shows both bars when either direction overflows; show only the one with
   somewhere to go. */
.back-scroll > scrollbar.horizontal,
.strip-scroll.h-scroll > scrollbar.vertical,
.strip-scroll.v-scroll > scrollbar.horizontal {
    display: none;
}

.strip-scroll.v-scroll > scrollbar.vertical,
.strip-scroll.h-scroll > scrollbar.horizontal {
    display: flex;
}

/* Opaque fill is REQUIRED: ScrollView with transparent inner content causes
   Skia to composite translated text over stale pixels during horizontal
   scroll, producing a ghost/smear trail at the head and tail of the strip.
   Solid fill matches the .strip-scroll rail midpoint so the seam is invisible. */
.lunchbox-slots {
    padding: 16px;
    background-color: #141821;
    border-radius: 0;
}

.plugin-title {
    font-size: 24px;
    font-weight: 300;
    text-align: center;
    color: #ffffff;
    height: 40px;
    margin-bottom: 16px;
}

/* 500 Series Module Slots
   Each card sits above the strip rail. Per-theme .api5500-theme etc. rules
   override the background/border with tinted variants (see below). The base
   box-shadow-alike effect comes from:
     • thicker border (set inline in Rust) acts as an outer edge
     • inner gradient lighter-at-top for a subtle bevel
     • darker control-backing wells inside controls read as inset. */
.module-slot {
    border-radius: 8px;
    margin: 4px;
}

.module-header {
    text-align: center;
    padding-bottom: 4px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.12);
}

.module-name {
    font-size: 16px;
    font-weight: 700;
    color: #e0e0e0;
    letter-spacing: 1px;
    text-transform: uppercase;
}

.module-type {
    font-size: 14px;
    font-weight: 500;
    color: #b8b8b8;
    letter-spacing: 0.5px;
    text-transform: uppercase;
    margin-top: 4px;
}

.section-label {
    font-size: 12px;
    font-weight: 600;
    color: #c8c8c8;
    text-transform: uppercase;
    letter-spacing: 0.8px;
    text-align: center;
    margin-bottom: 4px;
}

/* Module section components - legacy support */
.module-section {
    background-color: #2a2a2a;
    border-radius: 8px;
    padding: 12px;
    margin: 4px;
    border: 1px solid #3a3a3a;
    transition: border-color 0.2s ease;
}

.module-section:hover {
    border-color: #4a4a4a;
}

.module-title {
    font-size: 16px;
    font-weight: 500;
    text-align: center;
    margin-bottom: 8px;
    text-transform: uppercase;
    letter-spacing: 0.5px;
}

.section-title {
    font-size: 12px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.8px;
    margin-bottom: 8px;
}

/* ── Module themes ─────────────────────────────────────────────────────────
   Cards sit above the strip rail. Tinted-dark gradients preserve the module
   color coding spec (EQ cyan, Comp orange, Pultec gold, DynEQ green,
   Transformer charcoal, Punch red) while keeping good contrast with controls
   that use a darker backing. No box-shadow (vizia-unsupported). Rust inline
   .border_color() and .background_color() override CSS; these rules mostly
   serve as a fallback and for the .module-title label tint. */

.api5500-theme {
    border: 3px solid #40a0d0 !important;
    background-image: url("api550_faceplate");
    background-size: 100% 100%;
}
.api5500-theme .module-title {
    color: #7fc8e8;
}

.buttercomp2-theme {
    border: 3px solid #ff9640 !important;
    background-image: url("buttercomp2_faceplate");
    background-size: 100% 100%;
}
.buttercomp2-theme .module-title {
    color: #ffb070;
}

.pultec-theme {
    border: 3px solid #ffd700 !important;
    background-image: url("pultec_faceplate");
    background-size: 100% 100%;
}
.pultec-theme .module-title {
    color: #ffe055;
}

.dynamic-eq-theme {
    border: 3px solid #66cc66 !important;
    background-image: url("dyneq_faceplate");
    background-size: 100% 100%;
}
.dynamic-eq-theme .module-title {
    color: #8fdf8f;
}

.transformer-theme {
    border: 3px solid #cc6633 !important;
    background-image: url("transformer_faceplate");
    background-size: 100% 100%;
}
.transformer-theme .module-title {
    color: #e08858;
}

.punch-theme {
    border: 3px solid #ff3344 !important;
    background-image: url("punch_faceplate");
    background-size: 100% 100%;
}
.punch-theme .module-title {
    color: #ff6b78;
}

.haas-theme {
    border: 3px solid #8ca0d2 !important;
    background-image: url("haas_faceplate");
    background-size: 100% 100%;
}
.haas-theme .module-title {
    color: #b4c0e4;
}

/* Signal flow indicator — subtle pill that blends into the chassis header
   gradient instead of reading as a separate framed block. */
.signal-flow-section {
    padding: 8px 8px;
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(14, 18, 23, 0.5), rgba(10, 13, 18, 0.55));
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.03);
}

.signal-flow-label {
    font-size: 11px;
    font-weight: 700;
    color: #8c98a8;
    text-transform: uppercase;
    letter-spacing: 1px;
}

/* ── Chain preset selector ─────────────────────────────────────────────────
   Compact horizontal button row inside the chassis header. Each button is
   a tag (3-char code) over a name. Visually borrows the zoom-btn aesthetic
   so the header reads as a unified control band, but with a slightly
   brighter accent on hover to invite experimentation. */

.chain-preset-btn {
    background-color: transparent;
    background-image: linear-gradient(180deg, #222730, #1b1f27);
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 4px;
    cursor: pointer;
    alignment: center;
    padding: 4px;
    gap: 1px;
    overflow: hidden;
}

.chain-preset-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(180deg, #2c3340, #242a36);
    border-color: rgba(180, 200, 255, 0.3);
}

.chain-preset-tag {
    font-size: 11px;
    font-weight: 800;
    color: #c0c8d4;
    letter-spacing: 1px;
    text-align: center;
    width: 1s;
    height: 14px;
}

.chain-preset-name {
    font-size: 9px;
    font-weight: 600;
    color: #8a929e;
    letter-spacing: 0.5px;
    text-transform: uppercase;
    text-align: center;
    text-wrap: false;
    text-overflow: ellipsis;
    width: 1s;
    height: 12px;
}

.chain-preset-btn:hover .chain-preset-tag {
    color: #ffffff;
}
.chain-preset-btn:hover .chain-preset-name {
    color: #c8d0dc;
}

/* ── Module trims ──────────────────────────────────────────────────────────
   Meters and faders share one dark strip, so they read on every faceplate. */
.trim-block {
    background-color: #0e1218;
    border-radius: 4px;
}
.trim-block .trim-side {
    font-size: 11px;
    color: #a0aab9;
    padding: 0px 4px;
}
.module-slot .trim-block .trim-value .knob-value,
.back-scroll .trim-block .trim-value .knob-value {
    font-size: 11px;
    color: #d0d8e0;
}
.trim-chip {
    font-size: 11px;
    font-weight: 700;
    color: #8a94a6;
    background-color: #1c222c;
    background-image: none;
    border: 1px solid #3a4250;
    border-radius: 4px;
    padding: 0px;
    alignment: center;
}
.trim-chip:hover {
    background-color: #28303c;
    background-image: none;
    border-color: #c8ccd4;
}
.trim-chip:checked,
.trim-chip:checked:hover {
    color: #0e1116;
    background-color: #ffd83a;
    background-image: none;
    border-color: #ffd83a;
}
.trim-chip-forced {
    color: #ffd83a;
}

/* The value under a control, which a double click lets you type over. */
.value-entry {
    border: 1px solid transparent;
    border-radius: 3px;
    min-height: 16px;
}
.value-entry.value-typing {
    border-color: #ffd83a;
}

/* ── Module view ──────────────────────────────────────────────────────────── */
.module-faceplate {
    border-radius: 8px;
}
.module-faceplate .knob-stack {
    width: 84px;
    height: 84px;
}
.module-faceplate .knob-stack.knob-scale-davies {
    width: 96px;
    height: 96px;
}
.detail-header .module-type {
    margin-top: 0px;
}
.detail-chip {
    width: auto;
    height: 28px;
    min-width: 64px;
    padding: 0px 8px;
    font-size: 11px;
    font-weight: 700;
    color: #d0d8e0;
    background-color: rgba(10, 13, 18, 0.7);
    background-image: none;
    border: 1px solid rgba(255, 255, 255, 0.18);
    border-radius: 4px;
    alignment: center;
}
.detail-chip:hover {
    background-color: rgba(60, 70, 90, 0.9);
    background-image: none;
}
.detail-chip-forced {
    color: #ffd83a;
}
.detail-graph {
    padding: 4px;
    background-color: rgba(10, 13, 18, 0.72);
    border-radius: 6px;
}

/* EXIT FOCUS pill in the chassis header. Sits beside the brand block while
   focus mode is active; matches the chain-preset button family but in an
   alert tone so it reads as "leave this mode". */
.exit-focus-btn {
    background-color: transparent;
    background-image: linear-gradient(180deg, #4a2018, #381610);
    border: 1px solid rgba(255, 140, 100, 0.4);
    border-radius: 4px;
    padding: 4px 12px;
    alignment: center;
}
.exit-focus-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(180deg, #5c2820, #4a1d16);
    border-color: rgba(255, 180, 140, 0.6);
}
.exit-focus-label {
    font-size: 11px;
    font-weight: 700;
    color: #ffb098;
    letter-spacing: 0.8px;
    text-transform: uppercase;
    height: 14px;
    width: Auto;
}
.exit-focus-btn:hover .exit-focus-label {
    color: #ffe0d4;
}

/* ── Library sidebar ───────────────────────────────────────────────────────
   Narrow vertical strip at the left edge of the rack area. Compact rows
   show a status dot + 3-char tag for each module. In-rack rows use the
   module's accent color; available rows are muted. */

.library-sidebar {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(20, 23, 30, 0.6), rgba(14, 16, 22, 0.7));
    border: 1px solid rgba(255, 255, 255, 0.04);
    border-radius: 6px;
    padding: 8px 4px;
}

.library-sidebar-header {
    font-size: 9px;
    font-weight: 800;
    color: #8c98a8;
    letter-spacing: 1.5px;
    text-transform: uppercase;
    text-align: center;
    height: 14px;
    width: 1s;
}

.library-row {
    padding: 4px;
    background-color: transparent;
    background-image: none;
    border: 1px solid transparent;
    border-radius: 3px;
}

.library-row:hover {
    background-color: rgba(255, 255, 255, 0.05);
    background-image: none;
    border-color: rgba(255, 255, 255, 0.1);
}

.library-row-in-rack {
    background-color: rgba(255, 255, 255, 0.03);
    background-image: none;
}

.library-row-dot {
    font-size: 11px;
    height: 14px;
    width: 12px;
    text-align: center;
}

.library-row-tag {
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.5px;
    height: 14px;
    width: 1s;
}

/* ── Preset browser (issue #21) ────────────────────────────────────────────
   Header pill shows the loaded preset name + a diverged-from-preset dot;
   the panel is a right-hand column (hidden by default) listing factory
   presets by category plus a dynamic user-preset list and a save row. */

.preset-header-btn {
    background-color: transparent;
    background-image: linear-gradient(180deg, #222730, #1b1f27);
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 4px;
    padding: 4px 12px;
    alignment: center;
}
.preset-header-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(180deg, #2c3340, #242a36);
    border-color: rgba(180, 200, 255, 0.3);
}
.preset-name-label {
    font-size: 11px;
    font-weight: 700;
    color: #c0c8d4;
    letter-spacing: 0.5px;
    text-wrap: false;
    text-overflow: ellipsis;
    height: 14px;
    width: Auto;
}
.preset-dirty-dot {
    font-size: 9px;
    color: #ffc85a;
    width: Auto;
    height: 14px;
}

.preset-browser-panel {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(20, 23, 30, 0.85), rgba(14, 16, 22, 0.9));
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 6px;
    padding: 8px;
}

.preset-browser-header {
    font-size: 10px;
    font-weight: 800;
    color: #8c98a8;
    letter-spacing: 1.5px;
    text-transform: uppercase;
    height: 14px;
    width: 1s;
}

.preset-save-row {
    alignment: center;
}
.preset-save-btn {
    background-color: rgba(255, 255, 255, 0.06);
    background-image: none;
    border: 1px solid rgba(255, 255, 255, 0.1);
    border-radius: 3px;
    padding: 4px 8px;
    font-size: 10px;
    font-weight: 700;
    color: #c0c8d4;
    letter-spacing: 0.5px;
}
.preset-save-btn:hover {
    background-color: rgba(255, 255, 255, 0.12);
    background-image: none;
}

.preset-category-label {
    font-size: 9px;
    font-weight: 800;
    color: #6c98d4;
    letter-spacing: 1px;
    text-transform: uppercase;
    height: 14px;
    width: 1s;
    top: 4px;
}

.preset-row {
    padding: 4px 8px;
    font-size: 11px;
    color: #c8d0dc;
    background-color: transparent;
    background-image: none;
    border-radius: 3px;
}
.preset-row:hover {
    background-color: rgba(255, 255, 255, 0.06);
    background-image: none;
    color: #ffffff;
}

.preset-empty-hint {
    font-size: 10px;
    font-style: italic;
    color: #6c7686;
    height: 16px;
    width: 1s;
}

/* ── Drag-and-drop: source + eligible target + active hover ────────────────
   Vizia's on_drag/on_drop API drives reorder. Three visual states:

   .slot-drag-source         the slot currently being dragged — slight
                             desaturation + dashed outline so the user can
                             see what they picked up

   .slot-eligible-target     every other slot while a drag is in flight —
                             subtle inner glow signalling "you can drop here"

   .slot-eligible-target:hover  the slot the cursor is actually over right
                                now — bright yellow ring matching VMR
                                conventions for "release commits here"

   The :hover compounded selector means we don't need a separate "hovered"
   reactive state; the CSS engine handles it. */

.slot-drag-source {
    opacity: 0.45;
    border-style: dashed !important;
}

.slot-eligible-target {
    background-color: rgb(34, 38, 46) !important;
}

.slot-eligible-target:hover {
    border-color: rgb(255, 220, 50) !important;
    background-color: rgb(56, 52, 36) !important;
}

.slot-eligible-target.slot-collapsed:hover {
    /* Tighten the highlight on narrow tabs so it doesn't wash out. */
    background-color: rgb(48, 44, 28) !important;
}

/* ── Live drop-position indicator ─────────────────────────────────────────
   While a drag is in flight, the per-slot on_mouse_move handler resolves
   the cursor X within the slot's bounds → DropPos and writes it to
   Data::drop_target. The model toggles one of these classes on the slot
   under the cursor so the user can preview the resolved drop intent
   *before* releasing:

   .drop-pos-before  cyan bar pinned to the LEFT edge — release here to
                     insert the dragged module in front of this slot
   .drop-pos-after   cyan bar pinned to the RIGHT edge — release here to
                     insert after this slot
   .drop-pos-onto    full bright ring + warm tint — release here to swap
                     the dragged module with this slot's contents

   The before/after bars use a thick, asymmetric border so the directional
   meaning reads at a glance. The onto state intensifies the existing
   :hover yellow into a fully saturated ring. */

.drop-pos-before {
    border-left-width: 6px !important;
    border-left-color: rgb(80, 220, 255) !important;
    background-color: rgb(28, 46, 60) !important;
}

.drop-pos-after {
    border-right-width: 6px !important;
    border-right-color: rgb(80, 220, 255) !important;
    background-color: rgb(28, 46, 60) !important;
}

.drop-pos-onto {
    border-color: rgb(255, 220, 50) !important;
    border-width: 4px !important;
    background-color: rgb(72, 64, 32) !important;
}

.card-btn {
    width: 52px;
    height: 1s;
    min-height: 24px;
    font-size: 10px;
    font-weight: 700;
    color: #d0d8e0;
    background-color: rgba(10, 13, 18, 0.7);
    border: 1px solid rgba(255, 255, 255, 0.18);
    border-radius: 3px;
    alignment: center;
}

.card-btn:hover {
    background-color: rgba(60, 70, 90, 0.9);
}

/* METERS, EARS ONLY and meter-scale buttons. */
.view-switch {
    width: 1s;
    height: 22px;
    font-size: 10px;
    font-weight: 700;
    color: #d0d8e0;
    background-color: rgba(10, 13, 18, 0.7);
    border: 1px solid rgba(255, 255, 255, 0.18);
    border-radius: 3px;
    padding: 0px;
    alignment: center;
}

.view-switch:hover {
    background-color: rgba(60, 70, 90, 0.9);
}

.view-switch.view-switch-on,
.card-btn.view-switch-on {
    color: #8fe08f;
    border-color: #4dbd4d;
}

.graph-legend {
    font-size: 10px;
    color: #8a94a6;
}

/* ── Floating drag ghost ───────────────────────────────────────────────────
   Small pill anchored to cursor while dragging. Built via a Binding gated
   on Data::drag_source so it only exists during a drag. position-type:
   absolute takes it out of layout flow; left/top track Data::cursor_x/y.
   pointer-events disabled so it doesn't intercept the on_drop on the slot
   underneath the cursor. */

.drag-ghost {
    background-color: rgba(20, 24, 32, 0.92);
    color: rgb(240, 244, 252);
    font-size: 12px;
    font-weight: 700;
    letter-spacing: 1.5px;
    padding: 8px 12px;
    border-radius: 4px;
    border: 1px solid rgba(255, 255, 255, 0.18);
    pointer-events: none;
    z-index: 9999;
}

/* ── Zoom controls ─────────────────────────────────────────────────────────
   Discrete zoom buttons in the chassis header. Active level has a tinted
   background + brighter label so the current scale is unambiguous. */

.zoom-controls {
    padding: 4px 8px;
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(14, 18, 23, 0.5), rgba(10, 13, 18, 0.55));
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.03);
}

.zoom-label {
    font-size: 10px;
    font-weight: 700;
    color: #8c98a8;
    text-transform: uppercase;
    letter-spacing: 1px;
    text-align: center;
}

.zoom-btn {
    background-color: transparent;
    background-image: linear-gradient(180deg, #222730, #1b1f27);
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 4px;
    cursor: pointer;
    display: flex;
    alignment: center;
}

.zoom-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(180deg, #2a303c, #232833);
    border-color: rgba(255, 255, 255, 0.12);
}

.zoom-btn-active {
    background-color: transparent !important;
    background-image: linear-gradient(180deg, #3a6888, #2a4e68) !important;
    border-color: rgba(138, 197, 232, 0.55) !important;
}

.zoom-btn-label {
    font-size: 11px;
    font-weight: 700;
    color: #a8b4c2;
    text-align: center;
    width: 1s;
}

.zoom-btn-active .zoom-btn-label {
    color: #ffffff;
}

/* Theme toggle chip (issue #24) — sits beside the zoom band, same dark
   hardware-chip family as .chain-preset-btn / .preset-header-btn. */
.theme-toggle-btn {
    background-color: transparent;
    background-image: linear-gradient(180deg, #222730, #1b1f27);
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 4px;
    cursor: pointer;
    alignment: center;
    padding: 4px 12px;
}

.theme-toggle-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(180deg, #2c3340, #242a36);
    border-color: rgba(180, 200, 255, 0.3);
}

.theme-toggle-label {
    font-size: 11px;
    font-weight: 700;
    color: #c0c8d4;
    letter-spacing: 0.5px;
    text-align: center;
    height: 14px;
    width: Auto;
}

.master-section {
    background-color: transparent;
    background-image: linear-gradient(145deg, #333333, #3a3a3a);
    border-radius: 8px;
    padding: 16px;
    margin: 8px;
    border: 2px solid #555555;
}

/* Parameter control components */
.param-group {
    margin: 4px;
    padding: 8px;
    background-color: rgba(255, 255, 255, 0.02);
    border-radius: 4px;
    border: 1px solid rgba(255, 255, 255, 0.05);
    min-width: 120px;
    flex: 1;
}

.param-control {
    /* padding removed — morphorm counts padding in Auto height resolution,
       causing DynEQ band columns to overflow by ~64px (8 sliders × 8px).
       Instead, a subtle rgba tint separates each control from the tinted
       module card behind it, reading as a lightly recessed well. */
    background-color: rgba(0, 0, 0, 0.18);
    border-radius: 3px;
    transition: background-color 0.15s ease;
}

.param-control:hover {
    background-color: rgba(0, 0, 0, 0.28);
}

/* Parameter labels for 500 series modules */
.param-label {
    font-size: 12px;
    color: #e0e0e0;
    text-align: center;
    margin-bottom: 4px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.5px;
}

/* Dark param labels for dark chassis areas */
.param-label.dark {
    color: #cccccc;
}

/* Compact param label for DynEQ band columns — slightly smaller to recover
   vertical space. Used with dynamic (Stretch) spacing in dyneq_band_col!. */
.dyneq-param-label {
    font-size: 11px;
    color: #d0d0d0;
    text-align: center;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.5px;
}

/* Specialized parameter controls */
.frequency-control .param-label {
    color: #40a0d0;
}

.gain-control .param-label {
    color: #ff9640;
}

.ratio-control .param-label {
    color: #66cc66;
}

/* ── Bypass button ─────────────────────────────────────────────────────────
   Kept simple and clear: dark = on/normal, green = enabled, red = bypassed.
   No box-shadow or transform (vizia-unsupported); we rely on color + border. */
.bypass-button {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a3038, #1f242c);
    border: 1px solid #3a4050;
    border-radius: 4px;
    color: #e0e6ee;
    padding: 8px 12px;
    font-size: 12px;
    font-weight: 600;
    text-align: center;
    cursor: pointer;
    min-width: 60px;
    text-transform: uppercase;
    letter-spacing: 0.5px;
    transition: background-color 0.15s ease, border-color 0.15s ease;
}

.bypass-button:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #343b45, #272d38);
    border-color: #4a5160;
}

.bypass-button.on {
    background-color: transparent;
    background-image: linear-gradient(145deg, #226b22, #1a5c1a);
    border-color: #3a8a3a;
    color: #ffffff;
}

.bypass-button.bypass {
    background-color: transparent;
    background-image: linear-gradient(145deg, #6b2222, #5c1a1a);
    border-color: #8a3a3a;
    color: #ffffff;
}

.bypass-button:checked {
    background-color: transparent;
    background-image: linear-gradient(145deg, #8a2a2a, #6e1f1f);
    border-color: #d05050;
    color: #ffffff;
}

.bypass-button:checked:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #9a3232, #7e2626);
    border-color: #e06060;
}

/* ── Active-LED button (module bypass) ─────────────────────────────────────
   Hardware power-LED convention: lit green when the module is processing,
   dark when bypassed. The BoolParam semantics are inverted (bypass=true means
   OFF), so the CSS applies the lit style to the UNCHECKED state and the dark
   style to :checked. Used for all module bypass toggles. */
.active-led-button {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2c8a2c, #1e7024);
    border: 1px solid #4dbd4d;
    border-radius: 4px;
    color: #f5fff5;
    padding: 8px 12px;
    font-size: 12px;
    font-weight: 700;
    text-align: center;
    cursor: pointer;
    min-width: 60px;
    text-transform: uppercase;
    letter-spacing: 0.8px;
    transition: background-color 0.15s ease, border-color 0.15s ease, color 0.15s ease;
}

.active-led-button:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #35a035, #24842a);
    border-color: #66d866;
}

.active-led-button:checked {
    background-color: transparent;
    background-image: linear-gradient(145deg, #1c1f24, #14171c);
    border-color: #2d3138;
    color: #6a7280;
}

.active-led-button:checked:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #22262c, #191d23);
    border-color: #3a4050;
    color: #8a93a0;
}

/* Always-visible status LED: small glowing dot in the module header.
   Same color semantics as .active-led-button (green = active, dark = bypassed)
   but shaped as a round indicator and sized for header placement. Empty-label
   so the :checked state only reads as color change, not text. Still clickable
   (vizia CSS lacks pointer-events: none) — that's fine, double-toggle is
   harmless since it targets the same bypass param. */
.module-led-indicator {
    background-color: transparent;
    background-image: radial-gradient(#6ee46e, #2c8a2c 60%, #1e7024);
    border: 1px solid #4dbd4d;
    border-radius: 7px;
    width: 14px;
    height: 14px;
    min-width: 14px;
    min-height: 14px;
    padding: 0;
    color: transparent;
    font-size: 1px;
}
.module-led-indicator:hover {
    border-color: #7ce87c;
}
.module-led-indicator:checked {
    background-color: transparent;
    background-image: radial-gradient(#2a2e36, #16181d 60%, #0d0f13);
    border-color: #2d3138;
}
.module-led-indicator:checked:hover {
    border-color: #3a4050;
}

/* Hide button — small "×" glyph in the module header that collapses the slot
   to a narrow tab. Subtle by default, brightens on hover so it's discoverable
   without stealing attention from the main controls. */
.hide-btn {
    width: 18px;
    height: 18px;
    min-width: 18px;
    min-height: 18px;
    padding: 0;
    font-size: 14px;
    font-weight: 700;
    color: #6a7280;
    background-color: transparent;
    background-image: none;
    border: 1px solid transparent;
    border-radius: 3px;
}
.hide-btn:hover {
    color: #e0a0a0;
    border-color: #5a3038;
    background-color: rgba(200, 60, 60, 0.08);
    background-image: none;
}

/* Eject button — header-mounted control that removes the slot's module and
   returns it to the picker state. Visually distinct from the hide button:
   uses the eject glyph (⏏) and a faint amber tint on hover so it reads as a
   destructive action without screaming for attention. */
.eject-btn {
    height: 20px;
    min-height: 20px;
    padding: 0 8px;
    gap: 4px;
    background-color: rgba(60, 30, 30, 0.45);
    background-image: none;
    border: 1px solid #5a3030;
    border-radius: 3px;
    alignment: center;
}
.eject-btn:hover {
    background-color: rgba(180, 60, 60, 0.55);
    background-image: none;
    border-color: #c46060;
}
.eject-btn-glyph {
    font-size: 11px;
    font-weight: 800;
    color: #d89090;
    text-align: center;
    height: 14px;
}
.eject-btn-label {
    font-size: 9px;
    font-weight: 700;
    letter-spacing: 1px;
    color: #d89090;
    text-align: center;
    height: 14px;
}
.eject-btn:hover .eject-btn-glyph,
.eject-btn:hover .eject-btn-label {
    color: #ffe0e0;
}

/* Empty slot theme — neutral steel border, dashed feel via a subtle muted
   gradient. Distinct from real-module themes so users can scan the rack and
   immediately see which slots are unoccupied. */
.empty-theme {
    border: 3px dashed #6e7480 !important;
    background-color: transparent !important;
    background-image: linear-gradient(165deg, #1e2128 0%, #181a20 45%, #14161b) !important;
}
.empty-theme .module-name {
    color: #9aa0ae;
    font-style: italic;
}
.empty-theme .module-type {
    color: #6e7480;
}

/* Empty rack slot — slim dashed-outline tab same width as a collapsed
   module tab. Single + glyph centered, with a small SLOT N label below.
   Clicking focuses the slot, which makes the next sidebar click target
   it specifically. */
.slot-empty {
    border-style: dashed !important;
    background-color: transparent !important;
    background-image: linear-gradient(170deg, #20232a 0%, #181a20 100%) !important;
}
.slot-empty:hover {
    border-color: #c8ccd4 !important;
    background-color: transparent !important;
    background-image: linear-gradient(170deg, #2a2e36 0%, #1e2026 100%) !important;
}
.slot-empty-focused {
    border-color: #ffd83a !important;
    background-color: transparent !important;
    background-image: linear-gradient(170deg, #2c2e2a 0%, #1f211c 100%) !important;
}
.empty-slot-glyph {
    font-size: 24px;
    font-weight: 300;
    color: #8a909a;
    text-align: center;
    width: 1s;
    height: 28px;
}
.slot-empty:hover .empty-slot-glyph {
    color: #ffe26a;
}
.slot-empty-focused .empty-slot-glyph {
    color: #ffd83a;
}
.empty-slot-label {
    font-size: 9px;
    font-weight: 700;
    letter-spacing: 1px;
    color: #6e7480;
    text-align: center;
    width: 1s;
    height: 12px;
}

/* Collapsed tab layout — 56px wide strip containing the 3-char module tag
   and a full-height expand button. The tab keeps the theme border color so
   the chain remains visually readable even with several modules collapsed. */
.slot-collapsed {
    gap: 8px;
    padding: 8px 4px;
}
.collapsed-name {
    font-size: 14px;
    font-weight: 800;
    letter-spacing: 1.5px;
    color: inherit;
    text-align: center;
    width: 1s;
    height: 18px;
}
.expand-btn {
    width: 1s;
    height: 1s;
    min-height: 32px;
    padding: 0;
    font-size: 16px;
    font-weight: 700;
    color: #a0a8b8;
    background-color: rgba(30, 34, 42, 0.6);
    background-image: none;
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 4px;
}
.expand-btn:hover {
    color: #ffffff;
    background-color: rgba(50, 58, 72, 0.8);
    background-image: none;
    border-color: rgba(255, 255, 255, 0.18);
}

/* Band ON button. Unchecked = band DISABLED = red-tinted alert.
   :checked = band ENABLED = dark with green outline/text. */
.on-button {
    background-color: transparent;
    background-image: linear-gradient(145deg, #4a1f1f, #3a1818);
    border: 1px solid #a04040;
    border-radius: 4px;
    color: #f0a0a0;
    padding: 8px 12px;
    font-size: 12px;
    font-weight: 700;
    text-align: center;
    cursor: pointer;
    min-width: 60px;
    text-transform: uppercase;
    letter-spacing: 0.5px;
}

.on-button:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #5a2626, #481e1e);
}

.on-button:checked {
    background-color: transparent;
    background-image: linear-gradient(145deg, #1c2a1c, #142014);
    border-color: #4dbd4d;
    color: #8fe08f;
}

.on-button:checked:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #223422, #1a281a);
    border-color: #66d866;
}

/* Band SOLO button: neutral when off, lit amber when soloed (:checked). */
.solo-button {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a3038, #1f242c);
    border: 1px solid #3a4050;
    border-radius: 4px;
    color: #a0a8b4;
    padding: 8px 12px;
    font-size: 12px;
    font-weight: 700;
    text-align: center;
    cursor: pointer;
    min-width: 60px;
    text-transform: uppercase;
    letter-spacing: 0.5px;
}

.solo-button:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #343b45, #272d38);
    border-color: #4a5160;
}

.solo-button:checked {
    background-color: transparent;
    background-image: linear-gradient(145deg, #b88a14, #94700e);
    border-color: #f0c040;
    color: #fff8e0;
}

.solo-button:checked:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #c8981c, #a47c12);
    border-color: #ffd060;
}

/* Enhanced slider styling */
slider {
    height: 20px;
    background-color: transparent;
    background-image: linear-gradient(145deg, #404040, #353535);
    border-radius: 10px;
    margin: 4px 0px;
    box-shadow: inset 0 2px 4px rgba(0, 0, 0, 0.3);
    transition: all 0.15s ease;
}

slider:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #454545, #3a3a3a);
}

slider .track {
    background-color: transparent;
    background-image: linear-gradient(145deg, #606060, #555555);
    border-radius: 10px;
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.2);
}

slider .active {
    background-color: transparent;
    background-image: linear-gradient(145deg, #4080ff, #3070ef);
    border-radius: 10px;
    box-shadow: 0 0 8px rgba(64, 128, 255, 0.3);
}

slider .thumb {
    background-color: transparent;
    background-image: linear-gradient(145deg, #ffffff, #e0e0e0);
    border: 1px solid #cccccc;
    border-radius: 50%;
    width: 16px;
    height: 16px;
    box-shadow: 0 2px 4px rgba(0, 0, 0, 0.3);
    transition: all 0.15s ease;
}

slider .thumb:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #ffffff, #f0f0f0);
    box-shadow: 0 3px 6px rgba(0, 0, 0, 0.4);
    transform: scale(1.1);
}

/* ── ParamSlider micro-interactions (roadmap v2.0 §4.4) ──────────────────
   ParamSlider (vizia_plug) is a sealed external widget — these rules target
   its own internal `.fill`/`.value` elements and `:active` pseudo-class
   (set by ParamSlider itself via cx.set_active() during drag) rather than
   any Rust-side override. Spring-back: an overshoot easing curve on the
   fill bar's left/width so it settles into place with a subtle bounce on
   every value change. Fade: the value label sits at reduced opacity at
   rest and eases to full opacity while the slider is being dragged. */
param-slider .fill {
    transition:
        left 0.3s cubic-bezier(0.34, 1.56, 0.64, 1),
        width 0.3s cubic-bezier(0.34, 1.56, 0.64, 1);
}

param-slider .value {
    opacity: 0.8;
    transition: opacity 0.15s ease;
}

param-slider:active .value {
    opacity: 1;
}

/* Floating value tooltip that follows the cursor during a ParamSlider
   drag — see `components::param_slider_with_tooltip`. */
.param-drag-tooltip {
    background-color: transparent;
    background-image: linear-gradient(145deg, #262a32, #1a1d24);
    border: 1px solid rgba(255, 255, 255, 0.15);
    border-radius: 4px;
    padding: 4px 8px;
    color: #ffffff;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.5px;
    top: -20px;
}

/* #25 hover-delay help tooltips (vizia's `tooltip` element, see
   `components::attach_tooltip`). vizia's default `label` rule sets
   `text-wrap: false`, so a help sentence never wrapped: it ran straight out of
   the 160px `tooltip` box and across the neighbouring modules. Allow wrapping
   at a fixed width: an auto-sized box can measure a wrapping label at its
   single-line width. The label is the box width minus the box's 8px padding
   (vizia's default theme) on each side. Height stays automatic. */
tooltip {
    width: 240px;
    max-width: 240px;
}

tooltip label {
    text-wrap: true;
    width: 224px;
}

/* Specialized slider themes */
.frequency-slider {
    border: 1px solid rgba(64, 160, 208, 0.3);
}

.frequency-slider .active {
    background-color: transparent;
    background-image: linear-gradient(145deg, #40a0d0, #3090c0);
}

.gain-slider {
    border: 1px solid rgba(255, 150, 64, 0.3);
}

.gain-slider .active {
    background-color: transparent;
    background-image: linear-gradient(145deg, #ff9640, #ef8630);
}

.ratio-slider {
    border: 1px solid rgba(102, 204, 102, 0.3);
}

.ratio-slider .active {
    background-color: transparent;
    background-image: linear-gradient(145deg, #66cc66, #56bc56);
}

/* Scrolling container */
.main-scroll-container {
    overflow-y: auto;
    overflow-x: hidden;
    height: 100%;
    width: 100%;
    padding-right: 8px;
}

/* Scrollbar styling */
scrollbar {
    width: 12px;
    background-color: rgba(255, 255, 255, 0.05);
    border-radius: 6px;
}

scrollbar .track {
    background-color: rgba(255, 255, 255, 0.1);
    border-radius: 6px;
}

scrollbar .thumb {
    background-color: rgba(255, 255, 255, 0.3);
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.1);
}

scrollbar .thumb:hover {
    background-color: rgba(255, 255, 255, 0.4);
}

/* Module section adjustments for flexible layout */
.module-section {
    background-color: #2a2a2a;
    border-radius: 6px;
    padding: 12px;
    margin: 8px;
    border: 1px solid #3a3a3a;
    transition: border-color 0.2s ease;
    min-height: 160px;
    height: auto;
}

/* Animation and interaction enhancements */
@keyframes glow-pulse {
    0%, 100% {
        box-shadow: 0 0 8px rgba(64, 160, 208, 0.2);
    }
    50% {
        box-shadow: 0 0 16px rgba(64, 160, 208, 0.4);
    }
}

.module-section.active {
    animation: glow-pulse 2s ease-in-out infinite;
}

/* Drag-handle styles removed: vizia's on_drag/on_drop API binds drag to
   the slot body itself (per VMR convention), no separate `≡` affordance.
   See `.slot-drag-source` / `.slot-eligible-target` above for the active
   drag visuals. */

/* ── DynEQ flip-view styles ──────────────────────────────────────────────── */

/* Compact card shown inside the strip slot */
.dyneq-card-hint {
    font-size: 14px;
    font-weight: 600;
    color: #66cc66;
    text-transform: uppercase;
    letter-spacing: 0.8px;
}

.dyneq-card-desc {
    font-size: 11px;
    color: #999999;
    font-style: italic;
    line-height: 1.4;
}

.dyneq-open-btn {
    background-color: transparent;
    background-image: linear-gradient(145deg, #1e3d1e, #2a5c2a);
    border: 2px solid #66cc66;
    border-radius: 6px;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
}

.dyneq-open-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a5c2a, #3a7a3a);
    border-color: #88ee88;
}

.dyneq-open-label {
    font-size: 14px;
    font-weight: 700;
    color: #66cc66;
    text-align: center;
    text-transform: uppercase;
    letter-spacing: 1px;
}

/* Back view container — deeper green/slate base so the spectrum canvas
   and band columns pop against it. Darker gradient at edges for a vignette
   feel without box-shadow. */
.dyneq-back-view {
    background-image: url("dyneq_backplate");
    background-size: 100% 100%;
    border: 2px solid #66cc66;
    border-radius: 8px;
}

/* Back button */
.dyneq-back-btn {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a2a2a, #333333);
    border: 1px solid #66cc66;
    border-radius: 5px;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
}

.dyneq-back-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #333333, #444444);
    border-color: #88ee88;
}

.dyneq-back-btn-label {
    font-size: 12px;
    font-weight: 700;
    color: #66cc66;
    text-align: center;
    text-transform: uppercase;
    letter-spacing: 0.8px;
}

/* Sidechain analysis buttons */
.dyneq-auto-btn {
    background-color: transparent;
    background-image: linear-gradient(145deg, #1e3d1e, #2a5c2a);
    border: 1px solid #66cc66;
    border-radius: 5px;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
}

.dyneq-auto-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a5c2a, #3a7a3a);
    border-color: #88ee88;
}

.dyneq-auto-btn:active {
    background-color: transparent;
    background-image: linear-gradient(145deg, #152a15, #1e3d1e);
}

/* ANALYZE SC while the audio thread is learning */
.dyneq-auto-btn.learning {
    background-image: linear-gradient(145deg, #34501e, #4a7a2a);
    border-color: #ccee66;
}

.dyneq-auto-btn.learning .dyneq-auto-btn-label {
    color: #ddff88;
}

.dyneq-auto-btn-label {
    font-size: 12px;
    font-weight: 700;
    color: #88ee88;
    text-align: center;
    letter-spacing: 0.8px;
}

.dyneq-apply-btn {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a2a2a, #303030);
    border: 1px solid #3d4d3d;
    border-radius: 5px;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
}

.dyneq-apply-btn-label {
    font-size: 12px;
    font-weight: 700;
    color: #5f6f5f;
    text-align: center;
    letter-spacing: 0.8px;
}

.dyneq-apply-btn.ready {
    background-image: linear-gradient(145deg, #1e3d1e, #2a5c2a);
    border-color: #66cc66;
}

.dyneq-apply-btn.ready:hover {
    background-image: linear-gradient(145deg, #2a5c2a, #3a7a3a);
    border-color: #88ee88;
}

.dyneq-apply-btn.ready .dyneq-apply-btn-label {
    color: #88ee88;
}

.dyneq-analysis-status {
    font-size: 11px;
    color: #9fcf9f;
}

/* Per-band sidechain-analysis suggestion strip */
.dyneq-suggestion-strip {
    background-color: #1a2a1a;
    border: 1px solid #3d5d3d;
    border-radius: 3px;
    padding-left: 4px;
    padding-right: 2px;
    padding-top: 1px;
    padding-bottom: 1px;
}

.dyneq-suggestion-text {
    font-size: 10px;
    color: #9fcf9f;
}

.dyneq-use-btn {
    background-color: #2a5c2a;
    border: 1px solid #66cc66;
    border-radius: 3px;
    cursor: pointer;
}

.dyneq-use-btn:hover {
    background-color: #3a7a3a;
    border-color: #88ee88;
}

.dyneq-use-btn-label {
    font-size: 10px;
    font-weight: 700;
    color: #88ee88;
    text-align: center;
}

/* A control whose value is currently ignored (DET FREQ while LINK is on). */
.dyneq-dimmed {
    opacity: 0.4;
}

.dyneq-back-title {
    font-size: 20px;
    font-weight: 700;
    color: #66cc66;
    text-transform: uppercase;
    letter-spacing: 2px;
    text-shadow: 0 0 10px rgba(102, 204, 102, 0.4);
}

.dyneq-bypassed-badge {
    font-size: 11px;
    font-weight: 700;
    color: #f0c040;
    background-color: rgba(240, 192, 64, 0.12);
    background-image: none;
    border: 1px solid rgba(240, 192, 64, 0.6);
    border-radius: 4px;
    padding-left: 8px;
    padding-right: 8px;
    letter-spacing: 0.5px;
}

/* Spectral analyzer placeholder */
.dyneq-spectrum {
    background-color: transparent;
    background-image: linear-gradient(145deg, #0d1a0d, #111f11);
    border: 1px solid rgba(102, 204, 102, 0.4);
    border-radius: 6px;
    display: flex;
    align-items: center;
    justify-content: center;
}

/* ── Sheen back view ───────────────────────────────────────────────────────
   Brass theme matches the front-panel plate. Deep warm-charcoal background
   with brass border so the back view feels like the inside of a vintage
   compressor — not a different plugin altogether. */
.sheen-back-view {
    background-image: url("sheen_backplate");
    background-size: 100% 100%;
    border: 2px solid #c8a04a;
    border-radius: 8px;
}

.sheen-back-btn {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a2218, #36281c);
    border: 1px solid #c8a04a;
    border-radius: 5px;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
}

.sheen-back-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #36281c, #463420);
    border-color: #ffd870;
}

.sheen-back-btn-label {
    font-size: 12px;
    font-weight: 700;
    color: #e8c878;
    text-align: center;
    text-transform: uppercase;
    letter-spacing: 0.8px;
}

.sheen-back-title {
    font-size: 24px;
    font-weight: 800;
    color: #e8c878;
    text-transform: uppercase;
    letter-spacing: 2px;
    text-shadow: 0 0 12px rgba(232, 200, 120, 0.4);
}

.sheen-master-bypass {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a2218, #1d1610);
    border: 1px solid #806020;
    border-radius: 4px;
    color: #e8c878;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 1px;
}

.sheen-master-bypass:checked {
    background-color: transparent;
    background-image: linear-gradient(145deg, #c8a04a, #a0822e);
    color: #1a1206;
    border-color: #ffd870;
}

.sheen-restore-btn {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a2218, #1d1610);
    border: 1px solid #806020;
    border-radius: 4px;
    padding: 8px 12px;
}

.sheen-restore-btn:hover {
    background-color: transparent;
    background-image: linear-gradient(145deg, #36281c, #463420);
}

.sheen-restore-label {
    color: #c8a04a;
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 1px;
    text-align: center;
}

.sheen-restore-btn:hover .sheen-restore-label {
    color: #ffd870;
}

/* Per-stage column on the Sheen back view. Wide gap, subtle internal
   panel so the five columns read as separate stages of one chain. */
.sheen-stage-column {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(40, 30, 16, 0.55), rgba(24, 18, 10, 0.65));
    border: 1px solid rgba(200, 160, 74, 0.18);
    border-radius: 6px;
    padding: 12px 8px;
    alignment: center;
}

.sheen-stage-name {
    font-size: 16px;
    font-weight: 800;
    color: #e8c878;
    text-transform: uppercase;
    letter-spacing: 2px;
    text-align: center;
}

.sheen-stage-sub {
    font-size: 10px;
    font-weight: 600;
    color: #806020;
    text-transform: uppercase;
    letter-spacing: 1px;
    text-align: center;
}

.sheen-slider {
    /* Inherits from the global .param-slider; brass tint applied via
       border-color so user feedback (drag highlight) still uses default. */
    border-color: rgba(200, 160, 74, 0.4);
}

.sheen-stage-bypass {
    background-color: transparent;
    background-image: linear-gradient(145deg, #1d1610, #14100a);
    border: 1px solid rgba(200, 160, 74, 0.28);
    border-radius: 3px;
    color: #c8a04a;
    font-size: 9px;
    font-weight: 700;
    letter-spacing: 0.8px;
    text-transform: uppercase;
}

.sheen-stage-bypass:checked {
    background-color: transparent;
    background-image: linear-gradient(145deg, #806020, #604818);
    color: #1a1206;
    border-color: #c8a04a;
}

.dyneq-spectrum-title {
    font-size: 14px;
    font-weight: 700;
    color: #66cc66;
    text-align: center;
    text-transform: uppercase;
    letter-spacing: 1.5px;
    opacity: 0.7;
}

.dyneq-spectrum-hint {
    font-size: 11px;
    color: #556655;
    text-align: center;
    font-style: italic;
}

/* Per-band column in the back view */
.dyneq-band-col {
    background-color: rgba(102, 204, 102, 0.04);
    background-image: none;
    border: 1px solid rgba(102, 204, 102, 0.15);
    border-radius: 6px;
    padding: 8px;
}

.dyneq-band-title {
    font-size: 11px;
    font-weight: 700;
    color: #66cc66;
    text-align: left;
    text-transform: uppercase;
    letter-spacing: 0.8px;
    text-wrap: false;
}

/* DynEQ per-band expand/collapse chevron button */
.dyneq-chevron {
    background-color: transparent;
    border-width: 0px;
    color: #8899aa;
}

.dyneq-chevron:hover {
    color: #ffffff;
}

/* Compact toggle (DynEQ detector LINK, master AUTO GAIN/BYPASS): neutral when off,
   green when on (:checked), red when a `.danger` toggle is on. */
.compact-toggle-button {
    background-color: transparent;
    background-image: linear-gradient(145deg, #2a3038, #1f242c);
    border: 1px solid #3a4050;
    border-radius: 3px;
    color: #a0a8b4;
    padding-left: 0px;
    padding-right: 0px;
    font-size: 10px;
    font-weight: 700;
    text-align: center;
}

.compact-toggle-button:hover {
    background-color: transparent;
    border-color: #4a5160;
}

.compact-toggle-button:checked {
    background-color: transparent;
    background-image: linear-gradient(145deg, #1c2a1c, #142014);
    border-color: #4dbd4d;
    color: #8fe08f;
}

.compact-toggle-button.danger:checked {
    background-color: transparent;
    background-image: linear-gradient(145deg, #8a2a2a, #6e1f1f);
    border-color: #d05050;
    color: #ffffff;
}

/* Responsive adjustments */
@media (max-width: 1200px) {
    .param-control {
        width: 80px;
    }

    slider {
        width: 70px;
    }
}

@media (max-width: 800px) {
    .module-section {
        padding: 8px;
        margin: 4px;
    }

    .param-control {
        width: 70px;
    }
}

/* ── Daylight theme (issue #24) ────────────────────────────────────────────
   Toggled via `.theme-daylight` on the chassis root (same mechanism as the
   `.zoom-*` tiers). Design approach: relight the *structural surfaces*
   (chassis/header/rail/module cards) and their text to a bright warm-neutral
   palette for outdoor-laptop readability, but deliberately leave every
   clickable control chip (buttons, LEDs, sliders) in its existing dark
   "hardware" finish — a light chassis body with dark tactile controls is a
   real outboard-gear convention, not an oversight, and it keeps this diff to
   the surfaces the roadmap actually calls out (§4.5) instead of reskinning
   every micro-interaction. The brass plate is explicitly EXCLUDED per the
   epic's sign-off (stays brass in both themes — brand identity, not theme).
   DynEQ/Sheen back views and the spectrum placeholder keep their dark
   "screen" treatment in both themes for the same reason real hardware LCDs
   stay dark regardless of the faceplate color. */

.theme-daylight .lunchbox-chassis {
    background-color: transparent;
    background-image: linear-gradient(160deg, #e8e4da, #d8d2c4 60%, #e0dbd0);
    border-color: #b6ae9c;
}

.theme-daylight .chassis-header {
    background-color: transparent;
    background-image: linear-gradient(180deg, #f2efe6 0%, #e8e3d6 35%, #ddd7c8 75%, #d2ccbc 100%);
    border-bottom-color: #c2baa8;
    border-top-color: #fffdf8;
}

.theme-daylight .strip-scroll {
    background-color: transparent;
    background-image: linear-gradient(180deg, #dcd7ca, #cec8b8 60%, #c2bcaa);
    border-color: #b4ac9a;
}

.theme-daylight .lunchbox-slots {
    background-color: #d2ccbc;
}

.theme-daylight .strip-scroll > scrollbar {
    background-color: #c2bcaa;
}

.theme-daylight .strip-scroll > scrollbar > .thumb {
    background-color: #7d7565;
}

.theme-daylight .plugin-title {
    color: #211d16;
}

.theme-daylight .master-controls {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.55), rgba(238, 232, 218, 0.6));
    border-color: rgba(0, 0, 0, 0.08);
}

.theme-daylight .master-label {
    color: #3a352a;
}

.theme-daylight .master-section {
    background-color: transparent;
    background-image: linear-gradient(145deg, #dcd6c4, #d0cab4);
    border-color: #a89e88;
}

.theme-daylight .signal-flow-section {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.5), rgba(238, 232, 218, 0.55));
    border-color: rgba(0, 0, 0, 0.06);
}

.theme-daylight .signal-flow-label {
    color: #5c5644;
}

.theme-daylight .zoom-controls {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.5), rgba(238, 232, 218, 0.55));
    border-color: rgba(0, 0, 0, 0.06);
}

.theme-daylight .zoom-label {
    color: #5c5644;
}

.theme-daylight .library-sidebar {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.6), rgba(236, 230, 216, 0.7));
    border-color: rgba(0, 0, 0, 0.08);
}

.theme-daylight .gain-strip {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.6), rgba(236, 230, 216, 0.7));
    border-color: rgba(0, 0, 0, 0.08);
}

.theme-daylight .gain-strip-title,
.theme-daylight .gain-strip .param-label,
.theme-daylight .gain-strip .knob-value {
    color: #3a352a;
}

.theme-daylight .library-sidebar-header {
    color: #5c5644;
}

.theme-daylight .library-row:hover {
    background-color: rgba(0, 0, 0, 0.06);
    background-image: none;
    border-color: rgba(0, 0, 0, 0.12);
}

.theme-daylight .library-row-in-rack {
    background-color: rgba(0, 0, 0, 0.04);
    background-image: none;
}

.theme-daylight .preset-browser-panel {
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.85), rgba(236, 230, 216, 0.9));
    border-color: rgba(0, 0, 0, 0.1);
}

.theme-daylight .preset-browser-header {
    color: #5c5644;
}

.theme-daylight .preset-category-label {
    color: #2f5a8c;
}

.theme-daylight .preset-row {
    color: #3a3528;
}

.theme-daylight .preset-row:hover {
    color: #000000;
}

.theme-daylight .preset-empty-hint {
    color: #847c68;
}

/* Module identity cards (ADR-0009) — background relit per module, border
   kept at the same accent hue (darkened where needed for contrast against
   the light rail), title text switched from a light tint to a dark one. */

/* The 550 is a dark anodized faceplate in both themes (hardware does not relight with
   the room), so Daylight keeps the same background and restores light lettering. */
.theme-daylight .api5500-theme {
    background-image: url("api550_faceplate");
    background-size: 100% 100%;
}
.theme-daylight .api5500-theme .module-name {
    color: #7fc8e8 !important;
}
.theme-daylight .api5500-theme .param-label,
.theme-daylight .api5500-theme .knob-value {
    color: #e0e0e0;
}
.theme-daylight .api5500-theme .section-label {
    color: #b8c4cc;
}
.theme-daylight .api5500-theme .module-type {
    color: #aab6be;
}
.theme-daylight .api5500-theme .frequency-control .param-label {
    color: #40a0d0;
}
.theme-daylight .api5500-theme .gain-control .param-label {
    color: #ff9640;
}

.theme-daylight .buttercomp2-theme {
    background-image: url("buttercomp2_faceplate");
    background-size: 100% 100%;
}
.theme-daylight .buttercomp2-theme .module-name {
    color: #ffb070;
}
.theme-daylight .buttercomp2-theme .param-label,
.theme-daylight .buttercomp2-theme .knob-value {
    color: #e0e0e0;
}
.theme-daylight .buttercomp2-theme .section-label {
    color: #c4c4c4;
}
.theme-daylight .buttercomp2-theme .module-type {
    color: #b0b0b0;
}

.theme-daylight .pultec-theme {
    background-image: url("pultec_faceplate");
    background-size: 100% 100%;
}
.theme-daylight .pultec-theme .module-name {
    color: #ffe055;
}
.theme-daylight .pultec-theme .param-label,
.theme-daylight .pultec-theme .knob-value {
    color: #e0e0e0;
}
.theme-daylight .pultec-theme .section-label {
    color: #c4c4c4;
}
.theme-daylight .pultec-theme .module-type {
    color: #b0b0b0;
}

.theme-daylight .dynamic-eq-theme {
    background-image: url("dyneq_faceplate");
    background-size: 100% 100%;
}
.theme-daylight .dynamic-eq-theme .module-name {
    color: #8fdf8f;
}
.theme-daylight .dynamic-eq-theme .module-type {
    color: #b0b0b0;
}
.theme-daylight .dyneq-card-desc {
    color: #a8bca8;
}

.theme-daylight .transformer-theme {
    background-image: url("transformer_faceplate");
    background-size: 100% 100%;
}
.theme-daylight .transformer-theme .module-name {
    color: #e08858;
}
.theme-daylight .transformer-theme .param-label,
.theme-daylight .transformer-theme .knob-value {
    color: #e0e0e0;
}
.theme-daylight .transformer-theme .section-label {
    color: #c4c4c4;
}
.theme-daylight .transformer-theme .module-type {
    color: #b0b0b0;
}

.theme-daylight .punch-theme {
    background-image: url("punch_faceplate");
    background-size: 100% 100%;
}
.theme-daylight .punch-theme .module-name {
    color: #ff6b78;
}
.theme-daylight .punch-theme .param-label,
.theme-daylight .punch-theme .knob-value {
    color: #e0e0e0;
}
.theme-daylight .punch-theme .section-label {
    color: #c4c4c4;
}
.theme-daylight .punch-theme .module-type {
    color: #b0b0b0;
}

.theme-daylight .haas-theme {
    background-image: url("haas_faceplate");
    background-size: 100% 100%;
}
.theme-daylight .haas-theme .module-name {
    color: #b4c0e4;
}
.theme-daylight .haas-theme .param-label,
.theme-daylight .haas-theme .knob-value {
    color: #e0e0e0;
}
.theme-daylight .haas-theme .section-label {
    color: #c4c4c4;
}
.theme-daylight .haas-theme .module-type {
    color: #b0b0b0;
}

.theme-daylight .empty-theme {
    border-color: #8a8470 !important;
    background-color: transparent !important;
    background-image: linear-gradient(165deg, #e2ded2 0%, #d6d2c4 45%, #cac6b6) !important;
}
.theme-daylight .empty-theme .module-name {
    color: #655f4e;
}
.theme-daylight .empty-theme .module-type {
    color: #87816c;
}

/* Card content text — readable dark-on-light instead of light-on-dark. */
.theme-daylight .module-header {
    border-bottom-color: rgba(0, 0, 0, 0.12);
}
.theme-daylight .module-name {
    color: #241f16 !important;
}
.theme-daylight .module-type {
    color: #5c5644;
}
.theme-daylight .section-label {
    color: #4a4434;
}
.theme-daylight .param-label {
    color: #241f16;
}
.theme-daylight .dyneq-param-label {
    color: #3a3528;
}

.theme-daylight .hide-btn {
    color: #4a4438;
}
.theme-daylight .empty-slot-glyph {
    color: #5c5644;
}
.theme-daylight .empty-slot-label {
    color: #6c6656;
}
.theme-daylight .slot-empty {
    background-color: transparent !important;
    background-image: linear-gradient(170deg, #e6e2d4 0%, #dad4c2 100%) !important;
}
.theme-daylight .slot-empty:hover {
    background-color: transparent !important;
    background-image: linear-gradient(170deg, #ece8dc 0%, #e2ddce 100%) !important;
    border-color: #8a8470 !important;
}
.theme-daylight .slot-empty-focused {
    background-color: transparent !important;
    background-image: linear-gradient(170deg, #f0ecd6 0%, #e6e0c6 100%) !important;
}

/* ── Rotary knobs (src/knob.rs) ────────────────────────────────────────────
   Sprites come from scripts/render_api550_assets.py. The pointer is a separate transparent
   sprite rotated by the widget; the face never rotates, so baked lighting stays put. */
.knob-stack {
    width: 60px;
    height: 60px;
}
.knob-large .knob-stack {
    width: 84px;
    height: 84px;
}
.knob-face,
.knob-pointer {
    background-size: 100% 100%;
}
.knob-gain {
    background-image: url("knob_api_gain");
}
.knob-freq {
    background-image: url("knob_api_freq");
}
.knob-q {
    background-image: url("knob_api_q");
}
.knob-brass {
    background-image: url("knob_brass");
}
.knob-oxide {
    background-image: url("knob_oxide");
}
.knob-crimson {
    background-image: url("knob_crimson");
}
.knob-indigo {
    background-image: url("knob_indigo");
}
.knob-bakelite {
    background-image: url("knob_bakelite");
}
.knob-teal {
    background-image: url("knob_teal");
}
.knob-chicken {
    background-image: url("knob_chicken");
}
.knob-fluted {
    background-image: url("knob_fluted");
}
.knob-davies {
    background-image: url("knob_davies");
}
.knob-dual {
    background-image: url("knob_dual");
}
.knob-hex {
    background-image: url("knob_hex");
}
.knob-pointer {
    background-image: url("knob_pointer");
}
.knob-pointer-chicken {
    background-image: url("knob_ptr_chicken");
}
.knob-pointer-davies {
    background-image: url("knob_ptr_davies");
}
.knob-pointer-dual {
    background-image: url("knob_ptr_dual");
}
/* Davies is rendered with a wider camera to fit its printed scale, so its sprite box is larger. */
.knob-stack.knob-scale-davies {
    width: 69px;
    height: 69px;
}
.knob-large .knob-stack.knob-scale-davies {
    width: 96px;
    height: 96px;
}
.knob-value {
    font-size: 11px;
    color: #cfd6dc;
    text-align: center;
}
.param-control.knob-control,
.param-control.knob-control:hover {
    background-color: transparent;
}

/* ── Faders (src/fader.rs): sprites from scripts/render_controls.py, 2x ───────────── */
.fader-track-tall,
.fader-track-short,
.fader-track-wide,
.fader-track-wshort,
.fader-cap-black,
.fader-cap-ivory,
.fader-cap-red,
.fader-hcap-black,
.fader-hcap-ivory,
.fader-hcap-red {
    background-size: 100% 100%;
}
.fader-track-tall {
    background-image: url("fader_track_tall");
}
.fader-track-short {
    background-image: url("fader_track_short");
}
.fader-track-wide {
    background-image: url("fader_track_wide");
}
.fader-track-wshort {
    background-image: url("fader_track_wshort");
}
.fader-cap-black {
    background-image: url("fader_cap_black");
}
.fader-hcap-black {
    background-image: url("fader_hcap_black");
}
.fader-cap-ivory {
    background-image: url("fader_cap_ivory");
}
.fader-hcap-ivory {
    background-image: url("fader_hcap_ivory");
}
.fader-cap-red {
    background-image: url("fader_cap_red");
}
.fader-hcap-red {
    background-image: url("fader_hcap_red");
}

/* ── Push buttons (src/choice_buttons.rs): 1176 ratio row and auto-release ────────── */
.choice-btn {
    background-image: url("ratio_btn_off");
    background-size: 100% 100%;
    height: 30px;
    alignment: center;
    text-align: center;
    font-size: 12px;
    font-weight: 700;
    color: #aeb2b8;
}
.choice-btn-on {
    background-image: url("ratio_btn_on");
    color: #ffffff;
}

/* ButterComp2 title: its accent, set here rather than inline (see build_full_slot). */
.buttercomp2-theme .module-name {
    color: #ff9640;
}

/* ── ButterComp2 per-model faceplates (class follows the model param; Classic keeps copper) ── */
.buttercomp2-theme.bc2-fet {
    background-image: url("fet_faceplate");
    background-size: 100% 100%;
}
.theme-daylight .buttercomp2-theme.bc2-fet {
    background-image: url("fet_faceplate");
    background-size: 100% 100%;
}
.buttercomp2-theme.bc2-vca {
    background-image: url("vca_faceplate");
    background-size: 100% 100%;
}
.theme-daylight .buttercomp2-theme.bc2-vca {
    background-image: url("vca_faceplate");
    background-size: 100% 100%;
}
/* Optical is a light LA-2A panel, so its lettering turns dark. */
.buttercomp2-theme.bc2-optical {
    background-image: url("optical_faceplate");
    background-size: 100% 100%;
}
.buttercomp2-theme.bc2-optical .module-name,
.theme-daylight .buttercomp2-theme.bc2-optical .module-name {
    color: #7a3408;
}
.buttercomp2-theme.bc2-optical .module-type,
.theme-daylight .buttercomp2-theme.bc2-optical .module-type {
    color: #34322e;
}
.buttercomp2-theme.bc2-optical .param-label,
.buttercomp2-theme.bc2-optical .knob-value,
.theme-daylight .buttercomp2-theme.bc2-optical .param-label,
.theme-daylight .buttercomp2-theme.bc2-optical .knob-value {
    color: #1c1b19;
}
.buttercomp2-theme.bc2-optical .section-label,
.theme-daylight .buttercomp2-theme.bc2-optical .section-label {
    color: #34322e;
}
.theme-daylight .buttercomp2-theme.bc2-optical {
    background-image: url("optical_faceplate");
    background-size: 100% 100%;
}

/* Zoom: content-only scaling. vizia-plug does not support runtime host-window
   resize, so zoom buttons toggle a .zoom-N class on the chassis root and CSS
   scales fonts per level. Slot width and chassis padding are scaled from Rust
   via a reactive lens; widget heights are intentionally left constant so the
   strip row stays vertically stable under zoom. */
.zoom-75 .module-name        { font-size: 11px; }
.zoom-75 .module-type        { font-size: 10px; }
.zoom-75 .section-label      { font-size: 9px;  }
.zoom-75 .param-label        { font-size: 9px;  }
.zoom-75 .dyneq-param-label  { font-size: 9px;  }
.zoom-75 .dyneq-band-title   { font-size: 10px; }

.zoom-125 .module-name       { font-size: 18px; }
.zoom-125 .module-type       { font-size: 15px; }
.zoom-125 .section-label     { font-size: 14px; }
.zoom-125 .param-label       { font-size: 14px; }
.zoom-125 .dyneq-param-label { font-size: 14px; }
.zoom-125 .dyneq-band-title  { font-size: 15px; }

.zoom-150 .module-name       { font-size: 22px; }
.zoom-150 .module-type       { font-size: 18px; }
.zoom-150 .section-label     { font-size: 16px; }
.zoom-150 .param-label       { font-size: 16px; }
.zoom-150 .dyneq-param-label { font-size: 16px; }
.zoom-150 .dyneq-band-title  { font-size: 18px; }

.zoom-200 .module-name       { font-size: 28px; }
.zoom-200 .module-type       { font-size: 23px; }
.zoom-200 .section-label     { font-size: 20px; }
.zoom-200 .param-label       { font-size: 20px; }
.zoom-200 .dyneq-param-label { font-size: 20px; }
.zoom-200 .dyneq-band-title  { font-size: 23px; }

/* ── Name badges ───────────────────────────────────────────────────────────
   A rendered black badge that stands proud of every faceplate, light or dark.
   Its size and text colours are set in code. */
.name-plate {
    background-color: transparent;
    background-image: url("name_badge");
    background-size: 100% 100%;
}
.name-plate:hover,
.name-plate-focused {
    background-image: url("name_badge_hover");
}
.module-slot .name-plate .module-type {
    margin-top: 0px;
}
.name-plate-open {
    width: auto;
    height: auto;
    font-weight: 700;
}
"#;

#[cfg(test)]
mod style_scale_tests {
    use super::COMPONENT_STYLES;

    const TYPE_SCALE_PRIMARY: [u32; 5] = [12, 14, 16, 20, 24];
    const TYPE_SCALE_MICRO: [u32; 3] = [9, 10, 11];
    const LETTER_SPACING_SCALE: [&str; 5] = ["0.5px", "0.8px", "1px", "1.5px", "2px"];
    const SPACING_GRID: [u32; 5] = [4, 8, 12, 16, 24];

    /// Selectors with a documented, deliberate exception (hidden-label hacks,
    /// a single hairline gap) rather than an unaudited outlier.
    ///
    /// `.dyneq-suggestion-strip` is a compact one-line row (16px "USE" button,
    /// 12px label) whose 1px/2px padding is intentional: snapping it to the
    /// 4px grid would grow every expanded DynEQ band's strip by 6px and shift
    /// the layout below it, so the off-grid padding stays as shipped.
    const SCALE_EXEMPT_SELECTORS: &[&str] = &[
        ".module-led-indicator",
        ".chain-preset-btn",
        ".dyneq-suggestion-strip",
    ];

    /// Line-based (not a full CSS parser) selector/declaration walker tailored
    /// to this hand-authored file's formatting: a selector either opens a
    /// multi-line block (`.foo {` alone on a line, declarations follow on
    /// their own lines until `}`) or is a single-line rule
    /// (`.foo { prop: val; }`, used by the `.zoom-*` overrides).
    fn for_each_declaration(css: &str, mut visit: impl FnMut(&str, &str)) {
        let mut current_selector = String::new();
        for line in css.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_suffix('{') {
                if !rest.trim().is_empty() {
                    current_selector = rest.trim().to_string();
                }
                continue;
            }
            if let Some(brace_pos) = line.find('{') {
                if line.trim_end().ends_with('}') {
                    let selector = line[..brace_pos].trim();
                    let body = &line[brace_pos + 1..line.rfind('}').unwrap()];
                    visit(selector, body);
                    continue;
                }
            }
            if line == "}" {
                continue;
            }
            if !current_selector.is_empty() {
                visit(&current_selector, line);
            }
        }
    }

    fn is_exempt(selector: &str) -> bool {
        selector.contains(".zoom-")
            || SCALE_EXEMPT_SELECTORS
                .iter()
                .any(|exempt| selector.contains(exempt))
    }

    fn extract_px_values(body: &str, property: &str) -> Vec<u32> {
        let prefix = format!("{property}-");
        body.split(';')
            .filter_map(|decl| {
                let decl = decl.trim();
                let (name, value) = decl.split_once(':')?;
                let name = name.trim();
                (name == property || name.starts_with(&prefix)).then(|| value.trim())
            })
            .flat_map(|value| value.split_whitespace())
            .filter_map(|token| token.strip_suffix("px").and_then(|n| n.parse::<u32>().ok()))
            .collect()
    }

    #[test]
    fn base_font_sizes_conform_to_type_scale() {
        for_each_declaration(COMPONENT_STYLES, |selector, body| {
            if is_exempt(selector) {
                return;
            }
            for px in extract_px_values(body, "font-size") {
                assert!(
                    TYPE_SCALE_PRIMARY.contains(&px) || TYPE_SCALE_MICRO.contains(&px),
                    "selector `{selector}` uses off-scale font-size {px}px \
                     (expected one of {TYPE_SCALE_PRIMARY:?} or {TYPE_SCALE_MICRO:?})"
                );
            }
        });
    }

    #[test]
    fn base_letter_spacing_conforms_to_scale() {
        for_each_declaration(COMPONENT_STYLES, |selector, body| {
            if is_exempt(selector) {
                return;
            }
            for decl in body.split(';') {
                let decl = decl.trim();
                let Some((name, value)) = decl.split_once(':') else {
                    continue;
                };
                if name.trim() != "letter-spacing" {
                    continue;
                }
                let value = value.trim();
                assert!(
                    LETTER_SPACING_SCALE.contains(&value),
                    "selector `{selector}` uses off-scale letter-spacing {value} \
                     (expected one of {LETTER_SPACING_SCALE:?})"
                );
            }
        });
    }

    #[test]
    fn base_spacing_conforms_to_grid() {
        for_each_declaration(COMPONENT_STYLES, |selector, body| {
            if is_exempt(selector) {
                return;
            }
            for property in ["padding", "margin", "gap"] {
                for px in extract_px_values(body, property) {
                    assert!(
                        px == 0 || SPACING_GRID.contains(&px),
                        "selector `{selector}` uses off-grid {property} {px}px \
                         (expected 0 or one of {SPACING_GRID:?})"
                    );
                }
            }
        });
    }

    /// Every module identity theme (ADR-0009's per-module color table, plus
    /// the `.empty-theme` placeholder) must carry a `.theme-daylight`
    /// background override (issue #24 DoD: "Daylight theme implemented,
    /// covering all module color-coding").
    #[test]
    fn every_module_theme_has_a_daylight_override() {
        const MODULE_THEME_CLASSES: &[&str] = &[
            "api5500-theme",
            "buttercomp2-theme",
            "pultec-theme",
            "dynamic-eq-theme",
            "transformer-theme",
            "punch-theme",
            "haas-theme",
            "empty-theme",
        ];
        for class in MODULE_THEME_CLASSES {
            let base_selector = format!(".{class} {{");
            assert!(
                COMPONENT_STYLES.contains(&base_selector),
                "expected a base rule for `.{class}`"
            );
            let daylight_selector = format!(".theme-daylight .{class} {{");
            assert!(
                COMPONENT_STYLES.contains(&daylight_selector),
                "`.{class}` has no `.theme-daylight` background override"
            );
        }
    }

    /// The brass plate is explicitly excluded from theming per the issue's
    /// sign-off (stays brass in both Studio and Daylight — brand identity,
    /// not theme). Guards against a future edit accidentally reskinning it.
    #[test]
    fn brand_plate_is_not_themed() {
        assert!(
            !COMPONENT_STYLES.contains(".theme-daylight .brand-plate-brass"),
            "brand plate must stay brass in both themes per the issue #24 sign-off"
        );
    }
}
