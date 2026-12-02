//! `ConvolverNode` for the reverb: fx.js's 0.6 s stereo noise impulse (exp(−t/0.15 s) envelope),
//! Chromium's response normalisation (`normalize = true`), and a uniformly partitioned FFT convolution
//! (overlap-save, 512-frame blocks, so the wet signal lags the dry one by 512 frames; Chromium's
//! convolver has a zero-latency direct head instead). Stereo IR × stereo input = L·IR0, R·IR1.

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub const BLOCK: usize = 512;

/// Tiny xorshift so the impulse does not need a rand dependency.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed | 1)
    }
    pub fn seeded() -> Self {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15);
        Rng::new(t ^ 0x2545F4914F6CDD1D)
    }
    /// Uniform in [0, 1).
    pub fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// fx.js `reverbImpulse`: 0.6 s stereo white noise × exp(−i / (rate·0.15)).
pub fn reverb_impulse(rate: f32, rng: &mut Rng) -> [Vec<f32>; 2] {
    let len = (rate * 0.6).floor() as usize;
    let mut l = Vec::with_capacity(len);
    let mut r = Vec::with_capacity(len);
    for i in 0..len {
        let decay = (-(i as f32) / (rate * 0.15)).exp();
        l.push((rng.next_f32() * 2.0 - 1.0) * decay);
        r.push((rng.next_f32() * 2.0 - 1.0) * decay);
    }
    [l, r]
}

/// Chromium `CalculateNormalizationScale`.
pub fn normalization_scale(ir: &[Vec<f32>], rate: f32) -> f32 {
    const GAIN_CALIBRATION: f32 = 0.00125;
    const GAIN_CALIBRATION_SAMPLE_RATE: f32 = 44100.0;
    const MIN_POWER: f32 = 0.000125;
    let channels = ir.len();
    let len = ir.first().map_or(0, |c| c.len());
    let mut power = 0.0f64;
    for c in ir {
        power += c.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>();
    }
    let mut power = (power / (channels * len).max(1) as f64).sqrt() as f32;
    if !power.is_finite() || power < MIN_POWER {
        power = MIN_POWER;
    }
    let mut scale = 1.0 / power;
    scale *= GAIN_CALIBRATION;
    scale *= GAIN_CALIBRATION_SAMPLE_RATE / rate;
    if channels == 4 {
        scale *= 0.5;
    }
    scale
}

/// Pre-transformed impulse partitions, built off the audio thread.
pub struct Kernel {
    parts: [Vec<Vec<Complex32>>; 2],
}

impl Kernel {
    pub fn new(ir: &[Vec<f32>; 2], normalize_rate: Option<f32>) -> Self {
        let scale = normalize_rate.map_or(1.0, |r| normalization_scale(ir, r));
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(2 * BLOCK);
        let make = |ch: &Vec<f32>| -> Vec<Vec<Complex32>> {
            ch.chunks(BLOCK)
                .map(|chunk| {
                    let mut buf = vec![0.0f32; 2 * BLOCK];
                    for (d, s) in buf.iter_mut().zip(chunk) {
                        *d = *s * scale;
                    }
                    let mut spec = fft.make_output_vec();
                    fft.process(&mut buf, &mut spec).expect("fft");
                    spec
                })
                .collect()
        };
        Kernel { parts: [make(&ir[0]), make(&ir[1])] }
    }

    pub fn reverb(rate: f32) -> Self {
        let ir = reverb_impulse(rate, &mut Rng::seeded());
        Kernel::new(&ir, Some(rate))
    }
}

pub struct Convolver {
    kernel: Kernel,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    /// last 2·BLOCK input samples per channel (previous block + current block)
    inbuf: [Vec<f32>; 2],
    /// output of the previous block, read out while the next block fills
    outbuf: [Vec<f32>; 2],
    pos: usize,
    /// frequency-domain delay line: spectra of past input blocks, newest at `fdl_pos`
    fdl: [Vec<Vec<Complex32>>; 2],
    fdl_pos: usize,
    scratch_t: Vec<f32>,
    scratch_f: Vec<Complex32>,
    acc: Vec<Complex32>,
    fft_scratch: Vec<Complex32>,
}

