// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Cascaded halfband FIR oversampler — shared by the Punch clipper and by
//! the saturation-bearing modules (Transformer, Pultec tube stage, FET
//! all-buttons). Each 2× stage is a 23-tap Kaiser-windowed halfband FIR
//! (β=8.0). Cascaded log₂(factor) times for 2×/4×/8×/16×.
//! [`Oversampler::new_steep`] swaps the first stage for a 127-tap filter.
//!
//! The implementation is strictly audio-thread safe: filter state is
//! fixed-size arrays, and the only heap usage is a pair of
//! `Vec<f32>` scratch buffers pre-allocated at construction time.

pub const HB_NUM_TAPS: usize = 23;
pub const MAX_OS_STAGES: usize = 4; // 2^4 = 16× max

/// Oversampling factor of the saturation stages (Transformer, Pultec tube, FET all-buttons,
/// Sheen WARMTH) at host rates below [`ADAPTIVE_OS_MIN_RATE_HZ`]: the v2.0 4× floor (#14).
pub const SATURATION_OS_BASE_FACTOR: usize = 4;
/// Maximum run-time oversampling factor any saturation stage can use, i.e. the largest value
/// [`saturation_os_factor`] returns. Every saturation module sizes its stack scratch array from
/// this (`TRANSFORMER_OS_MAX`, `PULTEC_TUBE_OS_MAX`, `FET_ALL_BUTTONS_OS_MAX`, Sheen `OS_MAX`),
/// so the arrays always fit `os.factor()` samples. It is a capacity, not the factor in use.
pub const SATURATION_OS_MAX_FACTOR: usize = SATURATION_OS_BASE_FACTOR;

// The scratch capacity must cover every factor the policy can return, and the policy factor
// must be an oversampler-supported power of two with a 2x reduced step available.
const _: () = assert!(
    SATURATION_OS_MAX_FACTOR >= SATURATION_OS_BASE_FACTOR,
    "saturation scratch capacity must cover the base oversampling factor"
);
const _: () = assert!(
    SATURATION_OS_BASE_FACTOR.is_power_of_two()
        && SATURATION_OS_BASE_FACTOR >= 2
        && SATURATION_OS_BASE_FACTOR <= (1 << MAX_OS_STAGES),
    "saturation base factor must be a power of two in 2..=2^MAX_OS_STAGES"
);
/// Host sample rate from which the saturation stages run at 2× instead of 4×. Any value up to
/// 88 199.99 puts 88.2 kHz and above on the 2× side; 88 000 leaves a little margin for hosts
/// that report a slightly low rate.
pub const ADAPTIVE_OS_MIN_RATE_HZ: f32 = 88_000.0;

/// Oversampling factor for the saturation stages at `sample_rate`: 4× normally, 2× from 88.2 kHz
/// up. At 88.2 kHz and above the audio is already far past the audible band, and 2× aliases no
/// worse into 20 Hz-20 kHz than the shipped 4× does at 44.1/48 kHz (measured by
/// `alias_vs_factor` in `perf_baseline.rs`; see ADR-0017).
pub fn saturation_os_factor(sample_rate: f32) -> usize {
    if sample_rate >= ADAPTIVE_OS_MIN_RATE_HZ {
        SATURATION_OS_BASE_FACTOR / 2
    } else {
        SATURATION_OS_BASE_FACTOR
    }
}

/// Taps of the first (base ↔ 2×) stage of a [`Oversampler::new_steep`] cascade. That stage alone
/// sets the passband edge and the rejection of images folding back into the audio band; 127 taps
/// at β=9 keep 44.1 kHz flat to 20 kHz with images landing in 0–20 kHz attenuated ~90 dB, where
/// the 23-tap stage is −6 dB at 20 kHz and lets images through at −11 dB.
pub const STEEP_HB_NUM_TAPS: usize = 127;
const STEEP_HB_BETA: f32 = 9.0;

/// Modified Bessel function of the first kind, order 0.
/// Series expansion — called at init time only.
pub(crate) fn bessel_i0(x: f32) -> f32 {
    let mut sum = 1.0_f32;
    let mut term = 1.0_f32;
    let q = (x * x) * 0.25;
    for k in 1..60 {
        let k_f = k as f32;
        term *= q / (k_f * k_f);
        sum += term;
        if sum.abs() > 0.0 && term.abs() / sum.abs() < 1.0e-9 {
            break;
        }
    }
    sum
}

/// Design a Kaiser-windowed halfband FIR (HB_NUM_TAPS, odd).
/// β=8.0 → ~-40 dB stopband for 23 taps (a big upgrade from linear-interp
/// / boxcar which rejects barely anything). Coefficients are normalized to
/// unity DC gain.
pub fn design_halfband_kaiser(beta: f32) -> [f32; HB_NUM_TAPS] {
    design_halfband_kaiser_taps(beta)
}

/// [`design_halfband_kaiser`] for any odd tap count `N`.
pub fn design_halfband_kaiser_taps<const N: usize>(beta: f32) -> [f32; N] {
    let mut coeffs = [0.0_f32; N];
    let m = (N - 1) as f32;
    let center = (N - 1) / 2;
    let denom = bessel_i0(beta);
    let pi = core::f32::consts::PI;

    // Index doubles as the tap number in the Kaiser/sinc maths; kept as-is so filter taps stay bit-identical.
    #[allow(clippy::needless_range_loop)]
    for n in 0..N {
        let offset = n as i32 - center as i32;

        let ideal = if offset == 0 {
            0.5
        } else if offset.unsigned_abs() % 2 == 0 {
            0.0
        } else {
            let arg = offset as f32 * pi * 0.5;
            arg.sin() / (offset as f32 * pi)
        };

        let normalized = (2.0 * n as f32 - m) / m;
        let w_arg = 1.0 - normalized * normalized;
        let window = if w_arg >= 0.0 {
            bessel_i0(beta * w_arg.sqrt()) / denom
        } else {
            0.0
        };

        coeffs[n] = ideal * window;
    }

    let sum: f32 = coeffs.iter().sum();
    if sum.abs() > f32::MIN_POSITIVE {
        for c in &mut coeffs {
            *c /= sum;
        }
    }
    coeffs
}

/// `M` = nonzero FIR-phase taps, `H` = `M / 2` = unique (symmetry-folded) taps.
/// A halfband of `N = 4H - 1` taps has `M = 2H` taps on the even polyphase phase.
const STD_H: usize = (HB_NUM_TAPS + 1) / 4;
const STEEP_H: usize = (STEEP_HB_NUM_TAPS + 1) / 4;
type StdStage = HalfbandFir<{ 2 * STD_H }, STD_H, { 4 * STD_H }>;
type SteepStage = HalfbandFir<{ 2 * STEEP_H }, STEEP_H, { 4 * STEEP_H }>;

