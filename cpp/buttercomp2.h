// SPDX-License-Identifier: GPL-3.0-or-later AND MIT
// Copyright (C) 2025-2026 Francis Secada (FFI wrapper and modifications)
// Copyright (c) 2018 Chris Johnson (ButterComp2 algorithm from Airwindows, MIT License)
// The upstream MIT notice is reproduced in THIRD_PARTY_NOTICES.md.
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

// ButterComp2 FFI wrapper for Rust integration
// A port of Airwindows ButterComp2 (MIT License)

typedef struct ButterComp2State ButterComp2State;

// Create/destroy ButterComp2 instance
ButterComp2State* buttercomp2_create(double sample_rate);
void buttercomp2_destroy(ButterComp2State* state);

// Set parameters: the original's three knobs, each 0.0 to 1.0
void buttercomp2_set_compress(ButterComp2State* state, double compress);
void buttercomp2_set_output(ButterComp2State* state, double output);
void buttercomp2_set_dry_wet(ButterComp2State* state, double dry_wet);

// High-pass what the detector hears, as a biquad with a0 = 1. The audio is not filtered.
// Pass enabled = 0 to let the detector hear everything.
void buttercomp2_set_sidechain_hp(ButterComp2State* state, int enabled,
                                  double b0, double b1, double b2,
                                  double a1, double a2);

// Take the next block's parameters at once instead of ramping to them (call after
// the compressor sat a block out).
void buttercomp2_snap_parameters(ButterComp2State* state);

// Process stereo audio (in-place)
void buttercomp2_process_stereo(ButterComp2State* state, 
                                float* left_channel, 
                                float* right_channel, 
                                int num_samples);

// Return to the initial state
void buttercomp2_reset(ButterComp2State* state);

// #22: current gain reduction in dB (0.0 = no reduction, positive = amount
// of attenuation), block-rate smoothed. For the GUI meter only.
double buttercomp2_get_gain_reduction_db(ButterComp2State* state);

#ifdef __cplusplus
}
#endif