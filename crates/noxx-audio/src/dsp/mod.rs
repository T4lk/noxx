//! The Web Audio graph of `ui/features/fx.js`, natively. Order, node types and numbers are fx.js's:
//!
//! ```text
//! in → [Enhancer] comp(−12, knee 10, ratio, .01, .1) → lowshelf 80 → peaking 2500 Q1.2 → highshelf 9000
//!                 → harmonic shaper (4x) → comp(−1, 0, 20, .005, .05)
//!    → [EQ] lowshelf 200 → peaking 1k Q0.9 → highshelf 4k → 10 × peaking Q1.1 (32 Hz … 16 kHz)
//!    → bus ┬ dry ────────────────────────────┐
//!          ├ distortion shaper → distGain ────┤
//!          ├ delay 0.3 s ⟲ 0.35 → echo gain ───┼→ master (fx volume 0..2)
//!          └ convolver (0.6 s noise IR) → rev ─┘
//!    → normalizer gain → limiter comp(−2, 0, 20, .003, .1)
//! ```
//! When every effect is at its default the chain is bypassed (fx.js wires the element straight to the
//! speakers). The level meter for the normalizer taps after the 3-band EQ (or at the EQ input when the EQ
//! is flat), like fx.js.

pub mod analyser;
pub mod bands;
pub mod biquad;
pub mod compressor;
pub mod convolver;
pub mod shaper;
pub mod stretch;

use biquad::{Biquad, Coefs, Kind};
use compressor::{CompParams, Compressor};
use convolver::{Convolver, Kernel};
use serde::{Deserialize, Serialize};
use shaper::Shaper;

pub const BAND_FREQS: [f32; 10] = [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
pub const BAND_LABELS: [&str; 10] = ["32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
pub const ECHO_TIME: f32 = 0.3;
pub const ECHO_FEEDBACK: f32 = 0.35;
/// fx.js enhancer engines: (id, label)
pub const ENGINES: [(&str, &str); 3] = [
    ("hqmusic-3", "hqmusic-3 (Harmonic Restorer)"),
    ("glyphs-7B", "glyphs-7B (High-End Upscaler)"),
    ("fyro1.1", "fyro1.1 (Dynamic Depth)"),
];

/// 3-band tone control (dB, ±12).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Tone {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

/// fx.js `S.a` (localStorage `fx.audio`), same JSON field names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AudioFx {
    /// 0.5..2, pitch preserved
    pub speed: f32,
    /// 0.5..2, tape (pitch follows)
    pub speed_pitch: f32,
    /// −12..12 semitones (tape mode)
    pub pitch: f32,
    /// 0..100
    pub reverb: f32,
    /// 0..100
    pub distortion: f32,
    /// 0..2 (fx master gain, not the player volume)
    pub volume: f32,
    /// 0..100
    pub echo: f32,
    pub eq: Tone,
    pub eq_bands: [f32; 10],
}

impl Default for AudioFx {
    fn default() -> Self {
        AudioFx {
            speed: 1.0,
            speed_pitch: 1.0,
            pitch: 0.0,
            reverb: 0.0,
            distortion: 0.0,
            volume: 1.0,
            echo: 0.0,
            eq: Tone::default(),
            eq_bands: [0.0; 10],
        }
    }
}

fn num(v: f32, d: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { d }
}

impl AudioFx {
    /// fx.js `cleanAudio`.
    pub fn clean(&self) -> Self {
        AudioFx {
            speed: num(self.speed, 1.0, 0.5, 2.0),
            speed_pitch: num(self.speed_pitch, 1.0, 0.5, 2.0),
            pitch: num(self.pitch, 0.0, -12.0, 12.0),
            reverb: num(self.reverb, 0.0, 0.0, 100.0),
            distortion: num(self.distortion, 0.0, 0.0, 100.0),
            volume: num(self.volume, 1.0, 0.0, 2.0),
            echo: num(self.echo, 0.0, 0.0, 100.0),
            eq: Tone {
                low: num(self.eq.low, 0.0, -12.0, 12.0),
                mid: num(self.eq.mid, 0.0, -12.0, 12.0),
                high: num(self.eq.high, 0.0, -12.0, 12.0),
            },
            eq_bands: self.eq_bands.map(|v| num(v, 0.0, -12.0, 12.0)),
        }
    }

    pub fn eq_active(&self) -> bool {
        self.eq.low != 0.0 || self.eq.mid != 0.0 || self.eq.high != 0.0 || self.eq_bands.iter().any(|v| *v != 0.0)
    }

    pub fn tempo_modified(&self) -> bool {
        self.speed != 1.0 || self.speed_pitch != 1.0 || self.pitch != 0.0
    }

    /// fx.js `isModified()` (lights the dot on the Audio pill).
    pub fn is_modified(&self) -> bool {
        self.tempo_modified()
            || self.reverb != 0.0
            || self.distortion != 0.0
            || self.volume != 1.0
            || self.echo != 0.0
            || self.eq_active()
    }

    /// fx.js `rateFor`: Speed (pitch) or Pitch set → tape mode at speedPitch·2^(pitch/12), Speed ignored;
    /// otherwise Speed with the pitch preserved. Returns (tape, rate).
    pub fn rate(&self) -> (bool, f64) {
        let tape = self.speed_pitch != 1.0 || self.pitch != 0.0;
        let rate =
            if tape { self.speed_pitch as f64 * 2f64.powf(self.pitch as f64 / 12.0) } else { self.speed as f64 };
        (tape, rate)
    }

    /// Smoothstep mix used by fx.js's 400 ms preset tween (`e` already eased).
    pub fn mix(&self, to: &AudioFx, e: f32) -> AudioFx {
        let m = |a: f32, b: f32| a + (b - a) * e;
        AudioFx {
            speed: m(self.speed, to.speed),
            speed_pitch: m(self.speed_pitch, to.speed_pitch),
            pitch: m(self.pitch, to.pitch),
            reverb: m(self.reverb, to.reverb),
            distortion: m(self.distortion, to.distortion),
            volume: m(self.volume, to.volume),
            echo: m(self.echo, to.echo),
            eq: Tone { low: m(self.eq.low, to.eq.low), mid: m(self.eq.mid, to.eq.mid), high: m(self.eq.high, to.eq.high) },
            eq_bands: std::array::from_fn(|i| m(self.eq_bands[i], to.eq_bands[i])),
        }
    }
}

/// fx.js `S.hq` (localStorage `fx.hq`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HqSettings {
    pub engine: String,
    /// unused by fx.js, kept for the saved JSON
    pub preset: String,
    /// −50..50, ×0.08 dB
    pub vocal: f32,
    pub air: f32,
    pub bass: f32,
}

