//! A port of Chromium's `DynamicsCompressorKernel` (what `DynamicsCompressorNode` runs in WebView2):
//! exponential knee + ratio static curve, automatic make-up gain `(1/fullRangeGain)^0.6`, 6 ms
//! look-ahead (pre-delay), detector with a 2.5 ms saturation release, attack/adaptive-release envelope
//! with the default release zones (0.09, 0.16, 0.42, 0.98) and the sin() gain warp, updated every 32 frames.

const N_DIVISION_FRAMES: usize = 32;
const MAX_PRE_DELAY_FRAMES: usize = 1024;
const PRE_DELAY_MASK: usize = MAX_PRE_DELAY_FRAMES - 1;
const DEFAULT_PRE_DELAY: f32 = 0.006;
const RELEASE_ZONES: [f32; 4] = [0.09, 0.16, 0.42, 0.98];
const HALF_PI: f32 = std::f32::consts::FRAC_PI_2;

#[inline]
fn db_to_lin(db: f32) -> f32 {
    10f32.powf(0.05 * db)
}
#[inline]
fn lin_to_db(x: f32) -> f32 {
    20.0 * x.log10()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompParams {
    pub threshold: f32,
    pub knee: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
}

pub struct Compressor {
    sr: f32,
    params: CompParams,
    // static curve
    curve_key: Option<(f32, f32, f32)>,
    linear_threshold: f32,
    slope: f32,
    knee_threshold: f32,
    knee_threshold_db: f32,
    db_threshold: f32,
    db_knee: f32,
    y_knee_threshold_db: f32,
    k: f32,
    // dynamics
    detector_average: f32,
    compressor_gain: f32,
    max_attack_compression_diff_db: f32,
    pre_delay: [Vec<f32>; 2],
    read: usize,
    write: usize,
    div_pos: usize,
    envelope_rate: f32,
    scaled_desired_gain: f32,
}

#[allow(non_snake_case)]
impl Compressor {
    pub fn new(sample_rate: f32, params: CompParams) -> Self {
        let mut c = Compressor {
            sr: sample_rate,
            params,
            curve_key: None,
            linear_threshold: 0.0,
            slope: 1.0,
            knee_threshold: 0.0,
            knee_threshold_db: 0.0,
            db_threshold: 0.0,
            db_knee: 0.0,
            y_knee_threshold_db: 0.0,
            k: 1.0,
            detector_average: 0.0,
            compressor_gain: 1.0,
            max_attack_compression_diff_db: -1.0,
            pre_delay: [vec![0.0; MAX_PRE_DELAY_FRAMES], vec![0.0; MAX_PRE_DELAY_FRAMES]],
            read: 0,
            write: 0,
            div_pos: 0,
            envelope_rate: 1.0,
            scaled_desired_gain: 1.0,
        };
        c.reset();
        c
    }

    fn pre_delay_frames(&self) -> usize {
        ((DEFAULT_PRE_DELAY * self.sr) as usize).min(MAX_PRE_DELAY_FRAMES - 1)
    }

    /// Chromium starts the detector at 0, which ducks the first ~100 ms after the node is created; we
    /// start settled (detector at 1) so enabling an effect never dips the volume.
    pub fn reset(&mut self) {
        self.detector_average = 1.0;
        self.compressor_gain = 1.0;
        self.max_attack_compression_diff_db = -1.0;
        for b in &mut self.pre_delay {
            b.iter_mut().for_each(|v| *v = 0.0);
        }
        self.read = 0;
        self.write = self.pre_delay_frames();
        self.div_pos = 0;
    }

    pub fn set_params(&mut self, p: CompParams) {
        self.params = p;
    }

    fn knee_curve(&self, x: f32, k: f32) -> f32 {
        if x < self.linear_threshold {
            return x;
        }
        self.linear_threshold + (1.0 - (-k * (x - self.linear_threshold)).exp()) / k
    }

    fn saturate(&self, x: f32, k: f32) -> f32 {
        if x < self.knee_threshold {
            self.knee_curve(x, k)
        } else {
            let x_db = lin_to_db(x);
            let y_db = self.y_knee_threshold_db + self.slope * (x_db - self.knee_threshold_db);
            db_to_lin(y_db)
        }
    }

    fn slope_at(&self, x: f32, k: f32) -> f32 {
        if x < self.linear_threshold {
            return 1.0;
        }
        let x2 = x * 1.001;
        let x_db = lin_to_db(x);
        let x2_db = lin_to_db(x2);
        let y_db = lin_to_db(self.knee_curve(x, k));
        let y2_db = lin_to_db(self.knee_curve(x2, k));
        (y2_db - y_db) / (x2_db - x_db)
    }

    fn k_at_slope(&self, desired_slope: f32) -> f32 {
        let x_db = self.db_threshold + self.db_knee;
        let x = db_to_lin(x_db);
        let mut min_k = 0.1f32;
        let mut max_k = 10000.0f32;
        let mut k = 5.0f32;
        for _ in 0..15 {
            let slope = self.slope_at(x, k);
            if slope < desired_slope {
                max_k = k;
            } else {
                min_k = k;
            }
            k = (min_k * max_k).sqrt();
        }
        k
    }

    fn update_static_curve(&mut self) -> f32 {
        let p = self.params;
        let threshold = p.threshold.clamp(-100.0, 0.0);
        let knee = p.knee.clamp(0.0, 40.0);
        let ratio = p.ratio.clamp(1.0, 20.0);
        let key = (threshold, knee, ratio);
        if self.curve_key != Some(key) {
            self.curve_key = Some(key);
            self.db_threshold = threshold;
            self.linear_threshold = db_to_lin(threshold);
            self.db_knee = knee;
            self.slope = 1.0 / ratio;
            let k = self.k_at_slope(1.0 / ratio);
            self.knee_threshold_db = threshold + knee;
            self.knee_threshold = db_to_lin(self.knee_threshold_db);
            self.y_knee_threshold_db = lin_to_db(self.knee_curve(self.knee_threshold, k));
            self.k = k;
        }
        self.k
    }

    /// The make-up gain Chromium applies for the current curve.
    pub fn makeup_gain(&mut self) -> f32 {
        let k = self.update_static_curve();
        let full_range_gain = self.saturate(1.0, k);
        (1.0 / full_range_gain).powf(0.6)
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let k = self.update_static_curve();
        let master_linear_gain = {
            let full_range_gain = self.saturate(1.0, k);
            (1.0 / full_range_gain).powf(0.6) // post gain 0 dB
        };
        let attack = self.params.attack.clamp(0.0, 1.0).max(0.001);
        let attack_frames = attack * self.sr;
        let release_frames = self.sr * self.params.release.clamp(0.0, 1.0);
        let sat_release_frames = 0.0025 * self.sr;
        let y1 = release_frames * RELEASE_ZONES[0];
        let y2 = release_frames * RELEASE_ZONES[1];
        let y3 = release_frames * RELEASE_ZONES[2];
        let y4 = release_frames * RELEASE_ZONES[3];
        let kA = 0.9999999999999998f32 * y1 + 1.8432219684323923e-16f32 * y2 - 1.9373394351676423e-16f32 * y3
            + 8.824516011816245e-18f32 * y4;
        let kB = -1.5788320352845888f32 * y1 + 2.3305837032074286f32 * y2 - 0.9141194204840429f32 * y3
            + 0.1623677525612032f32 * y4;
        let kC = 0.5334142869106424f32 * y1 - 1.272736789213631f32 * y2 + 0.9258856042207512f32 * y3
            - 0.18656310191776226f32 * y4;
        let kD = 0.08783463138207234f32 * y1 - 0.1694162967925622f32 * y2 + 0.08588057951595272f32 * y3
            - 0.00429891410546283f32 * y4;
        let kE = -0.042416883008123074f32 * y1 + 0.1115693827987602f32 * y2 - 0.09764676325265872f32 * y3
            + 0.028494263462021576f32 * y4;

        let n = l.len().min(r.len());
        for i in 0..n {
            if self.div_pos == 0 {
                // Per-division envelope computation.
                if !self.detector_average.is_finite() {
                    self.detector_average = 1.0;
                }
                let desired_gain = self.detector_average;
                let scaled_desired_gain = desired_gain.clamp(-1.0, 1.0).asin() / HALF_PI;
                let is_releasing = scaled_desired_gain > self.compressor_gain;
                let mut compression_diff_db = lin_to_db(self.compressor_gain / scaled_desired_gain);
                let envelope_rate;
                if is_releasing {
                    self.max_attack_compression_diff_db = -1.0;
                    if !compression_diff_db.is_finite() {
                        compression_diff_db = -1.0;
                    }
                    let mut x = compression_diff_db.clamp(-12.0, 0.0);
                    x = 0.25 * (x + 12.0);
                    let x2 = x * x;
                    let x3 = x2 * x;
                    let x4 = x2 * x2;
                    let release_frames = kA + kB * x + kC * x2 + kD * x3 + kE * x4;
                    let db_per_frame = 5.0 / release_frames;
                    envelope_rate = db_to_lin(db_per_frame);
                } else {
                    if !compression_diff_db.is_finite() {
                        compression_diff_db = 1.0;
                    }
                    if self.max_attack_compression_diff_db == -1.0
                        || self.max_attack_compression_diff_db < compression_diff_db
                    {
                        self.max_attack_compression_diff_db = compression_diff_db;
                    }
                    let eff = self.max_attack_compression_diff_db.max(0.5);
                    let x = 0.25 / eff;
                    envelope_rate = 1.0 - x.powf(1.0 / attack_frames);
                }
                self.envelope_rate = envelope_rate;
                self.scaled_desired_gain = scaled_desired_gain;
            }

            let (xl, xr) = (l[i], r[i]);
            self.pre_delay[0][self.write] = xl;
            self.pre_delay[1][self.write] = xr;
            let abs_input = xl.abs().max(xr.abs());
            let shaped = self.saturate(abs_input, k);
            let attenuation = if abs_input <= 0.0001 { 1.0 } else { shaped / abs_input };
            let attenuation_db = (-lin_to_db(attenuation)).max(2.0);
            let db_per_frame = attenuation_db / sat_release_frames;
            let sat_release_rate = db_to_lin(db_per_frame) - 1.0;
            let rate = if attenuation > self.detector_average { sat_release_rate } else { 1.0 };
            self.detector_average += (attenuation - self.detector_average) * rate;
            self.detector_average = self.detector_average.min(1.0);
            if !self.detector_average.is_finite() {
                self.detector_average = 1.0;
            }
            if self.envelope_rate < 1.0 {
                self.compressor_gain += (self.scaled_desired_gain - self.compressor_gain) * self.envelope_rate;
            } else {
                self.compressor_gain *= self.envelope_rate;
                self.compressor_gain = self.compressor_gain.min(1.0);
            }
            let post_warp = (HALF_PI * self.compressor_gain).sin();
            let total_gain = master_linear_gain * post_warp;
            l[i] = self.pre_delay[0][self.read] * total_gain;
            r[i] = self.pre_delay[1][self.read] * total_gain;
            self.read = (self.read + 1) & PRE_DELAY_MASK;
            self.write = (self.write + 1) & PRE_DELAY_MASK;
            self.div_pos = (self.div_pos + 1) % N_DIVISION_FRAMES;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limiter(sr: f32) -> Compressor {
        Compressor::new(sr, CompParams { threshold: -2.0, knee: 0.0, ratio: 20.0, attack: 0.003, release: 0.1 })
    }

    #[test]
    fn limiter_makeup_gain() {
        // knee 0: Saturate(1) = -2 + 2/20 = -1.9 dB, make-up = (1/0.8035)^0.6 -> +1.14 dB
        let mut c = limiter(48000.0);
        let m = lin_to_db(c.makeup_gain());
        assert!((m - 1.14).abs() < 0.01, "makeup {m}");
    }

    #[test]
    fn quiet_signal_passes_with_makeup_after_predelay() {
        let mut c = limiter(48000.0);
        let mk = c.makeup_gain();
        let mut l = vec![0.0f32; 48000];
        l[40000] = 0.1;
        let mut r = l.clone();
        c.process(&mut l, &mut r);
        let d = (0.006 * 48000.0) as usize;
        assert!((l[40000 + d] - 0.1 * mk).abs() < 1e-4, "{}", l[40000 + d]);
    }

    #[test]
    fn loud_sine_is_limited() {
        let sr = 48000.0;
        let mut c = limiter(sr);
        let n = 48000;
        let mut l: Vec<f32> = (0..n).map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / sr).sin()).collect();
        let mut r = l.clone();
        c.process(&mut l, &mut r);
        let peak = l[24000..].iter().fold(0f32, |a, &b| a.max(b.abs()));
        // 0 dBFS in: static curve gives -1.9 dB, make-up +1.14 dB → about -0.76 dBFS out
        let db = lin_to_db(peak);
        assert!(db < 0.0 && db > -3.0, "peak {db} dB");
    }
}