/// Compact polyphase form of a dense halfband FIR of `N = 4H - 1` taps (centre index odd).
///
/// A halfband has zeros at every second tap except the centre, so splitting `h` into its even
/// (`h[2j]`) and odd (`h[2j + 1]`) polyphase phases leaves a symmetric `2H`-tap FIR on the even
/// phase (stored folded: only the first `H` taps) and a single nonzero tap — the centre — on
/// the odd phase, which is a pure delay. See
/// `research_oversampler-simd-validation_2026-11-28.md` §1.
#[derive(Clone, Copy)]
pub struct HbKernel<const H: usize> {
    /// `h[2j]` for `j < H`; the other half mirrors it (linear phase).
    half: [f32; H],
    /// Centre tap `h[(N - 1) / 2]` (≈ 0.5), the only nonzero odd-phase tap.
    centre: f32,
}

impl<const H: usize> HbKernel<H> {
    const fn zeroed() -> Self {
        Self {
            half: [0.0; H],
            centre: 0.0,
        }
    }

    /// Build from the dense coefficients produced by [`design_halfband_kaiser_taps`].
    fn from_dense<const N: usize>(dense: &[f32; N]) -> Self {
        const { assert!(N == 4 * H - 1) };
        let mut half = [0.0_f32; H];
        for (j, c) in half.iter_mut().enumerate() {
            *c = dense[2 * j];
        }
        Self {
            half,
            centre: dense[(N - 1) / 2],
        }
    }
}

/// Symmetry-folded dot product of the newest-first window `w` (length `2H`) with the
/// symmetric FIR whose first half is `half`: `Σ half[j] · (w[j] + w[2H-1-j])`.
///
/// Eight independent accumulators break the single FP-add dependency chain (the root cause of
/// the old kernel's cost) and let LLVM emit SIMD code on the baseline x86-64 target. Float
/// results differ from a sequential sum at the 1e-7 level.
#[inline]
fn fold_dot<const H: usize>(w: &[f32], half: &[f32; H]) -> f32 {
    // Wider lanes only pay off once there are enough taps to fill them.
    if H >= 16 {
        fold_dot_lanes::<H, 8>(w, half)
    } else {
        fold_dot_lanes::<H, 4>(w, half)
    }
}

#[inline(always)]
fn fold_dot_lanes<const H: usize, const LANES: usize>(w: &[f32], half: &[f32; H]) -> f32 {
    let (a, b) = w.split_at(H);
    let mut pre = [0.0_f32; H];
    for ((p, &x), &y) in pre.iter_mut().zip(a).zip(b.iter().rev()) {
        *p = x + y;
    }

    let mut acc = [0.0_f32; LANES];
    let (h_chunks, h_tail) = half.as_chunks::<LANES>();
    let (p_chunks, p_tail) = pre.as_chunks::<LANES>();
    for (hc, pc) in h_chunks.iter().zip(p_chunks) {
        // Indexed on purpose: this form vectorizes ~30% better than an iterator zip here.
        #[allow(clippy::needless_range_loop)]
        for l in 0..LANES {
            acc[l] += hc[l] * pc[l];
        }
    }
    for (l, (&h, &p)) in h_tail.iter().zip(p_tail).enumerate() {
        acc[l] += h * p;
    }
    // Pairwise tree reduction.
    let mut n = LANES;
    while n > 1 {
        n /= 2;
        for i in 0..n {
            acc[i] += acc[i + n];
        }
    }
    acc[0]
}

/// Single polyphase halfband stage. Runs at the *lower* of the two rates it bridges and
/// evaluates only the nonzero taps (≈ 1/8 of the dense convolve work for upsampling).
///
/// History is a double-write buffer: every sample is stored at `pos` and `pos + M`, so the
/// newest `M` samples are always the contiguous slice `hist[pos..pos + M]` (newest first)
/// with no per-tap wrap test.
#[derive(Clone)]
pub struct HalfbandFir<const M: usize, const H: usize, const BUF: usize> {
    hist: [f32; BUF],
    pos: usize,
    /// Downsample only: the odd-phase input delayed by `H` samples (the centre-tap path).
    delay_b: [f32; H],
    pos_b: usize,
}

impl<const M: usize, const H: usize, const BUF: usize> HalfbandFir<M, H, BUF> {
    pub fn new() -> Self {
        const { assert!(M == 2 * H && BUF == 2 * M) };
        Self {
            hist: [0.0; BUF],
            pos: 0,
            delay_b: [0.0; H],
            pos_b: 0,
        }
    }

    pub fn reset(&mut self) {
        self.hist = [0.0; BUF];
        self.pos = 0;
        self.delay_b = [0.0; H];
        self.pos_b = 0;
    }

    #[inline]
    fn push(&mut self, x: f32) {
        self.pos = if self.pos == 0 { M - 1 } else { self.pos - 1 };
        self.hist[self.pos] = x;
        self.hist[self.pos + M] = x;
    }

    /// 2× upsample of one input sample → two output samples (even phase, odd phase).
    /// Equivalent to zero-stuff + dense FIR + ×2 gain, but only the nonzero taps are touched.
    #[inline]
    pub fn upsample_2x(&mut self, x: f32, k: &HbKernel<H>) -> (f32, f32) {
        self.push(x);
        let w = &self.hist[self.pos..self.pos + M];
        let y0 = fold_dot(w, &k.half) * 2.0;
        // Odd phase: only the centre tap is nonzero → the input delayed by H - 1 samples.
        let y1 = (k.centre * w[H - 1]) * 2.0;
        (y0, y1)
    }

    /// 2× downsample of two input samples (`y0` older, `y1` newer) → one output sample.
    #[inline]
    pub fn downsample_2x(&mut self, y0: f32, y1: f32, k: &HbKernel<H>) -> f32 {
        self.push(y0);
        let w = &self.hist[self.pos..self.pos + M];
        let even = fold_dot(w, &k.half);
        // `delay_b[pos_b]` holds the odd-phase input from H calls ago (the centre-tap path).
        let out = even + k.centre * self.delay_b[self.pos_b];
        self.delay_b[self.pos_b] = y1;
        self.pos_b = if self.pos_b + 1 == H {
            0
        } else {
            self.pos_b + 1
        };
        out
    }
}

impl<const M: usize, const H: usize, const BUF: usize> Default for HalfbandFir<M, H, BUF> {
    fn default() -> Self {
        Self::new()
    }
}

