# ADR-0020: The Saturation Stages Report a Constant Latency

**Status**: Accepted

**Deciders**: Francis Secada (Claude Code session, issue #74)

---

## Context

Five inline oversampled passes delay the audio: Pultec's tube stage, the Transformer's input and output stages, the FET compressor's saturation stage and Sheen WARMTH. Each was 16.5 samples at 4x and 11 at 2x, applied whenever its module ran, and none was reported to the host (ADR-0017 recorded the omission). A reader of the 2.0.0-beta.2 announcement pointed this out. An impulse through `process()` at 48 kHz confirmed it: 16.5 samples on a fresh instance (Sheen is on by default), 33 with the Transformer alone and about 82 with everything engaged, all reported as 0. A processed bus blended with a dry copy comb-filtered, with the first notch near 1.45 kHz for one pass, and global bypass moved the audio in time.

## Decision

1. **Whole samples per pass.** `Oversampler::new_saturation` pads the round trip by 2 oversampled samples at 4x, making a pass 17 samples. 2x is 11 already. Punch and the true-peak meter are unchanged.
2. **A constant figure.** The plugin always reports all five passes (85 samples below 88.2 kHz, 55 from there up), on top of Pultec linear phase and an engaged Punch as before.
3. **Every pass always delays.** A module that is bypassed, out of the rack, on another compressor model or under global bypass runs its signal through its own `SatDryPath` ring (`SatDryPath::drain`). Global bypass walks the delays in the order processing does.
4. **What is heard around a switch is the untouched input.** A stage's own ring holds audio partway through its gain staging (after a drive or an IN trim, before the make-up), so it cannot stand in for the stage. `AlignedBypass` (`src/aligned_bypass.rs`) keeps a delayed copy of the input around each slot module with a constant latency, trims included, and around the whole plugin for global bypass. Switching off cuts to that copy. Switching on, or to or from the FET model, stays on it until the delays have refilled, then fades into the processed audio over 1 ms. The module rings are still fed so that they are current.

## Rejected

- **Following what is engaged.** Lower latency with modules off, but the host re-compensates on every toggle.
- **Rounding the report** and leaving the half sample. A 50/50 blend would still have been about 2 dB down at 20 kHz at 48 kHz (calculated).
- **One compensating delay after the rack** for whatever did not run. It was built first and measured: each toggle moved delay between that buffer and a module, putting about 85 samples of misaligned audio into the output.

## Consequences

- A plugin with every module off still adds 85 samples (1.8 ms at 48 kHz), which matters only for live monitoring.
- Switching a module, the compressor model or global bypass no longer drops or shifts audio, or plays a few samples with half of a gain pair applied.
- A switch back on is heard late by that module's latency plus the fade (about 1.4 ms at 48 kHz, 12 ms with Pultec in linear phase, and the whole reported latency for global bypass).
- A delayed module takes its trims at once on return from bypass instead of gliding over 20 ms.
- Auto Gain compares the output with the input delayed by the latency ahead of its measurement.
- Punch is outside item 4: its latency changes with its bypass, which the host re-compensates.
- Dragging a module to another slot, or out of the rack, during playback changes the order of the delays and can still be heard as a short splice.
- Processed audio is half a sample later per 4x pass than in beta.2, so renders do not null against it.
- The delayed-dry path is now a plain integer delay; the 32-tap fractional filter it needed is gone.
- No parameter IDs changed.

`test_reported_latency_matches_measured_delay`, `test_toggling_does_not_disturb_the_audio`, the `test_switching_*_stays_flat` tests and `test_auto_gain_compares_time_aligned_audio` hold this.
