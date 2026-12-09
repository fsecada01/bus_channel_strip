---
title: Parameter Reference
description: Complete reference for all 187 parameter IDs
---

:::caution[Parameter ID Stability]
Parameter IDs are permanent. Changing an `#[id = "..."]` value breaks existing DAW sessions and presets. Never rename IDs — add new ones with new names instead.
:::

Parameter IDs are written into every DAW session file and preset. The display name (shown in the DAW) can change, but the `#[id]` string never can.

This page lists every parameter ID the plugin defines (187 in total). The ranges, defaults, units, skews and smoothing styles below are taken from the definitions in `src/params/`. "Skewed range" means a non-linear fader curve, and a negative skew factor gives the low end of the range more fader travel.

:::note[Default state]
A fresh instance starts with every slot module bypassed: `eq_bypass`, `comp_bypass`, `pultec_bypass`, `dyneq_bypass`, `transformer_bypass`, `haas_bypass` and `punch_bypass` default to on. Sheen is pinned at the master end and starts engaged (`sheen_bypass` defaults to off), so a fresh instance still colours the audio. Turn on `sheen_bypass` to leave the signal to the slot modules, or `global_bypass` to bypass everything.
:::

---

## Latency

The plugin tells the host how much it delays the audio, so delay compensation keeps it aligned with the rest of the session.

| Source | Samples | When |
|---|---|---|
| Saturation oversampling | 85 below 88.2 kHz, 55 from there up | always |
| Pultec Linear Phase | 512 | while the switch is on |
| Punch | fixed alignment delay | while Punch is not bypassed |

The saturation figure does not change when you bypass, remove or switch modules, so those never move the audio in time. Dragging a module to another place in the rack during playback can still be heard briefly.

Bypassing Pultec, Transformer, the compressor or Sheen, and global bypass, crossfade over 5 ms. A change to or from the FET compressor does too, about 50 ms after the click, so that the new model has caught up with the level.

Dynamic EQ's external sidechain is not delayed to match, so it arrives early by the latency of the stages ahead of Dynamic EQ: up to 142 samples (3 ms) at 48 kHz, which is 68 from the saturation stages and 74 from an engaged Punch, plus 512 with Pultec ahead of it in linear phase (654 in all).

## Global

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Input Gain | `input_gain` | -30 to +30 | 0 | dB | Trim ahead of the first module (the `IN` strip). Stored as linear, displayed as dB. Logarithmic smoothing (50 ms). Sessions and presets saved without it load at 0 dB. Auto Gain corrects by at most about ±18 dB, so a larger trim is only partly compensated |
| Gain | `gain` | -30 to +30 | 0 | dB | Master output gain, the last stage of the chain (the `OUT` strip). Stored as linear, displayed as dB. Logarithmic smoothing (50 ms) |
| Bypass | `global_bypass` | on/off | off | — | Passes audio through without running any module, Sheen included, and without Input Gain or Gain. The latency reported to the host is held, so toggling bypass does not move the signal in time |
| Auto Gain | `global_auto_gain` | on/off | off | — | Measures the RMS level after Input Gain and again after the slot modules, smooths that correction, and undoes Input Gain as it moves, so the output matches the level before Input Gain. Sheen sits after the second measurement, so its lift and its trims are not compensated away. The slot modules' trims are inside it, so they are. The correction is limited to about ±18 dB and is applied after Sheen, before the master Gain |

---

## Module trims

Gain ahead of and behind each slot module and Sheen, set with the `IN` and `OUT` faders on its card and in its detailed view. The faders cover ±12 dB, with a switch for the full ±24 dB; a trim beyond ±12 dB shows the wide range whatever the switch says. A change glides, so automating a trim does not click. While **Trim Link** is on, the input trim is taken back off after the module; it does not match loudness. A bypassed module sits at unity whatever its trims say. With **Auto Gain** on, the correction is measured around the slot modules, so it takes a slot module's trims back out and they do nothing audible; Sheen's trims sit outside that measurement and stay audible. Sessions saved before these existed load at 0 dB with Link on, which changes nothing.