/// Cascaded halfband FIR oversampler.
/// `up_stages[0]` operates at the base rate (1× → 2×), `up_stages[n-1]` at the
/// highest rate (factor/2 → factor). `down_stages` mirror this.
pub struct Oversampler {
    factor: usize,
    /// Upper bound on `factor` for this instance's lifetime; `upsample_buffer`
    /// is sized to this instead of the global `MAX_OS_STAGES` ceiling.
    max_factor: usize,
    num_stages: usize,
    hb_kernel: HbKernel<STD_H>,
    up_stages: [StdStage; MAX_OS_STAGES],
    down_stages: [StdStage; MAX_OS_STAGES],
    /// When set, `steep_up`/`steep_down` replace `up_stages[0]`/`down_stages[0]`.
    steep_first_stage: bool,
    /// All zeros unless `steep_first_stage`.
    steep_kernel: HbKernel<STEEP_H>,
    steep_up: SteepStage,
    steep_down: SteepStage,
    upsample_buffer: Vec<f32>,
    /// Empty (no allocation) for an `Oversampler` built via
    /// `new_upsample_only` — such an instance must never call `downsample`.
    downsample_buffer: Vec<f32>,
    /// Set by [`Oversampler::new_saturation`]: pad the round trip to whole base-rate samples.
    whole_sample_latency: bool,
    /// Oversampled samples of delay added ahead of the downsampler; 0 unless padding.
    pad: usize,
    /// The last `pad` samples of the previous frame.
    pad_state: [f32; 1 << MAX_OS_STAGES],
}

impl Oversampler {
    fn new_inner(max_factor: usize, max_block_size: usize, needs_downsample: bool) -> Self {
        let max_factor = max_factor.clamp(1, 1 << MAX_OS_STAGES);
        Self {
            factor: 1,
            max_factor,
            num_stages: 0,
            hb_kernel: HbKernel::from_dense(&design_halfband_kaiser(8.0)),
            steep_first_stage: false,
            steep_kernel: HbKernel::zeroed(),
            steep_up: HalfbandFir::new(),
            steep_down: HalfbandFir::new(),
            up_stages: [
                HalfbandFir::new(),
                HalfbandFir::new(),
                HalfbandFir::new(),
                HalfbandFir::new(),
            ],
            down_stages: [
                HalfbandFir::new(),
                HalfbandFir::new(),
                HalfbandFir::new(),
                HalfbandFir::new(),
            ],
            upsample_buffer: vec![0.0; max_block_size * max_factor],
            downsample_buffer: if needs_downsample {
                vec![0.0; max_block_size]
            } else {
                Vec::new()
            },
            whole_sample_latency: false,
            pad: 0,
            pad_state: [0.0; 1 << MAX_OS_STAGES],
        }
    }

    /// `max_factor` should be the largest factor this instance will ever be
    /// switched to via `set_factor`, not just its starting factor.
    pub fn new(max_factor: usize, max_block_size: usize) -> Self {
        Self::new_inner(max_factor, max_block_size, true)
    }

    /// Like [`Oversampler::new`], but with a [`STEEP_HB_NUM_TAPS`]-tap first stage: flat to
    /// 20 kHz and far stronger image rejection, for ~52 extra base-rate samples of latency.
    pub fn new_steep(max_factor: usize, max_block_size: usize) -> Self {
        let mut os = Self::new_inner(max_factor, max_block_size, true);
        os.steep_first_stage = true;
        os.steep_kernel = HbKernel::from_dense(&design_halfband_kaiser_taps::<STEEP_HB_NUM_TAPS>(
            STEEP_HB_BETA,
        ));
        os
    }

    /// Construct an `Oversampler` already set to `factor`. Equivalent to
    /// `Oversampler::new(factor, max_block_size)` followed by
    /// `set_factor(factor)`, but removes the two-step footgun: `new()` alone
    /// leaves `factor` at 1×/passthrough, so a call site that forgets the
    /// follow-up `set_factor` call silently gets no oversampling at all.
    pub fn new_at_factor(factor: usize, max_block_size: usize) -> Self {
        let mut os = Self::new(factor, max_block_size);
        os.set_factor(factor);
        os
    }

    /// For the inline saturation stages: like `new_at_factor` for one sample at a time, with
    /// the round trip padded to a whole number of base-rate samples (17 instead of 16.5 at 4x;
    /// 2x is 11 already), so the plugin can report it to the host exactly.
    pub fn new_saturation(factor: usize) -> Self {
        let mut os = Self::new_at_factor(factor, 1);
        os.whole_sample_latency = true;
        os.update_pad();
        os
    }

    /// Like `new_at_factor`, but for a caller that will only ever call
    /// `upsample()` (e.g. a metering tap) — skips the downsample buffer.
    /// Calling `downsample()` on the result panics (empty buffer).
    pub fn new_upsample_only(factor: usize, max_block_size: usize) -> Self {
        let mut os = Self::new_inner(factor, max_block_size, false);
        os.set_factor(factor);
        os
    }

    pub fn set_factor(&mut self, factor: usize) {
        let factor = factor.min(self.max_factor);
        let new_num_stages = match factor {
            1 => 0,
            2 => 1,
            4 => 2,
            8 => 3,
            16 => 4,
            _ => 0,
        };
        if new_num_stages != self.num_stages {
            self.reset_stages();
        }
        self.factor = factor;
        self.num_stages = new_num_stages;
        self.update_pad();
    }

    fn update_pad(&mut self) {
        self.pad = if self.whole_sample_latency && self.num_stages > 0 {
            let cascade = self.cascade_latency();
            ((cascade.ceil() - cascade) * (1 << self.num_stages) as f32).round() as usize
        } else {
            0
        };
    }

    fn reset_stages(&mut self) {
        for s in self.up_stages.iter_mut().chain(self.down_stages.iter_mut()) {
            s.reset();
        }
        self.steep_up.reset();
        self.steep_down.reset();
        self.pad_state = [0.0; 1 << MAX_OS_STAGES];
    }

    /// Group delay of an `upsample` → `downsample` round trip at the current factor, in
    /// base-rate samples, including any padding. Fractional at 4× and above without it (e.g.
    /// 16.5 for the standard 4× cascade).
    pub fn latency_samples(&self) -> f32 {
        self.cascade_latency() + self.pad as f32 / (1 << self.num_stages) as f32
    }

    /// The halfband cascade's own share of [`Self::latency_samples`].
    fn cascade_latency(&self) -> f32 {
        if self.num_stages == 0 {
            return 0.0;
        }
        let first_taps = if self.steep_first_stage {
            STEEP_HB_NUM_TAPS
        } else {
            HB_NUM_TAPS
        };
        // Each 2× stage delays by (taps − 1) / 2 samples at its upper rate on the way up and
        // again on the way down.
        (first_taps - 1) as f32 * 0.5
            + (1..self.num_stages)
                .map(|stage| (HB_NUM_TAPS - 1) as f32 / (1 << (stage + 1)) as f32)
                .sum::<f32>()
    }

