# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

This document provides context and guidelines for AI assistance with the bus channel strip plugin development.

# Extended AI Session Context
@docs/SYSTEM_PROMPT.md

## Project Overview

A multi-module bus channel strip VST plugin built with NIH-Plug and Airwindows-based DSP modules in Rust. **Currently at v1.0.0** (see GitHub releases for v1.0.0 notes).

**Signal Flow**: `[API5500 EQ] → [ButterComp2] → [Pultec EQ] → [Transformer] → [Haas] → [Punch] → [Sheen]` (default; Dynamic EQ is added from the module library)

Seven reorderable slots are driven by the `module_order_*` params; the default fills six and leaves slot 7 empty, where Dynamic EQ can be added. **Sheen** is pinned to the master end of the chain (post-Punch, pre-master-gain) and is not a slot module — it's a chassis-level "polish coat" exposed only via the brushed-brass brand plate that flips into a hidden back view.

**Current Status (v1.0.0)**:
- ✅ ALL 7 SLOT MODULES + SHEEN POLISH STAGE IMPLEMENTED
- ✅ MULTI-FX RACK REDESIGN: native vizia drag-drop, swap-or-insert hit-test, live drop preview, floating ghost label, focus mode (1-7 / Esc), library sidebar as sole add path
- ✅ BRUSHED-BRASS BRAND PLATE → SHEEN BACK VIEW (mutually exclusive with DynEQ back view)
- ✅ 187 PARAMETER IDS (7 NON-AUTOMATABLE)
- ✅ LOCAL BUILD, BUNDLE, AND DEPLOY WORKING
- ✅ SUCCESSFUL VST3 AND CLAP BUNDLE CREATION
- ✅ CI bundles the plugins per platform and builds the Windows MSI and macOS pkg installers (`.github/workflows/main.yml`)

## Workflow: Worktrees vs. Direct Branching

Default to working directly in the main repo checkout (`C:\dev\projects\vst3s\bus_channel_strip`), using plain `git branch` / `git checkout` to switch work — not a worktree.

Reserve worktrees for when work genuinely needs to run in parallel (e.g. multiple subagents/sessions active on different branches at once) or when deliberately A/B-ing two approaches side by side. Outside those cases, a worktree just adds a second checkout that can silently drift out of sync with `main` (see `xtask bundle`/`deploy` resolving to the wrong checkout entirely when invoked from a nested worktree) and needs its own manual `git pull`/cleanup.

## Development Guidelines

### Audio Processing Requirements
- All real-time audio processing must be **lock-free** and **allocation-free**
- Parameters must be automation-safe and uniquely identified
- Use `#[derive(Params)]` for parameter bindings

### DSP Implementation
- Implement math shaping functions in `src/shaping.rs` for reuse across modules
- Common shaping functions:
  - `sigmoid(x)` / `tanh(x)` for soft knees and saturation
  - `poly(x) + log(x)` for filter or tone control curves
  - `log2(x)`, `exp(x)` for perceptual/gain scaling

### FFI Integration
- Airwindows modules must be wrapped in FFI-safe C++ using `extern "C"` interface
- FFI wrappers go in `cpp/*.cpp`
- Use `build.rs` for FFI compilation

### GUI Development
- Built with `vizia` via `vizia-plug` for modern, performant GUI
- Follow vizia architecture patterns: Entity-Component-System (ECS) with reactive state management
- Use CSS-like styling with performant rendering via Skia graphics library
- Module color coding:
  - **EQ**: blue-gray background, cyan accents
  - **Compressor**: slate or black, orange knobs
  - **Pultec**: brass tones, gold highlights
  - **Dynamic EQ**: steel blue, green accents
  - **Console/Tape**: charcoal or oxide red tones
- Keep GUI interactions performant and audio-thread safe
- See [ADR-0009](docs/adr/0009-gui-framework-and-color-coding.md) for the GUI framework decision and full color-coding table, and [ADR-0007](docs/adr/0007-multi-fx-rack-native-drag-drop.md) for the rack/drag-drop design

