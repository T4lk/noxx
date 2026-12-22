//! What the cpal callback runs: voices (current, preloaded next, fading tails) → mix → DSP chain →
//! visualizer tap → volume. Lives behind a mutex shared with the control thread, which only holds it
//! for short, allocation-free-ish updates; heavy work (decoder setup, resamplers, impulse FFTs) is done
//! before taking the lock.

use crate::TrackId;
use crate::dsp::Chain;
use crate::dsp::analyser::FFT_SIZE;
use crate::dsp::convolver::Kernel;
use crate::voice::{Curve, Env, Fill, SHORT_FADE_SECS, VoiceRt};
use parking_lot::Mutex;
use std::sync::Arc;

/// Pause / play fade.
pub const PLAY_FADE_SECS: f32 = 0.010;
/// After a pause the reverb / echo ring out until this quiet (peak, ≈ -80 dBFS)...
const TAIL_FLOOR: f32 = 1e-4;
/// ...for this long,
const TAIL_QUIET_SECS: f32 = 0.25;
/// or at most this long.
const TAIL_MAX_SECS: f32 = 12.0;
/// NeedNext fires this long before the crossfade point (or before the end when gapless).
pub const NEED_NEXT_LEAD_SECS: f64 = 10.0;
const BLOCK: usize = crate::dsp::MAX_BLOCK;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtEvent {
    Started(TrackId),
    Ended(TrackId),
    NeedNext(TrackId),
}

/// The last mono output samples for the visualizers.
pub struct VizRing {
    pub buf: [f32; FFT_SIZE],
    pub pos: usize,
    pub seq: u64,
    /// A longer stretch, for `dsp::bands`.
    long: Box<[f32]>,
    /// Samples written in all.
    pub written: u64,
    pub rate: u32,
}

impl Default for VizRing {
    fn default() -> Self {
        VizRing { buf: [0.0; FFT_SIZE], pos: 0, seq: 0, long: vec![0.0; Self::LONG].into(), written: 0, rate: 48_000 }
    }
}

impl VizRing {
    pub const LONG: usize = 16_384;

    pub fn push(&mut self, s: f32) {
        self.buf[self.pos] = s;
        self.pos = (self.pos + 1) % FFT_SIZE;
        self.long[self.written as usize % Self::LONG] = s;
        self.written += 1;
    }

    /// The samples up to number `end` (oldest first) into `out`.
    pub fn window_at(&self, end: u64, out: &mut [f32]) {
        let n = out.len() as u64;
        for (i, o) in out.iter_mut().enumerate() {
            let at = end + i as u64;
            *o = if at < n { 0.0 } else { self.long[(at - n) as usize % Self::LONG] };
        }
    }

    pub fn ordered(&self) -> [f32; FFT_SIZE] {
        std::array::from_fn(|i| self.buf[(self.pos + i) % FFT_SIZE])
    }
}

pub struct Renderer {
    pub dev_rate: u32,
    pub current: Option<VoiceRt>,
    pub next: Option<VoiceRt>,
    pub fading: Vec<VoiceRt>,
    pub playing: bool,
    /// The last song ended with nothing ready behind it: a next song that shows up now plays
    /// right away (`Control::carry_on`).
    pub ran_out: bool,
    play_env: Env,
    pause_pending: bool,
    /// Paused, but the effect tails still ring out (the chain runs on silence).
    tail: bool,
    tail_frames: usize,
    tail_quiet: usize,
    pub flush_kernel: Option<Kernel>,
    pub chain: Chain,
    vol_target: f32,
    vol: f32,
    pub crossfade: f32,
    pub tempo: f64,
    pub tape: f64,
    pub events: Vec<RtEvent>,
    pub garbage: Vec<VoiceRt>,
    need_next_sent: bool,
    pub underrun: bool,
    viz: Arc<Mutex<VizRing>>,
    ml: Vec<f32>,
    mr: Vec<f32>,
    sl: Vec<f32>,
    sr: Vec<f32>,
}

