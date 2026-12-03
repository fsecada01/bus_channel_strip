// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! CPU baseline harness. Not a correctness test: every test here is `#[ignore]`d and only prints
//! timings.
//!
//! Drives the real `BusChannelStrip::initialize()` + `process()` (the same path a host takes) and
//! times each block. Scenarios switch modules on through the params, one at a time and then
//! together, so the cost of each module — and the fixed cost of an idle plugin — can be read off
//! directly.
//!
//! Run (release, otherwise the numbers are meaningless):
//!
//! ```text
//! cargo +nightly test --release perf_baseline -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Read the table as a ratio, not an absolute: it was measured on whatever machine ran it. Compare
//! "before" and "after" runs from the same machine, idle, power plan fixed.

#[cfg(test)]
mod tests {
    use crate::oversampler::Oversampler;
    use crate::BusChannelStrip;
    use nice_plug::prelude::*;
    use std::time::Instant;

    const SAMPLE_RATE: f32 = 48_000.0;
    const BLOCK: usize = 256;
    /// Audio rendered and discarded before timing starts: lets smoothers, envelopes and
    /// oversampler delay lines settle.
    const WARMUP_SECONDS: usize = 2;
    const MEASURED_SECONDS: usize = 8;

    // Declaration order of `ModuleType` (enum params take their variant index as the plain value).
    const MOD_API5500: f32 = 0.0;
    const MOD_BUTTERCOMP: f32 = 1.0;
    const MOD_PULTEC: f32 = 2.0;
    const MOD_DYNEQ: f32 = 3.0;
    const MOD_TRANSFORMER: f32 = 4.0;
    const MOD_HAAS: f32 = 5.0;
    const MOD_PUNCH: f32 = 6.0;

    // `OversamplingFactor` variant indices.
    const OS_4X: f32 = 1.0;
    const OS_8X: f32 = 2.0;
    const OS_16X: f32 = 3.0;

    struct TestContext {
        transport: Transport,
    }