    pub fn factor(&self) -> usize {
        self.factor
    }

    #[allow(dead_code)]
    pub fn num_stages(&self) -> usize {
        self.num_stages
    }

    /// Upsample a single input sample to `factor` output samples. Writes them
    /// into `upsample_buffer[idx*factor .. (idx+1)*factor]` and returns that
    /// slice.
    #[inline]
    pub fn upsample(&mut self, input: f32, idx: usize) -> &[f32] {
        let start = idx * self.factor;
        let end = start + self.factor;

        // Dispatch once per call to a version whose stage count (and therefore every loop trip
        // count and the final copy length) is a compile-time constant. The previous runtime-count
        // version spent ~5% of the full chain in `memcpy` calls and bounds checks.
        match self.num_stages {
            0 => self.upsample_buffer[start] = input,
            1 => self.upsample_cascade::<1, 2>(input, start),
            2 => self.upsample_cascade::<2, 4>(input, start),
            3 => self.upsample_cascade::<3, 8>(input, start),
            _ => self.upsample_cascade::<4, 16>(input, start),
        }
        &self.upsample_buffer[start..end]
    }

    /// `STAGES` 2× stages, `F = 1 << STAGES` output samples written at `upsample_buffer[start..]`.
    #[inline(never)]
    // Hot audio path: keep the exact `chunks_exact_mut(2)` iteration (no restructuring of the oversampler).
    #[allow(clippy::chunks_exact_to_as_chunks)]
    fn upsample_cascade<const STAGES: usize, const F: usize>(&mut self, input: f32, start: usize) {
        let mut buf_a = [0.0_f32; F];
        let mut buf_b = [0.0_f32; F];
        buf_a[0] = input;

        for stage_idx in 0..STAGES {
            let steep = stage_idx == 0 && self.steep_first_stage;
            let (src, dst) = if stage_idx % 2 == 0 {
                (&buf_a, &mut buf_b)
            } else {
                (&buf_b, &mut buf_a)
            };
            let count = 1_usize << stage_idx;
            for (s, d) in src[..count]
                .iter()
                .zip(dst[..2 * count].chunks_exact_mut(2))
            {
                let (y0, y1) = if steep {
                    self.steep_up.upsample_2x(*s, &self.steep_kernel)
                } else {
                    self.up_stages[stage_idx].upsample_2x(*s, &self.hb_kernel)
                };
                d[0] = y0;
                d[1] = y1;
            }
        }

        let out = if STAGES % 2 == 0 { &buf_a } else { &buf_b };
        self.upsample_buffer[start..start + F].copy_from_slice(out);
    }

    /// Downsample `factor` input samples to a single output sample.
    #[inline]
    pub fn downsample(&mut self, processed: &[f32], idx: usize) -> f32 {
        let mut padded = [0.0_f32; 1 << MAX_OS_STAGES];
        let processed = if self.pad == 0 {
            processed
        } else {
            self.delay_frame(processed, &mut padded);
            &padded[..self.factor]
        };
        let result = match self.num_stages {
            0 => processed[0],
            1 => self.downsample_cascade::<1, 2>(processed),
            2 => self.downsample_cascade::<2, 4>(processed),
            3 => self.downsample_cascade::<3, 8>(processed),
            _ => self.downsample_cascade::<4, 16>(processed),
        };
        self.downsample_buffer[idx] = result;
        result
    }

    /// Write `processed`, delayed by `pad` oversampled samples, to `out`. As in the cascade,
    /// samples missing from a short frame read as 0.
    #[inline]
    fn delay_frame(&mut self, processed: &[f32], out: &mut [f32; 1 << MAX_OS_STAGES]) {
        let (pad, factor) = (self.pad, self.factor);
        let mut frame = [0.0_f32; 1 << MAX_OS_STAGES];
        let given = processed.len().min(factor);
        frame[..given].copy_from_slice(&processed[..given]);
        out[..pad].copy_from_slice(&self.pad_state[..pad]);
        out[pad..factor].copy_from_slice(&frame[..factor - pad]);
        self.pad_state[..pad].copy_from_slice(&frame[factor - pad..factor]);
    }

    /// Mirror of [`Self::upsample_cascade`]; `processed` holds `F` samples (missing ones read as 0).
    #[inline(never)]
    // Hot audio path: keep the exact `chunks_exact(2)` iteration (no restructuring of the oversampler).
    #[allow(clippy::chunks_exact_to_as_chunks)]
    fn downsample_cascade<const STAGES: usize, const F: usize>(
        &mut self,
        processed: &[f32],
    ) -> f32 {
        let mut buf_a = [0.0_f32; F];
        let mut buf_b = [0.0_f32; F];
        for (d, s) in buf_a.iter_mut().zip(processed) {
            *d = *s;
        }

        for stage_idx in 0..STAGES {
            let stage = STAGES - 1 - stage_idx;
            let steep = stage == 0 && self.steep_first_stage;
            let (src, dst) = if stage_idx % 2 == 0 {
                (&buf_a, &mut buf_b)
            } else {
                (&buf_b, &mut buf_a)
            };
            let count = F >> (stage_idx + 1);
            for (s, d) in src[..2 * count]
                .chunks_exact(2)
                .zip(dst[..count].iter_mut())
            {
                *d = if steep {
                    self.steep_down
                        .downsample_2x(s[0], s[1], &self.steep_kernel)
                } else {
                    self.down_stages[stage].downsample_2x(s[0], s[1], &self.hb_kernel)
                };
            }
        }

        if STAGES % 2 == 0 {
            buf_a[0]
        } else {
            buf_b[0]
        }
    }

    pub fn reset(&mut self) {
        self.reset_stages();
        self.downsample_buffer.fill(0.0);
    }

    /// Clear the filter history, then run `history` (oldest first, base-rate inputs) through the
    /// up/down cascade with an identity nonlinearity, discarding the output. Both cascades are
    /// FIRs, so once `history` covers `2 * latency_samples() + 1` inputs the state is exactly
    /// what continuous identity processing of the same signal would have left, which lets an idle
    /// stage re-engage with no stale or missing history. No allocation. Inline use only
    /// (`idx` 0), like the saturation stages.
    pub fn prime(&mut self, history: impl Iterator<Item = f32>) {
        self.reset_stages();
        let mut frame = [0.0_f32; 1 << MAX_OS_STAGES];
        let factor = self.factor.min(frame.len());
        for x in history {
            frame[..factor].copy_from_slice(self.upsample(x, 0));
            self.downsample(&frame[..factor], 0);
        }
    }
}

