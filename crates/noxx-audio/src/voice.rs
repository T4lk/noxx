//! The audio-thread side of one track: ring buffer → (WSOLA tempo) → rubato resampler to the device
//! rate (tape speed folded into the ratio) → gain envelopes.

use crate::TrackId;
use crate::decode::VoiceShared;
use crate::dsp::stretch::Stretch;
use rtrb::Consumer;
use rubato::{
    Resampler, SincFixedOut, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

const CHUNK: usize = 256;
const TMP: usize = 4096;
/// Max tape factor either way (speedPitch 0.5..2 × pitch ±12 st).
const MAX_RELATIVE: f64 = 4.0;
/// Fade used for seeks and replaced tracks.
pub const SHORT_FADE_SECS: f32 = 0.008;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Linear,
    /// sin(k·π/2): the incoming half of an equal-power crossfade
    EqualPowerIn,
    /// cos(k·π/2) when going 1 → 0: the outgoing half
    EqualPowerOut,
}

/// A gain envelope from `from` to `to` over `len` frames.
#[derive(Clone, Copy, Debug)]
pub struct Env {
    from: f32,
    to: f32,
    k: f32,
    dk: f32,
    curve: Curve,
}

impl Env {
    pub fn constant(v: f32) -> Self {
        Env { from: v, to: v, k: 1.0, dk: 0.0, curve: Curve::Linear }
    }
    pub fn ramp(from: f32, to: f32, frames: f32, curve: Curve) -> Self {
        Env { from, to, k: 0.0, dk: 1.0 / frames.max(1.0), curve }
    }
    /// Ramp from the current value.
    pub fn to(&self, to: f32, frames: f32) -> Self {
        Env::ramp(self.value(), to, frames, Curve::Linear)
    }
    pub fn shape(curve: Curve, k: f32) -> f32 {
        match curve {
            Curve::Linear => k,
            Curve::EqualPowerIn => (k * FRAC_PI_2).sin(),
            Curve::EqualPowerOut => 1.0 - (k * FRAC_PI_2).cos(),
        }
    }
    #[inline]
    pub fn value(&self) -> f32 {
        self.from + (self.to - self.from) * Self::shape(self.curve, self.k.min(1.0))
    }
    #[inline]
    pub fn next(&mut self) -> f32 {
        let v = self.value();
        if self.k < 1.0 {
            self.k += self.dk;
            // snap the f32 accumulation: `frames` steps always end exactly at 1
            if self.k > 1.0 - 0.5 * self.dk {
                self.k = 1.0;
            }
        }
        v
    }
    pub fn done(&self) -> bool {
        self.k >= 1.0
    }
    pub fn target(&self) -> f32 {
        self.to
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Ok,
    Underrun,
    Exhausted,
}

pub struct VoiceRt {
    pub uid: u64,
    pub id: TrackId,
    pub shared: Arc<VoiceShared>,
    cons: Consumer<f32>,
    pub generation: u64,
    pub src_rate: u32,
    dev_rate: u32,
    pub base_pos: f64,
    consumed: u64,
    stretch: Stretch,
    rs: SincFixedOut<f32>,
    tape: f64,
    staged: [Vec<f32>; 2],
    staged_len: usize,
    rs_out: [Vec<f32>; 2],
    out_rd: usize,
    out_len: usize,
    tmp: [Vec<f32>; 2],
    /// output frames the real (non-padding) resampler input is worth, at the ratio it was staged with
    expected_out: f64,
    /// output frames delivered since the last reset (after the delay trim)
    produced_out: u64,
    /// the source is done: stop after `expected_out` frames
    draining: bool,
    exhausted: bool,
    /// crossfade / replace envelope
    pub env: Env,
    /// seek dip envelope
    seek_env: Env,
    pending_seek: Option<(Consumer<f32>, f64, u64)>,
    pub duration_hint: Option<f64>,
}

impl Drop for VoiceRt {
    fn drop(&mut self) {
        self.shared.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn make_resampler(src: u32, dev: u32, tape: f64) -> SincFixedOut<f32> {
    let params = SincInterpolationParameters {
        sinc_len: 128,
        f_cutoff: 0.95,
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 128,
        window: WindowFunction::BlackmanHarris2,
    };
    let base = dev as f64 / src as f64;
    let mut rs = SincFixedOut::<f32>::new(base, MAX_RELATIVE, params, CHUNK, 2).expect("resampler");
    apply_tape(&mut rs, src, dev, tape, false);
    rs
}

/// Fold the tape factor into the resampler ratio. Needed after every `reset()` too: rubato's
/// `reset` puts the ratio back to the one given to `new` (no tape), which played a track at
/// normal speed after a seek while the voice still believed it was at the tape speed.
fn apply_tape(rs: &mut SincFixedOut<f32>, src: u32, dev: u32, tape: f64, ramp: bool) {
    let base = dev as f64 / src as f64;
    let _ = rs.set_resample_ratio(base / tape.clamp(1.0 / MAX_RELATIVE, MAX_RELATIVE), ramp);
}

impl VoiceRt {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        uid: u64,
        id: TrackId,
        shared: Arc<VoiceShared>,
        cons: Consumer<f32>,
        src_rate: u32,
        dev_rate: u32,
        base_pos: f64,
        tempo: f64,
        tape: f64,
    ) -> Self {
        let rs = make_resampler(src_rate, dev_rate, tape);
        let in_max = rs.input_frames_max();
        let out_max = rs.output_frames_max();
        let mut stretch = Stretch::new(src_rate);
        stretch.set_tempo(tempo);
        VoiceRt {
            uid,
            id,
            shared,
            cons,
            generation: 0,
            src_rate,
            dev_rate,
            base_pos,
            consumed: 0,
            stretch,
            rs,
            tape,
            staged: [vec![0.0; in_max], vec![0.0; in_max]],
            staged_len: 0,
            rs_out: [vec![0.0; out_max], vec![0.0; out_max]],
            out_rd: 0,
            out_len: 0,
            tmp: [vec![0.0; TMP], vec![0.0; TMP]],
            expected_out: 0.0,
            produced_out: 0,
            draining: false,
            exhausted: false,
            env: Env::constant(1.0),
            seek_env: Env::constant(1.0),
            pending_seek: None,
            duration_hint: None,
        }
    }

    /// Source position (seconds) of what is being played.
    pub fn position(&self) -> f64 {
        self.base_pos + self.consumed as f64 / self.src_rate as f64
    }

    pub fn duration(&self) -> Option<f64> {
        self.shared.duration().or(self.duration_hint)
    }

    /// Something decoded is waiting (or the stream already ended): ready to start.
    pub fn is_ready(&self) -> bool {
        self.cons.slots() >= 2 * 2048 || self.shared.is_eof(self.generation)
    }

    pub fn has_pending_seek(&self) -> bool {
        self.pending_seek.is_some()
    }

    /// Playback speed relative to the source (tempo × tape).
    pub fn set_rate(&mut self, tempo: f64, tape: f64) {
        self.stretch.set_tempo(tempo);
        if tape != self.tape {
            self.tape = tape;
            apply_tape(&mut self.rs, self.src_rate, self.dev_rate, tape, true);
        }
    }

    /// Rebuild for a new device rate (allocates; call off the audio thread).
    pub fn set_dev_rate(&mut self, dev_rate: u32) {
        if dev_rate == self.dev_rate {
            return;
        }
        self.dev_rate = dev_rate;
        self.rs = make_resampler(self.src_rate, dev_rate, self.tape);
        let (in_max, out_max) = (self.rs.input_frames_max(), self.rs.output_frames_max());
        self.staged = [vec![0.0; in_max], vec![0.0; in_max]];
        self.rs_out = [vec![0.0; out_max], vec![0.0; out_max]];
        self.reset_pipeline();
    }

    fn reset_pipeline(&mut self) {
        self.stretch.reset();
        self.rs.reset();
        apply_tape(&mut self.rs, self.src_rate, self.dev_rate, self.tape, false);
        self.staged_len = 0;
        self.out_rd = 0;
        self.out_len = 0;
        self.expected_out = 0.0;
        self.produced_out = 0;
        self.draining = false;
        self.exhausted = false;
    }

    /// Seek: switch to a fresh ring (filled from `base_pos` by the decoder). With `fade` the old audio
    /// dips out first (8 ms) and the new one fades in.
    pub fn seek(&mut self, cons: Consumer<f32>, base_pos: f64, generation: u64, fade: bool) {
        if fade {
            self.pending_seek = Some((cons, base_pos, generation));
            self.seek_env = self.seek_env.to(0.0, SHORT_FADE_SECS * self.dev_rate as f32);
        } else {
            self.apply_seek(cons, base_pos, generation);
            self.seek_env = Env::constant(1.0);
        }
    }

    fn apply_seek(&mut self, cons: Consumer<f32>, base_pos: f64, generation: u64) {
        self.cons = cons;
        self.base_pos = base_pos;
        self.generation = generation;
        self.consumed = 0;
        self.reset_pipeline();
    }

    fn ring_eof(&self) -> bool {
        // eof first (acquire), then emptiness: everything pushed before the flag is visible
        self.shared.is_eof(self.generation) && self.cons.slots() < 2
    }

    /// Read up to `max` frames from the ring into `tmp`.
    fn read_ring(&mut self, max: usize) -> usize {
        let avail = (self.cons.slots() / 2).min(max).min(TMP);
        if avail == 0 {
            return 0;
        }
        if let Ok(chunk) = self.cons.read_chunk(avail * 2) {
            let (a, b) = chunk.as_slices();
            let mut i = 0;
            for pair in a.chunks_exact(2).chain(b.chunks_exact(2)) {
                self.tmp[0][i] = pair[0];
                self.tmp[1][i] = pair[1];
                i += 1;
            }
            chunk.commit_all();
            self.consumed += avail as u64;
            avail
        } else {
            0
        }
    }

    /// Source frames (after the tempo stage) into `staged[from..to]`.
    fn source_pull(&mut self, from: usize, to: usize) -> usize {
        if self.stretch.is_passthrough() {
            let k = self.read_ring(to - from);
            for c in 0..2 {
                self.staged[c][from..from + k].copy_from_slice(&self.tmp[c][..k]);
            }
            return k;
        }
        loop {
            let eof = self.ring_eof();
            let [sl, sr] = &mut self.staged;
            let k = self.stretch.pull(&mut sl[from..to], &mut sr[from..to], eof);
            if k > 0 || eof {
                return k;
            }
            let w = self.stretch.wants();
            if w == 0 {
                return 0;
            }
            let got = self.read_ring(w);
            if got == 0 {
                return 0;
            }
            let [tl, tr] = &self.tmp;
            self.stretch.push(&tl[..got], &tr[..got]);
        }
    }

    /// Render up to `l.len()` frames (overwrites). Returns frames written and the status.
    pub fn fill(&mut self, l: &mut [f32], r: &mut [f32]) -> (usize, Fill) {
        let want = l.len();
        let mut got = 0;
        while got < want {
            if self.out_rd < self.out_len {
                let k = (self.out_len - self.out_rd).min(want - got);
                l[got..got + k].copy_from_slice(&self.rs_out[0][self.out_rd..self.out_rd + k]);
                r[got..got + k].copy_from_slice(&self.rs_out[1][self.out_rd..self.out_rd + k]);
                self.out_rd += k;
                got += k;
                continue;
            }
            if self.draining && self.produced_out as f64 >= self.expected_out.round() {
                self.exhausted = true;
            }
            if self.exhausted {
                return (got, Fill::Exhausted);
            }
            let need = self.rs.input_frames_next();
            let ratio = self.dev_rate as f64 / self.src_rate as f64 / self.tape;
            let before = self.staged_len;
            if !self.draining {
                while self.staged_len < need {
                    let k = self.source_pull(self.staged_len, need);
                    if k == 0 {
                        break;
                    }
                    self.staged_len += k;
                }
                self.expected_out += (self.staged_len - before) as f64 * ratio;
            }
            if self.staged_len < need {
                if !self.draining {
                    let source_done =
                        self.ring_eof() && (self.stretch.is_passthrough() || self.stretch.buffered_input() == 0);
                    if !source_done {
                        return (got, Fill::Underrun);
                    }
                    self.draining = true;
                }
                // pad with silence to flush the resampler's delay line
                for c in 0..2 {
                    self.staged[c][self.staged_len..need].iter_mut().for_each(|v| *v = 0.0);
                }
                self.staged_len = need;
            }
            let res = {
                let ins = [&self.staged[0][..need], &self.staged[1][..need]];
                let [o0, o1] = &mut self.rs_out;
                let mut outs = [&mut o0[..], &mut o1[..]];
                self.rs.process_into_buffer(&ins, &mut outs, None)
            };
            self.staged_len = 0;
            let (_, nout) = match res {
                Ok(v) => v,
                Err(_) => (need, 0),
            };
            self.out_rd = 0;
            self.out_len = nout;
            if self.draining {
                let left = (self.expected_out.round() as u64).saturating_sub(self.produced_out) as usize;
                self.out_len = self.out_rd + left.min(self.out_len - self.out_rd);
            }
            self.produced_out += (self.out_len - self.out_rd) as u64;
        }
        (got, Fill::Ok)
    }

    /// Render and add into the mix with the envelopes applied.
    pub fn mix_into(&mut self, l: &mut [f32], r: &mut [f32], sl: &mut [f32], sr: &mut [f32]) -> (usize, Fill) {
        let n = l.len();
        let mut done = 0;
        let mut status = Fill::Ok;
        while done < n {
            // a pending seek waits for the dip to reach zero, then swaps rings
            let limit = if self.pending_seek.is_some() {
                let left = ((1.0 - self.seek_env.k) / self.seek_env.dk.max(1e-9)).ceil() as usize;
                left.max(1).min(n - done)
            } else {
                n - done
            };
            let (k, st) = self.fill(&mut sl[done..done + limit], &mut sr[done..done + limit]);
            for i in done..done + k {
                let g = self.env.next() * self.seek_env.next();
                l[i] += sl[i] * g;
                r[i] += sr[i] * g;
            }
            done += k;
            if self.pending_seek.is_some() && (self.seek_env.done() || st != Fill::Ok) {
                let (cons, pos, generation) = self.pending_seek.take().unwrap();
                self.apply_seek(cons, pos, generation);
                self.seek_env = Env::ramp(0.0, 1.0, SHORT_FADE_SECS * self.dev_rate as f32, Curve::Linear);
                continue;
            }
            if st != Fill::Ok {
                status = st;
                break;
            }
        }
        (done, status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtrb::RingBuffer;
    use std::sync::atomic::Ordering;

    #[test]
    fn equal_power_crossfade_keeps_power() {
        let n = 1000.0;
        let mut a = Env::ramp(1.0, 0.0, n, Curve::EqualPowerOut);
        let mut b = Env::ramp(0.0, 1.0, n, Curve::EqualPowerIn);
        for _ in 0..1000 {
            let (x, y) = (a.next(), b.next());
            assert!((x * x + y * y - 1.0).abs() < 1e-5);
        }
        assert!(a.done() && b.done());
        assert!(a.value().abs() < 1e-6 && (b.value() - 1.0).abs() < 1e-6);
    }

    fn voice_with(samples: &[f32], src: u32, dev: u32) -> VoiceRt {
        let (mut p, c) = RingBuffer::new(samples.len().max(2));
        let chunk = p.write_chunk_uninit(samples.len()).unwrap();
        chunk.fill_from_iter(samples.iter().copied());
        let shared = VoiceShared::new();
        shared.eof_gen.store(0, Ordering::Release);
        VoiceRt::new(1, 1, shared, c, src, dev, 0.0, 1.0, 1.0)
    }

    #[test]
    fn ring_to_output_keeps_length_and_ends() {
        // 1 s of stereo at 44.1 kHz → ~48000 frames at 48 kHz, then Exhausted
        let n = 44100;
        let mut s = Vec::with_capacity(n * 2);
        for i in 0..n {
            let v = (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / 44100.0).sin() * 0.5;
            s.push(v);
            s.push(-v);
        }
        let mut v = voice_with(&s, 44100, 48000);
        let (mut l, mut r) = (vec![0.0; 512], vec![0.0; 512]);
        let mut total = 0;
        let mut out = vec![];
        loop {
            let (k, st) = v.fill(&mut l, &mut r);
            total += k;
            out.extend_from_slice(&l[..k]);
            assert!(l[..k].iter().zip(&r[..k]).all(|(a, b)| (a + b).abs() < 1e-4));
            if st == Fill::Exhausted {
                break;
            }
            assert_eq!(st, Fill::Ok);
        }
        assert!((total as i64 - 48000).abs() <= 2, "total {total}");
        assert!((v.position() - 1.0).abs() < 1e-9);
        // starts in phase (resampler delay trimmed): first samples are the sine start, not silence
        assert!(out[100].abs() > 0.1);
    }

    #[test]
    fn underrun_when_ring_empty_and_not_eof() {
        let (_p, c) = RingBuffer::<f32>::new(1024);
        let mut v = VoiceRt::new(1, 1, VoiceShared::new(), c, 48000, 48000, 0.0, 1.0, 1.0);
        let (mut l, mut r) = (vec![0.0; 64], vec![0.0; 64]);
        assert_eq!(v.fill(&mut l, &mut r), (0, Fill::Underrun));
    }

    #[test]
    fn tape_speed_shortens() {
        let n = 48000;
        let s: Vec<f32> = (0..n * 2).map(|i| ((i / 2) as f32 * 0.05).sin() * 0.3).collect();
        let mut v = voice_with(&s, 48000, 48000);
        v.set_rate(1.0, 2.0);
        let (mut l, mut r) = (vec![0.0; 500], vec![0.0; 500]);
        let mut total = 0;
        loop {
            let (k, st) = v.fill(&mut l, &mut r);
            total += k;
            if st != Fill::Ok {
                assert_eq!(st, Fill::Exhausted);
                break;
            }
        }
        assert!((total as i64 - 24000).abs() < 300, "total {total}");
    }

    /// A seek resets the resampler; the tape speed must survive it (rubato's `reset` restores the
    /// ratio given to `new`, so tape presets went back to normal speed after a seek / restart).
    #[test]
    fn tape_speed_survives_reset() {
        for (src, dev) in [(48000u32, 48000u32), (44100, 48000)] {
            let n = src as usize;
            let s: Vec<f32> = (0..n * 2).map(|i| ((i / 2) as f32 * 0.05).sin() * 0.3).collect();
            let mut v = voice_with(&s, src, dev);
            v.set_rate(1.0, 1.3);
            v.reset_pipeline();
            let (mut l, mut r) = (vec![0.0; 500], vec![0.0; 500]);
            let mut total = 0;
            loop {
                let (k, st) = v.fill(&mut l, &mut r);
                total += k;
                if st != Fill::Ok {
                    assert_eq!(st, Fill::Exhausted);
                    break;
                }
            }
            let expect = dev as f64 / 1.3;
            assert!((total as f64 - expect).abs() < 0.01 * expect, "{src}->{dev}: {total} vs {expect}");
        }
    }

    /// rubato's `SincFixedOut` output is already aligned to its input (its `output_delay` is
    /// compensated inside): trimming it again started every track 64 frames late into the audio
    /// and cut the last 64 frames, which left a dip at every gapless handoff.
    #[test]
    fn resampler_output_is_aligned() {
        for (src, dev) in [(48000u32, 48000u32), (44100, 48000)] {
            for reset in [false, true] {
                let n = src as usize / 2;
                let mut s = vec![0.0f32; n * 2];
                s[2000] = 1.0;
                s[2001] = 1.0;
                let mut v = voice_with(&s, src, dev);
                if reset {
                    v.reset_pipeline();
                }
                let (mut l, mut r) = (vec![0.0; 480], vec![0.0; 480]);
                let mut out = vec![];
                loop {
                    let (k, st) = v.fill(&mut l, &mut r);
                    out.extend_from_slice(&l[..k]);
                    if st == Fill::Exhausted {
                        break;
                    }
                }
                let peak = out.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0 as f64;
                let ideal = 1000.0 * dev as f64 / src as f64;
                assert!((peak - ideal).abs() <= 1.0, "{src}->{dev} reset={reset}: peak at {peak}, ideal {ideal}");
            }
        }
    }

    /// A track that reaches its end with pitch-keeping speed on must end (it used to spin
    /// forever in the stretcher's drain, inside the audio callback).
    #[test]
    fn ends_with_speed_changed() {
        for tempo in [0.5, 1.35] {
            let n = 48000;
            let samples: Vec<f32> = (0..n * 2).map(|i| ((i / 2) as f32 * 0.05).sin() * 0.5).collect();
            let (mut p, c) = RingBuffer::new(samples.len());
            p.write_chunk_uninit(samples.len()).unwrap().fill_from_iter(samples.iter().copied());
            let shared = VoiceShared::new();
            shared.eof_gen.store(0, Ordering::Release);
            let mut v = VoiceRt::new(1, 1, shared, c, 48000, 48000, 0.0, tempo, 1.0);
            let (mut l, mut r) = (vec![0.0; 480], vec![0.0; 480]);
            let mut total = 0usize;
            for _ in 0..10_000 {
                let (k, st) = v.fill(&mut l, &mut r);
                total += k;
                if st == Fill::Exhausted {
                    let expect = n as f64 / tempo;
                    assert!((total as f64 - expect).abs() < 0.05 * expect, "tempo {tempo}: {total} vs {expect}");
                    break;
                }
                assert_ne!(st, Fill::Underrun, "tempo {tempo}: underrun at {total}");
            }
            assert!(v.exhausted, "tempo {tempo}: never ended ({total} frames)");
        }
    }
}