impl Renderer {
    pub fn new(dev_rate: u32, viz: Arc<Mutex<VizRing>>) -> Self {
        viz.lock().rate = dev_rate;
        Renderer {
            dev_rate,
            current: None,
            next: None,
            fading: Vec::with_capacity(16),
            playing: false,
            ran_out: false,
            play_env: Env::constant(0.0),
            pause_pending: false,
            tail: false,
            tail_frames: 0,
            tail_quiet: 0,
            flush_kernel: None,
            chain: Chain::new(dev_rate, Kernel::reverb(dev_rate as f32)),
            vol_target: 0.8f32.powi(3),
            vol: 0.8f32.powi(3),
            crossfade: 4.0,
            tempo: 1.0,
            tape: 1.0,
            events: Vec::with_capacity(64),
            garbage: Vec::with_capacity(16),
            need_next_sent: false,
            underrun: false,
            viz,
            ml: vec![0.0; BLOCK],
            mr: vec![0.0; BLOCK],
            sl: vec![0.0; BLOCK],
            sr: vec![0.0; BLOCK],
        }
    }

    fn short_fade(&self) -> f32 {
        SHORT_FADE_SECS * self.dev_rate as f32
    }

    /// Gain applied after everything (player volume, already cubed).
    pub fn set_volume(&mut self, gain: f32) {
        self.vol_target = gain.max(0.0);
    }

    pub fn play(&mut self) {
        self.playing = true;
        self.pause_pending = false;
        // a tail still ringing just carries on under the music
        self.tail = false;
        self.flush_kernel = None;
        self.play_env = self.play_env.to(1.0, PLAY_FADE_SECS * self.dev_rate as f32);
    }

    /// Playing and not on the way to a pause.
    pub fn wants_play(&self) -> bool {
        self.playing && !self.pause_pending
    }

    /// Fade the music out, then stop advancing it. Reverb / echo ring out on their own first;
    /// with a kernel they are flushed once they have died away (user pause, fx.js `flushEffects`).
    pub fn pause(&mut self, flush: Option<Kernel>) {
        self.ran_out = false;
        if !self.playing {
            if let Some(k) = flush {
                if self.tail {
                    self.flush_kernel = Some(k);
                } else {
                    self.chain.flush(k);
                }
            }
            return;
        }
        self.pause_pending = true;
        if flush.is_some() {
            self.flush_kernel = flush;
        }
        self.play_env = self.play_env.to(0.0, PLAY_FADE_SECS * self.dev_rate as f32);
    }

    /// Stop at once, without the fade: the device it would be heard on is gone.
    pub fn halt(&mut self) {
        self.playing = false;
        self.pause_pending = false;
        self.play_env = Env::constant(0.0);
    }

    /// Make `v` the current track; the old one fades out quickly (no Ended event).
    pub fn replace_current(&mut self, v: Option<VoiceRt>) {
        if let Some(mut old) = self.current.take() {
            if self.playing {
                old.env = old.env.to(0.0, self.short_fade());
                self.fading.push(old);
            } else {
                self.garbage.push(old);
            }
        }
        if let Some(mut v) = v {
            v.set_rate(self.tempo, self.tape);
            v.env = Env::constant(1.0);
            self.events.push(RtEvent::Started(v.id));
            self.current = Some(v);
            self.chain.reset_normalizer();
        }
        self.need_next_sent = false;
        self.underrun = false;
        self.ran_out = false;
    }

    pub fn set_next(&mut self, v: Option<VoiceRt>) {
        if let Some(old) = self.next.take() {
            self.garbage.push(old);
        }
        if let Some(mut v) = v {
            v.set_rate(self.tempo, self.tape);
            self.next = Some(v);
        }
    }

    pub fn set_rate(&mut self, tempo: f64, tape: f64) {
        self.tempo = tempo;
        self.tape = tape;
        for v in self.current.iter_mut().chain(self.next.iter_mut()).chain(self.fading.iter_mut()) {
            v.set_rate(tempo, tape);
        }
    }

    /// Real-time playback rate (source seconds per second).
    fn speed(&self) -> f64 {
        self.tempo * self.tape
    }

    pub fn position(&self) -> Option<(TrackId, f64, Option<f64>)> {
        self.current.as_ref().map(|v| (v.id, v.position(), v.duration()))
    }