/// Delay of one inline saturation pass at `sample_rate`, in whole samples. Allocates, so call
/// it from `initialize`, not from the audio thread.
pub fn saturation_pass_latency(sample_rate: f32) -> u32 {
    Oversampler::new_saturation(saturation_os_factor(sample_rate)).latency_samples() as u32
}

/// The pre-polyphase implementation (dense circular-buffer convolution, single accumulator),
/// kept verbatim as the ground truth the polyphase kernel is tested against.
#[cfg(test)]
#[allow(clippy::needless_range_loop)] // verbatim legacy code, deliberately left untouched
mod reference {
    use super::*;

    #[derive(Clone, Copy)]
    pub struct DenseHalfbandFir<const N: usize> {
        delay: [f32; N],
        pos: usize,
    }

    impl<const N: usize> DenseHalfbandFir<N> {
        pub fn new() -> Self {
            Self {
                delay: [0.0; N],
                pos: 0,
            }
        }

        fn convolve(&self, coeffs: &[f32; N]) -> f32 {
            let mut sum = 0.0_f32;
            let mut read = self.pos;
            for k in 0..N {
                sum += coeffs[k] * self.delay[read];
                read = if read == 0 { N - 1 } else { read - 1 };
            }
            sum
        }

        fn advance(&mut self) {
            self.pos = if self.pos + 1 == N { 0 } else { self.pos + 1 };
        }

        pub fn upsample_2x(&mut self, x: f32, coeffs: &[f32; N]) -> (f32, f32) {
            self.delay[self.pos] = x;
            let y0 = self.convolve(coeffs);
            self.advance();

            self.delay[self.pos] = 0.0;
            let y1 = self.convolve(coeffs);
            self.advance();

            (y0 * 2.0, y1 * 2.0)
        }

        pub fn downsample_2x(&mut self, y0: f32, y1: f32, coeffs: &[f32; N]) -> f32 {
            self.delay[self.pos] = y0;
            let x = self.convolve(coeffs);
            self.advance();

            self.delay[self.pos] = y1;
            self.advance();

            x
        }
    }

    /// Dense upsampling cascade evaluated entirely in f64 (using the same f32-quantised
    /// coefficients), i.e. the rounding-free ground truth for those coefficients. Lets the tests
    /// tell "new kernel is wrong" apart from "both f32 kernels carry f32 rounding noise".
    pub struct TruthUpsampler {
        stages: Vec<(Vec<f64>, Vec<f64>)>, // (dense coefficients, zero-stuffed history newest-first)
    }

    impl TruthUpsampler {
        pub fn new(factor: usize, steep: bool) -> Self {
            let std: Vec<f64> = design_halfband_kaiser(8.0)
                .iter()
                .map(|&c| c as f64)
                .collect();
            let steep_c: Vec<f64> = design_halfband_kaiser_taps::<STEEP_HB_NUM_TAPS>(STEEP_HB_BETA)
                .iter()
                .map(|&c| c as f64)
                .collect();
            let stages = (0..factor.trailing_zeros() as usize)
                .map(|i| {
                    let c = if i == 0 && steep { &steep_c } else { &std };
                    (c.clone(), vec![0.0; c.len()])
                })
                .collect();
            Self { stages }
        }

        pub fn upsample(&mut self, input: f32) -> Vec<f64> {
            let mut cur = vec![input as f64];
            for (coeffs, hist) in &mut self.stages {
                let mut next = Vec::with_capacity(cur.len() * 2);
                for &s in &cur {
                    for v in [s, 0.0] {
                        hist.rotate_right(1);
                        hist[0] = v;
                        let y: f64 = coeffs.iter().zip(hist.iter()).map(|(c, h)| c * h).sum();
                        next.push(y * 2.0);
                    }
                }
                cur = next;
            }
            cur
        }
    }

    /// Cascade logic of the old `Oversampler`, using `Vec`s instead of ping-pong buffers.
    pub struct RefOversampler {
        num_stages: usize,
        steep: bool,
        coeffs: [f32; HB_NUM_TAPS],
        steep_coeffs: [f32; STEEP_HB_NUM_TAPS],
        up: [DenseHalfbandFir<HB_NUM_TAPS>; MAX_OS_STAGES],
        down: [DenseHalfbandFir<HB_NUM_TAPS>; MAX_OS_STAGES],
        steep_up: DenseHalfbandFir<STEEP_HB_NUM_TAPS>,
        steep_down: DenseHalfbandFir<STEEP_HB_NUM_TAPS>,
    }

    impl RefOversampler {
        pub fn new(factor: usize, steep: bool) -> Self {
            Self {
                num_stages: factor.trailing_zeros() as usize,
                steep,
                coeffs: design_halfband_kaiser(8.0),
                steep_coeffs: design_halfband_kaiser_taps(STEEP_HB_BETA),
                up: [DenseHalfbandFir::new(); MAX_OS_STAGES],
                down: [DenseHalfbandFir::new(); MAX_OS_STAGES],
                steep_up: DenseHalfbandFir::new(),
                steep_down: DenseHalfbandFir::new(),
            }
        }

        pub fn upsample(&mut self, input: f32) -> Vec<f32> {
            let mut cur = vec![input];
            for stage in 0..self.num_stages {
                let mut next = Vec::with_capacity(cur.len() * 2);
                for &s in &cur {
                    let (a, b) = if stage == 0 && self.steep {
                        self.steep_up.upsample_2x(s, &self.steep_coeffs)
                    } else {
                        self.up[stage].upsample_2x(s, &self.coeffs)
                    };
                    next.push(a);
                    next.push(b);
                }
                cur = next;
            }
            cur
        }

        pub fn downsample(&mut self, processed: &[f32]) -> f32 {
            let mut cur = processed.to_vec();
            for stage_idx in 0..self.num_stages {
                let stage = self.num_stages - 1 - stage_idx;
                let mut next = Vec::with_capacity(cur.len() / 2);
                for pair in cur.chunks(2) {
                    next.push(if stage == 0 && self.steep {
                        self.steep_down
                            .downsample_2x(pair[0], pair[1], &self.steep_coeffs)
                    } else {
                        self.down[stage].downsample_2x(pair[0], pair[1], &self.coeffs)
                    });
                }
                cur = next;
            }
            cur[0]
        }
    }
}

#[cfg(test)]
mod tests {
    /// ADR-0017: 4x below 88.2 kHz, 2x from there up; 88 199.99 (a host rounding) is still 2x.
    #[test]
    fn saturation_os_factor_policy() {
        for (sr, expected) in [
            (8_000.0, 4),
            (44_100.0, 4),
            (48_000.0, 4),
            (87_999.0, 4),
            (88_000.0, 2),
            (88_199.99, 2),
            (88_200.0, 2),
            (96_000.0, 2),
            (192_000.0, 2),
            (384_000.0, 2),
        ] {
            assert_eq!(saturation_os_factor(sr), expected, "sample rate {sr}");
        }
    }

