//! `AnalyserNode` frequency data as Chromium's `RealtimeAnalyser` computes it for
//! `getByteFrequencyData`: Blackman window over the last fftSize mono samples, |X|/fftSize,
//! smoothing `τ·prev + (1−τ)·|X|`, dB mapped from [minDecibels, maxDecibels] = [−100, −30] to 0..1
//! (we return the value before the byte quantisation).

use realfft::num_complex::Complex32;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub const FFT_SIZE: usize = 128;
pub const BINS: usize = FFT_SIZE / 2;
pub const SMOOTHING: f32 = 0.8;
pub const MIN_DB: f32 = -100.0;
pub const MAX_DB: f32 = -30.0;

pub struct Analyser {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    smoothed: Vec<f32>,
    input: Vec<f32>,
    spec: Vec<Complex32>,
}

impl Default for Analyser {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyser {
    pub fn new() -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        let alpha = 0.16f64;
        let a0 = 0.5 * (1.0 - alpha);
        let a1 = 0.5;
        let a2 = 0.5 * alpha;
        let window = (0..FFT_SIZE)
            .map(|i| {
                let x = i as f64 / FFT_SIZE as f64;
                (a0 - a1 * (2.0 * std::f64::consts::PI * x).cos() + a2 * (4.0 * std::f64::consts::PI * x).cos()) as f32
            })
            .collect();
        Analyser {
            spec: fft.make_output_vec(),
            fft,
            window,
            smoothed: vec![0.0; BINS],
            input: vec![0.0; FFT_SIZE],
        }
    }

    pub fn reset(&mut self) {
        self.smoothed.iter_mut().for_each(|v| *v = 0.0);
    }

    /// One analysis frame from the latest `FFT_SIZE` mono samples (oldest first). Returns 0..1 per bin.
    pub fn frame(&mut self, samples: &[f32]) -> Vec<f32> {
        for i in 0..FFT_SIZE {
            self.input[i] = samples.get(i).copied().unwrap_or(0.0) * self.window[i];
        }
        let _ = self.fft.process(&mut self.input, &mut self.spec);
        let scale = 1.0 / FFT_SIZE as f32;
        let k = SMOOTHING;
        let mut out = Vec::with_capacity(BINS);
        for i in 0..BINS {
            // Chromium drops the packed Nyquist value: imag[0] = 0
            let c = if i == 0 { Complex32::new(self.spec[0].re, 0.0) } else { self.spec[i] };
            let mag = c.norm() * scale;
            let s = k * self.smoothed[i] + (1.0 - k) * mag;
            self.smoothed[i] = if s.is_finite() { s } else { 0.0 };
            let db = 20.0 * self.smoothed[i].max(1e-20).log10();
            out.push(((db - MIN_DB) / (MAX_DB - MIN_DB)).clamp(0.0, 1.0));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_peaks_in_its_bin() {
        let sr = 48000.0f32;
        let bin = 10;
        let f = bin as f32 * sr / FFT_SIZE as f32;
        // −20 dBFS: a full-scale sine clips its neighbour bins to 1.0 as well (like Chromium),
        // and the tie would make the argmax land on the last of them.
        let x: Vec<f32> = (0..FFT_SIZE).map(|i| 0.1 * (2.0 * std::f32::consts::PI * f * i as f32 / sr).sin()).collect();
        let mut a = Analyser::new();
        let mut v = vec![];
        for _ in 0..40 {
            v = a.frame(&x);
        }
        let max = v.iter().cloned().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert_eq!(max.0, bin);
        assert!(max.1 > 0.9);
        assert!(v[40] < 0.5);
        let silent = Analyser::new().frame(&[0.0; FFT_SIZE]);
        assert!(silent.iter().all(|&b| b == 0.0));
    }
}
