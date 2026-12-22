//! Levels for the mini player's visualizer: `BANDS` bands from bass to treble, evenly spaced by
//! ear (log scale). Each is shown against how loud it has been lately, so a loud, dense song
//! moves as much as a quiet one instead of holding every bar at the top.

use crate::render::VizRing;
use realfft::num_complex::Complex32;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub const BANDS: usize = 48;
/// Samples looked at per frame (43 ms at 48 kHz).
pub const WINDOW: usize = 2048;
/// Streams are often cut off at 16 kHz; bands above that would never move.
const LOW_HZ: f32 = 45.0;
const HIGH_HZ: f32 = 15_000.0;
/// Music gets quieter toward the treble by about this much.
const TILT_DB: f32 = 3.5;
/// How long a band's usual level is remembered (s).
const MEMORY: f32 = 2.5;
/// Where a band at its usual level sits.
const REST: f32 = 0.4;

pub struct BandMeter {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    spec: Vec<Complex32>,
    /// The sample shown now: runs on evenly while the device takes audio in big steps.
    at: f64,
    usual: [f32; BANDS],
    /// How far levels usually stray from `usual` (dB).
    stray: f32,
    /// Seconds of sound heard so far, up to `MEMORY`.
    heard: f32,
}

impl Default for BandMeter {
    fn default() -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
        BandMeter {
            window: (0..WINDOW).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos()).collect(),
            input: vec![0.0; WINDOW],
            spec: fft.make_output_vec(),
            fft,
            at: 0.0,
            usual: [0.0; BANDS],
            stray: 5.0,
            heard: 0.0,
        }
    }
}

impl BandMeter {
    /// Moves on by `dt` seconds and copies the samples to look at. Short: the ring is shared
    /// with the audio callback.
    pub fn take(&mut self, ring: &VizRing, dt: f32) {
        let end = ring.written as f64;
        self.at += (dt.max(0.0) * ring.rate as f32) as f64;
        // Drifting behind: catch up gently.
        self.at += (end - self.at - WINDOW as f64).max(0.0) * 0.05;
        if self.at > end || end - self.at > (VizRing::LONG - WINDOW) as f64 {
            self.at = end;
        }
        ring.window_at(self.at as u64, &mut self.input);
    }