| Parameter Name | ID | Range | Default | Unit |
|---------------|-----|-------|---------|------|
| API 5500 In Trim | `api5500_trim_in` | -24 to +24 | 0 | dB |
| API 5500 Out Trim | `api5500_trim_out` | -24 to +24 | 0 | dB |
| API 5500 Trim Link | `api5500_trim_link` | on/off | on | — |
| Comp In Trim | `comp_trim_in` | -24 to +24 | 0 | dB |
| Comp Out Trim | `comp_trim_out` | -24 to +24 | 0 | dB |
| Comp Trim Link | `comp_trim_link` | on/off | on | — |
| Pultec In Trim | `pultec_trim_in` | -24 to +24 | 0 | dB |
| Pultec Out Trim | `pultec_trim_out` | -24 to +24 | 0 | dB |
| Pultec Trim Link | `pultec_trim_link` | on/off | on | — |
| Dyn EQ In Trim | `dyneq_trim_in` | -24 to +24 | 0 | dB |
| Dyn EQ Out Trim | `dyneq_trim_out` | -24 to +24 | 0 | dB |
| Dyn EQ Trim Link | `dyneq_trim_link` | on/off | on | — |
| Transformer In Trim | `transformer_trim_in` | -24 to +24 | 0 | dB |
| Transformer Out Trim | `transformer_trim_out` | -24 to +24 | 0 | dB |
| Transformer Trim Link | `transformer_trim_link` | on/off | on | — |
| Punch In Trim | `punch_trim_in` | -24 to +24 | 0 | dB |
| Punch Out Trim | `punch_trim_out` | -24 to +24 | 0 | dB |
| Punch Trim Link | `punch_trim_link` | on/off | on | — |
| Haas In Trim | `haas_trim_in` | -24 to +24 | 0 | dB |
| Haas Out Trim | `haas_trim_out` | -24 to +24 | 0 | dB |
| Haas Trim Link | `haas_trim_link` | on/off | on | — |
| Sheen In Trim | `sheen_trim_in` | -24 to +24 | 0 | dB |
| Sheen Out Trim | `sheen_trim_out` | -24 to +24 | 0 | dB |
| Sheen Trim Link | `sheen_trim_link` | on/off | on | — |

---

## API5500 EQ

5-band semi-parametric equalizer. LF and HF are shelving filters. LMF, MF, and HMF are fully parametric with Q control.

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| EQ Bypass | `eq_bypass` | on/off | on | — | Bypasses entire API5500 EQ module |
| LF Freq | `lf_freq` | 20–400 | 100 | Hz | Low shelf frequency. Skewed range (skew factor -2) |
| LF Gain | `lf_gain` | -15 to +15 | 0 | dB | Low shelf boost/cut |
| LMF Freq | `lmf_freq` | 50–2000 | 200 | Hz | Low-mid parametric center frequency. Skewed range (skew factor -2) |
| LMF Gain | `lmf_gain` | -15 to +15 | 0 | dB | Low-mid boost/cut |
| LMF Q | `lmf_q` | 0.1–10 | 0.7 | — | Low-mid bandwidth. Skewed range (skew factor -1) |
| MF Freq | `mf_freq` | 200–8000 | 1000 | Hz | Mid parametric center frequency. Skewed range (skew factor -2) |
| MF Gain | `mf_gain` | -15 to +15 | 0 | dB | Mid boost/cut |
| MF Q | `mf_q` | 0.1–10 | 0.7 | — | Mid bandwidth. Skewed range (skew factor -1) |
| HMF Freq | `hmf_freq` | 1000–15000 | 3000 | Hz | High-mid parametric center frequency. Skewed range (skew factor -2) |
| HMF Gain | `hmf_gain` | -15 to +15 | 0 | dB | High-mid boost/cut |
| HMF Q | `hmf_q` | 0.1–10 | 0.7 | — | High-mid bandwidth. Skewed range (skew factor -1) |
| HF Freq | `hf_freq` | 3000–20000 | 10000 | Hz | High shelf frequency. Skewed range (skew factor -2) |
| HF Gain | `hf_gain` | -15 to +15 | 0 | dB | High shelf boost/cut |

---

## ButterComp2

Compressor with four selectable models. **Classic** is the Airwindows ButterComp2 algorithm, ported from C++ via `extern "C"` FFI. **Optical**, **VCA** and **1176 FET** are alternative compressors. `comp_model` picks the active model, and each model reads only its own controls (listed in the subsections below). Bypass and the model selector apply to all models.

