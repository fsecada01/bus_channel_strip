// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
/// Integration tests — exercise the full plugin pipeline, not just individual DSP modules.
///
/// These tests create `BusChannelStrip::default()` and catch failure modes that
/// isolated module tests cannot find:
///
///   1. Wrong parameter range — `value()` returning 0–1 instead of dB
///   2. `update_parameters` argument order mismatch
///   3. Bypass default changed unexpectedly
///   4. Module not processing audio when bypass is explicitly off
///
/// All modules default to bypass=true (the GUI bypass button activates each one).
/// Tests that need bypass OFF call `plugin.pultec.update_parameters + plugin.pultec.process`
/// directly — this exercises the plugin's real module instance (same init, same sample rate)
/// without needing NIH-plug's crate-private param setters.
#[cfg(test)]
mod tests {
    use crate::BusChannelStrip;
    use nice_plug::buffer::Buffer;
    use nice_plug::prelude::Params;

    fn make_sine_buffer(freq_hz: f32, sr: f32, n: usize) -> (Vec<f32>, Vec<f32>) {
        let omega = 2.0 * core::f32::consts::PI * freq_hz / sr;
        let l: Vec<f32> = (0..n).map(|i| (omega * i as f32).sin()).collect();
        let r = l.clone();
        (l, r)
    }

    fn peak_gain_db(signal: &[f32]) -> f32 {
        let half = signal.len() / 2;
        let peak = signal[half..].iter().fold(0.0_f32, |a, &x| a.max(x.abs()));
        20.0 * peak.log10()
    }

    fn run_pultec<F: FnMut(&mut Buffer)>(l: &mut [f32], r: &mut [f32], mut f: F) {
        let n = l.len();
        let mut buf = Buffer::default();
        unsafe {
            buf.set_slices(n, |ss| {
                ss.clear();
                ss.push(l);
                ss.push(r);
            });
        }
        f(&mut buf);
    }

    // ─── Param range sanity ────────────────────────────────────────────────────

    /// The LF boost param must use a dB range (0..15), not a 0–1 normalized range.
    /// If this fails the DSP receives 1.0 instead of 15.0 at max knob position.
    #[cfg(feature = "pultec")]
    #[test]
    fn test_pultec_lf_boost_param_range_is_db() {
        let plugin = BusChannelStrip::default();
        let range = plugin.params.pultec.pultec_lf_boost_gain.range();
        let max_db = range.unnormalize(1.0);
        let default_db = plugin.params.pultec.pultec_lf_boost_gain.value();
        assert!(
            (max_db - 18.0).abs() < 0.01,
            "LF boost param max should be 18.0 dB, got {max_db:.4}"
        );
        assert!(
            default_db.abs() < 0.01,
            "LF boost param default should be 0.0 dB, got {default_db:.4}"
        );
    }

    /// Pultec bypass defaults to true (modules are inactive until the user enables them).
    /// If this changes, modules will always process audio even when the user expects silence.
    #[cfg(feature = "pultec")]
    #[test]
    fn test_pultec_bypass_defaults_to_true() {
        let plugin = BusChannelStrip::default();
        assert!(
            plugin.params.pultec.pultec_bypass.value(),
            "pultec_bypass must default to true (module inactive until user enables it)"
        );
    }

    /// Punch's clipper ceiling defaults to -1.0 dBTP, leaving DAC/intersample headroom.
    #[cfg(feature = "punch")]
    #[test]
    fn test_punch_threshold_defaults_to_minus_one_dbtp() {
        let plugin = BusChannelStrip::default();
        let default_db = plugin.params.punch.punch_threshold.value();
        assert!(
            (default_db - (-1.0)).abs() < 0.01,
            "punch_threshold default should be -1.0 dBTP, got {default_db:.4}"
        );
    }

    // ─── Gain delivery through the plugin's pultec instance ───────────────────

    /// Zero gains through the plugin's own PultecEQ instance must be transparent.
    /// Catches coefficient initialization bugs or accidental DC offsets.
    #[cfg(feature = "pultec")]
    #[test]
    fn test_pultec_zero_gains_are_transparent() {
        let sr = 48_000.0_f32;
        let mut plugin = BusChannelStrip {
            pultec: crate::pultec::PultecEQ::new(sr),
            ..Default::default()
        };
        plugin.pultec.update_parameters(
            60.0, 0.0, 0.67, 100.0, 0.0, 0.5, 10000.0, 0.0, 0.5, 10000.0, 0.0, 0.0,
        );

        let (mut l, mut r) = make_sine_buffer(100.0, sr, 8192);
        run_pultec(&mut l, &mut r, |buf| {
            plugin.pultec.process(buf);
        });
        let gain_db = peak_gain_db(&l);
        assert!(
            gain_db.abs() < 0.5,
            "Zero-gain Pultec must be transparent at 100 Hz, got {gain_db:.2} dB"
        );
    }

    /// LF boost +15 dB / 60 Hz through the plugin's own PultecEQ instance.
    /// If this passes but Reaper shows no effect, the bug is in param wiring —
    /// check `test_pultec_lf_boost_param_range_is_db` and the bypass GUI state.
    #[cfg(feature = "pultec")]
    #[test]
    fn test_pultec_lf_boost_plugin_instance_30hz() {
        let sr = 48_000.0_f32;
        let mut plugin = BusChannelStrip {
            pultec: crate::pultec::PultecEQ::new(sr),
            ..Default::default()
        };
        plugin.pultec.update_parameters(
            60.0, 15.0, 0.67, // LF boost: 60 Hz, +15 dB, default width
            100.0, 0.0, 0.5, // LF cut: off
            10000.0, 0.0, 0.5, // HF boost: off
            10000.0, 0.0, // HF cut: off
            0.0, // tube: off
        );

        let (mut l, mut r) = make_sine_buffer(30.0, sr, 8192);
        run_pultec(&mut l, &mut r, |buf| {
            plugin.pultec.process(buf);
        });
        let gain_db = peak_gain_db(&l);
        assert!(
            gain_db > 10.0,
            "Plugin instance: Pultec LF +15 dB / 60 Hz must deliver ≥ +10 dB at 30 Hz, got {gain_db:.2} dB"
        );
    }

    /// LF resonant peak: at the shelf corner frequency the LCR bump should push
    /// total gain well above the shelf midpoint alone (~7.5 dB) — target ≥ +8 dB.
    #[cfg(feature = "pultec")]
    #[test]
    fn test_pultec_lf_resonant_bump_at_corner() {
        let sr = 48_000.0_f32;
        let mut plugin = BusChannelStrip {
            pultec: crate::pultec::PultecEQ::new(sr),
            ..Default::default()
        };
        plugin.pultec.update_parameters(
            100.0, 15.0, 0.67, 100.0, 0.0, 0.5, 10000.0, 0.0, 0.5, 10000.0, 0.0, 0.0,
        );

        let (mut l, mut r) = make_sine_buffer(100.0, sr, 8192);
        run_pultec(&mut l, &mut r, |buf| {
            plugin.pultec.process(buf);
        });
        let gain_db = peak_gain_db(&l);
        assert!(
            gain_db > 8.0,
            "Pultec LCR resonant bump must produce ≥ +8 dB at the 100 Hz corner, got {gain_db:.2} dB"
        );
    }

    // ─── #15: session compatibility ───────────────────────────────────────────

    /// The linear-phase toggle is a new, additive param. It must default OFF
    /// so a v1.0 session (which has no value for it) loads at zero latency
    /// with the minimum-phase response it was mixed with.
    #[cfg(feature = "pultec")]
    #[test]
    fn test_pultec_linear_phase_param_defaults_off() {
        let plugin = BusChannelStrip::default();
        assert!(
            !plugin.params.pultec.pultec_linear_phase.value(),
            "pultec_linear_phase must default to false"
        );
        let ids: Vec<String> = plugin
            .params
            .param_map()
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();
        assert!(ids.iter().any(|id| id == "pultec_linear_phase"));
    }

