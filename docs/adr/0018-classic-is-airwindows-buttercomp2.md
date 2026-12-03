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
- A non-finite input sample is read as silence, and the detector sees at most 100 (+26 dBFS at full
  drive), so one huge sample cannot mute half of the wave for seconds.
- **The detector target has a floor of 1/sqrt(2), which caps its gain at +6 dB.** The original has
  none, so one-sided input winds its gain up. In the first version of this port, which only kept
  the numbers finite, the audio after 8 s of one-sided input came out about 3400 times over full
  scale.
  A signal that averages zero keeps the target near 1 or above, so it never meets the floor.
- Exact digital silence updates both halves, so neither is left holding its reduction. In the
  original, the added noise decides which half updates during silence, mostly the positive one,
  so it comes back lopsided. After a 1 s gap at full Compress on a -3 dBFS 100 Hz tone, its
  positive and negative peaks are -7.4 and -20.2 dBFS; here they are -7.1 and -7.2 dBFS.
- A knob move is ramped across one block. A move made while the compressor sat a block out is not.
- **At Compress 0 the detector returns to rest (50 ms time constant).** In the original the detector's
  speed is proportional to Compress, so at 0 it stops and keeps whatever gain reduction it had.
  Settings above 0 are unaffected.
- A gain reduction reading for the meter: the smallest gain multiplier in each block, smoothed.

The program-dependent release of ADR-0014 is removed: it scaled the release speed of the code that
is gone. `comp_adaptive_env_bypass` stays as a parameter with no effect, so that saved sessions and
automation still load.

`classic_matches_the_upstream_algorithm` compares the C++ with a Rust transcription of the original
loop. Both were written from the upstream source, so the port was also checked against the original
itself on 2026-12-03: its three source files, compiled unmodified with a stand-in SDK header,
against `cpp/buttercomp2.cpp`, over 400 combinations of 5 signals, 4 sample rates (44.1 to
192 kHz) and knob settings. Without stretches of exact silence, the largest sample difference was
2.4e-7 (-132 dBFS), which is float rounding. That harness is not in the repository, and the
released Airwindows binary was not run.

## Consequences

- Sessions that use Classic sound different. This lands before 2.0.0 is final.
- At Compress 0 and Output 0.5, Classic is 1.6 dB quieter than before.
- The compressor is slow, and Compress sets its speed as much as its depth. On a -24 to -3 dBFS step,
  90% of the gain change takes 5 s at Compress 1.0, 12 s at 0.35 and 39 s at 0.1; recovery takes 2,
  7 and 26 s. Transients pass. This is the original's behaviour. Only Compress exactly 0 releases
  quickly: turning it from high to nearly 0 leaves the old reduction in place for a long time.
- As in the other models, a bypassed or removed compressor keeps its detector state and returns
  with the gain reduction it had. Resetting it on return would let loud material through
  uncompressed for seconds.
- Classic's `SC HP` knob still does nothing. Wiring it needs a detector input separate from the
  audio path.