    use super::*;

    #[test]
    fn test_new_upsample_only_matches_new_at_factor_output() {
        let mut os_full = Oversampler::new_at_factor(4, 64);
        let mut os_lean = Oversampler::new_upsample_only(4, 64);

        for i in 0..64 {
            let x = (i as f32 * 0.1).sin();
            let full = os_full.upsample(x, i).to_vec();
            let lean = os_lean.upsample(x, i).to_vec();
            assert_eq!(
                full, lean,
                "new_upsample_only output diverged from new_at_factor at sample {i}"
            );
        }
    }

    #[test]
    fn test_set_factor_clamps_to_max_factor() {
        let mut os = Oversampler::new_upsample_only(4, 16);
        os.set_factor(16);
        assert_eq!(os.factor(), 4, "set_factor should clamp to max_factor");

        for i in 0..16 {
            os.upsample(0.0, i); // must not panic (OOB if the clamp were missing)
        }
    }

    #[test]
    fn test_bessel_i0_at_zero_is_one() {
        // I0(0) = 1 by definition (the series' only surviving term).
        assert!((bessel_i0(0.0) - 1.0).abs() < 1.0e-6);
    }

    #[test]
    fn test_halfband_kaiser_has_unity_dc_gain() {
        let coeffs = design_halfband_kaiser(8.0);
        let sum: f32 = coeffs.iter().sum();
        assert!(
            (sum - 1.0).abs() < 1.0e-5,
            "halfband FIR must be normalized to unity DC gain, got {sum}"
        );
    }

    #[test]
    fn test_halfband_kaiser_is_linear_phase_symmetric() {
        // A Kaiser-windowed FIR is symmetric about its center tap (linear
        // phase) — required so the cascade doesn't introduce frequency-
        // dependent phase distortion into the oversampled signal.
        let coeffs = design_halfband_kaiser(8.0);
        for n in 0..HB_NUM_TAPS {
            assert!(
                (coeffs[n] - coeffs[HB_NUM_TAPS - 1 - n]).abs() < 1.0e-7,
                "tap {n} ({}) should mirror tap {} ({})",
                coeffs[n],
                HB_NUM_TAPS - 1 - n,
                coeffs[HB_NUM_TAPS - 1 - n]
            );
        }
    }

    #[test]
    fn test_halfband_fir_reset_clears_delay_line() {
        let kernel = HbKernel::<STD_H>::from_dense(&design_halfband_kaiser(8.0));
        let mut warmed = StdStage::new();
        for _ in 0..HB_NUM_TAPS {
            warmed.upsample_2x(1.0, &kernel);
            warmed.downsample_2x(1.0, -1.0, &kernel);
        }
        warmed.reset();

        let mut fresh = StdStage::new();
        for _ in 0..HB_NUM_TAPS {
            let a = warmed.upsample_2x(0.3, &kernel);
            let b = fresh.upsample_2x(0.3, &kernel);
            assert_eq!(
                a, b,
                "reset() should make state identical to a fresh instance"
            );
            let a = warmed.downsample_2x(0.3, -0.2, &kernel);
            let b = fresh.downsample_2x(0.3, -0.2, &kernel);
            assert_eq!(
                a, b,
                "reset() should make state identical to a fresh instance"
            );
        }
    }

    #[test]
    fn test_oversampler_factor_1_is_passthrough() {
        let mut os = Oversampler::new_at_factor(1, 8);
        assert_eq!(os.num_stages(), 0);

        let up = os.upsample(0.42, 0).to_vec();
        assert_eq!(
            up,
            vec![0.42],
            "factor=1 upsample must pass the sample through unchanged"
        );

        let down = os.downsample(&up, 0);
        assert_eq!(
            down, 0.42,
            "factor=1 downsample must pass the sample through unchanged"
        );
    }

    #[test]
    fn test_oversampler_dc_round_trip_converges_to_input() {
        // Feeding a constant DC value through upsample -> downsample with no
        // processing in between should reconstruct that DC value once the
        // FIR cascade's delay lines have filled (steady state) — the whole
        // point of a unity-DC-gain halfband cascade.
        for factor in [2usize, 4, 8, 16] {
            let mut os = Oversampler::new_at_factor(factor, 1);
            let dc = 0.5_f32;
            let mut last = 0.0_f32;
            for i in 0..(HB_NUM_TAPS * 4) {
                let up = os.upsample(dc, 0).to_vec();
                last = os.downsample(&up, 0);
                let _ = i;
            }
            assert!(
                (last - dc).abs() < 1.0e-3,
                "factor={factor}: steady-state DC round trip should converge to {dc}, got {last}"
            );
        }
    }

    #[test]
    fn test_oversampler_all_factors_produce_finite_output() {
        // Exercises both the even (factor 4, 16) and odd (factor 2, 8)
        // num_stages ping-pong buffer paths in upsample()/downsample().
        for factor in [1usize, 2, 4, 8, 16] {
            let mut os = Oversampler::new_at_factor(factor, 4);
            for i in 0..4 {
                let x = (i as f32 * 0.7).sin();
                let up = os.upsample(x, i).to_vec();
                assert_eq!(up.len(), factor);
                assert!(
                    up.iter().all(|s| s.is_finite()),
                    "factor={factor}: NaN/Inf in upsample output"
                );

                let down = os.downsample(&up, i);
                assert!(
                    down.is_finite(),
                    "factor={factor}: NaN/Inf in downsample output"
                );
            }
        }
    }

    #[test]
    fn test_oversampler_reset_clears_filter_state() {
        let mut os = Oversampler::new_at_factor(4, 1);
        for _ in 0..HB_NUM_TAPS {
            let up = os.upsample(1.0, 0).to_vec();
            os.downsample(&up, 0);
        }
        os.reset();

        let mut fresh = Oversampler::new_at_factor(4, 1);
        let up_reset = os.upsample(0.25, 0).to_vec();
        let up_fresh = fresh.upsample(0.25, 0).to_vec();
        assert_eq!(
            up_reset, up_fresh,
            "reset() should make state identical to a fresh instance"
        );
    }

