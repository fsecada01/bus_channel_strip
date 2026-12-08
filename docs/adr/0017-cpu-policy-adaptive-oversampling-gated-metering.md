# ADR-0017: CPU Policy: Adaptive Saturation Oversampling, Editor-Gated True-Peak Meter, Scoped FTZ

**Status**: Implemented

**Deciders**: Project (Claude Code session, CPU-performance Phase 3)

---

## Context

The v2.0 roadmap fixed a 4x oversampling floor for every nonlinear module (decision of 2026-09-05, issue #14, "no CPU-saver toggle"). The reason was aliasing from `tanh`/polynomial/hysteresis stages at 44.1 and 48 kHz. That reasoning does not carry over to high host rates: at 88.2 kHz and above the audible band 20 Hz-20 kHz sits at or below 0.23 of the sample rate, so a saturator's harmonics have a full octave or more of headroom before they fold back into it.

The Phase 2 profile (design-cpu-performance.md, section 4) showed the oversampler at about 46% of the chain, with the four saturation stages (Transformer, Pultec tube, ButterComp2 All-Buttons, Sheen WARMTH) the largest users. Three display- or platform-level costs also showed up: the Punch true-peak detector (about 6.6% of the full chain, display-only), denormal handling (a per-module MXCSR write in Haas and none anywhere else), and nothing gating the work when no editor is open.

## Decision

1. **Adaptive saturation oversampling.** `oversampler::saturation_os_factor(sample_rate)` returns 4 below 88 kHz and 2 from there up. Transformer, Pultec tube, ButterComp2 All-Buttons and Sheen WARMTH build their `Oversampler`s and their `HysteresisCell` clock from it. The 4x constants stay as the *maximum*, sizing the stack scratch arrays; processing uses `up.len()` / `factor()`. Punch is not affected: it has its own user-selectable 4x/8x/16x factor.

   Evidence (`alias_vs_factor` in `src/perf_baseline.rs`, `tanh(4x)` of a 0.9-amplitude sine, power of everything in 20 Hz-20 kHz that is not a harmonic of the tone, relative to the fundamental): the 2x figure at 88.2/96 kHz is at or below the shipped 4x figure at 44.1/48 kHz for every tone tested (11 kHz tone: 2x at 88.2 kHz -56.1 dB vs 4x at 44.1 kHz -56.1 dB; 2x at 96 kHz -63.4 dB vs 4x at 48 kHz -56.1 dB; 7 kHz tone: -85.3/-86.3 dB vs -84.6/-88.7 dB). From 176.4 kHz up 2x equals 4x to the measurement precision.

   Measured saving at 96 kHz (A/B, min of 6 pinned runs, `cpu_baseline_per_module`): Sheen -44%, Pultec -40%, Transformer -38%, full chain -25%, worst case (linear-phase Pultec, Punch 16x) -22%.

2. **True-peak meter gated on editor-open.** `PunchModule::set_true_peak_enabled(editor_open)` skips the BS.1770 4x detector when the editor is closed; the reading falls to the floor and the audio is untouched. Saves 6-30% of Punch (full chain -6.7%).

3. **Scoped FTZ.** `nice-plug`'s `unsafe_flush_denormals` feature sets FTZ around each `process()` call and restores it afterwards. Haas's own unscoped `_mm_setcsr` write (which leaked FTZ/DAZ into the host thread) is removed; its anti-denormal dither stays.

## Consequences

**Easier:** High-rate sessions (88.2/96 kHz mixing is common) cost a quarter less. No new parameter, no UI, no preset impact.

**Harder:** The v2.0 "4x floor" now has a documented exception; the `*_OS_MAX` scratch-size constants (all defined from `oversampler::SATURATION_OS_MAX_FACTOR`) mean "maximum", not "the factor". Code that indexes scratch arrays must use the run-time factor (`os.factor()`, read before `upsample`), not the constant.

**Different:** Output at 88.2 kHz and above differs slightly from the previous 4x build (aliasing floor moves; the 23-tap halfband's passband behaviour dominates the measured residue in both). Saved sessions are unaffected in structure. Reported latency is unchanged: the inline saturation oversamplers never contributed to it. (Superseded by ADR-0020: they are now reported, and padded to whole samples.)

**Unchanged:** No parameter IDs changed. 44.1/48 kHz behaviour is bit-identical to before this ADR.

**Rejected for now:** a user-facing quality tier (a product decision, left to the owner), and 2x at 44.1/48 kHz (the measured aliasing is 25-30 dB worse on high tones there).
