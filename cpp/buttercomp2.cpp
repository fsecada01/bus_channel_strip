// SPDX-License-Identifier: GPL-3.0-or-later AND MIT
// Copyright (C) 2025-2026 Francis Secada (FFI wrapper and modifications)
// Copyright (c) 2018 Chris Johnson (ButterComp2 algorithm from Airwindows, MIT License)
// The upstream MIT notice is reproduced in THIRD_PARTY_NOTICES.md.
#include "buttercomp2.h"
#include <algorithm>
#include <cmath>
#include <cstdlib>

// Port of Airwindows ButterComp2 (plugins/WinVST/ButterComp2/ButterComp2Proc.cpp at
// https://github.com/airwindows/airwindows). The per-sample maths follows the original.
// Differences, all outside it (docs/adr/0018-classic-is-airwindows-buttercomp2.md):
//   - no noise injection or output dither (nice-plug flushes denormals);
//   - a non-finite input sample is read as silence, and what one sample can add to the
//     detector is limited;
//   - the detector has a floor, which caps its gain at +6 dB. The original's winds up
//     without limit on one-sided input and then bursts thousands of times over full scale;
//   - exact digital silence updates both halves (in the original, its added noise decides
//     which half updates);
//   - a knob move is ramped across one block instead of stepping;
//   - at Compress 0 the detector returns to rest (the original's stops there and keeps
//     whatever gain reduction it had);
//   - a gain reduction reading for the meter;
//   - an optional high-pass on what the detector hears. Off, the detector hears the
//     input as the original does.