### Model and bypass

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Comp Bypass | `comp_bypass` | on/off | on | — | Bypasses compressor module |
| Model | `comp_model` | enum | Classic | — | Selects the active compressor. Variants: `Classic`, `Optical`, `VCA`, `1176 FET`. Classic uses the Classic controls, Optical the Optical controls, VCA the VCA controls and 1176 FET the FET controls |
| SC HP | `comp_sc_hp` | 20–400 | 20 | Hz | Sidechain high-pass corner for the detector, used by all four models (Classic, VCA, Optical and 1176 FET). 20 Hz = effectively off. Skewed range (skew factor -1.5) |
| Comp Mix | `comp_dry_wet` | 0–1 | 1 | — | All models. Dry/wet blend. 1.0 = fully compressed |

### Classic model controls

Controls follow the Airwindows parameter convention (0.0–1.0 normalized ranges with internal mapping).

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Compress | `comp_compress` | 0–1 | 0 | — | Classic model only. Drive and speed of the compressor. 0 = unchanged signal, 1 = maximum |
| Comp Output | `comp_output` | 0–1 | 0.5 | — | Classic model only. Output gain, 0 to 2x. 0.5 = unity |
| Comp Adaptive Env Bypass | `comp_adaptive_env_bypass` | on/off | off | — | No effect. Kept so that saved sessions and automation still load. |

### VCA model controls

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| VCA Threshold | `comp_vca_thresh` | -60 to 0 | -18 | dB | VCA model only. Detection threshold. Linear smoothing (5 ms) |
| VCA Ratio | `comp_vca_ratio` | 1–20 | 4 | — | VCA model only. Compression ratio. Linear smoothing (5 ms) |
| VCA Attack | `comp_vca_atk` | 0.1–100 | 10 | ms | VCA model only. Attack time. Linear smoothing (5 ms) |
| VCA Release | `comp_vca_rel` | 10–1000 | 100 | ms | VCA model only. Release time. Linear smoothing (5 ms) |

### Optical model controls

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Opt Threshold | `comp_opt_thresh` | -60 to 0 | -12 | dB | Optical model only. Detection threshold. Linear smoothing (5 ms) |
| Opt Speed | `comp_opt_speed` | 0–1 | 0.5 | — | Optical model only. Higher is faster: the control sweeps attack from about 50 ms down to 3 ms and release from about 3000 ms down to 80 ms. Shown as a percentage in the host. Linear smoothing (5 ms) |
| Opt Character | `comp_opt_char` | 0–1 | 0.5 | — | Optical model only. Character. Higher gives more program memory and a tighter knee (the knee narrows from 12 dB to 3 dB across the range). Shown as a percentage in the host. Linear smoothing (5 ms) |

### 1176 FET model controls

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| FET Input | `comp_fet_input` | -20 to +40 | 0 | dB | 1176 FET model only. Input drive into the compressor. Linear smoothing (5 ms) |
| FET Output | `comp_fet_output` | -20 to +20 | 0 | dB | 1176 FET model only. Output make-up level. Linear smoothing (5 ms) |
| FET Attack | `comp_fet_atk` | 0.02–0.8 | 0.2 | ms | 1176 FET model only. Attack time. Skewed range (skew factor -2). Linear smoothing (5 ms). Ignored when FET Ratio is `ALL`, which uses a fixed 0.02 ms attack |
| FET Release | `comp_fet_rel` | 50–1100 | 250 | ms | 1176 FET model only. Release time. Skewed range (skew factor -2). Linear smoothing (5 ms) |
| FET Ratio | `comp_fet_ratio` | enum | 4:1 | — | 1176 FET model only. Variants: `4:1`, `8:1`, `12:1`, `20:1`, `ALL`. `ALL` is the all-buttons-in mode: the gain computer runs at 20:1 with a separate gain-reduction cap |
| FET Auto Release | `comp_fet_auto` | on/off | off | — | 1176 FET model only. When on, the release time scales with the current gain-reduction depth (about 40 ms to 1100 ms) instead of following the Release control. ALL ratio mode uses its own release blend |

---

## Pultec EQ