impl Default for HqSettings {
    fn default() -> Self {
        HqSettings { engine: "hqmusic-3".into(), preset: "studio".into(), vocal: 0.0, air: 0.0, bass: 0.0 }
    }
}

impl HqSettings {
    /// fx.js `cleanHq`.
    pub fn clean(&self) -> Self {
        HqSettings {
            engine: if ENGINES.iter().any(|(id, _)| *id == self.engine) { self.engine.clone() } else { "hqmusic-3".into() },
            preset: self.preset.clone(),
            vocal: num(self.vocal, 0.0, -50.0, 50.0),
            air: num(self.air, 0.0, -50.0, 50.0),
            bass: num(self.bass, 0.0, -50.0, 50.0),
        }
    }
}

/// Everything the Audio panel controls that the engine needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct DspSettings {
    /// `fx.audio`
    pub audio: AudioFx,
    /// `fx.hq`
    pub hq: HqSettings,
    /// `fx.hqOn` — Enhancer ("High Quality") on
    pub hq_on: bool,
    /// `fx.norm` — "Normalize volume"
    pub normalize: bool,
}

impl DspSettings {
    pub fn clean(&self) -> Self {
        DspSettings { audio: self.audio.clean(), hq: self.hq.clean(), hq_on: self.hq_on, normalize: self.normalize }
    }

    /// fx.js `needsGraph()` (minus the visualizer, which we always feed).
    pub fn needs_graph(&self) -> bool {
        let a = &self.audio;
        self.hq_on
            || self.normalize
            || a.eq_active()
            || a.reverb > 0.0
            || a.echo > 0.0
            || a.distortion > 0.0
            || a.volume != 1.0
    }
}

/// A preset from fx.js `PRESETS` (or a custom one).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub settings: AudioFx,
}