namespace {
// Block-rate smoothing time constant for the GR meter reading: fast enough to feel
// responsive, slow enough not to flicker between blocks.
constexpr double kGrMeterSmoothTcSeconds = 0.05;
// 1 / sqrt(2), so a control (1 / target^2) never exceeds 2. A target is the average of
// max(0, 1 + x)^2, which stays near 1 or above for any signal that averages zero; only long
// one-sided input drives it down.
constexpr double kMinTarget = 0.7071067811865476;
// Largest mirrored input (1 + driven sample) the detector sees: +26 dBFS at full drive.
constexpr double kMaxDetectorInput = 100.0;
// How fast the detector returns to rest at Compress 0.
constexpr double kReleaseAtZeroTcSeconds = 0.05;
// The original's knob laws.
constexpr double kMaxDriveDb = 14.0;       // input drive at Compress 1
constexpr double kDetectorRate = 0.012;    // detector speed per sample, scaled by
constexpr double kDetectorDivisor = 135.0; // Compress over this
constexpr double kMakeupDivisor = 1.5;     // share of the drive taken back after
constexpr double kOutputRange = 2.0;       // linear gain at Output 1
// The sample rate the original's time constants are written for.
constexpr double kReferenceRate = 44100.0;

enum Side { kPos = 0, kNeg = 1 };

struct Channel {
    // The two interleaved compressors (A and B), each with a positive and a negative control.
    double control_a[2];
    double control_b[2];
    double target[2];
    double last_output;
    // Sidechain high-pass history, direct form I.
    double x1, x2, y1, y2;
};

// Biquad coefficients with a0 = 1.
struct HighPass {
    double b0, b1, b2, a1, a2;
};

void clear_sidechain(Channel& ch) {
    ch.x1 = ch.x2 = ch.y1 = ch.y2 = 0.0;
}

double filter_sidechain(Channel& ch, const HighPass& f, double x) {
    const double y = f.b0 * x + f.b1 * ch.x1 + f.b2 * ch.x2 - f.a1 * ch.y1 - f.a2 * ch.y2;
    ch.x2 = ch.x1;
    ch.x1 = x;
    ch.y2 = ch.y1;
    ch.y1 = y;
    return y;
}

struct Settings {
    double compress; // A
    double output;   // B
    double dry_wet;  // C
};

// The values the original derives from its knobs at the top of every block.
struct Derived {
    double input_gain;
    double comp_factor;
    double output_gain; // makeup divisor
    double output;
    double wet;
};

Derived derive(const Settings& s) {
    Derived d;
    d.input_gain = std::pow(10.0, (s.compress * kMaxDriveDb) / 20.0);
    d.comp_factor = kDetectorRate * (s.compress / kDetectorDivisor);
    d.output_gain = (d.input_gain - 1.0) / kMakeupDivisor + 1.0;
    d.output = s.output * kOutputRange;
    d.wet = s.dry_wet;
    return d;
}

void reset_channel(Channel& ch) {
    for (int side = 0; side < 2; side++) {
        ch.control_a[side] = 1.0;
        ch.control_b[side] = 1.0;
        ch.target[side] = 1.0;
    }
    ch.last_output = 0.0;
    clear_sidechain(ch);
}

// One step of every detector value toward its resting value of 1 (unity gain).
void relax_channel(Channel& ch, double step) {
    for (int side = 0; side < 2; side++) {
        ch.control_a[side] += (1.0 - ch.control_a[side]) * step;
        ch.control_b[side] += (1.0 - ch.control_b[side]) * step;
        ch.target[side] += (1.0 - ch.target[side]) * step;
    }
}

double clamp_unit(double v) {
    return std::max(0.0, std::min(1.0, v));
}

// One sample of one channel. The detector hears `heard`, which is `dry` unless the
// sidechain is filtered. `multiplier_out` receives the compressor's gain.
double process_sample(Channel& ch, double dry, double heard, const Derived& d,
                      double overall_scale, bool flip, double& multiplier_out) {
    const double input = dry * d.input_gain;
    const double detect = heard * d.input_gain;

    // Recovery slows while the output has been high.
    double remainder = d.comp_factor / (1.0 + std::fabs(ch.last_output));
    remainder /= overall_scale;
    const double divisor = 1.0 - remainder;

    // Mirrored targets for the positive and negative halves of the wave.
    double half[2];
    double calc[2];
    const double mirrored[2] = {detect + 1.0, -detect + 1.0};
    for (int side = 0; side < 2; side++) {
        const double v = std::min(kMaxDetectorInput, std::max(0.0, mirrored[side]));
        half[side] = std::min(1.0, v / 2.0);
        ch.target[side] = std::max(kMinTarget, ch.target[side] * divisor + v * v * remainder);
        const double inverse = 1.0 / ch.target[side];
        calc[side] = inverse * inverse;
    }

    // Each of the four controls updates only when its side and its turn are active (both
    // sides at exactly zero).
    double* control = flip ? ch.control_a : ch.control_b;
    if (detect >= 0.0) {
        control[kPos] = control[kPos] * divisor + calc[kPos] * remainder;
    }
    if (detect <= 0.0) {
        control[kNeg] = control[kNeg] * divisor + calc[kNeg] * remainder;
    }

    const double multiplier = control[kPos] * half[kPos] + control[kNeg] * half[kNeg];
    multiplier_out = multiplier;

    double output = input * multiplier / d.output_gain;
    output *= d.output;
    output = output * d.wet + dry * (1.0 - d.wet);
    ch.last_output = output;
    return output;
}
} // namespace

struct ButterComp2State {
    double sample_rate;

    // Requested by the host, and what the last processed sample used.
    Settings target;
    Settings applied;
    // False until a block has run since creation, reset or a skip: the next one takes the
    // requested values at once instead of ramping from old ones.
    bool ramp_primed;

    // Block-rate smoothed linear gain (1.0 = no reduction) of the most-reduced sample in a
    // block, across both channels. Display only.
    double gr_meter_smoothed;

    Channel channels[2]; // left, right
    bool sidechain_on;
    HighPass sidechain;
    // Which of the two interleaved compressors runs on this sample.
    bool flip;
};

