# ADR-0018: The Classic Compressor Is a Port of Airwindows ButterComp2

**Status**: Implemented

**Deciders**: Francis Secada, 2026-12-02

Supersedes [ADR-0014](0014-buttercomp2-adaptive-envelope.md). Corrects [ADR-0008](0008-buttercomp2-ffi-wrapper.md).

---

## Context

ADR-0008 says `cpp/` wraps the original Airwindows source. It did not. From the first commit,
`cpp/buttercomp2.cpp` was a different algorithm that carried the name. Its detector had a time constant
of about 1000 seconds, so it applied no compression: on a 100 Hz sine at full Compress, the level
rose by the same 6.2 dB whatever the input level, and the default settings added 1.6 dB. The README,
the site and `THIRD_PARTY_NOTICES.md` described the original.

Classic is the default compressor model. No factory preset uses it.

## Decision

Replace the body of `cpp/buttercomp2.cpp` with a port of `ButterComp2Proc.cpp`, keeping the
`extern "C"` boundary. The Compress, Output and Dry/Wet parameters are the original's A, B and C
knobs with no rescaling, so the defaults (0, 0.5, 1) are unity.

The per-sample maths follows the original. These differences are deliberate:

- No noise injection and no output dither. nice-plug already flushes denormals.
- A non-finite input sample is read as silence, and the detector target has a floor of 1e-10.
- A knob move is ramped across one block. A move made while the compressor sat a block out is not.
- **At Compress 0 the detector returns to rest (50 ms time constant).** In the original the detector's
  speed is proportional to Compress, so at 0 it stops and keeps whatever gain reduction it had.
  Settings above 0 are unaffected.
- A gain reduction reading for the meter: the smallest gain multiplier in each block, smoothed.

The program-dependent release of ADR-0014 is removed: it scaled the release speed of the code that
is gone. `comp_adaptive_env_bypass` stays as a parameter with no effect, so that saved sessions and
automation still load.

`classic_matches_the_upstream_algorithm` compares the C++ with a Rust transcription of the original
loop. Both were written from the upstream source; neither is the Airwindows binary.

## Consequences

- Sessions that use Classic sound different. This lands before 2.0.0 is final.
- At Compress 0 and Output 0.5, Classic is 1.6 dB quieter than before.
- The compressor is slow. On a -24 to -3 dBFS step it takes about 5 s to reach 90% of its gain
  change, and 2 to 6 s to recover, so transients pass. This is the original's behaviour.
- Classic's `SC HP` knob still does nothing. Wiring it needs a detector input separate from the
  audio path.