impl Convolver {
    pub fn new(kernel: Kernel) -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(2 * BLOCK);
        let inv = planner.plan_fft_inverse(2 * BLOCK);
        let parts = kernel.parts[0].len().max(1);
        let bins = BLOCK + 1;
        let scratch_len = fwd.get_scratch_len().max(inv.get_scratch_len());
        Convolver {
            fdl: [vec![vec![Complex32::default(); bins]; parts], vec![vec![Complex32::default(); bins]; parts]],
            kernel,
            fwd,
            inv,
            inbuf: [vec![0.0; 2 * BLOCK], vec![0.0; 2 * BLOCK]],
            outbuf: [vec![0.0; BLOCK], vec![0.0; BLOCK]],
            pos: 0,
            fdl_pos: 0,
            scratch_t: vec![0.0; 2 * BLOCK],
            scratch_f: vec![Complex32::default(); bins],
            acc: vec![Complex32::default(); bins],
            fft_scratch: vec![Complex32::default(); scratch_len],
        }
    }

    /// Swap in a new impulse (fx.js regenerates it on a user pause) and clear the tail.
    pub fn set_kernel(&mut self, kernel: Kernel) {
        *self = Convolver::new(kernel);
    }

    fn run_block(&mut self) {
        let parts = self.fdl[0].len();
        self.fdl_pos = (self.fdl_pos + 1) % parts;
        let norm = 1.0 / (2 * BLOCK) as f32;
        for ch in 0..2 {
            self.scratch_t.copy_from_slice(&self.inbuf[ch]);
            let slot = &mut self.fdl[ch][self.fdl_pos];
            let _ = self.fwd.process_with_scratch(&mut self.scratch_t, slot, &mut self.fft_scratch);
            self.acc.iter_mut().for_each(|c| *c = Complex32::default());
            let kparts = &self.kernel.parts[ch];
            for (p, h) in kparts.iter().enumerate() {
                let x = &self.fdl[ch][(self.fdl_pos + parts - p) % parts];
                for ((a, xv), hv) in self.acc.iter_mut().zip(x).zip(h) {
                    *a += xv * hv;
                }
            }
            self.scratch_f.copy_from_slice(&self.acc);
            // realfft requires purely real DC/Nyquist bins for the inverse
            self.scratch_f[0].im = 0.0;
            self.scratch_f[BLOCK].im = 0.0;
            let _ = self.inv.process_with_scratch(&mut self.scratch_f, &mut self.scratch_t, &mut self.fft_scratch);
            for i in 0..BLOCK {
                self.outbuf[ch][i] = self.scratch_t[BLOCK + i] * norm;
            }
            // slide: current block becomes the "previous" half
            self.inbuf[ch].copy_within(BLOCK.., 0);
        }
    }

    /// Writes the wet signal into `wl`/`wr` (same length as the input).
    pub fn process(&mut self, l: &[f32], r: &[f32], wl: &mut [f32], wr: &mut [f32]) {
        for i in 0..l.len() {
            self.inbuf[0][BLOCK + self.pos] = l[i];
            self.inbuf[1][BLOCK + self.pos] = r[i];
            wl[i] = self.outbuf[0][self.pos];
            wr[i] = self.outbuf[1][self.pos];
            self.pos += 1;
            if self.pos == BLOCK {
                self.pos = 0;
                self.run_block();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_direct_convolution() {
        let mut rng = Rng::new(7);
        let ir_len = 1500;
        let ir: [Vec<f32>; 2] =
            [(0..ir_len).map(|_| rng.next_f32() - 0.5).collect(), (0..ir_len).map(|_| rng.next_f32() - 0.5).collect()];
        let n = 4000;
        let x: Vec<f32> = (0..n).map(|_| rng.next_f32() - 0.5).collect();
        let mut c = Convolver::new(Kernel::new(&ir, None));
        let mut wl = vec![0.0; n];
        let mut wr = vec![0.0; n];
        // feed in odd-sized pieces to exercise the block buffering
        let mut i = 0;
        for step in [7usize, 300, 1, 1000, 2692] {
            let e = (i + step).min(n);
            c.process(&x[i..e], &x[i..e], &mut wl[i..e], &mut wr[i..e]);
            i = e;
        }
        for t in (BLOCK..n).step_by(97) {
            let k = t - BLOCK; // latency of one block
            let direct: f32 = (0..ir_len.min(k + 1)).map(|j| ir[0][j] * x[k - j]).sum();
            assert!((wl[t] - direct).abs() < 1e-3, "t={t} {} vs {direct}", wl[t]);
        }
    }

    #[test]
    fn normalization_matches_chromium_formula() {
        let ir = [vec![0.5f32; 100], vec![0.5f32; 100]];
        // rms 0.5 → 1/0.5 · 0.00125 · 44100/48000
        let s = normalization_scale(&ir, 48000.0);
        assert!((s - 2.0 * 0.00125 * 44100.0 / 48000.0).abs() < 1e-7);
        let imp = reverb_impulse(48000.0, &mut Rng::new(1));
        assert_eq!(imp[0].len(), 28800);
    }
}