    fn round_trip_impulse_response(os: &mut Oversampler, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| {
                let up = os.upsample(if n == 0 { 1.0 } else { 0.0 }, 0).to_vec();
                os.downsample(&up, 0)
            })
            .collect()
    }

    /// |H| in dB of an impulse response at `freq_hz`.
    fn response_db(ir: &[f32], freq_hz: f32, sample_rate: f32) -> f32 {
        let w = core::f32::consts::TAU * freq_hz / sample_rate;
        let (re, im) = ir
            .iter()
            .enumerate()
            .fold((0.0_f64, 0.0_f64), |(re, im), (n, &h)| {
                let phase = (w * n as f32) as f64;
                (re + h as f64 * phase.cos(), im - h as f64 * phase.sin())
            });
        (10.0 * (re * re + im * im).log10()) as f32
    }

    /// `prime` over `2 * latency + 1` inputs must leave exactly the state continuous identity
    /// processing would have, so a stage re-engaging from idle replays nothing stale or missing.
    #[test]
    fn test_prime_reproduces_continuous_history() {
        for factor in [2usize, 4] {
            let sig = |n: usize| ((n as f32 * 0.37).sin() + (n as f32 * 1.9).sin()) * 0.4;
            let mut run = Oversampler::new_at_factor(factor, 1);
            let mut primed = Oversampler::new_at_factor(factor, 1);
            let mut frame = [0.0_f32; 4];
            let mut step = |os: &mut Oversampler, x: f32| {
                frame[..factor].copy_from_slice(os.upsample(x, 0));
                os.downsample(&frame[..factor], 0)
            };
            let split = 300;
            for n in 0..split {
                step(&mut run, sig(n));
            }
            // Leave `primed` holding unrelated stale state, then prime from the true history.
            for n in 0..50 {
                step(&mut primed, 5.0 * sig(n + 7));
            }
            let len = (2.0 * run.latency_samples()).ceil() as usize + 2;
            primed.prime((split - len..split).map(sig));
            for n in split..split + 100 {
                let (a, b) = (step(&mut run, sig(n)), step(&mut primed, sig(n)));
                assert!((a - b).abs() < 1e-6, "{factor}x sample {n}: {a} vs {b}");
            }
        }
    }

    #[test]
    fn test_saturation_oversampler_delays_by_whole_samples() {
        for (factor, latency) in [(2_usize, 11.0_f32), (4, 17.0)] {
            let mut os = Oversampler::new_saturation(factor);
            assert_eq!(os.latency_samples(), latency, "{factor}x");
            let mut frame = vec![0.0_f32; factor];
            let (mut sum, mut moment) = (0.0_f64, 0.0_f64);
            for n in 0..128 {
                let x = if n == 0 { 1.0 } else { 0.0 };
                frame.copy_from_slice(os.upsample(x, 0));
                let y = f64::from(os.downsample(&frame, 0));
                sum += y;
                moment += n as f64 * y;
            }
            let centroid = (moment / sum) as f32;
            assert!(
                (centroid - latency).abs() < 0.01,
                "{factor}x: latency_samples() = {latency} but group delay is {centroid}"
            );
        }
    }

    /// The padding is state too: `prime` has to restore it, and `reset` clear it.
    #[test]
    fn test_padded_downsample_reads_missing_samples_as_zero() {
        let mut short = Oversampler::new_saturation(4);
        let mut full = Oversampler::new_saturation(4);
        for _ in 0..64 {
            assert_eq!(
                short.downsample(&[0.5], 0),
                full.downsample(&[0.5, 0.0, 0.0, 0.0], 0)
            );
        }
    }

    #[test]
    fn test_prime_restores_the_padding() {
        let signal = |n: usize| (n as f32 * 0.31).sin();
        let mut run = Oversampler::new_saturation(4);
        let mut primed = Oversampler::new_saturation(4);
        let round_trip = |os: &mut Oversampler, x: f32| {
            let mut frame = [0.0_f32; 4];
            frame.copy_from_slice(os.upsample(x, 0));
            os.downsample(&frame, 0)
        };
        for n in 0..200 {
            round_trip(&mut run, signal(n));
            round_trip(&mut primed, -1.0);
        }
        let len = 2 * run.latency_samples() as usize + 2;
        primed.prime((200 - len..200).map(signal));
        for n in 200..264 {
            assert_eq!(
                round_trip(&mut run, signal(n)),
                round_trip(&mut primed, signal(n)),
                "sample {n}"
            );
        }
    }

    #[test]
    fn test_latency_samples_matches_round_trip_group_delay() {
        for steep in [false, true] {
            for factor in [1usize, 2, 4, 8, 16] {
                let mut os = if steep {
                    Oversampler::new_steep(factor, 1)
                } else {
                    Oversampler::new(factor, 1)
                };
                os.set_factor(factor);
                // A linear-phase cascade's impulse response is symmetric about its group delay,
                // so its centroid is exactly that delay.
                let ir = round_trip_impulse_response(&mut os, 400);
                let centroid = ir
                    .iter()
                    .enumerate()
                    .map(|(n, &h)| n as f32 * h)
                    .sum::<f32>()
                    / ir.iter().sum::<f32>();
                assert!(
                    (centroid - os.latency_samples()).abs() < 0.01,
                    "steep={steep} {factor}x: latency_samples() = {} but group delay is {centroid}",
                    os.latency_samples()
                );
            }
        }
    }

    #[test]
    fn test_steep_first_stage_is_flat_to_20khz_at_44k() {
        let sr = 44_100.0;
        for factor in [2usize, 4, 16] {
            let mut os = Oversampler::new_steep(factor, 1);
            os.set_factor(factor);
            let ir = round_trip_impulse_response(&mut os, 400);
            for freq in [1000.0, 16_000.0, 19_000.0, 20_000.0] {
                let db = response_db(&ir, freq, sr);
                assert!(db.abs() < 0.1, "{factor}x at {freq} Hz: {db:.3} dB");
            }
        }
    }

    #[test]
    fn test_steep_first_stage_rejects_images_that_would_fold_into_the_audio_band() {
        // At 2× of 44.1 kHz, 26 kHz sits above base Nyquist and would fold to 18.1 kHz.
        let rate_2x = 88_200.0_f32;
        let tone = 26_000.0_f32;
        let settle = STEEP_HB_NUM_TAPS * 2;
        let mut os = Oversampler::new_steep(2, 1);
        os.set_factor(2);
        let mut sum_sq = 0.0_f32;
        let mut count = 0;
        for n in 0..4000 {
            let phase = |k: usize| (core::f32::consts::TAU * tone * k as f32 / rate_2x).sin();
            let y = os.downsample(&[phase(2 * n), phase(2 * n + 1)], 0);
            if n >= settle {
                sum_sq += y * y;
                count += 1;
            }
        }
        let rms_db = 10.0 * (sum_sq / count as f32).log10() + 3.01;
        assert!(rms_db < -70.0, "image leaked through at {rms_db:.1} dB");
    }

    #[test]
    #[should_panic]
    fn test_upsample_only_downsample_panics() {
        // Documented invariant: an Oversampler built via new_upsample_only
        // never allocates a downsample buffer, so calling downsample() on it
        // must panic rather than silently doing nothing.
        let mut os = Oversampler::new_upsample_only(4, 8);
        let up = os.upsample(0.1, 0).to_vec();
        os.downsample(&up, 0);
    }

    // ---- Equivalence of the polyphase kernel against the dense reference ----

    /// Deterministic noise in [-1, 1) (LCG; no `rand` dependency).
    fn noise(seed: &mut u32) -> f32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }

    /// Test signals at the base rate: noise, a log sweep to Nyquist, and sparse impulses.
    fn test_signals(len: usize) -> Vec<(&'static str, Vec<f32>)> {
        let mut seed = 0x1234_5678;
        let noise_sig: Vec<f32> = (0..len).map(|_| noise(&mut seed)).collect();
        let (f0, f1) = (20.0_f64, 0.499_f64);
        let sweep: Vec<f32> = {
            // Normalised frequency sweeps exponentially from ~20 Hz/48k to 0.499 cycles/sample.
            let (a, b) = (f0 / 48_000.0, f1);
            let k = (b / a).ln() / len as f64;
            (0..len)
                .map(|n| {
                    let phase = core::f64::consts::TAU * a * (((k * n as f64).exp() - 1.0) / k);
                    phase.sin() as f32
                })
                .collect()
        };
        let impulses: Vec<f32> = (0..len)
            .map(|n| match n % 97 {
                0 => 1.0,
                31 => -0.7,
                _ => 0.0,
            })
            .collect();
        vec![
            ("noise", noise_sig),
            ("sweep", sweep),
            ("impulses", impulses),
        ]
    }

    const EQUIV_TOLERANCE: f32 = 1.0e-6;

    #[test]
    fn test_polyphase_upsample_matches_dense_reference() {
        for steep in [false, true] {
            for factor in [2usize, 4, 8, 16] {
                for (name, sig) in test_signals(3000) {
                    let mut new = if steep {
                        Oversampler::new_steep(factor, 1)
                    } else {
                        Oversampler::new(factor, 1)
                    };
                    new.set_factor(factor);
                    let mut reference = reference::RefOversampler::new(factor, steep);
                    let mut truth = reference::TruthUpsampler::new(factor, steep);
                    let (mut worst, mut new_err, mut ref_err) = (0.0_f32, 0.0_f64, 0.0_f64);
                    for &x in &sig {
                        let a = new.upsample(x, 0).to_vec();
                        let b = reference.upsample(x);
                        let t = truth.upsample(x);
                        assert_eq!(a.len(), b.len());
                        for ((p, q), t) in a.iter().zip(&b).zip(&t) {
                            worst = worst.max((p - q).abs());
                            new_err = new_err.max((*p as f64 - t).abs());
                            ref_err = ref_err.max((*q as f64 - t).abs());
                        }
                    }
                    println!(
                        "upsample steep={steep} {factor}x {name}: |new-ref|={worst:e} \
                         |new-truth|={new_err:e} |ref-truth|={ref_err:e}"
                    );
                    // The requirement is accuracy: the new kernel must be at least as close to
                    // the f64 ground truth as the old one is allowed to be (1e-6), and the two
                    // f32 kernels may differ from each other by their combined rounding noise.
                    assert!(
                        new_err < EQUIV_TOLERANCE as f64,
                        "upsample steep={steep} {factor}x {name}: |new - truth| = {new_err:e}"
                    );
                    assert!(
                        worst < 2.0 * EQUIV_TOLERANCE,
                        "upsample steep={steep} {factor}x {name}: |new - ref| = {worst:e}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_polyphase_downsample_matches_dense_reference() {
        // Full-band noise injected directly at the oversampled rate exercises the whole
        // downsample path independent of the upsample path.
        for steep in [false, true] {
            for factor in [2usize, 4, 8, 16] {
                let mut new = if steep {
                    Oversampler::new_steep(factor, 1)
                } else {
                    Oversampler::new(factor, 1)
                };
                new.set_factor(factor);
                let mut reference = reference::RefOversampler::new(factor, steep);
                let mut seed = 0xCAFE_F00D;
                let mut worst = 0.0_f32;
                for _ in 0..3000 {
                    let block: Vec<f32> = (0..factor).map(|_| noise(&mut seed)).collect();
                    let a = new.downsample(&block, 0);
                    let b = reference.downsample(&block);
                    worst = worst.max((a - b).abs());
                }
                assert!(
                    worst < EQUIV_TOLERANCE,
                    "downsample steep={steep} {factor}x: max |new - ref| = {worst:e}"
                );
            }
        }
    }

    #[test]
    fn test_polyphase_round_trip_matches_dense_reference() {
        // The way every consumer uses it: upsample, process (here a soft clip), downsample.
        for steep in [false, true] {
            for factor in [2usize, 4, 8, 16] {
                for (name, sig) in test_signals(3000) {
                    let mut new = if steep {
                        Oversampler::new_steep(factor, 1)
                    } else {
                        Oversampler::new(factor, 1)
                    };
                    new.set_factor(factor);
                    let mut reference = reference::RefOversampler::new(factor, steep);
                    let mut worst = 0.0_f32;
                    for &x in &sig {
                        let mut a = new.upsample(x, 0).to_vec();
                        let mut b = reference.upsample(x);
                        a.iter_mut().for_each(|s| *s = (*s * 2.0).tanh());
                        b.iter_mut().for_each(|s| *s = (*s * 2.0).tanh());
                        worst = worst.max((new.downsample(&a, 0) - reference.downsample(&b)).abs());
                    }
                    assert!(
                        worst < EQUIV_TOLERANCE,
                        "round trip steep={steep} {factor}x {name}: max |new - ref| = {worst:e}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_hb_kernel_folding_assumes_symmetric_odd_phase_free_halfband() {
        // The compact kernel is only valid if the dense design really is symmetric and has
        // zeros at every second tap except the centre.
        fn check<const N: usize>(beta: f32) {
            let h = design_halfband_kaiser_taps::<N>(beta);
            let centre = (N - 1) / 2;
            for k in 0..N {
                assert!(
                    (h[k] - h[N - 1 - k]).abs() < 1.0e-7,
                    "N={N} tap {k} not symmetric"
                );
                if k != centre && (k as i32 - centre as i32) % 2 == 0 {
                    assert_eq!(h[k], 0.0, "N={N} tap {k} should be exactly zero");
                }
            }
        }
        check::<HB_NUM_TAPS>(8.0);
        check::<STEEP_HB_NUM_TAPS>(STEEP_HB_BETA);
    }
}