Pultec EQP-1A style passive equalizer with simultaneous boost/cut and tube saturation. Frequencies are continuous controls, not the hardware's stepped switch positions. The low-frequency boost and attenuation have independent frequency and bandwidth controls, so the classic boost-and-cut low-end trick works (for example boost at 60 Hz, attenuate at 200 Hz).

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Pultec Bypass | `pultec_bypass` | on/off | on | — | Bypasses Pultec EQ module |
| LF Boost Freq | `pultec_lf_boost_freq` | 20–300 | 60 | Hz | Low-frequency boost center frequency. Skewed range (skew factor -1) |
| LF Boost | `pultec_lf_boost_gain` | 0–18 | 0 | dB | Low-frequency shelf boost amount |
| LF Boost BW | `pultec_lf_bw` | 0–1 | 0.67 | — | Low-frequency boost shelf width. 0 = narrow/modern (Q 1.0), 1 = wide/vintage (Q 0.25). The 0.67 default gives the warm Q 0.5 shelf |
| LF Atten Freq | `pultec_lf_cut_freq` | 20–400 | 100 | Hz | Low-frequency attenuation frequency, independent of the boost frequency. Skewed range (skew factor -1) |
| LF Atten | `pultec_lf_cut_gain` | 0–18 | 0 | dB | Low-frequency attenuation amount |
| LF Atten BW | `pultec_lf_cut_bw` | 0–1 | 0.5 | — | Low-frequency attenuation shelf width. Same convention as LF Boost BW (0 = Q 1.0, 1 = Q 0.25) |
| HF Boost Freq | `pultec_hf_boost_freq` | 5000–20000 | 10000 | Hz | High-frequency boost center frequency. Skewed range (skew factor -1) |
| HF Boost | `pultec_hf_boost_gain` | 0–10 | 0 | dB | High-frequency boost amount |
| HF Bandwidth | `pultec_hf_boost_bandwidth` | 0–1 | 0.5 | — | High-frequency boost bandwidth. Maps to Q 0.6 to 2.0 (0.6 + 1.4 times the square of the value) |
| HF Atten Freq | `pultec_hf_cut_freq` | 5000–20000 | 10000 | Hz | High-frequency attenuation frequency. Skewed range (skew factor -1) |
| HF Atten | `pultec_hf_cut_gain` | 0–8 | 0 | dB | High-frequency attenuation amount |
| Tube Drive | `pultec_tube_drive` | 0–1 | 0.2 | — | Tube saturation character. 0.2 = subtle default |
| Linear Phase | `pultec_linear_phase` | on/off | off | — | New in v2.0. Replaces the five EQ sections with a single zero-phase FIR. Adds 512 samples of latency, reported to the host, while it is on |

---

## Dynamic EQ

4-band frequency-dependent compressor. Each band has independent frequency, threshold, ratio, attack/release, gain, Q, range, detector link, detector frequency, processing mode, enabled, and solo controls. Requires the `dynamic_eq` feature flag.

Each band's detector listens at the band's own frequency while **Det Link** is on (the default); switch it off to listen at **Detector Freq** instead. **Range** caps how far the band's gain can move in either direction. A thin bar under THRESH in the DynEQ view shows the detector's live level against the threshold.

Bands: Band 1 (Low, default 200 Hz), Band 2 (Low-Mid, default 800 Hz), Band 3 (High-Mid, default 3 kHz), Band 4 (High, default 8 kHz).

The notes below are written against Band 1. Bands 2–4 follow the same structure with `band2_`, `band3_`, `band4_` prefixes and different frequency ranges and defaults.