    fn check_transitions(&mut self) {
        let Some(cur) = self.current.as_ref() else { return };
        let Some(dur) = cur.duration() else {
            // unknown length: ask for the next track once the whole stream is decoded
            if !self.need_next_sent && cur.shared.is_eof(cur.generation) {
                self.need_next_sent = true;
                self.events.push(RtEvent::NeedNext(cur.id));
            }
            return;
        };
        let pos = cur.position();
        let remaining = dur - pos;
        let x = self.crossfade.max(0.0) as f64;
        if !self.need_next_sent && remaining <= x + NEED_NEXT_LEAD_SECS {
            self.need_next_sent = true;
            self.events.push(RtEvent::NeedNext(cur.id));
        }
        if x > 0.0
            && dur > x + 1.0
            && remaining <= x
            && !cur.has_pending_seek()
            && self.next.as_ref().is_some_and(|n| n.is_ready())
        {
            // crossfade: equal-power over what is left of this track (in real time)
            let real = (remaining.max(0.05) / self.speed()) as f32;
            let frames = real * self.dev_rate as f32;
            let mut old = self.current.take().unwrap();
            old.env = Env::ramp(old.env.value(), 0.0, frames, Curve::EqualPowerOut);
            self.events.push(RtEvent::Ended(old.id));
            self.fading.push(old);
            let mut new = self.next.take().unwrap();
            new.env = Env::ramp(0.0, 1.0, frames, Curve::EqualPowerIn);
            self.events.push(RtEvent::Started(new.id));
            self.current = Some(new);
            self.need_next_sent = false;
            self.chain.reset_normalizer();
        }
    }

    /// Render `l.len()` frames of planar stereo (overwrites).
    pub fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        let mut off = 0;
        while off < l.len() {
            let n = (l.len() - off).min(BLOCK);
            self.render_block(&mut l[off..off + n], &mut r[off..off + n]);
            off += n;
        }
    }

    fn render_block(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len();
        l.fill(0.0);
        r.fill(0.0);
        if !self.playing {
            if self.tail {
                self.render_tail(l, r);
            }
            Self::tap_viz(&self.viz, l, r);
            return;
        }
        self.check_transitions();
        let (ml, mr) = (&mut self.ml[..n], &mut self.mr[..n]);
        ml.fill(0.0);
        mr.fill(0.0);
        let (sl, sr) = (&mut self.sl[..n], &mut self.sr[..n]);

        // current track, continuing gaplessly into the preloaded one
        let mut off = 0;
        let mut starved = false;
        let mut queue_ended = false;
        while off < n {
            let Some(cur) = self.current.as_mut() else { break };
            let (k, st) = cur.mix_into(&mut ml[off..], &mut mr[off..], &mut sl[off..], &mut sr[off..]);
            off += k;
            match st {
                Fill::Ok => {}
                Fill::Underrun => {
                    starved = true;
                    break;
                }
                Fill::Exhausted => {
                    let old = self.current.take().unwrap();
                    self.events.push(RtEvent::Ended(old.id));
                    self.garbage.push(old);
                    self.need_next_sent = false;
                    if let Some(mut next) = self.next.take() {
                        next.env = Env::constant(1.0);
                        self.events.push(RtEvent::Started(next.id));
                        self.current = Some(next);
                        self.chain.reset_normalizer();
                    } else {
                        // nothing queued: stop, letting the effect tails ring out
                        self.playing = false;
                        self.play_env = Env::constant(0.0);
                        self.ran_out = true;
                        queue_ended = true;
                        break;
                    }
                }
            }
        }
        self.underrun = starved;

        // fading tails (crossfade, replaced tracks)
        let mut i = 0;
        while i < self.fading.len() {
            let v = &mut self.fading[i];
            let (_, st) = v.mix_into(ml, mr, sl, sr);
            if st == Fill::Exhausted || (v.env.done() && v.env.target() == 0.0) {
                let v = self.fading.swap_remove(i);
                self.garbage.push(v);
            } else {
                i += 1;
            }
        }

        // the pause/play fade goes on the music before the effects, so a pause leaves the
        // reverb / echo of what just played ringing instead of cutting it off
        for i in 0..n {
            let g = self.play_env.next();
            ml[i] *= g;
            mr[i] *= g;
        }
        let playing = self.playing;
        self.chain.process(ml, mr, playing);
        Self::tap_viz(&self.viz, ml, mr);
        apply_volume(&mut self.vol, self.vol_target, self.dev_rate, ml, mr, l, r);
        if self.pause_pending && self.play_env.done() {
            self.pause_pending = false;
            self.playing = false;
            self.start_tail();
        } else if queue_ended {
            self.start_tail();
        }
    }

    /// Just stopped: ring the effects out when there are any, else flush right away.
    fn start_tail(&mut self) {
        self.tail_frames = 0;
        self.tail_quiet = 0;
        self.tail = self.chain.has_tail();
        if !self.tail {
            if let Some(k) = self.flush_kernel.take() {
                self.chain.flush(k);
            }
        }
    }

    /// Paused: feed the chain silence so reverb / echo die away naturally.
    fn render_tail(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len();
        let (ml, mr) = (&mut self.ml[..n], &mut self.mr[..n]);
        ml.fill(0.0);
        mr.fill(0.0);
        self.chain.process(ml, mr, false);
        apply_volume(&mut self.vol, self.vol_target, self.dev_rate, ml, mr, l, r);
        let peak = ml.iter().chain(mr.iter()).fold(0.0f32, |a, v| a.max(v.abs()));
        self.tail_frames += n;
        self.tail_quiet = if peak < TAIL_FLOOR { self.tail_quiet + n } else { 0 };
        let rate = self.dev_rate as f32;
        if self.tail_quiet as f32 >= TAIL_QUIET_SECS * rate || self.tail_frames as f32 >= TAIL_MAX_SECS * rate || !self.chain.has_tail() {
            self.tail = false;
            if let Some(k) = self.flush_kernel.take() {
                self.chain.flush(k);
            }
        }
    }

    fn tap_viz(viz: &Mutex<VizRing>, l: &[f32], r: &[f32]) {
        if let Some(mut v) = viz.try_lock() {
            for i in 0..l.len() {
                v.push(0.5 * (l[i] + r[i]));
            }
            v.seq = v.seq.wrapping_add(1);
        }
    }
}