**Key vizia Resources:**
- vizia-plug GitHub: https://github.com/vizia/vizia-plug
- vizia book: https://vizia.dev/
- vizia examples: https://github.com/vizia/vizia/tree/main/examples

## Build Commands

### Core Development
- **Development build**: `cargo build` (core modules)
- **Development build with GUI**: `cargo +nightly build --features "api5500,buttercomp2,pultec,transformer,gui"`
- **Release build**: `cargo build --release`
- **Run tests**: `cargo test`

### Plugin Bundle Creation (Production)
- **RECOMMENDED**: `just bundle` — uses the `FEATURES` var (api5500,buttercomp2,pultec,transformer,punch,haas,dynamic_eq,sheen,gui) and handles env vars automatically.
- **Manual full-feature command**:
  ```cmd
  set LLVM_HOME=C:\Program Files\LLVM
  set LIBCLANG_PATH=C:\Program Files\LLVM\bin
  cargo +nightly run --package xtask -- bundle bus_channel_strip --release --features "api5500,buttercomp2,pultec,transformer,punch,haas,dynamic_eq,sheen,gui"
  ```
- **Core modules only (no GUI, fast iteration)**: `just bundle-core` — same feature list minus `gui`

### Code Quality
- **Format code**: `cargo +nightly fmt` or `pre-commit run rustfmt-nightly --all-files`  
- **Lint**: `cargo clippy --all-targets --all-features`
- **Install pre-commit hooks**: `pre-commit install`

### Important Build Notes
- ✅ Build xtask first: `cargo +nightly build --package xtask`
- ✅ Use minimal environment variables to avoid Skia build conflicts
- ❌ Complex preflight script (`bin\preflight_build.bat`) causes Skia compilation issues
- ❌ Do not set BINDGEN_EXTRA_CLANG_ARGS or CC/CXX environment variables when building GUI

## File Structure