### Band 1 (Low) — default 200 Hz

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| DynEQ Bypass | `dyneq_bypass` | on/off | on | — | Bypasses entire Dynamic EQ module |
| DynEQ Detect | `dyneq_detect_mode` | enum | RMS | — | Variants: `RMS`, `Peak`. Detector ballistics for all bands. Peak reads short hits close to their peak |
| DynEQ 1 Freq | `dyneq_band1_freq` | 20–2000 | 200 | Hz | Band 1 center frequency. Skewed range (skew factor -2) |
| DynEQ 1 Thresh | `dyneq_band1_threshold` | -60 to 0 | -18 | dB | Detection threshold |
| DynEQ 1 Ratio | `dyneq_band1_ratio` | 1–20 | 4 | — | Compression ratio. Skewed range (skew factor -1.5) |
| DynEQ 1 Attack | `dyneq_band1_attack` | 0.1–200 | 10 | ms | Attack time. Skewed range (skew factor -2) |
| DynEQ 1 Release | `dyneq_band1_release` | 1–2000 | 100 | ms | Release time. Skewed range (skew factor -2) |
| DynEQ 1 Gain | `dyneq_band1_gain` | -18 to +18 | 0 | dB | Static bell boost/cut at Freq, added to the dynamic change (total capped at ±24 dB) |
| DynEQ 1 Q | `dyneq_band1_q` | 0.3–8 | 1 | — | Band Q. Skewed range (skew factor 0.5) |
| DynEQ 1 On | `dyneq_band1_enabled` | on/off | on | — | Enable/disable this band |
| DynEQ 1 Detector Freq | `dyneq_band1_detector_freq` | 20–2000 | 200 | Hz | Detector frequency, used only while Det Link is off. Skewed range (skew factor -2) |
| DynEQ 1 Mode | `dyneq_band1_mode` | enum | Compress Down | — | Variants: `Compress Down`, `Expand Up`, `Gate`. Gate reduces the gain of signal below the threshold |
| DynEQ 1 Solo | `dyneq_band1_solo` | on/off | off | — | Solo this band for monitoring |
| DynEQ 1 Det Link | `dyneq_band1_detector_link` | on/off | on | — | Detector listens at Freq instead of Detector Freq |
| DynEQ 1 Range | `dyneq_band1_range` | 0–30 | 18 | dB | Largest gain change in either direction |

### Band 2 (Low-Mid) — default 800 Hz

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| DynEQ 2 Freq | `dyneq_band2_freq` | 200–5000 | 800 | Hz | Skewed range (skew factor -2) |
| DynEQ 2 Thresh | `dyneq_band2_threshold` | -60 to 0 | -18 | dB |  |
| DynEQ 2 Ratio | `dyneq_band2_ratio` | 1–20 | 4 | — | Skewed range (skew factor -1.5) |
| DynEQ 2 Attack | `dyneq_band2_attack` | 0.1–200 | 10 | ms | Skewed range (skew factor -2) |
| DynEQ 2 Release | `dyneq_band2_release` | 1–2000 | 100 | ms | Skewed range (skew factor -2) |
| DynEQ 2 Gain | `dyneq_band2_gain` | -18 to +18 | 0 | dB |  |
| DynEQ 2 Q | `dyneq_band2_q` | 0.3–8 | 1 | — | Skewed range (skew factor 0.5) |
| DynEQ 2 On | `dyneq_band2_enabled` | on/off | on | — |  |
| DynEQ 2 Detector Freq | `dyneq_band2_detector_freq` | 200–5000 | 800 | Hz | Skewed range (skew factor -2) |
| DynEQ 2 Mode | `dyneq_band2_mode` | enum | Compress Down | — |  |
| DynEQ 2 Solo | `dyneq_band2_solo` | on/off | off | — |  |
| DynEQ 2 Det Link | `dyneq_band2_detector_link` | on/off | on | — |  |
| DynEQ 2 Range | `dyneq_band2_range` | 0–30 | 18 | dB |  |

### Band 3 (High-Mid) — default 3 kHz

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| DynEQ 3 Freq | `dyneq_band3_freq` | 1000–15000 | 3000 | Hz | Skewed range (skew factor -2) |
| DynEQ 3 Thresh | `dyneq_band3_threshold` | -60 to 0 | -18 | dB |  |
| DynEQ 3 Ratio | `dyneq_band3_ratio` | 1–20 | 4 | — | Skewed range (skew factor -1.5) |
| DynEQ 3 Attack | `dyneq_band3_attack` | 0.1–200 | 5 | ms | Faster default than Band 1/2. Skewed range (skew factor -2) |
| DynEQ 3 Release | `dyneq_band3_release` | 1–2000 | 60 | ms | Skewed range (skew factor -2) |
| DynEQ 3 Gain | `dyneq_band3_gain` | -18 to +18 | 0 | dB |  |
| DynEQ 3 Q | `dyneq_band3_q` | 0.3–8 | 1 | — | Skewed range (skew factor 0.5) |
| DynEQ 3 On | `dyneq_band3_enabled` | on/off | on | — |  |
| DynEQ 3 Det Freq | `dyneq_band3_detector_freq` | 1000–15000 | 3000 | Hz | Skewed range (skew factor -2) |
| DynEQ 3 Mode | `dyneq_band3_mode` | enum | Compress Down | — |  |
| DynEQ 3 Solo | `dyneq_band3_solo` | on/off | off | — |  |
| DynEQ 3 Det Link | `dyneq_band3_detector_link` | on/off | on | — |  |
| DynEQ 3 Range | `dyneq_band3_range` | 0–30 | 18 | dB |  |

