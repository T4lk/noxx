//! `WaveShaperNode`: curve lookup with Chromium's linear interpolation, plus the two curves fx.js builds
//! and an optional 4x oversampler (Chromium uses two 2x half-band stages; ours is one polyphase
//! Kaiser-windowed sinc FIR, close but not bit-identical).

use std::f64::consts::PI;

/// fx.js `distortionCurve(amount)`: 256 points, k = amount * 2.5.
pub fn distortion_curve(amount: f32) -> Vec<f32> {
    let n = 256;
    let k = amount as f64 * 2.5;
    let deg = PI / 180.0;
    (0..n)
        .map(|i| {
            let x = (i as f64 * 2.0) / n as f64 - 1.0;
            (if k <= 0.0 { x } else { ((3.0 + k) * x * 20.0 * deg) / (PI + k * x.abs()) }) as f32
        })
        .collect()
}

/// fx.js `harmonicCurve(amount)`: x − (amount·0.02)·x³, 256 points.
pub fn harmonic_curve(amount: f32) -> Vec<f32> {
    let n = 256;
    let k = amount as f64 * 0.02;
    (0..n)
        .map(|i| {
            let x = (i as f64 * 2.0) / n as f64 - 1.0;
            (x - k * x.powi(3)) as f32
        })
        .collect()
}

/// Chromium `WaveShaperDSPKernel` curve lookup.
#[inline]
pub fn shape(curve: &[f32], x: f32) -> f32 {
    let n = curve.len();
    if n == 0 {
        return x;
    }
    let v = 0.5 * (n - 1) as f64 * (x as f64 + 1.0);
    if v < 0.0 {
        curve[0]
    } else if v >= (n - 1) as f64 {
        curve[n - 1]
    } else {
        let k = v.floor();
        let f = (v - k) as f32;
        let k = k as usize;
        (1.0 - f) * curve[k] + f * curve[k + 1]
    }
}

const OS: usize = 4;
const TAPS_PER_PHASE: usize = 16;
const TAPS: usize = OS * TAPS_PER_PHASE;

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let y = x * x / 4.0;
    for k in 1..50 {
        term *= y / (k * k) as f64;
        sum += term;
    }
    sum
}

fn lowpass_kernel() -> Vec<f64> {
    // cutoff just under the original Nyquist, expressed at the 4x rate
    let fc = 0.5 / OS as f64 * 0.9;
    let beta = 8.0;
    let m = (TAPS - 1) as f64;
    let mut h: Vec<f64> = (0..TAPS)
        .map(|i| {
            let t = i as f64 - m / 2.0;
            let sinc = if t == 0.0 { 2.0 * fc } else { (2.0 * PI * fc * t).sin() / (PI * t) };
            let w = bessel_i0(beta * (1.0 - (2.0 * i as f64 / m - 1.0).powi(2)).sqrt()) / bessel_i0(beta);
            sinc * w
        })
        .collect();
    let s: f64 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= s);
    h
}

/// A wave shaper with optional 4x oversampling, stereo.
pub struct Shaper {
    pub curve: Vec<f32>,
    oversample: bool,
    h: Vec<f32>,
    up_hist: [[f32; TAPS_PER_PHASE]; 2],
    up_pos: usize,
    down_hist: [[f32; TAPS]; 2],
    down_pos: usize,
}

impl Shaper {
    pub fn new(curve: Vec<f32>, oversample: bool) -> Self {
        Shaper {
            curve,
            oversample,
            h: lowpass_kernel().into_iter().map(|v| v as f32).collect(),
            up_hist: [[0.0; TAPS_PER_PHASE]; 2],
            up_pos: 0,
            down_hist: [[0.0; TAPS]; 2],
            down_pos: 0,
        }
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.oversample {
            for x in l.iter_mut().chain(r.iter_mut()) {
                *x = shape(&self.curve, *x);
            }
            return;
        }
        let n = l.len().min(r.len());
        for i in 0..n {
            let up_pos = self.up_pos;
            let down_start = self.down_pos;
            for (ch, buf) in [&mut *l, &mut *r].into_iter().enumerate() {
                let x = buf[i];
                self.up_hist[ch][up_pos] = x;
                let mut dpos = down_start;
                for p in 0..OS {
                    // polyphase upsample (gain OS to keep unity after zero-stuffing)
                    let mut acc = 0.0f32;
                    for k in 0..TAPS_PER_PHASE {
                        let idx = (up_pos + TAPS_PER_PHASE - k) % TAPS_PER_PHASE;
                        acc += self.h[k * OS + p] * self.up_hist[ch][idx];
                    }
                    let y = shape(&self.curve, acc * OS as f32);
                    self.down_hist[ch][dpos] = y;
                    dpos = (dpos + 1) % TAPS;
                }
                // decimate: one FIR output per OS upsampled samples
                let newest = (dpos + TAPS - 1) % TAPS;
                let mut acc = 0.0f32;
                for j in 0..TAPS {
                    acc += self.h[j] * self.down_hist[ch][(newest + TAPS - j) % TAPS];
                }
                buf[i] = acc;
            }
            self.up_pos = (self.up_pos + 1) % TAPS_PER_PHASE;
            self.down_pos = (self.down_pos + OS) % TAPS;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_match_fx_js() {
        let c = distortion_curve(75.0);
        assert_eq!(c.len(), 256);
        // i = 192 → x = 0.5, k = 187.5: (3+k)·0.5·20°/(π + k·0.5)
        let k = 187.5f64;
        let want = ((3.0 + k) * 0.5 * 20.0 * PI / 180.0) / (PI + k * 0.5);
        assert!((c[192] as f64 - want).abs() < 1e-6);
        let h = harmonic_curve(0.5);
        assert!((h[192] - (0.5 - 0.01 * 0.125)).abs() < 1e-7);
        assert_eq!(distortion_curve(0.0)[64], -0.5);
    }

    #[test]
    fn lookup_interpolates_and_clamps() {
        let c = vec![-1.0, 0.0, 1.0];
        assert_eq!(shape(&c, 0.0), 0.0);
        assert_eq!(shape(&c, 0.5), 0.5);
        assert_eq!(shape(&c, 2.0), 1.0);
        assert_eq!(shape(&c, -3.0), -1.0);
    }

    #[test]
    fn oversampled_identity_is_transparent() {
        // identity curve (exact through the interpolation) → the oversampler alone: a delayed, ~unity sine
        let mut s = Shaper::new(vec![-1.0, 1.0], true);
        let sr = 48000.0f32;
        let n = 4800;
        let src: Vec<f32> = (0..n).map(|i| 0.5 * (i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / sr).sin()).collect();
        let mut l = src.clone();
        let mut r = src.clone();
        s.process(&mut l, &mut r);
        let peak = l[2000..].iter().fold(0f32, |a, &b| a.max(b.abs()));
        assert!((peak - 0.5).abs() < 0.01, "peak {peak}");
    }
}