/// fx.js built-in presets, in order.
pub fn builtin_presets() -> Vec<Preset> {
    let d = AudioFx::default;
    let list: [(&str, &str, AudioFx); 6] = [
        ("p_default", "default", d()),
        ("p_speedup", "speed up (orig pitch)", AudioFx { speed: 1.35, ..d() }),
        ("p_speedup_pitch", "speed up (tape pitch)", AudioFx { speed_pitch: 1.30, ..d() }),
        ("p_slowed", "slowed + reverb", AudioFx { speed_pitch: 0.82, reverb: 65.0, echo: 15.0, ..d() }),
        ("p_nightcore", "nightcore", AudioFx { speed_pitch: 1.25, reverb: 20.0, ..d() }),
        ("p_distortion", "distortion hard", AudioFx { distortion: 75.0, volume: 1.25, ..d() }),
    ];
    list.into_iter().map(|(id, name, settings)| Preset { id: id.into(), name: name.into(), settings }).collect()
}

/// Node parameters derived from the settings — fx.js `params()`.
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub eq: [f32; 3],
    pub bands: [f32; 10],
    pub reverb: f32,
    pub echo: f32,
    pub dist_gain: f32,
    pub dry: f32,
    pub master: f32,
    pub hq_comp: CompParams,
    pub sat: f32,
    pub hq_bass: f32,
    pub hq_vocal: f32,
    pub hq_air: f32,
}

pub fn params(s: &DspSettings) -> Params {
    let a = &s.audio;
    let h = &s.hq;
    let c12 = |v: f32| v.clamp(-12.0, 12.0);
    let c4 = |v: f32| v.clamp(-4.0, 4.0);
    let (mut bass, mut air, mut sat, mut ratio) = (0.0, 0.0, 0.0, 1.5);
    match h.engine.as_str() {
        "hqmusic-3" => sat = 0.5,
        "glyphs-7B" => {
            sat = 0.2;
            air = 2.5;
        }
        "fyro1.1" => {
            sat = 0.2;
            bass = 3.0;
            ratio = 2.0;
        }
        _ => {}
    }
    let d = a.distortion > 0.0;
    Params {
        eq: [c12(a.eq.low), c12(a.eq.mid), c12(a.eq.high)],
        bands: a.eq_bands.map(c12),
        reverb: a.reverb / 100.0,
        echo: a.echo / 100.0,
        dist_gain: if d { a.distortion / 100.0 * 0.75 } else { 0.0 },
        dry: if d { 1.0 - a.distortion / 100.0 * 0.4 } else { 1.0 },
        master: a.volume,
        hq_comp: CompParams { threshold: -12.0, knee: 10.0, ratio, attack: 0.01, release: 0.1 },
        sat,
        hq_bass: if s.hq_on { c4(bass + h.bass * 0.08) } else { 0.0 },
        hq_vocal: if s.hq_on { c4(h.vocal * 0.08) } else { 0.0 },
        hq_air: if s.hq_on { c4(air + h.air * 0.08) } else { 0.0 },
    }
}

pub const LEVEL_SIZE: usize = 2048;
const BAND_TAU: f32 = 0.02;
const NORM_TAU: f32 = 0.8;
const COEF_STEP: usize = 32;

/// The whole fx.js graph at one sample rate. All buffers are allocated up front; `process` does not
/// allocate.
pub struct Chain {
    sr: f32,
    s: DspSettings,
    p: Params,
    active: bool,
    // enhancer
    hq_comp: Compressor,
    hq_bass: Biquad,
    hq_vocal: Biquad,
    hq_air: Biquad,
    hq_sat: Shaper,
    hq_limit: Compressor,
    // eq
    eq_low: Biquad,
    eq_mid: Biquad,
    eq_high: Biquad,
    bands: [Biquad; 10],
    band_gain: [f32; 10],
    band_coef_pos: usize,
    // effects
    dist: Shaper,
    dist_amount: f32,
    delay: [Vec<f32>; 2],
    delay_pos: usize,
    conv: Convolver,
    // output
    norm_gain: f32,
    norm_target: f32,
    limiter: Compressor,
    // normalizer meter (mono ring of the level tap)
    level: Vec<f32>,
    level_pos: usize,
    level_frames: usize,
    level_avg: f32,
    // scratch
    bl: Vec<f32>,
    br: Vec<f32>,
    wl: Vec<f32>,
    wr: Vec<f32>,
}