### Band 4 (High) — default 8 kHz

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| DynEQ 4 Freq | `dyneq_band4_freq` | 3000–20000 | 8000 | Hz | Skewed range (skew factor -2) |
| DynEQ 4 Thresh | `dyneq_band4_threshold` | -60 to 0 | -18 | dB |  |
| DynEQ 4 Ratio | `dyneq_band4_ratio` | 1–20 | 4 | — | Skewed range (skew factor -1.5) |
| DynEQ 4 Attack | `dyneq_band4_attack` | 0.1–200 | 2 | ms | Fastest default — high-frequency transients. Skewed range (skew factor -2) |
| DynEQ 4 Release | `dyneq_band4_release` | 1–2000 | 30 | ms | Skewed range (skew factor -2) |
| DynEQ 4 Gain | `dyneq_band4_gain` | -18 to +18 | 0 | dB |  |
| DynEQ 4 Q | `dyneq_band4_q` | 0.3–8 | 1 | — | Skewed range (skew factor 0.5) |
| DynEQ 4 On | `dyneq_band4_enabled` | on/off | on | — |  |
| DynEQ 4 Det Freq | `dyneq_band4_detector_freq` | 3000–20000 | 8000 | Hz | Skewed range (skew factor -2) |
| DynEQ 4 Mode | `dyneq_band4_mode` | enum | Compress Down | — |  |
| DynEQ 4 Solo | `dyneq_band4_solo` | on/off | off | — |  |
| DynEQ 4 Det Link | `dyneq_band4_detector_link` | on/off | on | — |  |
| DynEQ 4 Range | `dyneq_band4_range` | 0–30 | 18 | dB |  |

---

## Transformer

Vintage transformer coloration with 4 models. Adds harmonic saturation, frequency-dependent response shaping, and transformer loading compression.

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Transformer Bypass | `transformer_bypass` | on/off | on | — | Bypasses Transformer module |
| Transformer Model | `transformer_model` | enum | Vintage | — | Variants: `Vintage`, `Modern`, `British`, `American` |
| Input Drive | `transformer_input_drive` | 0–1 | 0.2 | — | Input stage saturation drive |
| Input Saturation | `transformer_input_saturation` | 0–1 | 0.3 | — | Input saturation character |
| Output Drive | `transformer_output_drive` | 0–1 | 0.1 | — | Output stage drive |
| Output Saturation | `transformer_output_saturation` | 0–1 | 0.4 | — | Output saturation character |
| Low Response | `transformer_low_response` | -1 to +1 | 0 | — | Low-frequency transformer response shaping. 0 = flat |
| High Response | `transformer_high_response` | -1 to +1 | 0 | — | High-frequency transformer response shaping. 0 = flat |
| Transformer Compression | `transformer_compression` | 0–1 | 0.3 | — | Transformer core loading/compression |
| Transformer Hysteresis Bypass | `transformer_hysteresis_bypass` | on/off | off | — | New in v2.0. Off (default) keeps the hysteresis-modeled saturation on. On restores the v1.0 saturation exactly |

---

## Haas

Psychoacoustic stereo widener: independent mid and side gain (M/S), plus a short comb delay in one of two modes. It adds no EQ, saturation or bass enhancement. Requires the `haas` feature flag. See the [Haas module page](/bus_channel_strip/modules/haas/) for the full description.