    /// The levels (0..1) of the samples taken last.
    pub fn levels(&mut self, rate: f32, dt: f32) -> [f32; BANDS] {
        for (s, w) in self.input.iter_mut().zip(&self.window) {
            *s = if s.is_finite() { *s * w } else { 0.0 };
        }
        let mut out = [0.0; BANDS];
        if self.fft.process(&mut self.input, &mut self.spec).is_err() {
            return out;
        }
        let bin_hz = rate / WINDOW as f32;
        let last = self.spec.len() - 1;
        let mag = |i: usize| self.spec[i.min(last)].norm() * 4.0 / WINDOW as f32;
        let hz = |i: f32| LOW_HZ * (HIGH_HZ / LOW_HZ).powf(i / BANDS as f32);
        let mut db = [0.0f32; BANDS];
        let mut loudest = -120.0f32;
        for (i, d) in db.iter_mut().enumerate() {
            let (a, b) = (hz(i as f32) / bin_hz, hz(i as f32 + 1.0) / bin_hz);
            // Bass bands are narrower than a bin: read between bins, so neighbours differ.
            let mid = (a + b) / 2.0;
            let mut m = mag(mid as usize) * (1.0 - mid.fract()) + mag(mid as usize + 1) * mid.fract();
            for k in a.ceil() as usize..b.ceil() as usize {
                m = m.max(mag(k));
            }
            let raw = 20.0 * m.max(1e-6).log10();
            loudest = loudest.max(raw);
            *d = raw + TILT_DB * (mid * bin_hz / 1000.0).log2();
        }
        // Near silence nothing is blown up to look like music.
        let gate = ((loudest + 72.0) / 14.0).clamp(0.0, 1.0);
        if gate <= 0.0 {
            return out;
        }
        let top = db.iter().copied().fold(f32::MIN, f32::max);
        for d in &mut db {
            *d = d.max(top - 60.0);
        }
        if self.heard <= 0.0 {
            self.usual = db;
        }
        self.heard = (self.heard + dt).min(MEMORY);
        let k = 1.0 - (-dt / self.heard.max(0.2)).exp();
        let stray = db.iter().zip(&self.usual).map(|(d, u)| (d - u).abs()).sum::<f32>() / BANDS as f32;
        self.stray += (stray - self.stray) * k;
        for (u, d) in self.usual.iter_mut().zip(&db) {
            *u += (d - *u) * k;
        }
        let all = self.usual.iter().sum::<f32>() / BANDS as f32;
        // The more even the song, the closer it is looked at.
        let range = (self.stray * 5.0).clamp(12.0, 34.0);
        for (i, o) in out.iter_mut().enumerate() {
            let rest = 0.7 * self.usual[i] + 0.3 * all;
            *o = (REST + (db[i] - rest) / range).clamp(0.0, 1.0) * gate;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// `secs` of a dense, clipped song: 200 bpm kick, noise and a moving lead.
    fn song(secs: f32, gain: f32) -> Vec<f32> {
        let mut seed = 1u32;
        (0..(secs * RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let beat = (t * 200.0 / 60.0).fract();
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
                let kick = (std::f32::consts::TAU * 55.0 * t).sin() * (-beat * 6.0).exp() * 2.5;
                let hat = noise * (-((beat + 0.5).fract()) * 9.0).exp() * 0.8;
                let lead = (std::f32::consts::TAU * (400.0 + 300.0 * (t * 2.0).floor() % 1200.0) * t).sin() * 0.5;
                (kick + hat + lead + noise * 0.05).clamp(-1.0, 1.0) * gain
            })
            .collect()
    }

    /// The levels at 60 fps while the device takes `chunk` samples at a time.
    fn run(x: &[f32], chunk: usize) -> Vec<[f32; BANDS]> {
        let mut ring = VizRing::default();
        ring.rate = RATE;
        let mut m = BandMeter::default();
        let (mut fed, mut out) = (0, Vec::new());
        let step = RATE as usize / 60;
        for f in 1..x.len() / step {
            while fed + chunk <= f * step {
                x[fed..fed + chunk].iter().for_each(|s| ring.push(*s));
                fed += chunk;
            }
            m.take(&ring, 1.0 / 60.0);
            out.push(m.levels(RATE as f32, 1.0 / 60.0));
        }
        out
    }

    fn spread(v: impl Iterator<Item = f32> + Clone) -> f32 {
        let n = v.clone().count() as f32;
        let mean = v.clone().sum::<f32>() / n;
        (v.map(|x| (x - mean).powi(2)).sum::<f32>() / n).sqrt()
    }

    #[test]
    fn a_loud_dense_song_moves_every_band() {
        let l = &run(&song(5.0, 1.0), 1920)[60..];
        let all: Vec<f32> = l.iter().flatten().copied().collect();
        let full = all.iter().filter(|v| **v > 0.97).count() as f32 / all.len() as f32;
        assert!(full < 0.15, "{full} of the bars are stuck at the top");
        for b in 0..BANDS {
            let s = spread(l.iter().map(|f| f[b]));
            assert!(s > 0.05, "band {b} hardly moves: {s}");
        }
    }

    #[test]
    fn a_quiet_song_looks_like_a_loud_one() {
        let (a, b) = (run(&song(4.0, 1.0), 480), run(&song(4.0, 0.05), 480));
        let (a, b) = (&a[90..], &b[90..]);
        let diff = a.iter().flatten().zip(b.iter().flatten()).map(|(x, y)| (x - y).abs()).sum::<f32>() / (a.len() * BANDS) as f32;
        assert!(diff < 0.03, "{diff}");
    }

    #[test]
    fn every_frame_is_new_between_device_steps() {
        // 40 ms device steps at 60 fps: two of three frames used to repeat.
        let l = &run(&song(3.0, 1.0), 1920)[60..];
        let same = l.windows(2).filter(|w| w[0] == w[1]).count();
        assert!(same * 20 < l.len(), "{same} of {} frames repeat", l.len());
    }

    #[test]
    fn silence_is_flat_and_bad_samples_are_harmless() {
        assert!(run(&vec![0.0; RATE as usize], 480).iter().flatten().all(|v| *v == 0.0));
        let mut x = song(1.0, 1.0);
        x[9000] = f32::NAN;
        assert!(run(&x, 480).iter().flatten().all(|v| (0.0..=1.0).contains(v)));
    }
}
