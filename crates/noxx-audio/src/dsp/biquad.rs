//! Biquad filters with the coefficient formulas of Web Audio's `BiquadFilterNode` (Chromium's
//! `Biquad::SetLowShelfParams` / `SetHighShelfParams` / `SetPeakingParams`, i.e. the RBJ cookbook with
//! shelf slope S = 1 and the frequency normalised to Nyquist and clamped to 0..1).

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    LowShelf,
    HighShelf,
    Peaking,
}

/// Normalised coefficients (a0 = 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coefs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Default for Coefs {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Coefs {
    pub const IDENTITY: Coefs = Coefs { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    fn norm(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        let k = 1.0 / a0;
        Coefs { b0: b0 * k, b1: b1 * k, b2: b2 * k, a1: a1 * k, a2: a2 * k }
    }

    fn gain_only(g: f64) -> Self {
        Coefs { b0: g, ..Self::IDENTITY }
    }

    /// Coefficients exactly as Chromium computes them. `q` is only used by `Peaking`.
    pub fn new(kind: Kind, freq: f64, q: f64, gain_db: f64, sample_rate: f64) -> Self {
        let nyquist = sample_rate * 0.5;
        let f = (freq / nyquist).clamp(0.0, 1.0);
        let a = 10f64.powf(gain_db / 40.0);
        match kind {
            Kind::LowShelf => {
                if f == 1.0 {
                    return Self::gain_only(a * a);
                }
                if f <= 0.0 {
                    return Self::IDENTITY;
                }
                let w0 = PI * f;
                let s = 1.0;
                let alpha = 0.5 * w0.sin() * ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).sqrt();
                let k = w0.cos();
                let k2 = 2.0 * a.sqrt() * alpha;
                let ap1 = a + 1.0;
                let am1 = a - 1.0;
                Self::norm(
                    a * (ap1 - am1 * k + k2),
                    2.0 * a * (am1 - ap1 * k),
                    a * (ap1 - am1 * k - k2),
                    ap1 + am1 * k + k2,
                    -2.0 * (am1 + ap1 * k),
                    ap1 + am1 * k - k2,
                )
            }
            Kind::HighShelf => {
                if f == 1.0 {
                    return Self::IDENTITY;
                }
                if f <= 0.0 {
                    return Self::gain_only(a * a);
                }
                let w0 = PI * f;
                let s = 1.0;
                let alpha = 0.5 * w0.sin() * ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).sqrt();
                let k = w0.cos();
                let k2 = 2.0 * a.sqrt() * alpha;
                let ap1 = a + 1.0;
                let am1 = a - 1.0;
                Self::norm(
                    a * (ap1 + am1 * k + k2),
                    -2.0 * a * (am1 + ap1 * k),
                    a * (ap1 + am1 * k - k2),
                    ap1 - am1 * k + k2,
                    2.0 * (am1 - ap1 * k),
                    ap1 - am1 * k - k2,
                )
            }
            Kind::Peaking => {
                if f <= 0.0 || f >= 1.0 {
                    return Self::IDENTITY;
                }
                if q <= 0.0 {
                    return Self::gain_only(a * a);
                }
                let w0 = PI * f;
                let alpha = w0.sin() / (2.0 * q);
                let k = w0.cos();
                Self::norm(1.0 + alpha * a, -2.0 * k, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * k, 1.0 - alpha / a)
            }
        }
    }

    /// Magnitude response in dB at `freq`.
    pub fn response_db(&self, freq: f64, sample_rate: f64) -> f64 {
        let w = 2.0 * PI * freq / sample_rate;
        let (c1, s1) = (w.cos(), w.sin());
        let (c2, s2) = ((2.0 * w).cos(), (2.0 * w).sin());
        // H(e^jw) = (b0 + b1 z^-1 + b2 z^-2) / (1 + a1 z^-1 + a2 z^-2), z^-1 = e^-jw
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        let mag = ((nr * nr + ni * ni) / (dr * dr + di * di)).sqrt();
        20.0 * mag.log10()
    }
}

/// A stereo biquad (transposed direct form II, f64 state).
#[derive(Clone, Debug, Default)]
pub struct Biquad {
    pub c: Coefs,
    s: [[f64; 2]; 2],
}