The module is bypassed by default, so the chain stays audibly unchanged until you engage it.

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Haas Bypass | `haas_bypass` | on/off | on | — | Bypasses Haas module |
| Haas Mid | `haas_mid_gain` | -12 to +6 | 0 | dB | Gain on the M/S mid (sum) channel. Linear smoothing (5 ms) |
| Haas Side | `haas_side_gain` | -6 to +6 | 0 | dB | Gain on the M/S side (difference) channel. Raising it widens the image. Linear smoothing (5 ms) |
| Haas Depth | `haas_comb_depth` | 0–1 | 0 | — | Amount of comb filter contribution. 0 = M/S gain control only. Wide Comb mode clamps the depth internally to 0.5. Linear smoothing (5 ms) |
| Haas Time | `haas_comb_time` | 1–20 | 7 | ms | Comb delay time. This parameter has no host-side smoother, but the DSP smooths the delay itself (20 ms one-pole), so sweeps do not zipper. Skewed range (skew factor -1) |
| Haas Mode | `haas_comb_mode` | enum | Side Comb | — | Variants: `Side Comb`, `Wide Comb`. Side Comb applies a polarity-flip comb to the side channel only (mono-compatible). Wide Comb injects a delayed L−R signal with opposing signs into L and R, which is more diffuse |
| Haas Mix | `haas_mix` | 0–1 | 1 | — | Dry/wet blend. 1.0 = fully processed. Linear smoothing (5 ms) |

---

## Punch

Clipper + Transient Shaper with oversampling (8x by default). Bypassed by default — the user must enable it intentionally. Requires the `punch` feature flag.

Transient detection occurs **before** the clipper to avoid post-clip gain modulation artifacts (pumping).

### Clipper Section

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Punch Bypass | `punch_bypass` | on/off | on | — | **Bypassed by default.** Enable intentionally |
| Clip Threshold | `punch_threshold` | -12 to 0 | -1 | dB | Clip ceiling. The -1 dB default leaves about 1 dB of DAC/intersample headroom |
| Clip Mode | `punch_clip_mode` | enum | Soft | — | Variants: `Hard`, `Soft`, `Cubic`. `Soft` is a tanh curve and `Cubic` a polynomial knee |
| Softness | `punch_softness` | 0–1 | 0.3 | — | Soft and Cubic: knee width, with values below 0.5 acting as 0.5. Hard: above 0.01, blends that share of soft clipping into the hard clip |
| Oversampling | `punch_oversampling` | enum | 8x | — | Variants: `1x`, `4x`, `8x`, `16x`. There is no 2x option |

### Transient Shaper Section

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Attack | `punch_attack` | -1 to +1 | 0 | — | Transient attack boost/cut. 0 = neutral |
| Sustain | `punch_sustain` | -1 to +1 | 0 | — | Transient sustain boost/cut. 0 = neutral |
| Attack Time | `punch_attack_time` | 0.1–30 | 5 | ms | Transient detector attack time. Skewed range (skew factor -2) |
| Release Time | `punch_release_time` | 10–500 | 100 | ms | Transient detector release time. Skewed range (skew factor -2) |
| Sensitivity | `punch_sensitivity` | 0–1 | 0.5 | — | Transient detector sensitivity |

### Global Punch Controls

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Punch Input | `punch_input_gain` | -12 to +12 | 0 | dB | Pre-processing input gain |
| Punch Output | `punch_output_gain` | -12 to +12 | 0 | dB | Post-processing output gain |
| Punch Mix | `punch_mix` | 0–1 | 1 | — | Dry/wet blend. 1.0 = fully processed |
| Punch Wet HPF | `punch_wet_hpf` | 20–1000 | 20 | Hz | High-pass filter on the wet (clipped and shaped) path only, not the dry path, so parallel blends add attack without muddying the low end. 20 Hz = effectively off. 120–400 Hz suits a drum submix. Skewed range (skew factor -2) |

---

## Sheen

Sheen is a five-stage polish coat pinned at the master end of the chain (after the last slot module, before the master Gain). It is not a slot module and starts engaged. It has no front-panel controls: click the brass brand plate in the chassis header to open its back view. Each stage has a value and its own bypass, plus a master bypass. The [Sheen module page](/bus_channel_strip/modules/sheen/) has the full reference, including its own parameter table. The IDs are listed here too so this page covers every ID in one place.

Requires the `sheen` feature flag.