    impl InitContext<BusChannelStrip> for TestContext {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Vst3
        }
        fn execute(&self, _task: ()) {}
        fn set_latency_samples(&self, _samples: u32) {}
        fn set_current_voice_capacity(&self, _capacity: u32) {}
    }

    impl ProcessContext<BusChannelStrip> for TestContext {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Vst3
        }
        fn execute_background(&self, _task: ()) {}
        fn execute_gui(&self, _task: ()) {}
        fn transport(&self) -> &Transport {
            &self.transport
        }
        fn next_event(&mut self) -> Option<PluginNoteEvent<BusChannelStrip>> {
            None
        }
        fn send_event(&mut self, _event: PluginNoteEvent<BusChannelStrip>) {}
        fn set_latency_samples(&self, _samples: u32) {}
        fn set_current_voice_capacity(&self, _capacity: u32) {}
    }

    /// Set params by id to a plain value, then reset smoothers, exactly as the wrapper loads state.
    fn set_params(plugin: &BusChannelStrip, settings: &[(&str, f32)]) {
        for (want, plain) in settings {
            let mut found = false;
            for (id, ptr, _) in plugin.params.param_map() {
                if id == *want {
                    // SAFETY: the pointer comes from this plugin's live param_map.
                    unsafe {
                        let normalized = ptr.preview_normalized(*plain);
                        ptr._internal_set_normalized_value(normalized);
                    }
                    found = true;
                    break;
                }
            }
            assert!(found, "unknown param id {want}");
        }
        for (_, ptr, _) in plugin.params.param_map() {
            // SAFETY: as above.
            unsafe { ptr._internal_update_smoother(SAMPLE_RATE, true) };
        }
    }

    /// One second of loud, busy program material: a few sustained partials plus noise bursts, so
    /// compressors, the clipper and the transient detector all have something to do. Stereo with
    /// slightly different content per side.
    fn program_second() -> (Vec<f32>, Vec<f32>) {
        let n = SAMPLE_RATE as usize;
        let mut seed = 0x9E37_79B9_u32;
        let mut l = vec![0.0_f32; n];
        let mut r = vec![0.0_f32; n];
        for i in 0..n {
            let t = i as f32 / SAMPLE_RATE;
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
            let beat = (t * 4.0).fract();
            let kick = (std::f32::consts::TAU * 55.0 * t).sin() * (-beat * 9.0).exp();
            let hat = noise * (-((t * 8.0).fract()) * 18.0).exp();
            let tone = 0.25 * (std::f32::consts::TAU * 220.0 * t).sin()
                + 0.15 * (std::f32::consts::TAU * 1_760.0 * t).sin();
            l[i] = (0.55 * kick + 0.35 * hat + tone).clamp(-0.95, 0.95);
            r[i] = (0.55 * kick + 0.30 * hat + 0.9 * tone).clamp(-0.95, 0.95);
        }
        (l, r)
    }

    struct Stats {
        median_us: f64,
        mean_us: f64,
        p99_us: f64,
        max_us: f64,
    }

    fn run_scenario(settings: &[(&str, f32)]) -> Stats {
        let mut plugin = BusChannelStrip::default();
        set_params(&plugin, settings);
        let layout = BusChannelStrip::AUDIO_IO_LAYOUTS[0];
        let config = BufferConfig {
            sample_rate: SAMPLE_RATE,
            min_buffer_size: None,
            max_buffer_size: BLOCK as u32,
            process_mode: ProcessMode::Realtime,
        };
        let mut ctx = TestContext {
            transport: Transport::new(SAMPLE_RATE),
        };
        assert!(plugin.initialize(&layout, &config, &mut ctx));
        plugin.reset();

        let (src_l, src_r) = program_second();
        let blocks_per_second = SAMPLE_RATE as usize / BLOCK;
        let total_blocks = (WARMUP_SECONDS + MEASURED_SECONDS) * blocks_per_second;
        let warmup_blocks = WARMUP_SECONDS * blocks_per_second;

        let mut l = vec![0.0_f32; BLOCK];
        let mut r = vec![0.0_f32; BLOCK];
        let mut sc_l = vec![0.0_f32; BLOCK];
        let mut sc_r = vec![0.0_f32; BLOCK];
        let mut times: Vec<f64> = Vec::with_capacity(total_blocks - warmup_blocks);

        for b in 0..total_blocks {
            let start = (b * BLOCK) % src_l.len();
            for i in 0..BLOCK {
                let j = (start + i) % src_l.len();
                l[i] = src_l[j];
                r[i] = src_r[j];
                // Sidechain: the same material, delayed, so DynEQ's detector has a live input.
                let k = (j + 4_800) % src_l.len();
                sc_l[i] = src_l[k];
                sc_r[i] = src_r[k];
            }
            let mut main = Buffer::default();
            let mut sc = Buffer::default();
            // SAFETY: the slices outlive both buffers, which drop at the end of this iteration.
            unsafe {
                main.set_slices(BLOCK, |ss| {
                    ss.clear();
                    ss.push(&mut l);
                    ss.push(&mut r);
                });
                sc.set_slices(BLOCK, |ss| {
                    ss.clear();
                    ss.push(&mut sc_l);
                    ss.push(&mut sc_r);
                });
            }
            let mut aux = AuxiliaryBuffers {
                inputs: std::slice::from_mut(&mut sc),
                outputs: &mut [],
            };
            let t0 = Instant::now();
            plugin.process(&mut main, &mut aux, &mut ctx);
            let dt = t0.elapsed().as_secs_f64() * 1e6;
            if b >= warmup_blocks {
                times.push(dt);
            }
            // Keep the optimiser honest about the output being used.
            std::hint::black_box(&l);
        }

        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let n = times.len();
        Stats {
            median_us: times[n / 2],
            mean_us: times.iter().sum::<f64>() / n as f64,
            p99_us: times[(n * 99) / 100],
            max_us: times[n - 1],
        }
    }

    /// Every module off except what a scenario enables. Sheen is on by default, so it is turned
    /// off here and given its own scenario.
    fn base() -> Vec<(&'static str, f32)> {
        vec![
            ("sheen_bypass", 1.0),
            // One of each module in its own slot so enabling it is just un-bypassing it.
            ("module_order_1", MOD_API5500),
            ("module_order_2", MOD_BUTTERCOMP),
            ("module_order_3", MOD_PULTEC),
            ("module_order_4", MOD_DYNEQ),
            ("module_order_5", MOD_TRANSFORMER),
            ("module_order_6", MOD_HAAS),
            ("module_order_7", MOD_PUNCH),
        ]
    }

    fn with(extra: &[(&'static str, f32)]) -> Vec<(&'static str, f32)> {
        let mut s = base();
        s.extend_from_slice(extra);
        s
    }

    const DYNEQ_ON: &[(&str, f32)] = &[
        ("dyneq_bypass", 0.0),
        ("dyneq_band1_enabled", 1.0),
        ("dyneq_band2_enabled", 1.0),
        ("dyneq_band3_enabled", 1.0),
        ("dyneq_band4_enabled", 1.0),
        ("dyneq_band1_threshold", -40.0),
        ("dyneq_band2_threshold", -40.0),
        ("dyneq_band3_threshold", -40.0),
        ("dyneq_band4_threshold", -40.0),
    ];

    #[test]
    #[ignore = "timing harness: run explicitly with --ignored --nocapture --release"]
    fn cpu_baseline_per_module() {
        let budget_us = BLOCK as f64 / SAMPLE_RATE as f64 * 1e6;
        let mut dyneq_solo = with(DYNEQ_ON);
        dyneq_solo.push(("dyneq_bypass", 0.0));

        let scenarios: Vec<(&str, Vec<(&str, f32)>)> = vec![
            ("idle (all bypassed, Sheen off)", base()),
            ("global bypass", with(&[("global_bypass", 1.0)])),
            ("Sheen only (factory defaults)", {
                let mut s = base();
                s.retain(|(id, _)| *id != "sheen_bypass");
                s
            }),
            ("API5500 EQ", with(&[("eq_bypass", 0.0)])),
            // Compress above 0: at 0 the Classic model takes its cheaper release path.
            (
                "ButterComp2",
                with(&[("comp_bypass", 0.0), ("comp_compress", 0.5)]),
            ),
            ("Pultec (min-phase)", with(&[("pultec_bypass", 0.0)])),
            (
                "Pultec (linear-phase)",
                with(&[("pultec_bypass", 0.0), ("pultec_linear_phase", 1.0)]),
            ),
            ("Dynamic EQ (4 bands)", dyneq_solo),
            ("Transformer", with(&[("transformer_bypass", 0.0)])),
            ("Haas", with(&[("haas_bypass", 0.0)])),
            (
                "Punch 4x",
                with(&[("punch_bypass", 0.0), ("punch_oversampling", OS_4X)]),
            ),
            (
                "Punch 8x",
                with(&[("punch_bypass", 0.0), ("punch_oversampling", OS_8X)]),
            ),
            (
                "Punch 16x",
                with(&[("punch_bypass", 0.0), ("punch_oversampling", OS_16X)]),
            ),
            ("FULL CHAIN (min-phase, Punch 8x, Sheen on)", {
                let mut s = with(&[
                    ("eq_bypass", 0.0),
                    ("comp_bypass", 0.0),
                    ("pultec_bypass", 0.0),
                    ("transformer_bypass", 0.0),
                    ("haas_bypass", 0.0),
                    ("punch_bypass", 0.0),
                    ("punch_oversampling", OS_8X),
                ]);
                s.extend_from_slice(DYNEQ_ON);
                s.retain(|(id, _)| *id != "sheen_bypass");
                s
            }),
            ("FULL CHAIN worst case (linear-phase, Punch 16x)", {
                let mut s = with(&[
                    ("eq_bypass", 0.0),
                    ("comp_bypass", 0.0),
                    ("pultec_bypass", 0.0),
                    ("pultec_linear_phase", 1.0),
                    ("transformer_bypass", 0.0),
                    ("haas_bypass", 0.0),
                    ("punch_bypass", 0.0),
                    ("punch_oversampling", OS_16X),
                ]);
                s.extend_from_slice(DYNEQ_ON);
                s.retain(|(id, _)| *id != "sheen_bypass");
                s
            }),
        ];

        eprintln!();
        eprintln!(
            "block = {BLOCK} samples @ {SAMPLE_RATE} Hz -> real-time budget {budget_us:.0} us/block, \
             {MEASURED_SECONDS} s measured per scenario"
        );
        eprintln!(
            "{:<50} {:>9} {:>9} {:>9} {:>9}   {:>7} {:>7}",
            "scenario", "median us", "mean us", "p99 us", "max us", "med %", "p99 %"
        );
        for (name, settings) in &scenarios {
            let s = run_scenario(settings);
            eprintln!(
                "{:<50} {:>9.1} {:>9.1} {:>9.1} {:>9.1}   {:>6.2}% {:>6.2}%",
                name,
                s.median_us,
                s.mean_us,
                s.p99_us,
                s.max_us,
                s.median_us / budget_us * 100.0,
                s.p99_us / budget_us * 100.0,
            );
        }
        eprintln!("(%: share of one core's real-time budget for one stereo instance)");
    }

    /// Runs only the default full chain (Punch 8x) for several measured passes, so a sampling
    /// profiler sees a realistic mix instead of 14 equally weighted scenarios:
    /// `samply record --save-only target/profiling/deps/<test exe> --ignored profile_full_chain`
    #[test]
    #[ignore = "profiling target: run under a sampling profiler with --ignored"]
    fn profile_full_chain() {
        let mut s = with(&[
            ("eq_bypass", 0.0),
            ("comp_bypass", 0.0),
            ("pultec_bypass", 0.0),
            ("transformer_bypass", 0.0),
            ("haas_bypass", 0.0),
            ("punch_bypass", 0.0),
            ("punch_oversampling", OS_8X),
        ]);
        s.extend_from_slice(DYNEQ_ON);
        s.retain(|(id, _)| *id != "sheen_bypass");
        for _ in 0..3 {
            let st = run_scenario(&s);
            eprintln!("full chain median {:.1} us", st.median_us);
        }
    }

    /// Denormal cliff check: loud program, then digital silence, timed per half second, with
    /// flush-to-zero cleared and then set on the audio thread (FTZ and DAZ together, `0x8040`;
    /// the shipped build gets FTZ only, via nice-plug's `unsafe_flush_denormals`).
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)] // `_mm_{get,set}csr`: the stable way to toggle FTZ here
    #[test]
    #[ignore = "timing harness: run explicitly with --ignored --nocapture --release"]
    fn cpu_denormal_tail() {
        use core::arch::x86_64::{_mm_getcsr, _mm_setcsr};
        const FTZ_DAZ: u32 = 0x8040;
        let mut settings = with(&[
            ("eq_bypass", 0.0),
            ("comp_bypass", 0.0),
            ("pultec_bypass", 0.0),
            ("transformer_bypass", 0.0),
            ("punch_bypass", 0.0),
            ("punch_oversampling", OS_8X),
        ]);
        settings.extend_from_slice(DYNEQ_ON);
        settings.retain(|(id, _)| *id != "sheen_bypass");

        let (src_l, src_r) = program_second();
        let blocks_per_half_second = SAMPLE_RATE as usize / BLOCK / 2;
        for ftz in [false, true] {
            let mut plugin = BusChannelStrip::default();
            set_params(&plugin, &settings);
            let layout = BusChannelStrip::AUDIO_IO_LAYOUTS[0];
            let config = BufferConfig {
                sample_rate: SAMPLE_RATE,
                min_buffer_size: None,
                max_buffer_size: BLOCK as u32,
                process_mode: ProcessMode::Realtime,
            };
            let mut ctx = TestContext {
                transport: Transport::new(SAMPLE_RATE),
            };
            assert!(plugin.initialize(&layout, &config, &mut ctx));
            plugin.reset();
            // 2 s loud (warm-up included), then 8 s of digital silence, 20 windows of 0.5 s.
            let mut windows: Vec<f64> = Vec::new();
            let mut cur: Vec<f64> = Vec::new();
            let total = 10 * 2 * blocks_per_half_second;
            let loud_blocks = 4 * blocks_per_half_second;
            let mut l = vec![0.0_f32; BLOCK];
            let mut r = vec![0.0_f32; BLOCK];
            let mut sc_l = vec![0.0_f32; BLOCK];
            let mut sc_r = vec![0.0_f32; BLOCK];
            for b in 0..total {
                for i in 0..BLOCK {
                    let j = (b * BLOCK + i) % src_l.len();
                    let loud = b < loud_blocks;
                    l[i] = if loud { src_l[j] } else { 0.0 };
                    r[i] = if loud { src_r[j] } else { 0.0 };
                    sc_l[i] = l[i];
                    sc_r[i] = r[i];
                }
                let mut main = Buffer::default();
                let mut sc = Buffer::default();
                // SAFETY: the slices outlive both buffers, which drop at the end of this iteration.
                unsafe {
                    main.set_slices(BLOCK, |ss| {
                        ss.clear();
                        ss.push(&mut l);
                        ss.push(&mut r);
                    });
                    sc.set_slices(BLOCK, |ss| {
                        ss.clear();
                        ss.push(&mut sc_l);
                        ss.push(&mut sc_r);
                    });
                }
                let mut aux = AuxiliaryBuffers {
                    inputs: std::slice::from_mut(&mut sc),
                    outputs: &mut [],
                };
                // SAFETY: per-thread control register; only this test thread is affected.
                unsafe {
                    let csr = _mm_getcsr();
                    _mm_setcsr(if ftz { csr | FTZ_DAZ } else { csr & !FTZ_DAZ });
                }
                let t0 = Instant::now();
                plugin.process(&mut main, &mut aux, &mut ctx);
                cur.push(t0.elapsed().as_secs_f64() * 1e6);
                std::hint::black_box(&l);
                if cur.len() == blocks_per_half_second {
                    cur.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    windows.push(cur[cur.len() / 2]);
                    cur.clear();
                }
            }
            eprintln!(
                "FTZ/DAZ {} (median us per block, 0.5 s windows; loud for the first 2 s):",
                if ftz { "ON " } else { "OFF" }
            );
            for (i, w) in windows.iter().enumerate() {
                eprint!("{w:7.1}");
                if i % 10 == 9 {
                    eprintln!();
                }
            }
        }
    }

    /// Denormal INPUT check: the host feeds subnormal samples (an upstream plugin's decaying
    /// tail, or a dithered-to-nothing bus) into the full chain. Compares MXCSR modes: none,
    /// FTZ only (what nice-plug's `unsafe_flush_denormals` sets in the shipped build), DAZ only,
    /// and FTZ|DAZ (what the old Haas write set), against a digital-silence reference. Medians
    /// per block over 2 s after a 1 s warm-up; each mode is run 3 times, interleaved, min reported.
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)] // `_mm_{get,set}csr`: the stable way to toggle FTZ/DAZ here
    #[test]
    #[ignore = "timing harness: run explicitly with --ignored --nocapture --release"]
    fn cpu_denormal_input() {
        use core::arch::x86_64::{_mm_getcsr, _mm_setcsr};
        const FTZ: u32 = 0x8000;
        const DAZ: u32 = 0x0040;
        let mut settings = with(&[
            ("eq_bypass", 0.0),
            ("comp_bypass", 0.0),
            ("pultec_bypass", 0.0),
            ("transformer_bypass", 0.0),
            ("punch_bypass", 0.0),
            ("punch_oversampling", OS_8X),
        ]);
        settings.extend_from_slice(DYNEQ_ON);
        settings.retain(|(id, _)| *id != "sheen_bypass");

        // (label, input kind): 0 = digital silence, 1 = subnormal noise, 2 = subnormal noise
        // 1 s then silence is not needed; steady subnormal input is the worst case for operands.
        let inputs: [(&str, u8); 2] = [("silence", 0), ("subnormal noise", 1)];
        let modes: [(&str, u32); 4] = [
            ("none", 0),
            ("FTZ only", FTZ),
            ("DAZ only", DAZ),
            ("FTZ|DAZ", FTZ | DAZ),
        ];
        let blocks_total = 3 * SAMPLE_RATE as usize / BLOCK;
        let warm = SAMPLE_RATE as usize / BLOCK;

        let run = |kind: u8, flags: u32| -> f64 {
            let mut plugin = BusChannelStrip::default();
            set_params(&plugin, &settings);
            let layout = BusChannelStrip::AUDIO_IO_LAYOUTS[0];
            let config = BufferConfig {
                sample_rate: SAMPLE_RATE,
                min_buffer_size: None,
                max_buffer_size: BLOCK as u32,
                process_mode: ProcessMode::Realtime,
            };
            let mut ctx = TestContext {
                transport: Transport::new(SAMPLE_RATE),
            };
            assert!(plugin.initialize(&layout, &config, &mut ctx));
            plugin.reset();
            let mut rng: u32 = 0x1234_5678;
            let mut times: Vec<f64> = Vec::with_capacity(blocks_total);
            let mut l = vec![0.0_f32; BLOCK];
            let mut r = vec![0.0_f32; BLOCK];
            let mut sc_l = vec![0.0_f32; BLOCK];
            let mut sc_r = vec![0.0_f32; BLOCK];
            for b in 0..blocks_total {
                for i in 0..BLOCK {
                    let mut next = || {
                        rng ^= rng << 13;
                        rng ^= rng >> 17;
                        rng ^= rng << 5;
                        rng
                    };
                    let (x, y) = if kind == 0 {
                        (0.0, 0.0)
                    } else {
                        // Subnormal f32: zero exponent field, random mantissa and sign.
                        let a = next();
                        let c = next();
                        (
                            f32::from_bits((a & 0x007F_FFFF) | (a & 0x8000_0000)),
                            f32::from_bits((c & 0x007F_FFFF) | (c & 0x8000_0000)),
                        )
                    };
                    l[i] = x;
                    r[i] = y;
                    sc_l[i] = x;
                    sc_r[i] = y;
                }
                let mut main = Buffer::default();
                let mut sc = Buffer::default();
                // SAFETY: the slices outlive both buffers, which drop at the end of this iteration.
                unsafe {
                    main.set_slices(BLOCK, |ss| {
                        ss.clear();
                        ss.push(&mut l);
                        ss.push(&mut r);
                    });
                    sc.set_slices(BLOCK, |ss| {
                        ss.clear();
                        ss.push(&mut sc_l);
                        ss.push(&mut sc_r);
                    });
                }
                let mut aux = AuxiliaryBuffers {
                    inputs: std::slice::from_mut(&mut sc),
                    outputs: &mut [],
                };
                // SAFETY: per-thread control register; only this test thread is affected.
                unsafe {
                    let csr = _mm_getcsr();
                    _mm_setcsr((csr & !(FTZ | DAZ)) | flags);
                }
                let t0 = Instant::now();
                plugin.process(&mut main, &mut aux, &mut ctx);
                let dt = t0.elapsed().as_secs_f64() * 1e6;
                std::hint::black_box(&l);
                if b >= warm {
                    times.push(dt);
                }
            }
            // SAFETY: restore this thread's default control register.
            unsafe {
                let csr = _mm_getcsr();
                _mm_setcsr(csr & !(FTZ | DAZ));
            }
            times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            times[times.len() / 2]
        };

        for (in_label, kind) in inputs {
            eprintln!("input: {in_label} (median us per block, min of 3 interleaved runs)");
            let mut best = [f64::MAX; 4];
            for _ in 0..3 {
                for (m, (_, flags)) in modes.iter().enumerate() {
                    let v = run(kind, *flags);
                    if v < best[m] {
                        best[m] = v;
                    }
                }
            }
            for (m, (label, _)) in modes.iter().enumerate() {
                eprintln!("  {label:9} {:8.1}", best[m]);
            }
        }
    }

    /// Aliasing vs oversampling factor for a hard saturator (`tanh(4x)`), per host sample rate.
    /// Reports the power of everything between 20 Hz and 20 kHz that is not a harmonic of the
    /// test tone (so: aliased partials plus filter residue), in dB relative to the fundamental.
    /// Used to decide whether the 4x stages may drop to 2x at 88.2 kHz and above.
    #[test]
    #[ignore = "measurement: run explicitly with --ignored --nocapture --release"]
    fn alias_vs_factor() {
        use realfft::RealFftPlanner;
        const N: usize = 1 << 16;
        const WARM: usize = 4096;
        // Blackman-Harris 4-term window: low enough sidelobes to see -120 dB partials.
        let window: Vec<f32> = (0..N)
            .map(|i| {
                let x = std::f64::consts::TAU * i as f64 / (N - 1) as f64;
                (0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos()
                    - 0.01168 * (3.0 * x).cos()) as f32
            })
            .collect();
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(N);

        eprintln!();
        eprintln!("aliasing of tanh(4x), 20 Hz-20 kHz, non-harmonic power in dB re fundamental");
        eprintln!(
            "{:>9} {:>8} {:>9} {:>9} {:>9} {:>9}",
            "fs", "tone Hz", "1x", "2x", "4x", "16x"
        );
        for &fs in &[
            44_100.0_f64,
            48_000.0,
            88_200.0,
            96_000.0,
            176_400.0,
            192_000.0,
        ] {
            for &f0 in &[1_013.0_f64, 3_117.0, 7_013.0, 11_011.0] {
                let mut row = String::new();
                for &factor in &[1usize, 2, 4, 16] {
                    let mut os = if factor == 1 {
                        None
                    } else {
                        Some(Oversampler::new_at_factor(factor, 1))
                    };
                    let mut out = vec![0.0_f32; N];
                    for n in 0..(N + WARM) {
                        let x = (0.9 * (std::f64::consts::TAU * f0 * n as f64 / fs).sin()) as f32;
                        let y = match os.as_mut() {
                            None => (4.0 * x).tanh(),
                            Some(os) => {
                                let up: Vec<f32> = os.upsample(x, 0).to_vec();
                                let sat: Vec<f32> = up.iter().map(|v| (4.0 * v).tanh()).collect();
                                os.downsample(&sat, 0)
                            }
                        };
                        if n >= WARM {
                            out[n - WARM] = y;
                        }
                    }
                    let mut buf: Vec<f32> = out.iter().zip(&window).map(|(a, w)| a * w).collect();
                    let mut spec = fft.make_output_vec();
                    fft.process(&mut buf, &mut spec).unwrap();
                    let bin_hz = fs / N as f64;
                    let power: Vec<f64> = spec.iter().map(|c| (c.norm_sqr()) as f64).collect();
                    let f_bin = (f0 / bin_hz).round() as usize;
                    let fund: f64 = (f_bin.saturating_sub(5)..=f_bin + 5)
                        .map(|b| power[b])
                        .sum();
                    let lo = (20.0 / bin_hz).ceil() as usize;
                    let hi = ((20_000.0 / bin_hz) as usize).min(power.len() - 1);
                    let mut alias = 0.0_f64;
                    for (b, &bin_power) in power.iter().enumerate().take(hi + 1).skip(lo) {
                        // Skip bins within +-6 of any harmonic of the tone.
                        let h = (b as f64 * bin_hz / f0).round();
                        let near = (b as f64 * bin_hz - h * f0).abs() / bin_hz <= 6.0;
                        if !near {
                            alias += bin_power;
                        }
                    }
                    row.push_str(&format!(" {:>8.1}", 10.0 * (alias / fund).log10()));
                }
                eprintln!("{fs:>9.0} {f0:>8.0}{row}");
            }
        }
    }

    /// libm `tanhf` vs `fast_tanh`, per element, in the two shapes the plugin uses it in:
    /// a contiguous block (auto-vectorizable) and one value at a time through `black_box`
    /// (forced scalar, as when it sits inside a stateful per-sample loop).
    #[test]
    #[ignore = "timing harness: run explicitly with --ignored --nocapture --release"]
    fn cpu_baseline_tanh() {
        use crate::shaping::fast_tanh;
        use std::hint::black_box;
        const N: usize = 4096;
        const REPS: usize = 20_000;
        let mut seed = 0x1234_5678_u32;
        let xs: Vec<f32> = (0..N)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0) * 3.0
            })
            .collect();
        let mut out = vec![0.0_f32; N];

        let time = |f: &mut dyn FnMut()| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e9 / (N * REPS) as f64
        };
        let mut best = [f64::MAX; 4];
        for _ in 0..5 {
            best[0] = best[0].min(time(&mut || {
                for _ in 0..REPS {
                    for (o, &x) in out.iter_mut().zip(&xs) {
                        *o = x.tanh();
                    }
                    black_box(&mut out);
                }
            }));
            best[1] = best[1].min(time(&mut || {
                for _ in 0..REPS {
                    for (o, &x) in out.iter_mut().zip(&xs) {
                        *o = fast_tanh(x);
                    }
                    black_box(&mut out);
                }
            }));
            best[2] = best[2].min(time(&mut || {
                for _ in 0..REPS {
                    for (o, &x) in out.iter_mut().zip(&xs) {
                        *o = black_box(x).tanh();
                    }
                    black_box(&mut out);
                }
            }));
            best[3] = best[3].min(time(&mut || {
                for _ in 0..REPS {
                    for (o, &x) in out.iter_mut().zip(&xs) {
                        *o = fast_tanh(black_box(x));
                    }
                    black_box(&mut out);
                }
            }));
        }
        eprintln!();
        eprintln!("tanh, ns per element (best of 5)");
        eprintln!("libm tanhf, block          {:>7.2}", best[0]);
        eprintln!("fast_tanh,  block          {:>7.2}", best[1]);
        eprintln!("libm tanhf, one at a time  {:>7.2}", best[2]);
        eprintln!("fast_tanh,  one at a time  {:>7.2}", best[3]);
    }

    /// Isolated oversampler cost per input sample (one channel, up + down), the number the
    /// polyphase rewrite has to beat. `new_steep` is what Punch uses; `new` is the 23-tap variant.
    #[test]
    #[ignore = "timing harness: run explicitly with --ignored --nocapture --release"]
    fn cpu_baseline_oversampler() {
        const MAX_BLOCK: usize = 512;
        const SAMPLES: usize = 4_000_000;
        eprintln!();
        eprintln!(
            "{:<28} {:>10} {:>14}",
            "oversampler (1 channel)", "ns/sample", "CPU @48k (1ch)"
        );
        for (label, steep) in [
            ("steep (127-tap first)", true),
            ("standard (23-tap)", false),
        ] {
            for factor in [2_usize, 4, 8, 16] {
                let mut os = if steep {
                    Oversampler::new_steep(factor, MAX_BLOCK)
                } else {
                    Oversampler::new(factor, MAX_BLOCK)
                };
                os.set_factor(factor);
                let mut seed = 0xDEAD_BEEF_u32;
                let mut acc = 0.0_f32;
                // Warm-up pass so the delay lines hold real data.
                for i in 0..20_000 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let x = (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                    let up = os.upsample(x, i % MAX_BLOCK).to_vec();
                    acc += os.downsample(&up, i % MAX_BLOCK);
                }
                let mut scratch = [0.0_f32; 16];
                let t0 = Instant::now();
                for i in 0..SAMPLES {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let x = (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                    let idx = i % MAX_BLOCK;
                    let up = os.upsample(x, idx);
                    let n = up.len();
                    scratch[..n].copy_from_slice(up);
                    acc += os.downsample(&scratch[..n], idx);
                }
                let ns = t0.elapsed().as_secs_f64() * 1e9 / SAMPLES as f64;
                std::hint::black_box(acc);
                let cpu = ns * SAMPLE_RATE as f64 / 1e9 * 100.0;
                eprintln!(
                    "{:<28} {:>10.1} {:>13.2}%",
                    format!("{label} {factor}x"),
                    ns,
                    cpu
                );
            }
        }
    }
}