extern "C" {

ButterComp2State* buttercomp2_create(double sample_rate) {
    ButterComp2State* state = (ButterComp2State*)calloc(1, sizeof(ButterComp2State));
    if (!state) return nullptr;

    state->sample_rate = sample_rate;
    // Compress 0, Output 0.5, fully wet: unity.
    state->target = {0.0, 0.5, 1.0};
    buttercomp2_reset(state);
    return state;
}

void buttercomp2_destroy(ButterComp2State* state) {
    if (state) {
        free(state);
    }
}

void buttercomp2_set_compress(ButterComp2State* state, double compress) {
    if (state) {
        state->target.compress = clamp_unit(compress);
    }
}

void buttercomp2_set_output(ButterComp2State* state, double output) {
    if (state) {
        state->target.output = clamp_unit(output);
    }
}

void buttercomp2_set_dry_wet(ButterComp2State* state, double dry_wet) {
    if (state) {
        state->target.dry_wet = clamp_unit(dry_wet);
    }
}

void buttercomp2_set_sidechain_hp(ButterComp2State* state, int enabled,
                                  double b0, double b1, double b2,
                                  double a1, double a2) {
    if (!state) return;

    // Switching on starts from silence; retuning keeps the history, so it does not click.
    if (enabled && !state->sidechain_on) {
        for (Channel& ch : state->channels) {
            clear_sidechain(ch);
        }
    }
    state->sidechain_on = enabled != 0;
    state->sidechain = {b0, b1, b2, a1, a2};
}

void buttercomp2_snap_parameters(ButterComp2State* state) {
    if (state) {
        state->ramp_primed = false;
    }
}

void buttercomp2_reset(ButterComp2State* state) {
    if (!state) return;

    for (Channel& ch : state->channels) {
        reset_channel(ch);
    }
    state->flip = false;
    state->ramp_primed = false;
    state->gr_meter_smoothed = 1.0;
}

void buttercomp2_process_stereo(ButterComp2State* state,
                                float* left_channel,
                                float* right_channel,
                                int num_samples) {
    if (!state || !left_channel || !right_channel || num_samples <= 0) return;

    if (!state->ramp_primed) {
        // The audio the sidechain filter remembers is no longer the last audio.
        for (Channel& ch : state->channels) {
            clear_sidechain(ch);
        }
        state->applied = state->target;
        state->ramp_primed = true;
    }
    const Settings start = state->applied;
    const Settings end = state->target;
    const bool ramping = start.compress != end.compress || start.output != end.output ||
                         start.dry_wet != end.dry_wet;

    const double overall_scale = state->sample_rate / kReferenceRate;
    Derived derived = derive(end);
    double block_min_gain = 1.0;
    const double release_at_zero =
        1.0 - std::exp(-1.0 / (kReleaseAtZeroTcSeconds * state->sample_rate));
    float* channels[2] = {left_channel, right_channel};

    for (int i = 0; i < num_samples; i++) {
        if (ramping) {
            const double t = double(i + 1) / double(num_samples);
            derived = derive({start.compress + (end.compress - start.compress) * t,
                              start.output + (end.output - start.output) * t,
                              start.dry_wet + (end.dry_wet - start.dry_wet) * t});
        }
        for (int ch = 0; ch < 2; ch++) {
            double input = (double)channels[ch][i];
            if (!std::isfinite(input)) input = 0.0;
            if (derived.comp_factor == 0.0) {
                relax_channel(state->channels[ch], release_at_zero);
            }
            double multiplier = 1.0;
            const double heard =
                state->sidechain_on
                    ? filter_sidechain(state->channels[ch], state->sidechain, input)
                    : input;
            const double output = process_sample(state->channels[ch], input, heard, derived,
                                                 overall_scale, state->flip, multiplier);
            block_min_gain = std::min(block_min_gain, multiplier);
            channels[ch][i] = (float)output;
        }
        // Shared by both channels, once per frame.
        state->flip = !state->flip;
    }
    state->applied = end;

    const double block_duration_s = (double)num_samples / state->sample_rate;
    const double smooth = std::exp(-block_duration_s / kGrMeterSmoothTcSeconds);
    state->gr_meter_smoothed =
        smooth * state->gr_meter_smoothed + (1.0 - smooth) * block_min_gain;
}

double buttercomp2_get_gain_reduction_db(ButterComp2State* state) {
    if (!state) return 0.0;
    double gain = std::max(state->gr_meter_smoothed, 1e-9);
    // Rounding can leave the gain at rest a hair above 1.
    return std::max(0.0, -20.0 * std::log10(gain));
}

} // extern "C"