**Core Plugin:**
- `src/lib.rs` - Main plugin entry point (187 parameter IDs, slot reordering, master-end Sheen dispatch)
- `src/api5500.rs` - 5-band semi-parametric EQ (custom implementation)
- `src/buttercomp2.rs` - Airwindows ButterComp2 FFI wrapper
- `src/pultec.rs` - Custom Pultec EQP-1A style EQ with tube saturation
- `src/dynamic_eq.rs` - 4-band dynamic EQ with frequency-dependent compression
- `src/transformer.rs` - Transformer coloration module (4 vintage models)
- `src/haas.rs` - Psychoacoustic stereo widener (M/S encoding + Haas effect comb filtering, two modes)
- `src/punch.rs` - Clipper + Transient Shaper module (hard/soft/cubic clip, 8x oversampling, transient detection)
- `src/sheen.rs` - **Pinned master-end "polish coat"** — 5 stages (BODY low shelf, PRESENCE peak, AIR high shelf, WARMTH Sonnox Inflator polynomial @ 4× oversample, 2× from 88.2 kHz, WIDTH M/S side-only). Not a slot module. Default-on at factory tuning.
- `src/editor.rs` - vizia GUI: chassis header + brass plate, library sidebar, scrollable rack with native drag-drop + live drop preview + floating ghost, DynEQ back view, Sheen back view (mutually exclusive)
- `src/editor/module_view.rs`, `src/editor/trim.rs` - a module's detailed view (opened from its name plate) and the IN/OUT trim faders with their meters, shared by the cards and the detailed view
- `src/module_graph.rs`, `src/level_meter.rs`, `src/metering.rs` - the graph each module draws of its settings, the meter widgets and the audio-to-GUI meter taps
- `src/components.rs` - Reusable vizia UI components
- `src/styles.rs` - CSS-like styling for vizia GUI (includes brass plate + Sheen back view themes)
- `src/svf.rs` - TPT / zero-delay-feedback state-variable filter core (`SvfCoefficients`, `TptSvf`) — the v2.0 filter topology behind every EQ stage (API5500, Pultec, DynamicEQ, Sheen). Null-tested against the biquad reference.
- `src/shaping.rs` - Common DSP shaping functions, the stereo `Filter` wrapper over `TptSvf`, and the `biquad_coeffs` helper (still used by ButterComp2/Transformer/Punch utility filters; normalizes against Nyquist with a below-Nyquist clamp; originally a workaround for biquad 0.5.0's `from_params` bug, fixed upstream in 0.6.0)
- `src/spectral.rs` - FFT analysis utilities
- `src/oversampler.rs` - Polyphase halfband oversampler (`Oversampler`, `saturation_os_factor`, `SATURATION_OS_MAX_FACTOR`)
- `src/saturation_xfade.rs` - `SatDryPath`: latency-matched dry path and crossfade for the four saturation stages
- `src/perf_baseline.rs` - `#[ignore]`d CPU benchmark and denormal harnesses

**Build System:**
- `cpp/` - FFI wrappers for Airwindows modules
- `xtask/` - Build tooling and bundling scripts
- `build.rs` - C++ compilation for FFI
- `justfile` - Recipes (`check`, `build`, `bundle`, `install`, `deploy`, `qa`); `FEATURES` and `CORE_FEATURES` are the canonical feature lists used by every recipe

**Documentation:**
- `docs/SYSTEM_PROMPT.md` - Extended AI session context (orchestration protocol, audio-thread rules, code standards)
- `docs/adr/` - Architecture Decision Records — the *why* behind DSP, UI, and integration decisions (Sheen: ADR-0006, Punch: ADR-0005, Haas: ADR-0004, the rack/drag-drop redesign: ADR-0007, ButterComp2 FFI: ADR-0008, GUI framework + color coding: ADR-0009, Mix Advisor: ADR-0010)
- `docs/CLIPPING_INSIGHTS.md` - Professional loudness techniques research
- `docs/README.md` - Overview of what lives in `docs/` vs. the published `site/`

## Performance and CPU Policy

The CPU work (Phases 0-3) is recorded in `docs/adr/0017-cpu-policy-adaptive-oversampling-gated-metering.md`; measurements live in `src/perf_baseline.rs`.

- **Adaptive saturation oversampling:** Transformer saturation, the Pultec tube stage, ButterComp2 All-Buttons and Sheen WARMTH run 4x below 88 kHz and 2x from 88.2 kHz up (`oversampler::saturation_os_factor`). The `*_OS_MAX` constants (from `SATURATION_OS_MAX_FACTOR`) only size scratch arrays; read the run-time factor from `os.factor()`.
- **Denormals:** nice-plug's `unsafe_flush_denormals` sets flush-to-zero (FTZ only, not DAZ) around `process()`. Never write MXCSR from module code.
- **Metering:** true-peak metering is gated off while the editor is closed.
- **Constant saturation latency (ADR-0020):** the five saturation passes (Pultec tube, Transformer input and output, FET, Sheen WARMTH) are padded to whole samples (`Oversampler::new_saturation`: 17 at 4x, 11 at 2x) and always reported to the host, 85 or 55 samples. So every pass must delay on every block: a stage that is off, and a module that is bypassed, out of the rack or under global bypass, runs through its `SatDryPath` ring (`src/saturation_xfade.rs`), with a 1 ms crossfade on the on/off edge. The FET on another compressor model does not: `comp_delay` stands in for its delay, and its rings refill while it runs unheard before a swap. A new skip path must call the module's `process_bypassed`, and global bypass must walk the delays in processing order. Do not reintroduce an undelayed early return. A module's ring holds audio partway through its gain staging, so `AlignedBypass` (`src/aligned_bypass.rs`) crossfades between the module and the untouched input, and keeps the module running while it can be heard. Ask `module_off`, not the bypass param, whether a delayed module runs. A new module with a constant latency needs an entry in `slot_latency`, and switch tests both with gains that cancel (`_stays_flat`) and with uneven ones (`_is_smooth`); flat gains hide both faults.
- **Benchmarks** (all `#[ignore]`): `cargo +nightly test --release --lib cpu_baseline_per_module -- --ignored --nocapture --test-threads=1`; also `cpu_denormal_tail`, `cpu_denormal_input`, `cpu_baseline_oversampler`, `cpu_baseline_tanh`. Run-to-run noise is about +-5%, so compare interleaved runs of two builds.
- **Tried and rejected:** `lto = "fat"` (full chain unchanged, Punch 8x about 23% slower than thin LTO).
- **Line endings:** source files are LF; `CLAUDE.md` and `docs/SYSTEM_PROMPT.md` are CRLF. Preserve each file's style (check with `tr -cd '\r' < file | wc -c`).

## Architecture Notes

**Plugin Architecture:**
- Built on NIH-Plug framework with 187 parameter IDs
- 7 reorderable slot modules + 1 pinned master-end module (Sheen)
- Lock-free, allocation-free audio processing thread
- FFI wrapper for C++ Airwindows modules via `build.rs`
- GUI uses vizia's native drag-drop API (`on_drag` / `on_drop`) — the previous hand-rolled `on_press_down` capture state machine was silently failing under baseview's Win32 `SetCapture` lifecycle (vizia#407)

**Key Dependencies:**
- `nih_plug` - Plugin framework
- `vizia_plug` - vizia GUI integration for NIH-Plug (modern GUI framework)
- `biquad` v0.6.0 - Filter implementations (updated API)
- `realfft` - FFT processing
- `skia-bindings` - Skia graphics library bindings (uses pre-built binaries)
- Custom C++ FFI wrappers in `cpp/`

**Feature Flags:**
- Default features: `api5500`, `buttercomp2`, `pultec`, `transformer`, `punch`, `haas`, `dynamic_eq`, `sheen`
- `gui` is NOT in defaults (kept opt-in so CI builds without GUI don't compile Skia for nothing); the justfile `FEATURES` recipe variable adds it for `bundle` / `deploy`
- Sheen is a default feature because it's part of the chassis identity (always present in v1.0.0+)
- Build with specific modules: `cargo build --features "api5500,pultec,punch"`

## Known Issues & Fixes

**CI/CD Pipeline:** the workflow bundles with `cargo +nightly run --locked --package xtask -- bundle bus_channel_strip --release` and builds the Windows MSI and macOS pkg installers (ADR-0015 covers signing). Test locally with `just bundle`.

**Biquad API Changes (RESOLVED):**
- Filter constructors now require gain parameter: `Type::PeakingEQ(gain_db)`
- No longer use `.set_gain()` method

**vizia-plug GUI Status (RESOLVED - September 2025):**
- ✅ Successfully integrated vizia-plug for modern GUI framework
- ✅ Fixed dependency configuration in `Cargo.toml` (removed conflicting skia-safe dependency)
- ✅ Updated to nightly Rust toolchain (required by vizia-plug)
- ✅ vizia-plug handles Skia compilation automatically with pre-built binaries
- ✅ Successful VST3 and CLAP bundle creation with GUI enabled
- ✅ Build time significantly reduced (no manual Skia compilation needed)

**vizia Build Configuration (Windows):**
- ✅ Requires LLVM/Clang 19+ for MSVC STL compatibility
- ✅ Set `LLVM_HOME=C:\Program Files\LLVM` and `LIBCLANG_PATH=C:\Program Files\LLVM\bin`
- ✅ skia-bindings 0.84.0 builds from source on Windows (no x86_64 pre-built binaries available)
- ✅ Use `cargo +nightly` for vizia-plug compatibility

**Successful Build Command (Windows):**
```cmd
set LLVM_HOME=C:\Program Files\LLVM
set LIBCLANG_PATH=C:\Program Files\LLVM\bin
cargo +nightly run --package xtask -- bundle bus_channel_strip --release --features "api5500,buttercomp2,pultec,transformer,punch,haas,gui"
```

**Or use the build script:** `bin\preflight_build_simple.bat`