pub const MAX_BLOCK: usize = 1024;

impl Chain {
    pub fn new(sample_rate: u32, kernel: Kernel) -> Self {
        let sr = sample_rate as f32;
        let s = DspSettings::default();
        let p = params(&s);
        let peq = |f: f32, q: f32| Biquad::new(Coefs::new(Kind::Peaking, f as f64, q as f64, 0.0, sr as f64));
        let delay_len = (ECHO_TIME * sr).round() as usize;
        let mut c = Chain {
            sr,
            active: false,
            hq_comp: Compressor::new(sr, p.hq_comp),
            hq_bass: Biquad::default(),
            hq_vocal: Biquad::default(),
            hq_air: Biquad::default(),
            hq_sat: Shaper::new(shaper::harmonic_curve(p.sat), true),
            hq_limit: Compressor::new(sr, CompParams { threshold: -1.0, knee: 0.0, ratio: 20.0, attack: 0.005, release: 0.05 }),
            eq_low: Biquad::default(),
            eq_mid: Biquad::default(),
            eq_high: Biquad::default(),
            bands: std::array::from_fn(|i| peq(BAND_FREQS[i], 1.1)),
            band_gain: [0.0; 10],
            band_coef_pos: 0,
            dist: Shaper::new(shaper::distortion_curve(0.0), false),
            dist_amount: 0.0,
            delay: [vec![0.0; delay_len.max(1)], vec![0.0; delay_len.max(1)]],
            delay_pos: 0,
            conv: Convolver::new(kernel),
            norm_gain: 1.0,
            norm_target: 1.0,
            limiter: Compressor::new(sr, CompParams { threshold: -2.0, knee: 0.0, ratio: 20.0, attack: 0.003, release: 0.1 }),
            level: vec![0.0; LEVEL_SIZE],
            level_pos: 0,
            level_frames: 0,
            level_avg: -120.0,
            bl: vec![0.0; MAX_BLOCK],
            br: vec![0.0; MAX_BLOCK],
            wl: vec![0.0; MAX_BLOCK],
            wr: vec![0.0; MAX_BLOCK],
            s,
            p,
        };
        c.set(&DspSettings::default());
        c
    }

    pub fn sample_rate(&self) -> u32 {
        self.sr as u32
    }

