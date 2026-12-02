//! Pitch-preserving tempo change ("Speed" in the Audio panel) — a pure Rust WSOLA
//! (waveform-similarity overlap-add): ~46 ms Hann frames at 50 % overlap, ±11.6 ms similarity search
//! on a decimated mono mix. At tempo 1 it is an exact pass-through; switching on/off is seamless because
//! the windowed tail plus the rising half of the natural continuation sums back to the input.
//! Planar stereo in, planar stereo out, all buffers pre-allocated (realtime safe after `new`).

pub struct Stretch {
    tempo: f64,
    active: bool,
    n: usize,
    hs: usize,
    delta: usize,
    win: Vec<f32>,
    inp: [Vec<f32>; 2],
    /// start (in `inp`) of the natural continuation of the previous frame
    nat: usize,
    /// nominal start of the next frame (in `inp`)
    pos: f64,
    /// windowed falling half of the previous frame
    acc: [Vec<f32>; 2],
    out: [Vec<f32>; 2],
    out_rd: usize,
    /// true when stopping: emit acc + the rest of the input verbatim, then pass through
    draining: bool,
}

const DECIM: usize = 4;

impl Stretch {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate as f64;
        let mut n = (0.046 * sr) as usize;
        n += n % 2;
        let hs = n / 2;
        let delta = (0.0116 * sr) as usize;
        // periodic Hann: w[i] + w[i + n/2] = 1
        let win = (0..n)
            .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32)
            .collect();
        let cap = 4 * n + 4 * delta + 16384;
        Stretch {
            tempo: 1.0,
            active: false,
            n,
            hs,
            delta,
            win,
            inp: [Vec::with_capacity(cap), Vec::with_capacity(cap)],
            nat: 0,
            pos: 0.0,
            acc: [vec![0.0; hs], vec![0.0; hs]],
            out: [Vec::with_capacity(cap), Vec::with_capacity(cap)],
            out_rd: 0,
            draining: false,
        }
    }

    pub fn tempo(&self) -> f64 {
        self.tempo
    }

    pub fn set_tempo(&mut self, tempo: f64) {
        self.tempo = tempo.clamp(0.25, 4.0);
    }

    /// Drop everything (seek / new track).
    pub fn reset(&mut self) {
        for c in 0..2 {
            self.inp[c].clear();
            self.out[c].clear();
            self.acc[c].iter_mut().for_each(|v| *v = 0.0);
        }
        self.out_rd = 0;
        self.active = false;
        self.draining = false;
        self.nat = 0;
        self.pos = 0.0;
    }

    /// Frames buffered inside (input not yet turned into output).
    pub fn buffered_input(&self) -> usize {
        self.inp[0].len()
    }

    /// How many input frames `process` would like to see appended right now.
    pub fn wants(&self) -> usize {
        if !self.active && self.tempo == 1.0 && !self.draining {
            return 0;
        }
        let need = (self.pos as usize + self.delta + self.n + 1).max(self.nat + self.n + 1);
        need.saturating_sub(self.inp[0].len()).max(self.hs)
    }

    /// Feed input frames. Must be called only in stretch mode (`is_passthrough()` false).
    pub fn push(&mut self, l: &[f32], r: &[f32]) {
        self.inp[0].extend_from_slice(l);
        self.inp[1].extend_from_slice(r);
    }

    pub fn is_passthrough(&self) -> bool {
        !self.active && !self.draining && self.tempo == 1.0 && self.out_rd >= self.out[0].len()
    }

    /// Pull output frames. Returns how many were written. `eof` flushes what is left.
    pub fn pull(&mut self, l: &mut [f32], r: &mut [f32], eof: bool) -> usize {
        let want = l.len();
        let mut got = 0;
        loop {
            let avail = self.out[0].len() - self.out_rd;
            if avail > 0 {
                let k = avail.min(want - got);
                l[got..got + k].copy_from_slice(&self.out[0][self.out_rd..self.out_rd + k]);
                r[got..got + k].copy_from_slice(&self.out[1][self.out_rd..self.out_rd + k]);
                self.out_rd += k;
                got += k;
                if self.out_rd == self.out[0].len() {
                    self.out[0].clear();
                    self.out[1].clear();
                    self.out_rd = 0;
                }
            }
            if got == want || !self.step(eof) {
                return got;
            }
        }
    }

    /// Produce one more hop of output into `out`. False if more input is needed.
    fn step(&mut self, eof: bool) -> bool {
        if !self.active {
            if self.tempo == 1.0 && !self.draining {
                // pass-through of anything still buffered
                if self.inp[0].is_empty() {
                    return false;
                }
                for c in 0..2 {
                    let (inp, out) = (&mut self.inp[c], &mut self.out[c]);
                    out.extend_from_slice(inp);
                    inp.clear();
                }
                return true;
            }
            // Not while draining: at eof the WSOLA step hands over to the drain below, and
            // restarting here instead re-read the same tail forever (hang in the audio callback).
            if self.tempo != 1.0 && !self.draining {
                // start: pretend the previous frame ended right before the buffered input
                if self.inp[0].len() < self.hs {
                    if eof && !self.inp[0].is_empty() {
                        self.tempo_passthrough_flush();
                        return true;
                    }
                    return false;
                }
                for c in 0..2 {
                    for i in 0..self.hs {
                        self.acc[c][i] = self.inp[c][i] * self.win[self.hs + i];
                    }
                }
                self.nat = 0;
                self.pos = 0.0;
                self.active = true;
                self.draining = false;
            }
        }
        if self.active && self.tempo == 1.0 {
            self.draining = true;
            self.active = false;
        }
        if self.draining {
            // acc (falling half of the last frame) + rising half of its natural continuation = input
            let len = self.inp[0].len();
            if len < self.nat + self.hs && !eof {
                return false;
            }
            for c in 0..2 {
                for i in 0..self.hs {
                    let x = self.inp[c].get(self.nat + i).copied().unwrap_or(0.0);
                    let v = self.acc[c][i] + x * self.win[i];
                    self.out[c].push(v);
                }
                let start = (self.nat + self.hs).min(len);
                let (inp, out) = (&mut self.inp[c], &mut self.out[c]);
                out.extend_from_slice(&inp[start..]);
                inp.clear();
            }
            self.draining = false;
            self.nat = 0;
            self.pos = 0.0;
            return true;
        }

        // one WSOLA frame
        let n = self.n;
        let hs = self.hs;
        let len = self.inp[0].len();
        let nominal = self.pos.round() as isize;
        let lo = (nominal - self.delta as isize).max(0) as usize;
        let hi = nominal as usize + self.delta;
        if len < hi + n + 1 || len < self.nat + n {
            if eof {
                // not enough left for a full search: finish like a drain
                self.draining = true;
                self.active = false;
                return self.step(true);
            }
            return false;
        }
        let best = self.search(lo, hi);
        for c in 0..2 {
            for i in 0..hs {
                let v = self.acc[c][i] + self.inp[c][best + i] * self.win[i];
                self.out[c].push(v);
            }
            for i in 0..hs {
                self.acc[c][i] = self.inp[c][best + hs + i] * self.win[hs + i];
            }
        }
        self.nat = best + hs;
        self.pos += hs as f64 * self.tempo;
        // drop consumed input occasionally
        let keep_from = self.nat.min((self.pos as usize).saturating_sub(self.delta));
        if keep_from > 8192 {
            for c in 0..2 {
                self.inp[c].drain(..keep_from);
            }
            self.nat -= keep_from;
            self.pos -= keep_from as f64;
        }
        true
    }

    fn tempo_passthrough_flush(&mut self) {
        for c in 0..2 {
            let (inp, out) = (&mut self.inp[c], &mut self.out[c]);
            out.extend_from_slice(inp);
            inp.clear();
        }
    }

    /// Best frame start in [lo, hi]: normalised cross-correlation of the overlap region against the
    /// natural continuation of the previous frame (mono, decimated).
    fn search(&self, lo: usize, hi: usize) -> usize {
        let hs = self.hs;
        let (l, r) = (&self.inp[0], &self.inp[1]);
        let nat = self.nat;
        let mut best = lo;
        let mut best_score = f32::MIN;
        let mut cand = lo;
        // coarse pass on every 2nd lag, then refine ±1
        let score = |c: usize| -> f32 {
            let mut xy = 0.0f32;
            let mut yy = 1e-9f32;
            let mut i = 0;
            while i < hs {
                let w = self.win[i];
                let x = (l[nat + i] + r[nat + i]) * w;
                let y = (l[c + i] + r[c + i]) * w;
                xy += x * y;
                yy += y * y;
                i += DECIM;
            }
            xy / yy.sqrt()
        };
        while cand <= hi {
            let s = score(cand);
            if s > best_score {
                best_score = s;
                best = cand;
            }
            cand += 2;
        }
        for c in [best.saturating_sub(1).max(lo), (best + 1).min(hi)] {
            let s = score(c);
            if s > best_score {
                best_score = s;
                best = c;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tempo: f64, input: &[f32]) -> Vec<f32> {
        let mut s = Stretch::new(48000);
        s.set_tempo(tempo);
        let mut out = vec![];
        let mut i = 0;
        let mut l = vec![0.0; 333];
        let mut r = vec![0.0; 333];
        let mut guard = 0u32;
        loop {
            guard += 1;
            assert!(guard < 1_000_000, "stuck: tempo {tempo} i {i} out {} inp {} want {} active {} draining {} pos {} nat {}", out.len(), s.inp[0].len(), s.wants(), s.active, s.draining, s.pos, s.nat);
            let want = s.wants();
            if want > 0 && i < input.len() {
                let e = (i + want).min(input.len());
                s.push(&input[i..e], &input[i..e]);
                i = e;
            } else if want > 0 && i >= input.len() {
                let k = s.pull(&mut l, &mut r, true);
                out.extend_from_slice(&l[..k]);
                if k == 0 {
                    break;
                }
                continue;
            } else if s.is_passthrough() {
                // tempo 1: direct
                out.extend_from_slice(&input[i..]);
                break;
            }
            let k = s.pull(&mut l, &mut r, false);
            out.extend_from_slice(&l[..k]);
        }
        out
    }

    #[test]
    fn tempo_changes_length_not_pitch() {
        let sr = 48000.0f32;
        let n = 48000 * 2;
        let f = 440.0f32;
        let x: Vec<f32> = (0..n).map(|i| 0.5 * (2.0 * std::f32::consts::PI * f * i as f32 / sr).sin()).collect();
        for tempo in [0.5, 0.8, 1.35, 2.0] {
            let y = run(tempo, &x);
            let expect = n as f64 / tempo;
            assert!(((y.len() as f64) - expect).abs() < 0.05 * expect, "tempo {tempo}: {} vs {expect}", y.len());
            // count zero crossings in the middle second → frequency stays 440 Hz
            let mid = &y[y.len() / 4..y.len() / 4 + 24000];
            let zc = mid.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
            assert!((zc as i32 - 220).abs() <= 6, "tempo {tempo}: {zc} crossings");
        }
    }

    #[test]
    fn tempo_one_is_identity() {
        let x: Vec<f32> = (0..5000).map(|i| (i as f32 * 0.01).sin()).collect();
        let y = run(1.0, &x);
        assert_eq!(x, y);
    }

    #[test]
    fn switching_off_is_seamless() {
        let sr = 48000.0f32;
        let x: Vec<f32> = (0..96000).map(|i| 0.5 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / sr).sin()).collect();
        let mut s = Stretch::new(48000);
        s.set_tempo(1.3);
        let (mut l, mut r) = (vec![0.0; 256], vec![0.0; 256]);
        let mut out = vec![];
        let mut i = 0;
        while out.len() < 20000 {
            let w = s.wants().max(1);
            s.push(&x[i..i + w], &x[i..i + w]);
            i += w;
            let k = s.pull(&mut l, &mut r, false);
            out.extend_from_slice(&l[..k]);
        }
        s.set_tempo(1.0);
        loop {
            let k = s.pull(&mut l, &mut r, false);
            if k == 0 {
                break;
            }
            out.extend_from_slice(&l[..k]);
        }
        assert!(s.is_passthrough());
        out.extend_from_slice(&x[i..i + 2000]);
        // no jumps larger than a sine step allows
        let max_step = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
        assert!(max_step < 0.05, "max step {max_step}");
    }
}