Sheen controls are read once per audio block and are not smoothed.

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Sheen Bypass | `sheen_bypass` | on/off | off | — | Master Sheen bypass. Off = Sheen engaged (the default) |
| Sheen Body | `sheen_body_db` | -2 to +3 | 1 | dB | BODY stage: low shelf at 100 Hz (Q 0.707) |
| Sheen Body Bypass | `sheen_body_bypass` | on/off | off | — | Bypasses the BODY stage |
| Sheen Presence | `sheen_presence_db` | -3 to +3 | 0 | dB | PRESENCE stage: peak at 3 kHz (Q 1.0). Transparent at the default |
| Sheen Presence Bypass | `sheen_presence_bypass` | on/off | off | — | Bypasses the PRESENCE stage |
| Sheen Air | `sheen_air_db` | 0–4 | 1.8 | dB | AIR stage: high shelf at 14 kHz (Q 0.5) |
| Sheen Air Bypass | `sheen_air_bypass` | on/off | off | — | Bypasses the AIR stage |
| Sheen Warmth | `sheen_warmth` | 0–1 | 0.2 | — | WARMTH stage: wet/dry amount of an Inflator-style polynomial saturator, run oversampled |
| Sheen Warmth Bypass | `sheen_warmth_bypass` | on/off | off | — | Bypasses the WARMTH stage |
| Sheen Warmth Tape Mode | `sheen_warmth_tape_mode` | on/off | off | — | New in v2.0. Opt-in "tape" hysteresis sub-mode for WARMTH |
| Sheen Width | `sheen_width` | 0–1 | 0.5 | — | WIDTH stage: side-channel-only M/S processing (side high-passed at 150 Hz, shelf at 500 Hz) |
| Sheen Width Bypass | `sheen_width_bypass` | on/off | off | — | Bypasses the WIDTH stage |

---

## Module Order and Visibility

Seven parameters define the runtime processing order of the slot modules. Each accepts any `ModuleType` value, allowing any permutation. A module placed in more than one slot runs only once, and `Empty` slots are skipped. Sheen is not part of the order: it always runs last.

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Module Order 1 | `module_order_1` | enum | API5500 EQ | — | First in chain |
| Module Order 2 | `module_order_2` | enum | ButterComp2 | — | Second in chain |
| Module Order 3 | `module_order_3` | enum | Pultec EQ | — | Third in chain |
| Module Order 4 | `module_order_4` | enum | Transformer | — | Fourth in chain |
| Module Order 5 | `module_order_5` | enum | Haas | — | Fifth in chain |
| Module Order 6 | `module_order_6` | enum | Punch | — | Sixth in chain |
| Module Order 7 | `module_order_7` | enum | Empty | — | Seventh in chain. Empty by default. Sessions saved before the current defaults keep their stored slot 7 value |

Valid `ModuleType` values (as shown in the host): `API5500 EQ`, `ButterComp2`, `Pultec EQ`, `Dynamic EQ`, `Transformer`, `Haas`, `Punch`, `Empty`.

:::note
Dynamic EQ is not in the default chain. Add it to any slot from the rack's library sidebar, or set a `module_order_*` parameter to `Dynamic EQ`. The default order places Haas before Punch so the clipper catches any residual peaks the widener introduces.
:::

### Module visibility

Seven hide flags collapse a module's panel to a narrow tab with an expand button. They are GUI view state only: the module stays in the chain and keeps processing. They are marked non-automatable so they do not clutter host automation lists, and are saved with the session. All panels are expanded by default.

| Parameter Name | ID | Range | Default | Unit | Notes |
|---------------|-----|-------|---------|------|-------|
| Hide API5500 | `hide_api5500` | on/off | off | — | Collapses the API5500 EQ panel to a tab. Non-automatable GUI view state, saved with the session |
| Hide ButterComp2 | `hide_buttercomp2` | on/off | off | — | Collapses the ButterComp2 panel to a tab. Non-automatable GUI view state, saved with the session |
| Hide Pultec | `hide_pultec` | on/off | off | — | Collapses the Pultec EQ panel to a tab. Non-automatable GUI view state, saved with the session |
| Hide Dynamic EQ | `hide_dynamic_eq` | on/off | off | — | Collapses the Dynamic EQ panel to a tab. Non-automatable GUI view state, saved with the session |
| Hide Transformer | `hide_transformer` | on/off | off | — | Collapses the Transformer panel to a tab. Non-automatable GUI view state, saved with the session |
| Hide Punch | `hide_punch` | on/off | off | — | Collapses the Punch panel to a tab. Non-automatable GUI view state, saved with the session |
| Hide Haas | `hide_haas` | on/off | off | — | Collapses the Haas panel to a tab. Non-automatable GUI view state, saved with the session |
