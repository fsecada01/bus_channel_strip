# ADR-0019: A Resizable Window, With a Patched Copy of `vizia_baseview`

**Status**: Implemented

**Deciders**: Francis Secada, 2026-12-03

---

## Context

The window had five fixed sizes (the zoom levels). At 125% and above it did not fit some screens, and
there was no way to reach what was cut off.

nice-plug supports host resizing. Two things below it did not:

- `vizia_baseview`, at the pinned vizia revision, ignores `WindowEvent::SetSize`. The window only
  changes size together with the zoom.
- `vizia_plug`'s `ViziaEditor` does not tell the host that it can be resized.

## Decision

- `vendor/vizia_baseview` is a copy of the upstream crate, used through `[patch]` in `Cargo.toml`,
  with two changes: `SetSize` updates the window size and reapplies the scale, and the GL context is
  made current while the drawing surfaces are rebuilt.
- `src/host_resize.rs` wraps the vizia editor and answers the host's resize calls.
- A grip in the bottom right corner (`src/resize_grip.rs`) asks the host for a new size.
- The size before zoom is saved with the plugin state (`ui-window-width`, `ui-window-height`).
- The rack scrolls in both directions (`src/pan_row.rs`). The wheel scrolls up and down when the cards
  are taller than the rack and sideways otherwise.
- The Dynamic EQ view lays out at least 620 px tall and the Sheen view 690 px, and each scrolls in a
  shorter window.

## Consequences

- A vizia upgrade must also refresh the vendored copy, or drop it once upstream handles `SetSize`.
- The five selector bars no longer change with the mouse wheel, so a scroll cannot switch them. Nor
  do the buttons on the cards and in the two full views.
- A size the host sets while it is being asked for a zoom change fits the window but is not saved. A
  reply that arrives later cannot be told from a host resize, and is saved.
- A zoom change multiplies whatever size the window has. A large window zoomed up can exceed the
  screen unless the host limits it.
- VST3 reports every resize request as accepted (`nice-plug`), so only CLAP restores the old size
  after a refusal. A Windows or Linux host that never reports its display scale, with the display
  scaled, may size the window wrongly when its edges are dragged. Neither has been seen.
- The header does not wrap. The corner grip stops at 1100 px before zoom.