    pub fn settings(&self) -> &DspSettings {
        &self.s
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Apply new settings (instant like fx.js `applyParams`, except the 10 bands which glide τ = 20 ms).
    pub fn set(&mut self, s: &DspSettings) {
        let s = s.clean();
        let p = params(&s);
        let sr = self.sr as f64;
        let c = |k: Kind, f: f64, q: f64, g: f32| Coefs::new(k, f, q, g as f64, sr);
        self.eq_low.c = c(Kind::LowShelf, 200.0, 0.0, p.eq[0]);
        self.eq_mid.c = c(Kind::Peaking, 1000.0, 0.9, p.eq[1]);
        self.eq_high.c = c(Kind::HighShelf, 4000.0, 0.0, p.eq[2]);
        if s.hq_on {
            self.hq_comp.set_params(p.hq_comp);
            if self.p.sat != p.sat || self.hq_sat.curve.is_empty() {
                self.hq_sat.curve = shaper::harmonic_curve(p.sat);
            }
            self.hq_bass.c = c(Kind::LowShelf, 80.0, 0.0, p.hq_bass);
            self.hq_vocal.c = c(Kind::Peaking, 2500.0, 1.2, p.hq_vocal);
            self.hq_air.c = c(Kind::HighShelf, 9000.0, 0.0, p.hq_air);
        }
        if s.audio.distortion > 0.0 && self.dist_amount != s.audio.distortion {
            self.dist.curve = shaper::distortion_curve(s.audio.distortion);
            self.dist_amount = s.audio.distortion;
        }
        if !s.normalize {
            // fx.js leaves the gain where it was; we glide back to 0 dB (see PARITY.md)
            self.norm_target = 1.0;
        }
        self.active = s.needs_graph();
        self.p = p;
        self.s = s;
    }

    /// Reverb or echo is on, so silence going in still rings out for a while.
    pub fn has_tail(&self) -> bool {
        self.active && (self.s.audio.reverb > 0.0 || self.s.audio.echo > 0.0)
    }

    /// fx.js `flushEffects()` on a user pause: fresh delay line and a fresh random impulse.
    pub fn flush(&mut self, kernel: Kernel) {
        for d in &mut self.delay {
            d.iter_mut().for_each(|v| *v = 0.0);
        }
        self.conv.set_kernel(kernel);
    }

    /// fx.js `resetLevelWatcher()` (track change): forget the average, glide back to 0 dB.
    pub fn reset_normalizer(&mut self) {
        self.level_avg = -120.0;
        self.norm_target = 1.0;
    }

    pub fn normalizer_gain_db(&self) -> f32 {
        20.0 * self.norm_gain.log10()
    }

    fn tap_level(level: &mut [f32], pos: &mut usize, l: &[f32], r: &[f32]) {
        for i in 0..l.len() {
            level[*pos] = 0.5 * (l[i] + r[i]);
            *pos = (*pos + 1) % LEVEL_SIZE;
        }
    }

    fn update_bands(&mut self, frames: usize) {
        // setTargetAtTime(τ = 20 ms), stepped every 32 frames
        self.band_coef_pos += frames;
        if self.band_coef_pos < COEF_STEP {
            return;
        }
        let steps = self.band_coef_pos / COEF_STEP;
        self.band_coef_pos %= COEF_STEP;
        let k = 1.0 - (-((steps * COEF_STEP) as f32) / (BAND_TAU * self.sr)).exp();
        for i in 0..10 {
            let target = self.p.bands[i];
            let g = &mut self.band_gain[i];
            if *g == target {
                continue;
            }
            *g += (target - *g) * k;
            if (*g - target).abs() < 1e-3 {
                *g = target;
            }
            self.bands[i].c = Coefs::new(Kind::Peaking, BAND_FREQS[i] as f64, 1.1, *g as f64, self.sr as f64);
        }
    }

    /// Process planar stereo in place. `playing` drives the normalizer meter (fx.js only meters while
    /// the element plays).
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], playing: bool) {
        let mut off = 0;
        while off < l.len() {
            let n = (l.len() - off).min(MAX_BLOCK);
            self.process_block(&mut l[off..off + n], &mut r[off..off + n], playing);
            off += n;
        }
    }

    fn process_block(&mut self, l: &mut [f32], r: &mut [f32], playing: bool) {
        let n = l.len();
        // keep gliding band gains even while bypassed so a later enable starts in place
        self.update_bands(n);
        if !self.active {
            return;
        }
        if self.s.hq_on {
            self.hq_comp.process(l, r);
            self.hq_bass.process(l, r);
            self.hq_vocal.process(l, r);
            self.hq_air.process(l, r);
            self.hq_sat.process(l, r);
            self.hq_limit.process(l, r);
        }
        if self.s.audio.eq_active() {
            self.eq_low.process(l, r);
            self.eq_mid.process(l, r);
            self.eq_high.process(l, r);
            Self::tap_level(&mut self.level, &mut self.level_pos, l, r);
            for b in &mut self.bands {
                b.process(l, r);
            }
        } else {
            Self::tap_level(&mut self.level, &mut self.level_pos, l, r);
        }

        // effects bus
        let p = self.p.clone();
        let (bl, br) = (&mut self.bl[..n], &mut self.br[..n]);
        bl.copy_from_slice(l);
        br.copy_from_slice(r);
        for i in 0..n {
            l[i] = bl[i] * p.dry;
            r[i] = br[i] * p.dry;
        }
        if self.s.audio.distortion > 0.0 {
            let (wl, wr) = (&mut self.wl[..n], &mut self.wr[..n]);
            wl.copy_from_slice(bl);
            wr.copy_from_slice(br);
            self.dist.process(wl, wr);
            for i in 0..n {
                l[i] += wl[i] * p.dist_gain;
                r[i] += wr[i] * p.dist_gain;
            }
        }
        if self.s.audio.echo > 0.0 {
            let len = self.delay[0].len();
            let mut pos = self.delay_pos;
            for i in 0..n {
                let yl = self.delay[0][pos];
                let yr = self.delay[1][pos];
                self.delay[0][pos] = bl[i] + ECHO_FEEDBACK * yl;
                self.delay[1][pos] = br[i] + ECHO_FEEDBACK * yr;
                l[i] += yl * p.echo;
                r[i] += yr * p.echo;
                pos += 1;
                if pos == len {
                    pos = 0;
                }
            }
            self.delay_pos = pos;
        }
        if self.s.audio.reverb > 0.0 {
            let (wl, wr) = (&mut self.wl[..n], &mut self.wr[..n]);
            self.conv.process(bl, br, wl, wr);
            for i in 0..n {
                l[i] += wl[i] * p.reverb;
                r[i] += wr[i] * p.reverb;
            }
        }
        let master = p.master;

        // normalizer: every 100 ms while playing, RMS of the last 2048 tapped samples
        if self.s.normalize && playing {
            self.level_frames += n;
            let period = (0.1 * self.sr) as usize;
            while self.level_frames >= period {
                self.level_frames -= period;
                let sum: f32 = self.level.iter().map(|v| v * v).sum();
                let rms = (sum / LEVEL_SIZE as f32).sqrt();
                let db = if rms > 0.0 { 20.0 * rms.log10() } else { -120.0 };
                if db > -50.0 {
                    self.level_avg =
                        if self.level_avg <= -120.0 { db } else { self.level_avg + (db - self.level_avg) * 0.05 };
                    let target_db = (-17.0 - self.level_avg).clamp(-9.0, 9.0);
                    self.norm_target = 10f32.powf(target_db / 20.0);
                }
            }
        }
        let kn = 1.0 - (-1.0 / (NORM_TAU * self.sr)).exp();
        let mut g = self.norm_gain;
        for i in 0..n {
            g += (self.norm_target - g) * kn;
            l[i] *= master * g;
            r[i] *= master * g;
        }
        self.norm_gain = g;
        self.limiter.process(l, r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain() -> Chain {
        Chain::new(48000, Kernel::reverb(48000.0))
    }

    #[test]
    fn params_match_fx_js() {
        let mut s = DspSettings::default();
        s.audio.distortion = 75.0;
        s.audio.reverb = 65.0;
        s.audio.echo = 15.0;
        s.hq_on = true;
        s.hq.engine = "fyro1.1".into();
        s.hq.bass = 50.0; // 3 + 4 = 7 → clamped to 4
        s.hq.vocal = -25.0;
        let p = params(&s);
        assert_eq!(p.dist_gain, 0.75 * 0.75);
        assert!((p.dry - 0.7).abs() < 1e-6);
        assert_eq!(p.reverb, 0.65);
        assert_eq!(p.echo, 0.15);
        assert_eq!(p.hq_bass, 4.0);
        assert_eq!(p.hq_vocal, -2.0);
        assert_eq!(p.hq_comp.ratio, 2.0);
        assert_eq!(p.sat, 0.2);
        s.hq_on = false;
        assert_eq!(params(&s).hq_bass, 0.0);
    }

    #[test]
    fn rate_follows_fx_js() {
        let mut a = AudioFx { speed: 1.35, ..Default::default() };
        assert_eq!(a.rate(), (false, 1.35f32 as f64));
        a.pitch = 12.0;
        assert_eq!(a.rate(), (true, 2.0));
        a.speed_pitch = 0.82;
        a.pitch = 0.0;
        assert_eq!(a.rate(), (true, 0.82f32 as f64));
    }

    #[test]
    fn presets_and_json_names() {
        let p = builtin_presets();
        assert_eq!(p.len(), 6);
        assert_eq!(p[3].settings.speed_pitch, 0.82);
        let json = serde_json::to_value(&p[3].settings).unwrap();
        assert_eq!(json["speedPitch"], 0.82f32 as f64);
        assert!(json["eqBands"].is_array());
        // fx.js-shaped JSON (partial) deserialises with defaults
        let a: AudioFx = serde_json::from_str(r#"{"speed":1.2,"eq":{"low":3}}"#).unwrap();
        assert_eq!(a.speed, 1.2);
        assert_eq!(a.eq.low, 3.0);
        assert_eq!(a.volume, 1.0);
        let s: DspSettings = serde_json::from_str(r#"{"hqOn":true}"#).unwrap();
        assert!(s.hq_on);
        assert_eq!(s.hq.engine, "hqmusic-3");
    }

    #[test]
    fn bypass_is_bit_exact() {
        let mut c = chain();
        let mut l: Vec<f32> = (0..3000).map(|i| (i as f32 * 0.01).sin()).collect();
        let orig = l.clone();
        let mut r = l.clone();
        c.process(&mut l, &mut r, true);
        assert_eq!(l, orig);
    }

    #[test]
    fn eq_band_boosts_its_frequency() {
        let mut c = chain();
        let mut s = DspSettings::default();
        s.audio.eq_bands[5] = 12.0; // 1 kHz
        c.set(&s);
        let sr = 48000.0;
        let n = 48000;
        let mut l: Vec<f32> = (0..n).map(|i| 0.05 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / sr).sin()).collect();
        let mut r = l.clone();
        c.process(&mut l, &mut r, true);
        let peak = l[n / 2..].iter().fold(0f32, |a, &b| a.max(b.abs()));
        // +12 dB band and the output limiter's +1.14 dB make-up (0.2 is under its threshold)
        let want = 0.05 * 10f32.powf(12.0 / 20.0) * 10f32.powf(1.14 / 20.0);
        assert!((peak / want - 1.0).abs() < 0.03, "peak {peak} want {want}");
    }

    #[test]
    fn echo_repeats_after_300_ms() {
        let mut c = chain();
        let mut s = DspSettings::default();
        s.audio.echo = 50.0;
        c.set(&s);
        let n = 48000;
        let mut l = vec![0.0f32; n];
        l[100] = 0.1;
        let mut r = l.clone();
        c.process(&mut l, &mut r, true);
        let pd = (0.006 * 48000.0) as usize; // limiter look-ahead
        let mk = 10f32.powf(1.14 / 20.0);
        assert!((l[100 + pd] - 0.1 * mk).abs() < 0.01 * mk, "{}", l[100 + pd]);
        let e = 100 + 14400 + pd;
        assert!((l[e] - 0.05 * mk).abs() < 0.003, "{}", l[e]);
        assert!((l[e + 14400] - 0.05 * 0.35 * mk).abs() < 0.002, "{}", l[e + 14400]);
    }

    #[test]
    fn normalizer_steers_to_minus_17() {
        let mut c = chain();
        let s = DspSettings { normalize: true, ..Default::default() };
        c.set(&s);
        let sr = 48000.0;
        // −30 dBFS RMS sine → wants +13 dB, capped at +9
        let amp = 10f32.powf(-30.0 / 20.0) * 2f32.sqrt();
        for k in 0..20 {
            let mut l: Vec<f32> =
                (0..48000).map(|i| amp * (2.0 * std::f32::consts::PI * 440.0 * (i + k * 48000) as f32 / sr).sin()).collect();
            let mut r = l.clone();
            c.process(&mut l, &mut r, true);
        }
        assert!((c.normalizer_gain_db() - 9.0).abs() < 0.2, "{}", c.normalizer_gain_db());
        c.reset_normalizer();
        for _ in 0..10 {
            let mut l = vec![0.0f32; 48000];
            let mut r = l.clone();
            c.process(&mut l, &mut r, true);
        }
        assert!(c.normalizer_gain_db().abs() < 0.1);
    }

    #[test]
    fn everything_on_stays_finite() {
        let mut c = chain();
        let mut s = DspSettings { hq_on: true, normalize: true, ..Default::default() };
        s.audio = AudioFx { reverb: 100.0, echo: 100.0, distortion: 100.0, volume: 2.0, ..Default::default() };
        s.audio.eq_bands = [12.0; 10];
        s.audio.eq = Tone { low: 12.0, mid: 12.0, high: 12.0 };
        c.set(&s);
        let mut rng = convolver::Rng::new(3);
        for _ in 0..50 {
            let mut l: Vec<f32> = (0..777).map(|_| rng.next_f32() * 2.0 - 1.0).collect();
            let mut r = l.clone();
            c.process(&mut l, &mut r, true);
            assert!(l.iter().chain(r.iter()).all(|v| v.is_finite() && v.abs() < 4.0));
        }
    }
}