impl Biquad {
    pub fn new(c: Coefs) -> Self {
        Biquad { c, s: [[0.0; 2]; 2] }
    }

    pub fn reset(&mut self) {
        self.s = [[0.0; 2]; 2];
    }

    #[inline]
    pub fn tick(&mut self, ch: usize, x: f32) -> f32 {
        let c = &self.c;
        let s = &mut self.s[ch];
        let x = x as f64;
        let y = c.b0 * x + s[0];
        s[0] = c.b1 * x - c.a1 * y + s[1];
        s[1] = c.b2 * x - c.a2 * y;
        y as f32
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if self.c == Coefs::IDENTITY {
            return;
        }
        for x in l.iter_mut() {
            *x = self.tick(0, *x);
        }
        for x in r.iter_mut() {
            *x = self.tick(1, *x);
        }
        // Flush denormals in the recursive state.
        for ch in &mut self.s {
            for v in ch.iter_mut() {
                if v.abs() < 1e-30 {
                    *v = 0.0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48000.0;

    #[test]
    fn peaking_hits_gain_at_centre() {
        for &(f, q, g) in &[(1000.0, 0.9, 6.0), (32.0, 1.1, -12.0), (16000.0, 1.1, 12.0), (2500.0, 1.2, 3.5)] {
            let c = Coefs::new(Kind::Peaking, f, q, g, SR);
            assert!((c.response_db(f, SR) - g).abs() < 1e-9, "peaking {f} Hz");
            // far away it is flat
            let far = if f > 1000.0 { 20.0 } else { 20000.0 };
            assert!(c.response_db(far, SR).abs() < 0.6, "peaking {f} Hz far {}", c.response_db(far, SR));
        }
    }

    #[test]
    fn shelves_follow_rbj() {
        let g = 9.0;
        let lo = Coefs::new(Kind::LowShelf, 200.0, 0.0, g, SR);
        assert!((lo.response_db(0.0, SR) - g).abs() < 1e-9);
        assert!(lo.response_db(SR / 2.0, SR).abs() < 1e-9);
        // S = 1 shelf: half the gain (in dB) at the corner frequency
        assert!((lo.response_db(200.0, SR) - g / 2.0).abs() < 1e-9);
        let hi = Coefs::new(Kind::HighShelf, 4000.0, 0.0, -g, SR);
        assert!((hi.response_db(SR / 2.0, SR) + g).abs() < 1e-9);
        assert!(hi.response_db(0.0, SR).abs() < 1e-9);
        assert!((hi.response_db(4000.0, SR) + g / 2.0).abs() < 1e-9);
    }

    #[test]
    fn known_coefficients() {
        // RBJ peaking, f0 = 1 kHz, fs = 48 kHz, Q = 0.9, +6 dB (reference values computed by hand from the
        // cookbook formulas: A = 1.4125375, w0 = 0.1308997, alpha = 0.0724090)
        let c = Coefs::new(Kind::Peaking, 1000.0, 0.9, 6.0, SR);
        let a = 10f64.powf(6.0 / 40.0);
        let w0 = 2.0 * PI * 1000.0 / SR;
        let alpha = w0.sin() / 1.8;
        let a0 = 1.0 + alpha / a;
        assert!((c.b0 - (1.0 + alpha * a) / a0).abs() < 1e-12);
        assert!((c.a1 - (-2.0 * w0.cos()) / a0).abs() < 1e-12);
        assert!((a - 1.4125375446227544).abs() < 1e-12);
        assert!((alpha - 0.07240905).abs() < 1e-6);
    }

    #[test]
    fn zero_gain_is_identity_and_filter_runs() {
        let c = Coefs::new(Kind::Peaking, 1000.0, 1.1, 0.0, SR);
        assert!((c.response_db(123.0, SR)).abs() < 1e-12);
        let mut b = Biquad::new(Coefs::new(Kind::LowShelf, 200.0, 0.0, 12.0, SR));
        let mut l = vec![1.0f32; 48000];
        let mut r = l.clone();
        b.process(&mut l, &mut r);
        // DC gain of a +12 dB low shelf converges to 10^(12/20)
        assert!((l[47999] - 10f32.powf(0.6)).abs() < 1e-3);
    }
}