/// Volume (smoothed, τ ≈ 5 ms) from the mix into the output.
fn apply_volume(vol: &mut f32, target: f32, rate: u32, ml: &[f32], mr: &[f32], l: &mut [f32], r: &mut [f32]) {
    let kv = 1.0 - (-1.0 / (0.005 * rate as f32)).exp();
    for i in 0..l.len() {
        *vol += (target - *vol) * kv;
        l[i] = ml[i] * *vol;
        r[i] = mr[i] * *vol;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::VoiceShared;
    use rtrb::RingBuffer;
    use std::sync::atomic::Ordering;

    fn voice(uid: u64, secs: f64, value: f32) -> VoiceRt {
        let rate = 48000u32;
        let frames = (secs * rate as f64) as usize;
        let (mut p, c) = RingBuffer::new(frames * 2 + 2);
        let chunk = p.write_chunk_uninit(frames * 2).unwrap();
        chunk.fill_from_iter(std::iter::repeat_n(value, frames * 2));
        let shared = VoiceShared::new();
        shared.set_duration(secs);
        shared.eof_gen.store(0, Ordering::Release);
        VoiceRt::new(uid, uid, shared, c, rate, rate, 0.0, 1.0, 1.0)
    }

    fn renderer() -> Renderer {
        let mut r = Renderer::new(48000, Arc::new(Mutex::new(VizRing::default())));
        r.set_volume(1.0);
        r
    }

    fn run(r: &mut Renderer, secs: f64) -> Vec<f32> {
        let mut out = vec![];
        let (mut l, mut rr) = (vec![0.0; 480], vec![0.0; 480]);
        for _ in 0..(secs * 100.0) as usize {
            r.render(&mut l, &mut rr);
            out.extend_from_slice(&l);
        }
        out
    }

    #[test]
    fn gapless_handoff() {
        let mut r = renderer();
        r.crossfade = 0.0;
        r.replace_current(Some(voice(1, 0.5, 0.25)));
        r.set_next(Some(voice(2, 0.5, 0.5)));
        r.play();
        let out = run(&mut r, 1.2);
        // after the 10 ms fade-in: 0.25 until 0.5 s, then 0.5 straight away, then silence
        assert!((out[24000 - 300] - 0.25).abs() < 2e-3);
        assert!((out[24000 + 300] - 0.5).abs() < 2e-3, "{}", out[24000 + 300]);
        // no gap at the boundary (band-limited step, never near zero)
        assert!(out[23900..24100].iter().all(|v| *v > 0.2), "gap at the handoff");
        assert!(out[48000 + 100].abs() < 1e-6);
        assert_eq!(
            r.events,
            vec![RtEvent::Started(1), RtEvent::NeedNext(1), RtEvent::Ended(1), RtEvent::Started(2), RtEvent::NeedNext(2), RtEvent::Ended(2)]
        );
        assert!(!r.playing);
    }

    #[test]
    fn crossfade_overlaps_with_equal_power() {
        let mut r = renderer();
        r.crossfade = 1.0;
        r.replace_current(Some(voice(1, 3.0, 0.5)));
        r.set_next(Some(voice(2, 3.0, 0.5)));
        r.play();
        let out = run(&mut r, 2.5);
        // the crossfade starts at 2.0 s and lasts 1 s: halfway both are at √½ → sum 0.5·√2
        let mid = out[(2.5 * 48000.0) as usize - 5];
        assert!((mid - 0.5 * 2f32.sqrt()).abs() < 0.01, "mid {mid}");
        assert!(r.events.contains(&RtEvent::Ended(1)));
        assert_eq!(r.current.as_ref().unwrap().id, 2);
        let started = r.events.iter().position(|e| *e == RtEvent::Started(2)).unwrap();
        let ended = r.events.iter().position(|e| *e == RtEvent::Ended(1)).unwrap();
        assert!(ended < started);
    }

    #[test]
    fn pause_fades_and_stops_advancing() {
        let mut r = renderer();
        r.replace_current(Some(voice(1, 2.0, 0.5)));
        r.play();
        run(&mut r, 0.2);
        r.pause(None);
        let out = run(&mut r, 0.05);
        assert!(out[0] > 0.4 && out[0] <= 0.5);
        assert!(out[480 * 2..].iter().all(|v| *v == 0.0));
        let p = r.position().unwrap().1;
        run(&mut r, 0.3);
        assert_eq!(r.position().unwrap().1, p);
    }

    #[test]
    fn pause_lets_effects_ring_out() {
        use crate::dsp::{AudioFx, DspSettings};
        let mut r = renderer();
        r.chain.set(&DspSettings { audio: AudioFx { reverb: 80.0, echo: 50.0, ..Default::default() }, ..Default::default() });
        r.replace_current(Some(voice(1, 4.0, 0.5)));
        r.play();
        run(&mut r, 1.0);
        r.pause(Some(Kernel::reverb(48000.0)));
        run(&mut r, 0.05);
        let p = r.position().unwrap().1;
        // well after the 10 ms fade the echo / reverb still sound, but the track stays put
        let ring = run(&mut r, 0.3);
        assert!(ring.iter().any(|v| v.abs() > 1e-3), "tail cut off");
        assert_eq!(r.position().unwrap().1, p);
        // and they die away, after which nothing renders
        run(&mut r, 13.0);
        assert!(!r.tail);
        assert!(run(&mut r, 0.1).iter().all(|v| *v == 0.0));
        assert_eq!(r.position().unwrap().1, p);
    }

    #[test]
    fn volume_scales_output() {
        let mut r = renderer();
        r.set_volume(0.5f32.powi(3));
        r.replace_current(Some(voice(1, 2.0, 0.5)));
        r.play();
        let out = run(&mut r, 0.5);
        assert!((out[20000] - 0.5 * 0.125).abs() < 1e-4);
    }
}