    /// Every parameter ID that shipped in v1.0.0 must still exist, unchanged.
    /// Hosts restore sessions by ID: a missing or renamed ID silently resets
    /// that control to default when a v1.0 project is opened under v2.0 —
    /// the "load failure" the #15 checklist rules out. Adding IDs is fine;
    /// removing or renaming one is a breaking change and must fail here.
    #[cfg(all(
        feature = "api5500",
        feature = "buttercomp2",
        feature = "pultec",
        feature = "transformer",
        feature = "punch",
        feature = "haas",
        feature = "dynamic_eq",
        feature = "sheen"
    ))]
    #[test]
    fn test_v1_0_param_ids_are_all_still_present() {
        const V1_0_PARAM_IDS: &[&str] = &[
            "global_bypass",
            "global_auto_gain",
            "gain",
            "eq_bypass",
            "lf_freq",
            "lf_gain",
            "lmf_freq",
            "lmf_gain",
            "lmf_q",
            "mf_freq",
            "mf_gain",
            "mf_q",
            "hmf_freq",
            "hmf_gain",
            "hmf_q",
            "hf_freq",
            "hf_gain",
            "comp_bypass",
            "comp_compress",
            "comp_output",
            "comp_dry_wet",
            "comp_model",
            "comp_sc_hp",
            "comp_vca_thresh",
            "comp_vca_ratio",
            "comp_vca_atk",
            "comp_vca_rel",
            "comp_opt_thresh",
            "comp_opt_speed",
            "comp_opt_char",
            "comp_fet_input",
            "comp_fet_output",
            "comp_fet_atk",
            "comp_fet_rel",
            "comp_fet_ratio",
            "comp_fet_auto",
            "pultec_bypass",
            "pultec_lf_boost_freq",
            "pultec_lf_boost_gain",
            "pultec_lf_bw",
            "pultec_lf_cut_freq",
            "pultec_lf_cut_gain",
            "pultec_lf_cut_bw",
            "pultec_hf_boost_freq",
            "pultec_hf_boost_gain",
            "pultec_hf_boost_bandwidth",
            "pultec_hf_cut_freq",
            "pultec_hf_cut_gain",
            "pultec_tube_drive",
            "dyneq_bypass",
            "dyneq_band1_freq",
            "dyneq_band1_threshold",
            "dyneq_band1_ratio",
            "dyneq_band1_attack",
            "dyneq_band1_release",
            "dyneq_band1_gain",
            "dyneq_band1_q",
            "dyneq_band1_enabled",
            "dyneq_band1_detector_freq",
            "dyneq_band1_mode",
            "dyneq_band1_solo",
            "dyneq_band2_freq",
            "dyneq_band2_threshold",
            "dyneq_band2_ratio",
            "dyneq_band2_attack",
            "dyneq_band2_release",
            "dyneq_band2_gain",
            "dyneq_band2_q",
            "dyneq_band2_enabled",
            "dyneq_band2_detector_freq",
            "dyneq_band2_mode",
            "dyneq_band2_solo",
            "dyneq_band3_freq",
            "dyneq_band3_threshold",
            "dyneq_band3_ratio",
            "dyneq_band3_attack",
            "dyneq_band3_release",
            "dyneq_band3_gain",
            "dyneq_band3_q",
            "dyneq_band3_enabled",
            "dyneq_band3_detector_freq",
            "dyneq_band3_mode",
            "dyneq_band3_solo",
            "dyneq_band4_freq",
            "dyneq_band4_threshold",
            "dyneq_band4_ratio",
            "dyneq_band4_attack",
            "dyneq_band4_release",
            "dyneq_band4_gain",
            "dyneq_band4_q",
            "dyneq_band4_enabled",
            "dyneq_band4_detector_freq",
            "dyneq_band4_mode",
            "dyneq_band4_solo",
            "transformer_bypass",
            "transformer_model",
            "transformer_input_drive",
            "transformer_input_saturation",
            "transformer_output_drive",
            "transformer_output_saturation",
            "transformer_low_response",
            "transformer_high_response",
            "transformer_compression",
            "punch_bypass",
            "punch_threshold",
            "punch_clip_mode",
            "punch_softness",
            "punch_oversampling",
            "punch_attack",
            "punch_sustain",
            "punch_attack_time",
            "punch_release_time",
            "punch_sensitivity",
            "punch_input_gain",
            "punch_output_gain",
            "punch_mix",
            "punch_wet_hpf",
            "haas_bypass",
            "haas_mid_gain",
            "haas_side_gain",
            "haas_comb_depth",
            "haas_comb_time",
            "haas_comb_mode",
            "haas_mix",
            "sheen_bypass",
            "sheen_body_db",
            "sheen_body_bypass",
            "sheen_presence_db",
            "sheen_presence_bypass",
            "sheen_air_db",
            "sheen_air_bypass",
            "sheen_warmth",
            "sheen_warmth_bypass",
            "sheen_width",
            "sheen_width_bypass",
            "module_order_1",
            "module_order_2",
            "module_order_3",
            "module_order_4",
            "module_order_5",
            "module_order_6",
            "module_order_7",
            "hide_api5500",
            "hide_buttercomp2",
            "hide_pultec",
            "hide_dynamic_eq",
            "hide_transformer",
            "hide_punch",
            "hide_haas",
        ];

        let plugin = BusChannelStrip::default();
        let ids: Vec<String> = plugin
            .params
            .param_map()
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();

        let missing: Vec<&&str> = V1_0_PARAM_IDS
            .iter()
            .filter(|want| !ids.iter().any(|have| have == *want))
            .collect();
        assert!(
            missing.is_empty(),
            "v1.0 parameter IDs missing (breaks session load): {missing:?}"
        );

        // IDs must also be unique — a duplicate makes host restore ambiguous.
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "duplicate parameter IDs present");
    }

    /// HF boost +10 dB / 8 kHz through the plugin's own instance.
    #[cfg(feature = "pultec")]
    #[test]
    fn test_pultec_hf_boost_plugin_instance_8khz() {
        let sr = 48_000.0_f32;
        let mut plugin = BusChannelStrip {
            pultec: crate::pultec::PultecEQ::new(sr),
            ..Default::default()
        };
        plugin.pultec.update_parameters(
            60.0, 0.0, 0.67, 100.0, 0.0, 0.5, 8000.0, 10.0, 0.5, 10000.0, 0.0, 0.0,
        );

        let (mut l, mut r) = make_sine_buffer(8000.0, sr, 8192);
        run_pultec(&mut l, &mut r, |buf| {
            plugin.pultec.process(buf);
        });
        let gain_db = peak_gain_db(&l);
        assert!(
            gain_db > 6.0,
            "Plugin instance: Pultec HF +10 dB / 8 kHz must deliver ≥ +6 dB at 8 kHz, got {gain_db:.2} dB"
        );
    }

    /// The DynEQ back-view analyzer must receive audio through the real module
    /// path — including while DynEQ is bypassed (its factory default).
    #[cfg(feature = "dynamic_eq")]
    #[test]
    fn test_dyneq_analyzer_receives_audio_while_bypassed() {
        use crate::spectral::{FFT_SIZE, SPECTRUM_BINS};
        use nice_plug::prelude::AuxiliaryBuffers;

        let sr = 48_000.0_f32;
        let tone_hz = 3000.0_f32;
        let expected_bin = (tone_hz * FFT_SIZE as f32 / sr).round() as usize;

        let mut plugin = BusChannelStrip::default();
        assert!(plugin.params.dynamic_eq.dyneq_bypass.value());

        let fft = realfft::RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        plugin.fft_input = fft.make_input_vec();
        plugin.fft_output = fft.make_output_vec();
        plugin.fft_scratch = fft.make_scratch_vec();
        plugin.sc_fft_input = fft.make_input_vec();
        plugin.sc_fft_output = fft.make_output_vec();
        plugin.fft_engine = Some(fft);
        plugin.fft_ring = vec![0.0; FFT_SIZE];
        plugin.sc_ring = vec![0.0; FFT_SIZE];
        plugin.learn_main_ring = vec![0.0; FFT_SIZE];
        plugin.fft_window = crate::shaping::hann_window(FFT_SIZE);
        plugin.fft_magnitude_smooth = vec![0.0; SPECTRUM_BINS];

        let (mut l, mut r) = make_sine_buffer(tone_hz, sr, FFT_SIZE * 4);
        run_pultec(&mut l, &mut r, |buf| {
            let mut aux = AuxiliaryBuffers {
                inputs: &mut [],
                outputs: &mut [],
            };
            plugin.process_module_dynamic_eq(buf, &mut aux);
        });

        let mut bins = vec![0.0_f32; SPECTRUM_BINS];
        assert!(
            plugin.spectrum_data.read_into_slice(&mut bins),
            "analyzer never published a spectrum frame"
        );
        let (peak_bin, &peak_mag) = bins
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        let peak_db = 20.0 * peak_mag.log10();
        assert!(
            peak_bin.abs_diff(expected_bin) <= 1,
            "peak at bin {peak_bin}, expected {expected_bin}"
        );
        assert!(peak_db > -20.0, "peak only {peak_db:.1} dBFS");
    }

    /// nice-plug's VST3 wrapper exposes only the first `AUDIO_IO_LAYOUTS` entry and cannot switch
    /// to a layout with a different bus count, so the sidechain must be in the first layout or
    /// VST3 hosts never see the DynEQ sidechain input.
    #[test]
    fn test_first_audio_io_layout_exposes_stereo_sidechain() {
        use nice_plug::prelude::Plugin;
        let first = BusChannelStrip::AUDIO_IO_LAYOUTS
            .first()
            .expect("at least one audio IO layout");
        assert_eq!(first.main_input_channels.map(|c| c.get()), Some(2));
        assert_eq!(first.main_output_channels.map(|c| c.get()), Some(2));
        assert_eq!(
            first
                .aux_input_ports
                .iter()
                .map(|c| c.get())
                .collect::<Vec<_>>(),
            vec![2],
            "first layout must carry the stereo sidechain for VST3 hosts"
        );
    }

    struct TestContext {
        transport: nice_plug::prelude::Transport,
    }

    impl nice_plug::prelude::InitContext<BusChannelStrip> for TestContext {
        fn plugin_api(&self) -> nice_plug::prelude::PluginApi {
            nice_plug::prelude::PluginApi::Vst3
        }
        fn execute(&self, _task: ()) {}
        fn set_latency_samples(&self, _samples: u32) {}
        fn set_current_voice_capacity(&self, _capacity: u32) {}
    }

    impl nice_plug::prelude::ProcessContext<BusChannelStrip> for TestContext {
        fn plugin_api(&self) -> nice_plug::prelude::PluginApi {
            nice_plug::prelude::PluginApi::Vst3
        }
        fn execute_background(&self, _task: ()) {}
        fn execute_gui(&self, _task: ()) {}
        fn transport(&self) -> &nice_plug::prelude::Transport {
            &self.transport
        }
        fn next_event(&mut self) -> Option<nice_plug::prelude::PluginNoteEvent<BusChannelStrip>> {
            None
        }
        fn send_event(&mut self, _event: nice_plug::prelude::PluginNoteEvent<BusChannelStrip>) {}
        fn set_latency_samples(&self, _samples: u32) {}
        fn set_current_voice_capacity(&self, _capacity: u32) {}
    }

    /// Load a nice-plug state JSON (`{"params": {"id": {"f32"|"i32"|"bool": v}}}`) the way the
    /// wrapper does: set every param by normalized value, then reset the smoothers.
    fn apply_state_json(plugin: &BusChannelStrip, json: &str, sr: f32) {
        let state: serde_json::Value = serde_json::from_str(json).expect("state JSON");
        let values = state["params"].as_object().expect("params object");
        for (id, ptr, _) in plugin.params.param_map() {
            let Some(v) = values.get(&id) else { continue };
            let plain = if let Some(f) = v.get("f32").and_then(|x| x.as_f64()) {
                f as f32
            } else if let Some(i) = v.get("i32").and_then(|x| x.as_i64()) {
                i as f32
            } else if let Some(b) = v.get("bool").and_then(|x| x.as_bool()) {
                f32::from(u8::from(b))
            } else {
                continue;
            };
            // SAFETY: the pointers come from this plugin's live param_map and outlive the call.
            unsafe {
                let normalized = ptr.preview_normalized(plain);
                ptr._internal_set_normalized_value(normalized);
            }
        }
        for (_, ptr, _) in plugin.params.param_map() {
            // SAFETY: as above.
            unsafe { ptr._internal_update_smoother(sr, true) };
        }
    }

    /// Runs the real `initialize()` + `process()` with a state exported from a DAW session and
    /// checks the chain output is audible and differs from its input. Set `BCS_STATE_JSON` to the
    /// decoded state JSON file.
    #[test]
    #[ignore = "needs BCS_STATE_JSON"]
    fn test_session_state_chain_is_audible() {
        use nice_plug::prelude::*;

        let path = std::env::var("BCS_STATE_JSON").expect("set BCS_STATE_JSON");
        let json = std::fs::read_to_string(path).expect("read state JSON");
        let sr = 96_000.0_f32;
        let block = 512_usize;

        let mut plugin = BusChannelStrip::default();
        apply_state_json(&plugin, &json, sr);
        let layout = BusChannelStrip::AUDIO_IO_LAYOUTS[0];
        let config = BufferConfig {
            sample_rate: sr,
            min_buffer_size: None,
            max_buffer_size: block as u32,
            process_mode: ProcessMode::Realtime,
        };
        let mut ctx = TestContext {
            transport: Transport::new(sr),
        };
        assert!(plugin.initialize(&layout, &config, &mut ctx));
        plugin.reset();
        let order: Vec<usize> = plugin
            .module_order()
            .iter()
            .map(|&mt| crate::module_type_index(mt))
            .collect();
        eprintln!(
            "order={order:?} global_bypass={} gain={}",
            plugin.params.global.global_bypass.value(),
            plugin.params.global.gain.value()
        );

        let (mut dry_energy, mut diff_energy, mut out_peak) = (0.0_f64, 0.0_f64, 0.0_f32);
        let mut seed = 0x1234_5678_u32;
        let n_blocks = 3 * sr as usize / block;
        for b in 0..n_blocks {
            let mut l = vec![0.0_f32; block];
            let mut r = vec![0.0_f32; block];
            for i in 0..block {
                let t = ((b * block + i) % (sr as usize / 2)) as f32 / sr;
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                let kick = (2.0 * core::f32::consts::PI * 60.0 * t).sin();
                let s = 0.5 * (-t * 20.0).exp() * (0.6 * kick + 0.4 * noise);
                l[i] = s;
                r[i] = s;
            }
            let dry = l.clone();
            let mut sc_l = vec![0.0_f32; block];
            let mut sc_r = vec![0.0_f32; block];
            {
                let mut main = Buffer::default();
                let mut sc = Buffer::default();
                // SAFETY: the slices outlive both buffers, which are dropped at the end of scope.
                unsafe {
                    main.set_slices(block, |ss| {
                        ss.clear();
                        ss.push(&mut l);
                        ss.push(&mut r);
                    });
                    sc.set_slices(block, |ss| {
                        ss.clear();
                        ss.push(&mut sc_l);
                        ss.push(&mut sc_r);
                    });
                }
                let mut aux = AuxiliaryBuffers {
                    inputs: std::slice::from_mut(&mut sc),
                    outputs: &mut [],
                };
                plugin.process(&mut main, &mut aux, &mut ctx);
            }
            for (o, d) in l.iter().zip(&dry) {
                dry_energy += f64::from(d * d);
                diff_energy += f64::from((o - d) * (o - d));
                out_peak = out_peak.max(if o.is_finite() {
                    o.abs()
                } else {
                    f32::INFINITY
                });
            }
        }

        let change_db = 10.0 * (diff_energy / dry_energy.max(1e-30)).log10();
        eprintln!(
            "out_peak={:.1} dBFS wet_vs_dry_difference={change_db:.1} dB",
            20.0 * out_peak.max(1e-9).log10()
        );
        assert!(
            out_peak.is_finite() && out_peak > 1e-3,
            "chain output is silent or non-finite"
        );
        assert!(
            change_db > -40.0,
            "chain output is indistinguishable from its input"
        );
    }

    /// Auto Gain level-matches the module chain only. Sheen sits after the measurement, so its
    /// lift survives (ADR-0006).
    #[cfg(all(feature = "sheen", feature = "api5500"))]
    #[test]
    fn test_auto_gain_excludes_sheen() {
        use nice_plug::prelude::*;

        const SR: f32 = 48_000.0;
        const BLOCK: usize = 256;
        // Long enough for the auto-gain smoother (0.9975 per block) to settle.
        const BLOCKS: usize = 2000;

        /// Output RMS of the last block for a 1 kHz tone, starting from the default state.
        fn run(state: &str) -> f32 {
            let mut plugin = BusChannelStrip::default();
            let config = BufferConfig {
                sample_rate: SR,
                min_buffer_size: None,
                max_buffer_size: BLOCK as u32,
                process_mode: ProcessMode::Realtime,
            };
            let mut ctx = TestContext {
                transport: Transport::new(SR),
            };
            assert!(plugin.initialize(&BusChannelStrip::AUDIO_IO_LAYOUTS[0], &config, &mut ctx));
            plugin.reset();
            apply_state_json(&plugin, state, SR);

            let mut rms = 0.0;
            for b in 0..BLOCKS {
                let mut l: Vec<f32> = (0..BLOCK)
                    .map(|i| {
                        let t = (b * BLOCK + i) as f32 / SR;
                        0.1 * (core::f32::consts::TAU * 1000.0 * t).sin()
                    })
                    .collect();
                let mut r = l.clone();
                let mut main = Buffer::default();
                // SAFETY: the slices outlive the buffer, which is dropped each iteration.
                unsafe {
                    main.set_slices(BLOCK, |ss| {
                        ss.clear();
                        ss.push(&mut l);
                        ss.push(&mut r);
                    });
                }
                let mut aux = AuxiliaryBuffers {
                    inputs: &mut [],
                    outputs: &mut [],
                };
                plugin.process(&mut main, &mut aux, &mut ctx);
                drop(main);
                rms = (l.iter().map(|x| x * x).sum::<f32>() / BLOCK as f32).sqrt();
            }
            rms
        }

        let off = run(r#"{"params": {}}"#);
        let on = run(r#"{"params": {"global_auto_gain": {"bool": true}}}"#);
        assert!(
            (on / off - 1.0).abs() < 0.005,
            "Auto Gain changed the level of a Sheen-only chain: {on} with, {off} without"
        );

        // It must still compensate the modules before Sheen.
        let boost =
            r#""eq_bypass": {"bool": false}, "mf_freq": {"f32": 1000.0}, "mf_gain": {"f32": 12.0}"#;
        let boosted = run(&format!(r#"{{"params": {{{boost}}}}}"#));
        let matched = run(&format!(
            r#"{{"params": {{{boost}, "global_auto_gain": {{"bool": true}}}}}}"#
        ));
        assert!(
            boosted > 2.0 * off && matched < 0.6 * boosted,
            "EQ boost not compensated: {off} flat, {boosted} boosted, {matched} with Auto Gain"
        );
    }

    /// ANALYZE SC end to end through `process()`: after the learning window, a 1 kHz sidechain
    /// tone yields a Ready suggestion at 1 kHz on band 2 (the band whose FREQ range contains
    /// 1 kHz and whose default FREQ is nearest); a silent sidechain yields NoSidechain instead of
    /// a bogus suggestion.
    #[test]
    fn test_sidechain_analysis_reports_status() {
        use crate::spectral::{AnalysisStatus, LEARN_SECONDS};
        use nice_plug::prelude::*;
        use std::sync::atomic::Ordering;

        let sr = 48_000.0_f32;
        let block = 512_usize;
        let blocks = (LEARN_SECONDS * sr / block as f32).ceil() as usize + 16;
        let tone = |i: usize| (core::f32::consts::TAU * 1000.0 * i as f32 / sr).sin();

        let run = |sidechain_amp: f32| {
            let mut plugin = BusChannelStrip::default();
            let slot = plugin.params.routing.module_order_4.as_ptr();
            // SAFETY: the pointer comes from this plugin's params, which outlive the call.
            unsafe {
                slot._internal_set_normalized_value(slot.preview_normalized(3.0));
                slot._internal_update_smoother(sr, true);
            }
            let config = BufferConfig {
                sample_rate: sr,
                min_buffer_size: None,
                max_buffer_size: block as u32,
                process_mode: ProcessMode::Realtime,
            };
            let mut ctx = TestContext {
                transport: Transport::new(sr),
            };
            assert!(plugin.initialize(&BusChannelStrip::AUDIO_IO_LAYOUTS[0], &config, &mut ctx));
            plugin.reset();
            // The wrapper resets every smoother on activation; an unreset one reads zero.
            for (_, ptr, _) in plugin.params.param_map() {
                // SAFETY: the pointers come from this plugin's live param_map.
                unsafe { ptr._internal_update_smoother(sr, true) };
            }
            assert!(plugin
                .module_order()
                .contains(&crate::ModuleType::DynamicEQ));

            plugin.analysis_result.set_status(AnalysisStatus::Pending);
            plugin.analysis_requested.store(true, Ordering::Relaxed);
            for b in 0..blocks {
                let mut l: Vec<f32> = (0..block).map(|i| 0.5 * tone(b * block + i)).collect();
                let mut r = l.clone();
                let mut sc_l: Vec<f32> = (0..block)
                    .map(|i| sidechain_amp * tone(b * block + i))
                    .collect();
                let mut sc_r = sc_l.clone();
                let mut main = Buffer::default();
                let mut sc = Buffer::default();
                // SAFETY: the slices outlive both buffers, which are dropped each iteration.
                unsafe {
                    main.set_slices(block, |ss| {
                        ss.clear();
                        ss.push(&mut l);
                        ss.push(&mut r);
                    });
                    sc.set_slices(block, |ss| {
                        ss.clear();
                        ss.push(&mut sc_l);
                        ss.push(&mut sc_r);
                    });
                }
                let mut aux = AuxiliaryBuffers {
                    inputs: std::slice::from_mut(&mut sc),
                    outputs: &mut [],
                };
                plugin.process(&mut main, &mut aux, &mut ctx);
            }

            let result = &plugin.analysis_result;
            (
                result.status(),
                std::array::from_fn::<_, 4, _>(|b| result.suggestions[b].load()),
            )
        };

        let (status, suggestions) = run(0.3);
        assert_eq!(status, AnalysisStatus::Ready);
        let suggestion =
            suggestions[1].unwrap_or_else(|| panic!("no band 2 suggestion: {suggestions:?}"));
        assert!(
            (suggestion.freq_hz - 1000.0).abs() < sr / 2048.0,
            "suggested {} Hz",
            suggestion.freq_hz
        );
        assert_eq!(suggestions.iter().flatten().count(), 1, "{suggestions:?}");

        let (status, suggestions) = run(0.0);
        assert_eq!(status, AnalysisStatus::NoSidechain);
        assert!(suggestions.iter().all(Option::is_none));
    }

    /// A smoother advanced once per block must move by the whole block. `next()` moves one sample,
    /// which stretched the 5 ms ramp of these controls over about 240 blocks (1.3 s at 256/48k).
    #[cfg(all(feature = "buttercomp2", feature = "haas"))]
    #[test]
    fn test_block_rate_smoothers_arrive_within_one_block() {
        use crate::buttercomp2::ButterComp2Model;
        use nice_plug::prelude::*;

        const SR: f32 = 48_000.0;
        const BLOCK: usize = 256; // longer than the 5 ms (240 sample) ramp

        fn set(param: &FloatParam, normalized: f32, snap: bool) {
            let ptr = param.as_ptr();
            // SAFETY: the pointer comes from a live plugin's params and outlives the call.
            unsafe {
                ptr._internal_set_normalized_value(normalized);
                ptr._internal_update_smoother(SR, snap);
            }
        }

        let mut plugin = BusChannelStrip::default();
        let config = BufferConfig {
            sample_rate: SR,
            min_buffer_size: None,
            max_buffer_size: BLOCK as u32,
            process_mode: ProcessMode::Realtime,
        };
        let mut ctx = TestContext {
            transport: Transport::new(SR),
        };
        assert!(plugin.initialize(&BusChannelStrip::AUDIO_IO_LAYOUTS[0], &config, &mut ctx));
        plugin.reset();

        let params = plugin.params.clone();
        let bc = &params.buttercomp2;
        let haas = &params.haas;
        // Both modules start bypassed, and a bypassed Haas snaps its smoothers instead of ramping.
        for off in [bc.comp_bypass.as_ptr(), haas.haas_bypass.as_ptr()] {
            // SAFETY: as above.
            unsafe { off._internal_set_normalized_value(0.0) };
        }

        let cases: [(Option<ButterComp2Model>, &[&FloatParam]); 4] = [
            (
                Some(ButterComp2Model::Vca),
                &[&bc.vca_thresh, &bc.vca_ratio, &bc.vca_atk, &bc.vca_rel],
            ),
            (
                Some(ButterComp2Model::Optical),
                &[&bc.opt_thresh, &bc.opt_speed, &bc.opt_char],
            ),
            (
                Some(ButterComp2Model::Fet),
                &[
                    &bc.fet_input_db,
                    &bc.fet_output_db,
                    &bc.fet_attack_ms,
                    &bc.fet_release_ms,
                ],
            ),
            (
                None, // Haas
                &[
                    &haas.haas_mid_gain,
                    &haas.haas_side_gain,
                    &haas.haas_comb_depth,
                    &haas.haas_mix,
                ],
            ),
        ];

        let (mut l, mut r) = make_sine_buffer(1000.0, SR, BLOCK);
        let mut late = Vec::new();
        for (model, targets) in cases {
            if let Some(model) = model {
                let ptr = bc.comp_model.as_ptr();
                // SAFETY: as above.
                unsafe {
                    ptr._internal_set_normalized_value(
                        ptr.preview_normalized(model.to_index() as f32),
                    );
                }
                assert_eq!(bc.comp_model.value(), model);
            }
            for param in targets {
                set(param, 0.2, true);
            }
            // One block at the old values, so the module is running when the targets move.
            run_pultec(&mut l, &mut r, |buf| match model {
                Some(_) => plugin.process_module_buttercomp(buf),
                None => plugin.process_module_haas(buf),
            });
            if model.is_none() {
                assert!(
                    plugin.haas.is_running(),
                    "Haas must process for this to test anything"
                );
            }
            for param in targets {
                set(param, 0.8, false);
            }
            run_pultec(&mut l, &mut r, |buf| match model {
                Some(_) => plugin.process_module_buttercomp(buf),
                None => plugin.process_module_haas(buf),
            });
            for param in targets {
                let (reached, target) = (param.smoothed.previous_value(), param.value());
                if (reached - target).abs() > 1e-3 * target.abs().max(1.0) {
                    late.push(format!("{}: {reached} of {target}", param.name()));
                }
            }
        }
        assert!(late.is_empty(), "still ramping after one block: {late:#?}");
    }

    /// While FET Input ramps across a block, the output must stay within what the knob positions
    /// on the way produce. A gain ramp and a threshold ramp that disagree bump the level mid-ramp.
    #[test]
    #[cfg(feature = "buttercomp2")]
    fn test_fet_input_jump_stays_within_the_levels_on_the_way() {
        use crate::buttercomp2::{FetCompressor, FetRatio};

        const SR: f32 = 48_000.0;
        const BLOCK: usize = 256;

        /// Runs `blocks` blocks of a continuous 1 kHz sine and returns the highest output sample.
        fn run(fet: &mut FetCompressor, input_db: f32, position: &mut usize, blocks: usize) -> f32 {
            let mut peak = 0.0_f32;
            for _ in 0..blocks {
                let mut l: Vec<f32> = (*position..*position + BLOCK)
                    .map(|n| (std::f32::consts::TAU * 1000.0 * n as f32 / SR).sin())
                    .collect();
                let mut r = l.clone();
                *position += BLOCK;
                fet.update_parameters(input_db, 0.0, 0.02, 250.0, FetRatio::R20, false, 20.0);
                run_pultec(&mut l, &mut r, |buf| fet.process(buf));
                fet.end_block();
                peak = l.iter().fold(peak, |max, x| max.max(x.abs()));
            }
            peak
        }

        let settled = (-20..=40)
            .map(|db| {
                let mut fet = FetCompressor::new(SR);
                let mut position = 0;
                run(&mut fet, db as f32, &mut position, 40);
                run(&mut fet, db as f32, &mut position, 1)
            })
            .fold(0.0_f32, f32::max);

        for (from, to) in [(-20.0, 40.0), (40.0, -20.0)] {
            let mut fet = FetCompressor::new(SR);
            let mut position = 0;
            run(&mut fet, from, &mut position, 40);
            let during = run(&mut fet, to, &mut position, 2);
            assert!(
                during <= 1.25 * settled,
                "{from} to {to} dB played {:.1} dB above any settled knob position",
                20.0 * (during / settled).log10()
            );
        }
    }

    /// A gain that moved while the FET compressor was bypassed must apply at once when it comes
    /// back, not glide down from the old value (a loud burst).
    #[test]
    #[cfg(feature = "buttercomp2")]
    fn test_fet_returns_from_bypass_at_the_current_gain() {
        use crate::buttercomp2::ButterComp2Model;
        use nice_plug::prelude::*;

        const SR: f32 = 48_000.0;
        const BLOCK: usize = 64; // shorter than the 5 ms smoother ramp
        const LEVEL: f32 = 1e-4; // far below the threshold even with +30 dB of input gain

        fn set(ptr: ParamPtr, normalized: f32) {
            // SAFETY: the pointer comes from a live plugin's params and outlives the call.
            unsafe {
                ptr._internal_set_normalized_value(normalized);
                ptr._internal_update_smoother(SR, false);
            }
        }

        let mut plugin = BusChannelStrip::default();
        let config = BufferConfig {
            sample_rate: SR,
            min_buffer_size: None,
            max_buffer_size: BLOCK as u32,
            process_mode: ProcessMode::Realtime,
        };
        let mut ctx = TestContext {
            transport: Transport::new(SR),
        };
        assert!(plugin.initialize(&BusChannelStrip::AUDIO_IO_LAYOUTS[0], &config, &mut ctx));
        plugin.reset();

        let params = plugin.params.clone();
        let bc = &params.buttercomp2;
        let model = bc.comp_model.as_ptr();
        // SAFETY: as above.
        let fet = unsafe { model.preview_normalized(ButterComp2Model::Fet.to_index() as f32) };
        set(model, fet);
        set(bc.comp_bypass.as_ptr(), 0.0);
        set(
            bc.fet_output_db.as_ptr(),
            bc.fet_output_db.preview_normalized(0.0),
        );
        set(
            bc.fet_input_db.as_ptr(),
            bc.fet_input_db.preview_normalized(30.0),
        );

        let block = |plugin: &mut BusChannelStrip| {
            let (mut l, mut r) = (vec![LEVEL; BLOCK], vec![LEVEL; BLOCK]);
            let code = crate::module_type_index(crate::ModuleType::ButterComp2);
            plugin.aim_slot(code);
            run_pultec(&mut l, &mut r, |buf| {
                plugin.capture_slot(code, buf);
                plugin.process_module_buttercomp(buf);
                plugin.resolve_slot(code, buf);
            });
            plugin.end_module_block(BLOCK);
            l
        };
        for _ in 0..20 {
            block(&mut plugin);
        }

        set(bc.comp_bypass.as_ptr(), 1.0);
        set(
            bc.fet_input_db.as_ptr(),
            bc.fet_input_db.preview_normalized(0.0),
        );
        // Long enough for the compressor to fade out and stop.
        for _ in 0..8 {
            block(&mut plugin);
        }
        assert!(!plugin.fet_compressor.is_running(), "the FET never stopped");
        set(bc.comp_bypass.as_ptr(), 0.0);

        let back = block(&mut plugin);
        let peak = back.iter().fold(0.0_f32, |max, x| max.max(x.abs()));
        // The latency-matched dry path overshoots about 6 % when a constant signal restarts from
        // silence, whatever the gains are; a stale gain is many times larger.
        assert!(
            peak <= 1.2 * LEVEL,
            "played {} dB above the current gain",
            20.0 * (peak / LEVEL).log10()
        );
    }

    /// A chain with nothing in it: every slot empty and Sheen off, so only the gain stages touch
    /// the signal.
    const EMPTY_CHAIN: &str = r#""module_order_1": {"i32": 7}, "module_order_2": {"i32": 7},
        "module_order_3": {"i32": 7}, "module_order_4": {"i32": 7},
        "module_order_5": {"i32": 7}, "module_order_6": {"i32": 7},
        "module_order_7": {"i32": 7}, "sheen_bypass": {"bool": true}"#;

    const RIG_BLOCK: usize = 256;

    /// A running plugin fed a 1 kHz, 0.1 peak tone one block at a time.
    struct Rig {
        plugin: BusChannelStrip,
        ctx: TestContext,
        position: usize,
        /// Everything fed so far, to line the input up with the delayed output.
        fed: Vec<f32>,
    }

    impl Rig {
        fn new(params: &str) -> Self {
            Self::at(48_000.0, params)
        }

        /// `new` at another sample rate; the tone helpers below still assume 48 kHz.
        fn at(sr: f32, params: &str) -> Self {
            use nice_plug::prelude::*;

            let mut plugin = BusChannelStrip::default();
            let config = BufferConfig {
                sample_rate: sr,
                min_buffer_size: None,
                max_buffer_size: RIG_BLOCK as u32,
                process_mode: ProcessMode::Realtime,
            };
            let mut ctx = TestContext {
                transport: Transport::new(sr),
            };
            assert!(plugin.initialize(&BusChannelStrip::AUDIO_IO_LAYOUTS[0], &config, &mut ctx));
            plugin.reset();
            apply_state_json(&plugin, &format!(r#"{{"params": {{{params}}}}}"#), sr);
            Self {
                plugin,
                ctx,
                position: 0,
                fed: Vec::new(),
            }
        }

        /// Change a parameter the way a host does while audio runs: the smoother glides.
        fn set(&self, id: &str, plain: f32) {
            let (_, ptr, _) = self
                .plugin
                .params
                .param_map()
                .into_iter()
                .find(|(name, _, _)| name == id)
                .expect("parameter ID");
            // SAFETY: the pointer comes from this plugin's live param_map.
            unsafe {
                ptr._internal_set_normalized_value(ptr.preview_normalized(plain));
                ptr._internal_update_smoother(48_000.0, false);
            }
        }

        /// Process one block and return `(input, output)` of the left channel, where `input`
        /// is what that output block was made from: the tone delayed by the reported latency.
        fn block(&mut self) -> (Vec<f32>, Vec<f32>) {
            self.block_at(0.1)
        }

        /// `block` with the tone at another level (0.0 for silence).
        fn block_at(&mut self, amplitude: f32) -> (Vec<f32>, Vec<f32>) {
            use nice_plug::prelude::*;

            let input: Vec<f32> = (0..RIG_BLOCK)
                .map(|i| {
                    let t = (self.position + i) as f32 / 48_000.0;
                    amplitude * (core::f32::consts::TAU * 1000.0 * t).sin()
                })
                .collect();
            self.position += RIG_BLOCK;
            let mut l = input.clone();
            let mut r = input.clone();
            let mut main = Buffer::default();
            // SAFETY: the slices outlive the buffer, which is dropped before they are read.
            unsafe {
                main.set_slices(RIG_BLOCK, |ss| {
                    ss.clear();
                    ss.push(&mut l);
                    ss.push(&mut r);
                });
            }
            let mut aux = AuxiliaryBuffers {
                inputs: &mut [],
                outputs: &mut [],
            };
            self.plugin.process(&mut main, &mut aux, &mut self.ctx);
            drop(main);
            self.fed.extend_from_slice(&input);
            let latency = self.plugin.reported_latency as usize;
            let start = self.fed.len() - RIG_BLOCK;
            let aligned = (start..self.fed.len())
                .map(|n| n.checked_sub(latency).map_or(0.0, |m| self.fed[m]))
                .collect();
            (aligned, l)
        }

        fn run(&mut self, blocks: usize) -> (Vec<f32>, Vec<f32>) {
            for _ in 1..blocks {
                self.block();
            }
            self.block()
        }
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |max, v| max.max(v.abs()))
    }

    fn db(value: f32) -> f32 {
        nice_plug::util::db_to_gain(value)
    }

    #[test]
    fn test_input_gain_at_default_leaves_the_signal_bit_identical() {
        let (input, output) = Rig::new(EMPTY_CHAIN).run(4);
        assert_eq!(input, output);
    }

    #[test]
    fn test_input_gain_scales_the_signal() {
        let boost = format!(r#"{EMPTY_CHAIN}, "input_gain": {{"f32": {}}}"#, db(6.0));
        let (input, output) = Rig::new(&boost).run(4);
        for (i, o) in input.iter().zip(&output) {
            assert!((o - i * db(6.0)).abs() < 1e-6, "{i} -> {o}");
        }
    }

    /// The trim is ahead of the modules: it drives the clipper rather than scaling its output.
    #[cfg(feature = "punch")]
    #[test]
    fn test_input_gain_drives_the_modules() {
        let state = format!(
            r#"{EMPTY_CHAIN}, "module_order_1": {{"i32": 6}}, "punch_bypass": {{"bool": false}},
                "punch_threshold": {{"f32": -6.0}}, "punch_clip_mode": {{"i32": 0}},
                "input_gain": {{"f32": {}}}"#,
            db(30.0)
        );
        let (_, output) = Rig::new(&state).run(40);
        assert!(peak(&output) > 0.3, "not driven: {}", peak(&output));
        assert!(peak(&output) < 1.0, "not clipped: {}", peak(&output));
    }

    /// Auto Gain matches the output to the signal before the trim, as bypass would hear it.
    #[test]
    fn test_auto_gain_matches_the_untrimmed_input() {
        let state = format!(
            r#"{EMPTY_CHAIN}, "global_auto_gain": {{"bool": true}}, "input_gain": {{"f32": {}}}"#,
            db(12.0)
        );
        // The correction settles by 0.9975 per block.
        let (input, output) = Rig::new(&state).run(4000);
        let ratio = rms(&output) / rms(&input);
        assert!((ratio - 1.0).abs() < 0.005, "level ratio {ratio}");
    }

    #[test]
    fn test_global_bypass_skips_input_gain() {
        let state = format!(
            r#"{EMPTY_CHAIN}, "global_bypass": {{"bool": true}}, "input_gain": {{"f32": {}}}"#,
            db(12.0)
        );
        let (input, output) = Rig::new(&state).run(4);
        assert_eq!(input, output);
    }

    /// A gain turned down during global bypass must not play at its old level on return.
    #[test]
    fn test_gains_return_from_global_bypass_at_the_current_value() {
        for id in ["input_gain", "gain"] {
            let state = format!(r#"{EMPTY_CHAIN}, "{id}": {{"f32": {}}}"#, db(24.0));
            let mut rig = Rig::new(&state);
            rig.run(4);
            rig.set("global_bypass", 1.0);
            rig.run(4);
            rig.set(id, 1.0);
            rig.run(4);
            rig.set("global_bypass", 0.0);
            let (input, output) = rig.block();
            assert!(
                peak(&output) <= peak(&input) * 1.001,
                "{id}: {} from {}",
                peak(&output),
                peak(&input)
            );
        }
    }

    /// Auto Gain compensates the input trim, so however the trim changed during global bypass,
    /// nothing may return with the old compensation. That includes the bypass-era audio still in
    /// a latency-compensating delay.
    #[test]
    fn test_auto_gain_returns_from_global_bypass_matched_to_the_new_trim() {
        for linear_phase in [false, true] {
            for by_state_load in [false, true] {
                for (before, after) in [(db(12.0), 1.0), (1.0, db(12.0)), (db(-12.0), 1.0)] {
                    let params = |trim: f32, bypass: bool| {
                        format!(
                            r#"{EMPTY_CHAIN}, "global_auto_gain": {{"bool": true}},
                                "pultec_linear_phase": {{"bool": {linear_phase}}},
                                "global_bypass": {{"bool": {bypass}}},
                                "input_gain": {{"f32": {trim}}}"#
                        )
                    };
                    let mut rig = Rig::new(&params(before, false));
                    rig.run(4000);
                    rig.set("global_bypass", 1.0);
                    rig.run(4);
                    if by_state_load {
                        let state = format!(r#"{{"params": {{{}}}}}"#, params(after, true));
                        apply_state_json(&rig.plugin, &state, 48_000.0);
                    } else {
                        rig.set("input_gain", after);
                    }
                    rig.run(4);
                    rig.set("global_bypass", 0.0);
                    for block in 0..6 {
                        let (_, output) = rig.block();
                        for (i, cycle) in output.as_chunks::<48>().0.iter().enumerate() {
                            let ratio = peak(cycle) / 0.1;
                            assert!(
                                (ratio - 1.0).abs() < 0.05,
                                "linear phase {linear_phase}, state load {by_state_load}, \
                                 {before} -> {after}, block {block} cycle {i}: {ratio}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Returning from global bypass into silence leaves only delayed bypass audio at the output.
    /// There is nothing to compare it with, so Auto Gain must not move on it.
    #[test]
    fn test_auto_gain_survives_a_return_from_bypass_into_silence() {
        let state = format!(
            r#"{EMPTY_CHAIN}, "global_auto_gain": {{"bool": true}},
                "pultec_linear_phase": {{"bool": true}}"#
        );
        let mut rig = Rig::new(&state);
        rig.run(40);
        rig.set("global_bypass", 1.0);
        rig.run(4);
        rig.set("input_gain", db(12.0));
        rig.run(4);
        rig.set("global_bypass", 0.0);
        for _ in 0..8 {
            rig.block_at(0.0);
        }
        // The latency is two blocks, so the third is the first full one of tone again.
        rig.run(2);
        let (_, output) = rig.block();
        let ratio = peak(&output) / 0.1;
        assert!((ratio - 1.0).abs() < 0.05, "level ratio {ratio}");
    }

    /// The trim is undone as it moves; only what the modules do is averaged over seconds.
    #[test]
    fn test_auto_gain_follows_a_trim_move_at_once() {
        let state = format!(r#"{EMPTY_CHAIN}, "global_auto_gain": {{"bool": true}}"#);
        let mut rig = Rig::new(&state);
        rig.run(40);
        rig.set("input_gain", db(12.0));
        rig.run(20); // past the 50 ms smoother
        let (input, output) = rig.block();
        let ratio = rms(&output) / rms(&input);
        assert!((ratio - 1.0).abs() < 0.05, "level ratio {ratio}");
    }

    /// Host sessions and presets saved before `input_gain` existed must load it at 0 dB, not
    /// keep whatever is dialed in.
    #[test]
    fn test_state_without_input_gain_loads_it_at_unity() {
        use nice_plug::plugin::{ParamValue, PluginState};
        use nice_plug::prelude::Plugin;

        let mut state = PluginState {
            version: "1.0.0".to_string(),
            params: Default::default(),
            fields: Default::default(),
        };
        BusChannelStrip::filter_state(&mut state);
        assert!(matches!(
            state.params.get("input_gain"),
            Some(ParamValue::F32(v)) if *v == 1.0
        ));

        state
            .params
            .insert("input_gain".to_string(), ParamValue::F32(2.0));
        BusChannelStrip::filter_state(&mut state);
        assert!(matches!(
            state.params.get("input_gain"),
            Some(ParamValue::F32(v)) if *v == 2.0
        ));
    }

    /// One compressor model in a running plugin, fed a continuous sine; returns the last block
    /// as `(input, output)` after the detector has settled.
    #[cfg(feature = "buttercomp2")]
    fn run_comp_model(
        model: crate::buttercomp2::ButterComp2Model,
        mix: f32,
        sc_hp_hz: f32,
        tone_hz: f32,
    ) -> (Vec<f32>, Vec<f32>) {
        use nice_plug::prelude::*;

        const SR: f32 = 48_000.0;
        const BLOCK: usize = 256;

        let mut plugin = BusChannelStrip::default();
        let config = BufferConfig {
            sample_rate: SR,
            min_buffer_size: None,
            max_buffer_size: BLOCK as u32,
            process_mode: ProcessMode::Realtime,
        };
        let mut ctx = TestContext {
            transport: Transport::new(SR),
        };
        assert!(plugin.initialize(&BusChannelStrip::AUDIO_IO_LAYOUTS[0], &config, &mut ctx));
        plugin.reset();

        let params = plugin.params.clone();
        let bc = &params.buttercomp2;
        let set = |ptr: ParamPtr, plain: f32| {
            // SAFETY: the pointers come from this plugin's params and outlive the call.
            unsafe { ptr._internal_set_normalized_value(ptr.preview_normalized(plain)) };
        };
        set(bc.comp_model.as_ptr(), model.to_index() as f32);
        set(bc.comp_bypass.as_ptr(), 0.0);
        set(bc.comp_dry_wet.as_ptr(), mix);
        set(bc.comp_sc_hp_freq.as_ptr(), sc_hp_hz);
        // Every model well into compression for a half-scale tone.
        set(bc.vca_thresh.as_ptr(), -40.0);
        set(bc.vca_ratio.as_ptr(), 10.0);
        set(bc.opt_thresh.as_ptr(), -40.0);
        set(bc.fet_input_db.as_ptr(), 30.0);
        set(bc.fet_output_db.as_ptr(), 0.0);
        for (_, ptr, _) in params.param_map() {
            // SAFETY: as above.
            unsafe { ptr._internal_update_smoother(SR, true) };
        }

        let mut position = 0;
        let mut last = (Vec::new(), Vec::new());
        for _ in 0..200 {
            let input: Vec<f32> = (position..position + BLOCK)
                .map(|n| 0.5 * (std::f32::consts::TAU * tone_hz * n as f32 / SR).sin())
                .collect();
            position += BLOCK;
            let (mut l, mut r) = (input.clone(), input.clone());
            run_pultec(&mut l, &mut r, |buf| plugin.process_module_buttercomp(buf));
            plugin.end_module_block(BLOCK);
            last = (input, l);
        }
        last
    }

    #[cfg(feature = "buttercomp2")]
    fn level(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// `MIX` at 0 plays the signal uncompressed on every model; at half it sits between.
    #[test]
    #[cfg(feature = "buttercomp2")]
    fn test_comp_mix_works_on_every_modern_model() {
        use crate::buttercomp2::ButterComp2Model::{Fet, Optical, Vca};

        // Four whole cycles per block, so a delayed copy measures the same level.
        const TONE: f32 = 750.0;

        for model in [Vca, Optical, Fet] {
            let (input, wet) = run_comp_model(model, 1.0, 20.0, TONE);
            let (_, dry) = run_comp_model(model, 0.0, 20.0, TONE);
            let (_, half) = run_comp_model(model, 0.5, 20.0, TONE);
            let (input, wet, dry, half) = (level(&input), level(&wet), level(&dry), level(&half));
            assert!(
                (wet / input - 1.0).abs() > 0.2,
                "{model:?}: the wet path barely differs, so the test shows nothing ({})",
                wet / input
            );
            assert!(
                (dry / input - 1.0).abs() < 0.01,
                "{model:?}: MIX 0 plays at {} of the input",
                dry / input
            );
            assert!(
                half > wet.min(dry) && half < wet.max(dry),
                "{model:?}: wet {wet}, half {half}, dry {dry}"
            );
        }
    }

    /// The 1176 runs at its oversampler latency; the dry signal must too, or blending combs.
    #[test]
    #[cfg(feature = "buttercomp2")]
    fn test_fet_dry_signal_is_latency_matched() {
        use crate::buttercomp2::ButterComp2Model::Fet;

        let latency = crate::oversampler::Oversampler::new_saturation(4).latency_samples();
        let (input, dry) = run_comp_model(Fet, 0.0, 20.0, 1000.0);
        // The tone is continuous across blocks, so compare against its delayed self.
        let start = 199 * 256;
        for (i, y) in dry.iter().enumerate() {
            let n = (start + i) as f32 - latency;
            let expected = 0.5 * (std::f32::consts::TAU * 1000.0 * n / 48_000.0).sin();
            assert!(
                (y - expected).abs() < 0.002,
                "sample {i}: {y} vs {expected}"
            );
        }
        assert_eq!(input.len(), dry.len());
    }

    /// `SC HP` keeps low frequencies out of the Optical detector, so they compress less.
    #[test]
    #[cfg(feature = "buttercomp2")]
    fn test_optical_sidechain_high_pass_reduces_low_frequency_compression() {
        use crate::buttercomp2::ButterComp2Model::Optical;

        let (_, open) = run_comp_model(Optical, 1.0, 20.0, 50.0);
        let (_, filtered) = run_comp_model(Optical, 1.0, 400.0, 50.0);
        assert!(
            level(&filtered) > 1.5 * level(&open),
            "{} vs {}",
            level(&filtered),
            level(&open)
        );
    }

    /// API 5500 alone in the rack and flat, so only the trims can change the level.
    #[cfg(feature = "api5500")]
    fn flat_eq(trims: &str) -> String {
        format!(
            r#"{EMPTY_CHAIN}, "module_order_1": {{"i32": 0}}, "eq_bypass": {{"bool": false}}{trims}"#
        )
    }

    /// Every sample of `output` is `input` scaled by `gain_db`.
    fn assert_scaled(input: &[f32], output: &[f32], gain_db: f32) {
        for (i, o) in input.iter().zip(output) {
            let expected = i * db(gain_db);
            assert!(
                (o - expected).abs() <= 1e-4 * db(gain_db),
                "{o} for {expected}"
            );
        }
    }

    #[cfg(feature = "api5500")]
    #[test]
    fn test_linked_trims_cancel_while_moving_and_settled() {
        let mut rig = Rig::new(&flat_eq(r#", "api5500_trim_in": {"f32": 12.0}"#));
        let (input, output) = rig.run(4);
        assert_scaled(&input, &output, 0.0);
        for target in [-24.0, 24.0, 0.0] {
            rig.set("api5500_trim_in", target);
            // The glide takes 960 samples.
            for _ in 0..6 {
                let (input, output) = rig.block();
                assert_scaled(&input, &output, 0.0);
            }
        }
    }

    #[cfg(feature = "api5500")]
    #[test]
    fn test_out_trim_adds_to_the_link_and_unlinked_in_trim_stays() {
        for (trims, expected) in [
            (
                r#", "api5500_trim_in": {"f32": 9.0}, "api5500_trim_out": {"f32": -3.0}"#,
                -3.0,
            ),
            (
                r#", "api5500_trim_in": {"f32": 9.0}, "api5500_trim_link": {"bool": false}"#,
                9.0,
            ),
            (
                r#", "api5500_trim_in": {"f32": 9.0}, "api5500_trim_out": {"f32": -3.0},
                    "api5500_trim_link": {"bool": false}"#,
                6.0,
            ),
        ] {
            let (input, output) = Rig::new(&flat_eq(trims)).run(8);
            assert_scaled(&input, &output, expected);
        }
    }

    /// Moving an unlinked trim glides, it does not step.
    #[cfg(feature = "api5500")]
    #[test]
    fn test_a_trim_move_is_ramped() {
        let mut rig = Rig::new(&flat_eq(""));
        rig.run(4);
        rig.set("api5500_trim_out", 24.0);
        let (input, output) = rig.block();
        let latency = rig.plugin.reported_latency as usize;
        let first = (latency + 8..latency + 16)
            .fold(0.0_f32, |max, i| max.max((output[i] / input[i]).abs()));
        assert!(first < db(1.0), "stepped to {first}");
        let (input, output) = rig.run(8);
        assert_scaled(&input, &output, 24.0);
    }

    #[cfg(feature = "api5500")]
    #[test]
    fn test_a_bypassed_module_ignores_its_trims() {
        let state = format!(
            r#"{EMPTY_CHAIN}, "module_order_1": {{"i32": 0}}, "eq_bypass": {{"bool": true}},
                "api5500_trim_in": {{"f32": 12.0}}, "api5500_trim_out": {{"f32": 6.0}},
                "api5500_trim_link": {{"bool": false}}"#
        );
        let (input, output) = Rig::new(&state).run(4);
        assert_eq!(input, output);
    }

    #[test]
    fn test_trims_of_absent_modules_and_global_bypass_do_nothing() {
        let trims = r#""api5500_trim_out": {"f32": 12.0}, "punch_trim_out": {"f32": 12.0},
            "sheen_trim_out": {"f32": 12.0}"#;
        for state in [
            format!("{EMPTY_CHAIN}, {trims}"),
            format!(
                r#"{EMPTY_CHAIN}, "module_order_1": {{"i32": 0}}, "eq_bypass": {{"bool": false}},
                    "global_bypass": {{"bool": true}}, {trims}"#
            ),
        ] {
            let (input, output) = Rig::new(&state).run(4);
            assert_eq!(input, output);
        }
    }

    /// The IN trim is ahead of the module: with LINK on, driving a clipper harder lowers its
    /// peaks instead of leaving them where they were.
    #[cfg(feature = "punch")]
    #[test]
    fn test_in_trim_drives_the_module() {
        let state = |trim: f32| {
            format!(
                r#"{EMPTY_CHAIN}, "module_order_1": {{"i32": 6}}, "punch_bypass": {{"bool": false}},
                    "punch_threshold": {{"f32": -12.0}}, "punch_clip_mode": {{"i32": 0}},
                    "punch_trim_in": {{"f32": {trim}}}"#
            )
        };
        let (_, clean) = Rig::new(&state(0.0)).run(40);
        let (_, driven) = Rig::new(&state(24.0)).run(40);
        assert!(
            peak(&driven) < 0.5 * peak(&clean),
            "{} against {}",
            peak(&driven),
            peak(&clean)
        );
    }

    /// Auto Gain measures around the modules, so it takes out a module trim but not Sheen's.
    #[cfg(all(feature = "api5500", feature = "sheen"))]
    #[test]
    fn test_auto_gain_takes_out_module_trims_but_not_sheen_trims() {
        let level = |trims: &str| {
            let state = format!(
                r#"{}, "sheen_bypass": {{"bool": false}}, "global_auto_gain": {{"bool": true}}{trims}"#,
                flat_eq("")
            );
            let (_, output) = Rig::new(&state).run(4000);
            rms(&output)
        };
        let neutral = level("");
        let module = level(r#", "api5500_trim_out": {"f32": 12.0}"#) / neutral;
        let sheen = level(r#", "sheen_trim_out": {"f32": 12.0}"#) / neutral;
        assert!((module - 1.0).abs() < 0.01, "module trim left {module}");
        assert!(
            (sheen / db(12.0) - 1.0).abs() < 0.01,
            "sheen trim gave {sheen}"
        );
    }

    /// Where the response to an impulse peaks, in samples after it.
    fn impulse_delay(rig: &mut Rig) -> usize {
        use nice_plug::prelude::*;

        let mut response = [Vec::new(), Vec::new()];
        // Silent blocks first so parameter changes and ramps have settled.
        for block in 0..32 {
            let mut l = vec![0.0_f32; RIG_BLOCK];
            if block == 16 {
                l[0] = 0.001;
            }
            let mut r = l.clone();
            let mut main = Buffer::default();
            // SAFETY: the slices outlive the buffer, which is dropped before they are read.
            unsafe {
                main.set_slices(RIG_BLOCK, |ss| {
                    ss.clear();
                    ss.push(&mut l);
                    ss.push(&mut r);
                });
            }
            let mut aux = AuxiliaryBuffers {
                inputs: &mut [],
                outputs: &mut [],
            };
            rig.plugin.process(&mut main, &mut aux, &mut rig.ctx);
            drop(main);
            if block >= 16 {
                response[0].extend(l);
                response[1].extend(r);
            }
        }
        let [left, right] = response.map(|channel| {
            channel
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .map_or(0, |(n, _)| n)
        });
        assert_eq!(left, right, "the channels must stay aligned");
        left
    }

    /// Issue #74: the host is told the delay the audio really has, and the saturation
    /// stages' share of it does not move when modules are engaged, removed or bypassed.
    #[cfg(all(
        feature = "pultec",
        feature = "transformer",
        feature = "buttercomp2",
        feature = "sheen",
        feature = "punch"
    ))]
    #[test]
    fn test_reported_latency_matches_measured_delay() {
        const FET: f32 = 3.0;
        const EMPTY: f32 = 7.0;
        for (sr, saturation) in [(48_000.0_f32, 85_usize), (96_000.0, 55)] {
            // Bits: Pultec, Transformer, FET, Sheen; then where they sit.
            for engaged in 0..16_u32 {
                for placement in ["in the rack", "out of the rack", "global bypass"] {
                    for with_fir_and_punch in [false, true] {
                        let mut rig = Rig::at(sr, "");
                        let off = |bit: u32| f32::from(u8::from(engaged & bit == 0));
                        rig.set("pultec_bypass", off(1));
                        rig.set("transformer_bypass", off(2));
                        rig.set("comp_model", FET);
                        rig.set("comp_bypass", off(4));
                        rig.set("sheen_bypass", off(8));
                        if with_fir_and_punch {
                            rig.set("pultec_linear_phase", 1.0);
                            rig.set("punch_bypass", 0.0);
                        }
                        if placement == "out of the rack" {
                            for slot in 1..=7 {
                                rig.set(&format!("module_order_{slot}"), EMPTY);
                            }
                        }
                        if placement == "global bypass" {
                            rig.set("global_bypass", 1.0);
                        }
                        let measured = impulse_delay(&mut rig);
                        let reported = rig.plugin.reported_latency as usize;
                        let case = format!(
                            "{sr} Hz, engaged {engaged:04b}, {placement},                              linear phase and Punch {with_fir_and_punch}"
                        );
                        assert_eq!(measured, reported, "{case}");
                        let extra = if with_fir_and_punch {
                            crate::pultec::LINEAR_PHASE_LATENCY
                                + crate::punch::PUNCH_LATENCY_SAMPLES
                        } else {
                            0
                        };
                        assert_eq!(reported, saturation + extra, "{case}");
                    }
                }
            }
        }
    }

    /// Issue #74: switching a module, the compressor model or the whole plugin during
    /// playback leaves no gap or jump. Every engaged stage here is set flat (the 0.1 tone is
    /// far below the FET's threshold), so the output has to stay the delayed tone throughout.
    #[cfg(all(
        feature = "pultec",
        feature = "transformer",
        feature = "buttercomp2",
        feature = "sheen"
    ))]
    #[test]
    fn test_toggling_does_not_disturb_the_audio() {
        const FET: f32 = 3.0;
        let mut rig = Rig::new(r#""sheen_bypass": {"bool": true}"#);
        for (id, value) in [
            ("comp_model", FET),
            ("comp_bypass", 0.0),
            ("comp_fet_input", 0.0),
            ("comp_fet_output", 0.0),
            ("pultec_bypass", 0.0),
            ("pultec_tube_drive", 0.0),
            ("transformer_bypass", 0.0),
            ("transformer_input_drive", 0.0),
            ("transformer_input_saturation", 0.0),
            ("transformer_output_drive", 0.0),
            ("transformer_output_saturation", 0.0),
            ("transformer_low_response", 0.0),
            ("transformer_high_response", 0.0),
            ("transformer_compression", 0.0),
        ] {
            rig.set(id, value);
        }
        let assert_flat = |rig: &mut Rig, after: &str| {
            for _ in 0..4 {
                let (want, got) = rig.block();
                for (n, (w, g)) in want.iter().zip(&got).enumerate() {
                    assert!((w - g).abs() < 2e-3, "{after}, sample {n}: {g} for {w}");
                }
            }
        };
        rig.run(64);
        assert_flat(&mut rig, "settled");
        // Each switch starts off, so on and then off is there and back.
        for id in [
            "comp_bypass",
            "pultec_bypass",
            "transformer_bypass",
            "global_bypass",
        ] {
            for value in [1.0, 0.0] {
                rig.set(id, value);
                assert_flat(&mut rig, &format!("{id} = {value}"));
            }
        }
        for model in [0.0, FET] {
            rig.set("comp_model", model);
            assert_flat(&mut rig, &format!("comp_model = {model}"));
        }
    }

    /// A rack that passes audio through unchanged with every module engaged, plus `extra`
    /// settings whose gains cancel. After each switch the output must stay the delayed input:
    /// anything else is audio caught between a gain and its make-up.
    fn assert_switches_stay_flat(extra: &[(&str, f32)], switches: &[(&str, f32, f32)]) {
        let mut rig = Rig::new(r#""sheen_bypass": {"bool": true}"#);
        let transparent = [
            ("comp_model", 3.0),
            ("comp_bypass", 0.0),
            ("comp_fet_input", 0.0),
            ("comp_fet_output", 0.0),
            ("pultec_bypass", 0.0),
            ("pultec_tube_drive", 0.0),
            ("transformer_bypass", 0.0),
            ("transformer_input_drive", 0.0),
            ("transformer_input_saturation", 0.0),
            ("transformer_output_drive", 0.0),
            ("transformer_output_saturation", 0.0),
            ("transformer_low_response", 0.0),
            ("transformer_high_response", 0.0),
            ("transformer_compression", 0.0),
        ];
        for &(id, value) in transparent.iter().chain(extra) {
            rig.set(id, value);
        }
        let assert_flat = |rig: &mut Rig, after: &str| {
            for block in 0..24 {
                let (want, got) = rig.block();
                for (n, (w, g)) in want.iter().zip(&got).enumerate() {
                    assert!(
                        (w - g).abs() < 2e-3,
                        "{extra:?}: {after}, block {block} sample {n}: {g} for {w}"
                    );
                }
            }
        };
        rig.run(200);
        assert_flat(&mut rig, "settled");
        for &(id, there, back) in switches {
            for value in [there, back] {
                rig.set(id, value);
                assert_flat(&mut rig, &format!("{id} = {value}"));
            }
        }
    }

    #[cfg(feature = "buttercomp2")]
    #[test]
    fn test_switching_with_fet_gain_staging_stays_flat() {
        assert_switches_stay_flat(
            &[("comp_fet_input", 6.0), ("comp_fet_output", -6.0)],
            &[
                ("comp_bypass", 1.0, 0.0),
                ("global_bypass", 1.0, 0.0),
                ("comp_model", 0.0, 3.0),
            ],
        );
    }

    #[cfg(feature = "transformer")]
    #[test]
    fn test_switching_a_driven_transformer_stays_flat() {
        // Full drive is 1.8x into the input stage and 1.6x into the output stage.
        let make_up = -20.0 * (1.8_f32 * 1.6).log10();
        assert_switches_stay_flat(
            &[
                ("transformer_input_drive", 1.0),
                ("transformer_output_drive", 1.0),
                ("transformer_trim_link", 0.0),
                ("transformer_trim_out", make_up),
            ],
            &[
                ("transformer_bypass", 1.0, 0.0),
                ("global_bypass", 1.0, 0.0),
            ],
        );
    }

    #[cfg(all(feature = "pultec", feature = "buttercomp2", feature = "transformer"))]
    #[test]
    fn test_switching_with_module_trims_stays_flat() {
        for (module, bypass) in [
            ("comp", "comp_bypass"),
            ("pultec", "pultec_bypass"),
            ("transformer", "transformer_bypass"),
        ] {
            let (link, trim_in, trim_out) = (
                format!("{module}_trim_link"),
                format!("{module}_trim_in"),
                format!("{module}_trim_out"),
            );
            assert_switches_stay_flat(
                &[(&link, 0.0), (&trim_in, 6.0), (&trim_out, -6.0)],
                &[(bypass, 1.0, 0.0), ("global_bypass", 1.0, 0.0)],
            );
        }
    }

    #[cfg(feature = "sheen")]
    #[test]
    fn test_switching_sheen_with_trims_stays_flat() {
        assert_switches_stay_flat(
            &[
                ("sheen_bypass", 0.0),
                ("sheen_body_bypass", 1.0),
                ("sheen_presence_bypass", 1.0),
                ("sheen_air_bypass", 1.0),
                ("sheen_warmth_bypass", 1.0),
                ("sheen_width_bypass", 1.0),
                ("sheen_trim_link", 0.0),
                ("sheen_trim_in", 6.0),
                ("sheen_trim_out", -6.0),
            ],
            &[("sheen_bypass", 1.0, 0.0), ("global_bypass", 1.0, 0.0)],
        );
    }

    #[cfg(feature = "pultec")]
    #[test]
    fn test_switching_linear_phase_pultec_with_trims_stays_flat() {
        assert_switches_stay_flat(
            &[
                ("pultec_linear_phase", 1.0),
                ("pultec_trim_link", 0.0),
                ("pultec_trim_in", 6.0),
                ("pultec_trim_out", -6.0),
            ],
            &[("pultec_bypass", 1.0, 0.0), ("global_bypass", 1.0, 0.0)],
        );
    }

    #[test]
    fn test_switching_global_bypass_with_global_gains_stays_flat() {
        assert_switches_stay_flat(
            &[("input_gain", db(12.0)), ("gain", db(-12.0))],
            &[("global_bypass", 1.0, 0.0)],
        );
    }

    /// Auto Gain must compare the output with the input that made it. A chain that only delays
    /// has nothing to correct, however the level moves from block to block.
    #[test]
    fn test_auto_gain_compares_time_aligned_audio() {
        for linear_phase in [false, true] {
            let state = format!(
                r#"{EMPTY_CHAIN}, "global_auto_gain": {{"bool": true}},
                    "pultec_linear_phase": {{"bool": {linear_phase}}}"#
            );
            let mut rig = Rig::new(&state);
            for block in 0..400 {
                rig.block_at(if block % 4 < 2 { 0.1 } else { 0.0 });
            }
            let correction = rig.plugin.auto_gain_correction;
            assert!(
                (correction - 1.0).abs() < 0.005,
                "linear phase {linear_phase}: correction {correction}"
            );
        }
    }

    /// The loudest sample and the largest step between neighbours over `blocks` blocks.
    fn peak_and_step(rig: &mut Rig, blocks: usize, last: &mut f32) -> (f32, f32) {
        let (mut loudest, mut step) = (0.0_f32, 0.0_f32);
        for _ in 0..blocks {
            for y in rig.block().1 {
                loudest = loudest.max(y.abs());
                step = step.max((y - *last).abs());
                *last = y;
            }
        }
        (loudest, step)
    }

    /// Switch between settings that sound different. On the way from one to the other the
    /// output may be neither louder than both ends nor jump further than a tone at those levels
    /// does by itself.
    fn assert_switches_are_smooth(extra: &[(&str, f32)], switches: &[(&str, f32, f32)]) {
        let mut rig = Rig::new(r#""sheen_bypass": {"bool": true}"#);
        let transparent = [
            ("comp_model", 3.0),
            ("comp_bypass", 0.0),
            ("comp_fet_input", 0.0),
            ("comp_fet_output", 0.0),
            ("pultec_bypass", 0.0),
            ("pultec_tube_drive", 0.0),
            ("transformer_bypass", 0.0),
            ("transformer_input_drive", 0.0),
            ("transformer_input_saturation", 0.0),
            ("transformer_output_drive", 0.0),
            ("transformer_output_saturation", 0.0),
            ("transformer_low_response", 0.0),
            ("transformer_high_response", 0.0),
            ("transformer_compression", 0.0),
        ];
        for &(id, value) in transparent.iter().chain(extra) {
            rig.set(id, value);
        }
        let mut last = 0.0;
        peak_and_step(&mut rig, 400, &mut last);
        let mut before = peak_and_step(&mut rig, 8, &mut last);
        // Three rounds, so that the switches land at different points of the tone's cycle.
        for round in 0..3 {
            for &(id, there, back) in switches {
                for value in [there, back] {
                    rig.set(id, value);
                    let during = peak_and_step(&mut rig, 120, &mut last);
                    let after = peak_and_step(&mut rig, 8, &mut last);
                    let loudest = before.0.max(after.0);
                    let step = before.1.max(after.1);
                    let what = format!("{extra:?}: round {round}, {id} = {value}");
                    assert!(
                        during.0 <= loudest * 1.05 + 1e-3,
                        "{what}: peak {} above {loudest}",
                        during.0
                    );
                    assert!(
                        during.1 <= step * 1.15 + 1e-3,
                        "{what}: step {} against {step}",
                        during.1
                    );
                    before = after;
                }
            }
        }
    }

    /// +20 dB into the FET and -20 dB out of it: about 15 dB of gain reduction.
    const FET_SQUASH: [(&str, f32); 2] = [("comp_fet_input", 20.0), ("comp_fet_output", -20.0)];

    #[cfg(feature = "buttercomp2")]
    #[test]
    fn test_bypassing_a_compressing_fet_is_smooth() {
        assert_switches_are_smooth(
            &FET_SQUASH,
            &[("comp_bypass", 1.0, 0.0), ("global_bypass", 1.0, 0.0)],
        );
    }

    #[cfg(feature = "buttercomp2")]
    #[test]
    fn test_changing_to_and_from_the_fet_while_compressing_is_smooth() {
        let mut settings = FET_SQUASH.to_vec();
        settings.extend([
            ("comp_vca_thresh", -45.0),
            ("comp_vca_ratio", 10.0),
            ("comp_vca_atk", 1.0),
        ]);
        assert_switches_are_smooth(&settings, &[("comp_model", 2.0, 3.0)]);
    }

    #[cfg(all(feature = "pultec", feature = "buttercomp2", feature = "transformer"))]
    #[test]
    fn test_bypassing_with_uneven_trims_is_smooth() {
        for (module, bypass) in [
            ("comp", "comp_bypass"),
            ("pultec", "pultec_bypass"),
            ("transformer", "transformer_bypass"),
        ] {
            let (link, trim_out) = (format!("{module}_trim_link"), format!("{module}_trim_out"));
            assert_switches_are_smooth(
                &[(&link, 0.0), (&trim_out, 12.0)],
                &[(bypass, 1.0, 0.0), ("global_bypass", 1.0, 0.0)],
            );
        }
    }

    #[cfg(feature = "pultec")]
    #[test]
    fn test_bypassing_linear_phase_pultec_with_uneven_trims_is_smooth() {
        assert_switches_are_smooth(
            &[
                ("pultec_linear_phase", 1.0),
                ("pultec_trim_link", 0.0),
                ("pultec_trim_in", 12.0),
            ],
            &[("pultec_bypass", 1.0, 0.0), ("global_bypass", 1.0, 0.0)],
        );
    }

    #[cfg(feature = "sheen")]
    #[test]
    fn test_bypassing_sheen_with_an_uneven_trim_is_smooth() {
        assert_switches_are_smooth(
            &[
                ("sheen_bypass", 0.0),
                ("sheen_body_bypass", 1.0),
                ("sheen_presence_bypass", 1.0),
                ("sheen_air_bypass", 1.0),
                ("sheen_warmth_bypass", 1.0),
                ("sheen_width_bypass", 1.0),
                ("sheen_trim_link", 0.0),
                ("sheen_trim_out", 12.0),
            ],
            &[("sheen_bypass", 1.0, 0.0), ("global_bypass", 1.0, 0.0)],
        );
    }

    /// A trim set on a bypassed module must be there in full when the module returns, and a
    /// switch reversed halfway through its fade must not jump.
    #[cfg(feature = "pultec")]
    #[test]
    fn test_reversing_a_switch_mid_fade_is_smooth() {
        let mut rig = Rig::new(
            r#""sheen_bypass": {"bool": true}, "pultec_bypass": {"bool": false},
                "pultec_trim_link": {"bool": false}, "pultec_trim_out": {"f32": 12.0}"#,
        );
        let mut last = 0.0;
        peak_and_step(&mut rig, 200, &mut last);
        let settled = peak_and_step(&mut rig, 8, &mut last);
        for toggle in 0..40 {
            // One block of 256 samples is only just longer than the fade.
            rig.set("pultec_bypass", f32::from(u8::from(toggle % 2 == 0)));
            let during = peak_and_step(&mut rig, 1, &mut last);
            assert!(
                during.1 <= settled.1 * 1.15 + 1e-3,
                "toggle {toggle}: step {} against {}",
                during.1,
                settled.1
            );
        }
    }
}
