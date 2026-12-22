//! One decoder thread per track: symphonia demux + decode → stereo f32 (interleaved, source rate) →
//! lock-free ring buffer read by the audio callback.

use crate::{Input, ReadSeek};
use rtrb::{Consumer, Producer, RingBuffer};
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use symphonia::core::audio::{SampleBuffer, SignalSpec};
use symphonia::core::codecs::{CODEC_TYPE_NULL, CODEC_TYPE_OPUS, Decoder, DecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::{Time, TimeBase};

/// Ring size in seconds of source audio.
pub const RING_SECS: f64 = 1.5;
pub const NO_EOF: u64 = u64::MAX;

pub fn ring_capacity(src_rate: u32) -> usize {
    ((src_rate as f64 * RING_SECS) as usize * 2).max(4096)
}

/// State shared by a decoder thread, the control thread and the audio callback.
pub struct VoiceShared {
    /// Generation (bumped by every seek) whose stream has been fully decoded; `NO_EOF` otherwise.
    pub eof_gen: AtomicU64,
    /// Seconds as f64 bits; NaN = unknown.
    pub duration: AtomicU64,
    pub stop: AtomicBool,
}

impl VoiceShared {
    pub fn new() -> Arc<Self> {
        Arc::new(VoiceShared {
            eof_gen: AtomicU64::new(NO_EOF),
            duration: AtomicU64::new(f64::NAN.to_bits()),
            stop: AtomicBool::new(false),
        })
    }
    pub fn duration(&self) -> Option<f64> {
        let d = f64::from_bits(self.duration.load(Ordering::Relaxed));
        if d.is_finite() && d > 0.0 { Some(d) } else { None }
    }
    pub fn set_duration(&self, d: f64) {
        self.duration.store(d.to_bits(), Ordering::Relaxed);
    }
    pub fn is_eof(&self, generation: u64) -> bool {
        self.eof_gen.load(Ordering::Acquire) == generation
    }
}

pub enum DecCmd {
    Seek { pos: f64, prod: Producer<f32>, generation: u64 },
}

pub enum DecMsg {
    Ready { cons: Consumer<f32>, src_rate: u32, seekable: bool },
    Error(String),
}

struct StreamSource {
    inner: Arc<parking_lot::Mutex<Box<dyn ReadSeek>>>,
    len: Option<u64>,
    seekable: bool,
    /// Reported as unseekable while the container is probed (see `open`).
    probing: Arc<AtomicBool>,
}

impl Read for StreamSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.lock().read(buf)
    }
}
impl Seek for StreamSource {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.lock().seek(pos)
    }
}
impl MediaSource for StreamSource {
    fn is_seekable(&self) -> bool {
        self.seekable && !self.probing.load(Ordering::Relaxed)
    }
    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

/// Stereo downmix weights for each source channel (Web Audio "speakers" rules: centre and surrounds at
/// √½, LFE dropped).
fn downmix_weights(spec: &SignalSpec) -> Vec<(f32, f32)> {
    use symphonia::core::audio::Channels as C;
    let n = spec.channels.count();
    match n {
        1 => return vec![(1.0, 1.0)],
        2 => return vec![(1.0, 0.0), (0.0, 1.0)],
        _ => {}
    }
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let mut w: Vec<(f32, f32)> = spec
        .channels
        .iter()
        .map(|c| {
            if c == C::FRONT_LEFT || c == C::FRONT_LEFT_WIDE {
                (1.0, 0.0)
            } else if c == C::FRONT_RIGHT || c == C::FRONT_RIGHT_WIDE {
                (0.0, 1.0)
            } else if c == C::FRONT_CENTRE {
                (h, h)
            } else if c == C::LFE1 || c == C::LFE2 {
                (0.0, 0.0)
            } else if c == C::SIDE_LEFT || c == C::REAR_LEFT || c == C::FRONT_LEFT_CENTRE || c == C::REAR_LEFT_CENTRE {
                (h, 0.0)
            } else if c == C::SIDE_RIGHT || c == C::REAR_RIGHT || c == C::FRONT_RIGHT_CENTRE || c == C::REAR_RIGHT_CENTRE {
                (0.0, h)
            } else {
                (h * 0.5, h * 0.5)
            }
        })
        .collect();
    if w.len() != n {
        // channel map without positions: alternate left/right
        w = (0..n).map(|i| if i % 2 == 0 { (1.0, 0.0) } else { (0.0, 1.0) }).collect();
    }
    w
}

/// A damaged float file can hold samples that are no number, or absurdly loud ones. One of
/// them would stay in the filters and the echo and mute everything played after it.
fn sane(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-8.0, 8.0) } else { 0.0 }
}

pub fn to_stereo(interleaved: &[f32], weights: &[(f32, f32)], out: &mut Vec<f32>) {
    out.clear();
    let ch = weights.len().max(1);
    for frame in interleaved.chunks_exact(ch) {
        let (mut l, mut r) = (0.0, 0.0);
        for (x, (wl, wr)) in frame.iter().zip(weights) {
            let x = sane(*x);
            l += x * wl;
            r += x * wr;
        }
        out.push(l);
        out.push(r);
    }
}

pub struct Opened {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    pub src_rate: u32,
    tb: TimeBase,
    pub duration: Option<f64>,
    pub seekable: bool,
}

pub fn open(input: Input) -> Result<Opened, String> {
    let mut hint = Hint::new();
    let probe = |hint: &Hint, source: Box<dyn MediaSource>| {
        let mss = MediaSourceStream::new(source, MediaSourceStreamOptions { buffer_len: 256 * 1024 });
        let fmt_opts = FormatOptions { enable_gapless: true, ..Default::default() };
        symphonia::default::get_probe()
            .format(hint, mss, &fmt_opts, &MetadataOptions::default())
            .map_err(|e| format!("unsupported or unreadable audio: {e}"))
    };
    let (probed, seekable) = match input {
        Input::File(path) => {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                hint.with_extension(ext);
            }
            let f = std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            (probe(&hint, Box::new(f))?, true)
        }
        Input::Stream { reader, len, ext_hint, seekable } => {
            let ext = ext_hint.as_deref().map(|e| e.trim_start_matches('.').to_ascii_lowercase());
            if let Some(ext) = ext.as_deref() {
                hint.with_extension(ext);
            }
            // A seekable MP4 is probed by walking every top-level atom to the end of the file,
            // which over HTTP is a ranged request per fragment before the first sound (a
            // fragmented YouTube m4a: the whole file). Probed as a stream it stops at the
            // first fragment; seeking works as usual afterwards. MP4s with the index at the
            // end only open the slow way, so those are probed again.
            let inner = Arc::new(parking_lot::Mutex::new(reader));
            // NOXX_PROBE_SEEKABLE=1: the old, slow way (for comparing in tests/playback_timing.rs).
            let mp4 = seekable
                && matches!(ext.as_deref(), Some("m4a" | "mp4" | "aac" | "m4b"))
                && std::env::var_os("NOXX_PROBE_SEEKABLE").is_none();
            let probing = Arc::new(AtomicBool::new(mp4));
            let src = StreamSource { inner: inner.clone(), len, seekable, probing: probing.clone() };
            let probed = match probe(&hint, Box::new(src)) {
                Err(e) if mp4 => {
                    log::debug!("mp4 stream probe failed ({e}), probing it seekable");
                    probing.store(false, Ordering::Relaxed);
                    inner.lock().seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
                    let src = StreamSource { inner, len, seekable, probing: probing.clone() };
                    probe(&hint, Box::new(src))?
                }
                r => r?,
            };
            probing.store(false, Ordering::Relaxed);
            (probed, seekable)
        }
    };
    let format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
        .or_else(|| format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL))
        .ok_or_else(|| "no audio track".to_string())?;
    if track.codec_params.codec == CODEC_TYPE_OPUS {
        return Err("Opus audio is not supported".into());
    }
    let decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("unsupported codec: {e}"))?;
    let src_rate = track.codec_params.sample_rate.ok_or("unknown sample rate")?;
    let tb = track.codec_params.time_base.unwrap_or(TimeBase::new(1, src_rate));
    let duration = track.codec_params.n_frames.map(|n| {
        let t = tb.calc_time(n);
        t.seconds as f64 + t.frac
    });
    let track_id = track.id;
    Ok(Opened { format, decoder, track_id, src_rate, tb, duration, seekable })
}

fn ts_of(tb: TimeBase, secs: f64) -> u64 {
    // ts = secs / (numer / denom)
    (secs * tb.denom as f64 / tb.numer as f64).max(0.0) as u64
}

enum Flow {
    Ok,
    Cmd(DecCmd),
    Stop,
}

struct Run {
    o: Opened,
    prod: Producer<f32>,
    generation: u64,
    cmds: flume::Receiver<DecCmd>,
    shared: Arc<VoiceShared>,
    /// drop decoded audio before this timestamp (accurate seek / start offset)
    skip_until: u64,
    sample_buf: Option<SampleBuffer<f32>>,
    weights: Vec<(f32, f32)>,
    spec: Option<SignalSpec>,
    stereo: Vec<f32>,
}

impl Run {
    fn push(&mut self, mut data: &[f32]) -> Flow {
        while !data.is_empty() {
            if self.shared.stop.load(Ordering::Relaxed) {
                return Flow::Stop;
            }
            if let Ok(cmd) = self.cmds.try_recv() {
                return Flow::Cmd(cmd);
            }
            let free = self.prod.slots() & !1;
            if free == 0 {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            let k = free.min(data.len());
            if let Ok(chunk) = self.prod.write_chunk_uninit(k) {
                chunk.fill_from_iter(data[..k].iter().copied());
            }
            data = &data[k..];
        }
        Flow::Ok
    }

    fn seek(&mut self, pos: f64) -> Result<(), String> {
        if !self.o.seekable {
            return Err("stream is not seekable".into());
        }
        let seeked = self
            .o
            .format
            .seek(SeekMode::Accurate, SeekTo::Time { time: Time::from(pos.max(0.0)), track_id: Some(self.o.track_id) })
            .map_err(|e| e.to_string())?;
        self.o.decoder.reset();
        self.skip_until = seeked.required_ts;
        Ok(())
    }

    /// Decode one packet into the ring. Ok(false) = end of stream.
    fn step(&mut self) -> Result<Option<Flow>, String> {
        let packet = match self.o.format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(SymError::ResetRequired) => {
                self.o.decoder.reset();
                return Ok(Some(Flow::Ok));
            }
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != self.o.track_id {
            return Ok(Some(Flow::Ok));
        }
        let ts = packet.ts();
        let decoded = match self.o.decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymError::DecodeError(e)) => {
                log::debug!("decode error (skipped): {e}");
                return Ok(Some(Flow::Ok));
            }
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let spec = *decoded.spec();
        let frames = decoded.frames();
        if frames == 0 {
            return Ok(Some(Flow::Ok));
        }
        if self.spec != Some(spec) {
            self.weights = downmix_weights(&spec);
            self.spec = Some(spec);
            self.sample_buf = None;
        }
        let need = decoded.capacity() as u64;
        if self.sample_buf.as_ref().is_none_or(|b| (b.capacity() as u64) < need * spec.channels.count() as u64) {
            self.sample_buf = Some(SampleBuffer::new(need, spec));
        }
        let sb = self.sample_buf.as_mut().unwrap();
        sb.copy_interleaved_ref(decoded);
        let ch = spec.channels.count().max(1);
        let mut samples = sb.samples();
        // accurate seek: drop the frames before the target
        if ts + (frames as u64) <= self.skip_until {
            return Ok(Some(Flow::Ok));
        }
        if ts < self.skip_until {
            let skip = (self.skip_until - ts) as usize;
            samples = &samples[(skip * ch).min(samples.len())..];
        }
        let mut stereo = std::mem::take(&mut self.stereo);
        to_stereo(samples, &self.weights, &mut stereo);
        let flow = self.push(&stereo);
        self.stereo = stereo;
        Ok(Some(flow))
    }
}

/// Decoder thread body. `ready` sends the consumer back once the stream is open.
pub fn run(
    input: Input,
    start_at: f64,
    // where a non-seekable stream starts in the song (its timestamps are 0 there)
    stream_start: f64,
    cmds: flume::Receiver<DecCmd>,
    shared: Arc<VoiceShared>,
    report: impl Fn(DecMsg) + Send + 'static,
) {
    let o = match open(input) {
        Ok(o) => o,
        Err(e) => {
            report(DecMsg::Error(e));
            return;
        }
    };
    let (prod, cons) = RingBuffer::new(ring_capacity(o.src_rate));
    if let Some(d) = o.duration {
        shared.set_duration(d);
    }
    report(DecMsg::Ready { cons, src_rate: o.src_rate, seekable: o.seekable });
    let tb = o.tb;
    let mut r = Run {
        o,
        prod,
        generation: 0,
        cmds,
        shared,
        skip_until: 0,
        sample_buf: None,
        weights: vec![],
        spec: None,
        stereo: Vec::with_capacity(16384),
    };
    if start_at > 0.0 {
        if r.o.seekable {
            if let Err(e) = r.seek(start_at) {
                log::warn!("start seek to {start_at:.2}s failed: {e}");
            }
        } else {
            // not seekable: decode and drop up to the start
            r.skip_until = ts_of(tb, (start_at - stream_start).max(0.0));
        }
    }
    let mut ended = false;
    loop {
        if r.shared.stop.load(Ordering::Relaxed) {
            return;
        }
        let flow = if ended {
            // stay around so a seek back after the end still works
            match r.cmds.recv_timeout(Duration::from_millis(100)) {
                Ok(cmd) => Flow::Cmd(cmd),
                Err(flume::RecvTimeoutError::Timeout) => Flow::Ok,
                Err(flume::RecvTimeoutError::Disconnected) => Flow::Stop,
            }
        } else {
            match r.step() {
                Ok(Some(f)) => f,
                Ok(None) => {
                    r.shared.eof_gen.store(r.generation, Ordering::Release);
                    ended = true;
                    Flow::Ok
                }
                Err(e) => {
                    report(DecMsg::Error(e));
                    r.shared.eof_gen.store(r.generation, Ordering::Release);
                    ended = true;
                    Flow::Ok
                }
            }
        };
        match flow {
            Flow::Ok => {}
            Flow::Stop => return,
            Flow::Cmd(DecCmd::Seek { pos, prod, generation }) => {
                r.prod = prod;
                r.generation = generation;
                ended = false;
                if let Err(e) = r.seek(pos) {
                    log::warn!("seek to {pos:.2}s failed: {e}");
                    r.shared.eof_gen.store(generation, Ordering::Release);
                    ended = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::audio::Channels;

    #[test]
    fn downmixes_to_stereo() {
        let mono = SignalSpec::new(44100, Channels::FRONT_LEFT);
        let mut out = vec![];
        to_stereo(&[0.5, -0.25], &downmix_weights(&mono), &mut out);
        assert_eq!(out, vec![0.5, 0.5, -0.25, -0.25]);
        let five_one = SignalSpec::new(
            48000,
            Channels::FRONT_LEFT
                | Channels::FRONT_RIGHT
                | Channels::FRONT_CENTRE
                | Channels::LFE1
                | Channels::REAR_LEFT
                | Channels::REAR_RIGHT,
        );
        to_stereo(&[1.0, 0.0, 1.0, 1.0, 0.0, 1.0], &downmix_weights(&five_one), &mut out);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        assert!((out[0] - (1.0 + h)).abs() < 1e-6);
        assert!((out[1] - (h + h)).abs() < 1e-6);
    }

    #[test]
    fn broken_samples_never_reach_the_effects() {
        let stereo = SignalSpec::new(44100, Channels::FRONT_LEFT | Channels::FRONT_RIGHT);
        let mut out = vec![];
        to_stereo(&[f32::NAN, 0.5, f32::INFINITY, -1e30], &downmix_weights(&stereo), &mut out);
        assert_eq!(out, vec![0.0, 0.5, 0.0, -8.0]);
    }
}

#[cfg(test)]
mod wav_tests {
    use super::*;
    use std::io::Cursor;

    /// 16-bit WAV with `ch` channels: channel c of frame i = ((i % 100) as f32 / 100 - 0.5) * (c + 1) / ch.
    fn wav(rate: u32, ch: u16, frames: usize) -> Vec<u8> {
        let spec = hound::WavSpec { channels: ch, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = hound::WavWriter::new(&mut buf, spec).unwrap();
            for i in 0..frames {
                for c in 0..ch {
                    let v = ((i % 100) as f32 / 100.0 - 0.5) * (c + 1) as f32 / ch as f32;
                    w.write_sample((v * 32767.0) as i16).unwrap();
                }
            }
            w.finalize().unwrap();
        }
        buf.into_inner()
    }

    struct Dec {
        cons: Consumer<f32>,
        shared: Arc<VoiceShared>,
        cmd: flume::Sender<DecCmd>,
        src_rate: u32,
        seekable: bool,
    }

    fn start(input: Input, start_at: f64) -> Result<Dec, String> {
        start_from(input, start_at, 0.0)
    }

    fn start_from(input: Input, start_at: f64, stream_start: f64) -> Result<Dec, String> {
        let shared = VoiceShared::new();
        let (cmd, crx) = flume::unbounded();
        let (tx, rx) = flume::unbounded();
        let sh = shared.clone();
        std::thread::spawn(move || run(input, start_at, stream_start, crx, sh, move |m| drop(tx.send(m))));
        match rx.recv_timeout(Duration::from_secs(5)).expect("decoder reports") {
            DecMsg::Ready { cons, src_rate, seekable } => Ok(Dec { cons, shared, cmd, src_rate, seekable }),
            DecMsg::Error(e) => Err(e),
        }
    }

    /// Drain everything until EOF of `generation`.
    fn drain(cons: &mut Consumer<f32>, shared: &VoiceShared, generation: u64) -> Vec<f32> {
        let mut out = vec![];
        let t0 = std::time::Instant::now();
        loop {
            let eof = shared.is_eof(generation);
            let n = cons.slots();
            if n > 0 {
                let c = cons.read_chunk(n).unwrap();
                let (a, b) = c.as_slices();
                out.extend_from_slice(a);
                out.extend_from_slice(b);
                c.commit_all();
            } else if eof {
                return out;
            } else {
                assert!(t0.elapsed() < Duration::from_secs(10), "decoder stalled");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn expect(i: usize, c: usize, ch: usize) -> f32 {
        ((i % 100) as f32 / 100.0 - 0.5) * (c + 1) as f32 / ch as f32
    }

    #[test]
    fn decodes_a_wav_file_completely() {
        let dir = std::env::temp_dir().join(format!("noxx-audio-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        std::fs::write(&path, wav(44100, 2, 44100 * 3)).unwrap();
        let mut d = start(Input::File(path.clone()), 0.0).unwrap();
        assert_eq!(d.src_rate, 44100);
        assert!(d.seekable);
        assert!((d.shared.duration().unwrap() - 3.0).abs() < 1e-9);
        let out = drain(&mut d.cons, &d.shared, 0);
        assert_eq!(out.len(), 44100 * 3 * 2);
        for i in [0, 1, 99, 1234, 44100 * 3 - 1] {
            assert!((out[2 * i] - expect(i, 0, 2)).abs() < 1e-3);
            assert!((out[2 * i + 1] - expect(i, 1, 2)).abs() < 1e-3);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mono_stream_is_upmixed_and_start_offset_is_sample_accurate() {
        let bytes = wav(8000, 1, 8000 * 2);
        let len = bytes.len() as u64;
        let input = Input::Stream { reader: Box::new(Cursor::new(bytes)), len: Some(len), ext_hint: Some("wav".into()), seekable: true };
        let mut d = start(input, 0.5).unwrap();
        let out = drain(&mut d.cons, &d.shared, 0);
        assert_eq!(out.len(), 8000 * 3 / 2 * 2);
        for k in [0, 7, 5000] {
            let i = 4000 + k;
            assert!((out[2 * k] - expect(i, 0, 1)).abs() < 1e-3, "frame {k}");
            assert_eq!(out[2 * k], out[2 * k + 1]);
        }
    }

    #[test]
    fn non_seekable_stream_skips_to_start_and_seek_cmd_ends_the_generation() {
        let bytes = wav(8000, 2, 8000);
        let input = Input::Stream { reader: Box::new(Cursor::new(bytes)), len: None, ext_hint: Some("wav".into()), seekable: false };
        let mut d = start(input, 0.25).unwrap();
        assert!(!d.seekable);
        let out = drain(&mut d.cons, &d.shared, 0);
        assert_eq!(out.len(), 6000 * 2);
        assert!((out[0] - expect(2000, 0, 2)).abs() < 1e-3);
    }

    #[test]
    fn reopened_stream_skips_only_from_where_it_starts() {
        // An HLS stream reopened at 1.0 s (a segment boundary) to play from 1.25 s: the stream's
        // own audio begins at 1.0 s, so only 0.25 s of it is dropped.
        let bytes = wav(8000, 2, 8000);
        let input = Input::Stream { reader: Box::new(Cursor::new(bytes)), len: None, ext_hint: Some("wav".into()), seekable: false };
        let mut d = start_from(input, 1.25, 1.0).unwrap();
        let out = drain(&mut d.cons, &d.shared, 0);
        assert_eq!(out.len(), 6000 * 2);
        assert!((out[0] - expect(2000, 0, 2)).abs() < 1e-3);
    }

    #[test]
    fn wrong_mp4_hint_still_opens_seekable() {
        // Hinted as MP4 (probed as a stream first), but it is a WAV: still opens, and the
        // source is seekable again once the probe is done.
        let bytes = wav(8000, 2, 800);
        let len = bytes.len() as u64;
        let input = Input::Stream { reader: Box::new(Cursor::new(bytes)), len: Some(len), ext_hint: Some("m4a".into()), seekable: true };
        let d = start(input, 0.0).unwrap();
        assert_eq!(d.src_rate, 8000);
        assert!(d.seekable);
    }

    #[test]
    fn seek_refills_a_fresh_ring_from_the_target() {
        let bytes = wav(8000, 2, 8000 * 4);
        let input = Input::Stream { reader: Box::new(Cursor::new(bytes)), len: None, ext_hint: Some("wav".into()), seekable: true };
        let d = start(input, 0.0).unwrap();
        let (prod, mut cons) = RingBuffer::new(ring_capacity(d.src_rate));
        d.cmd.send(DecCmd::Seek { pos: 3.0, prod, generation: 1 }).unwrap();
        let out = drain(&mut cons, &d.shared, 1);
        assert_eq!(out.len(), 8000 * 2);
        assert!((out[0] - expect(24000, 0, 2)).abs() < 1e-3);
        assert!((out[2 * 77 + 1] - expect(24077, 1, 2)).abs() < 1e-3);
        d.shared.stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn garbage_is_a_clean_error() {
        let input = Input::Stream { reader: Box::new(Cursor::new(vec![7u8; 4096])), len: Some(4096), ext_hint: None, seekable: true };
        let e = start(input, 0.0).err().expect("error");
        assert!(e.contains("unsupported"), "{e}");
        let e = start(Input::File("/nonexistent/x.mp3".into()), 0.0).err().expect("error");
        assert!(e.contains("x.mp3"), "{e}");
    }
}

#[cfg(test)]
mod opus_tests {
    use super::*;

    fn crc(data: &[u8]) -> u32 {
        let mut c = 0u32;
        for &b in data {
            c ^= (b as u32) << 24;
            for _ in 0..8 {
                c = if c & 0x8000_0000 != 0 { (c << 1) ^ 0x04c1_1db7 } else { c << 1 };
            }
        }
        c
    }

    fn page(flags: u8, seq: u32, granule: u64, payload: &[u8]) -> Vec<u8> {
        let mut p = b"OggS".to_vec();
        p.push(0);
        p.push(flags);
        p.extend_from_slice(&granule.to_le_bytes());
        p.extend_from_slice(&1u32.to_le_bytes());
        p.extend_from_slice(&seq.to_le_bytes());
        p.extend_from_slice(&[0; 4]);
        p.push(1);
        p.push(payload.len() as u8);
        p.extend_from_slice(payload);
        let c = crc(&p);
        p[22..26].copy_from_slice(&c.to_le_bytes());
        p
    }

    #[test]
    fn ogg_opus_is_a_clean_error() {
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 2, 0x38, 0x01, 0x80, 0xbb, 0, 0, 0, 0, 0]);
        let mut tags = b"OpusTags".to_vec();
        tags.extend_from_slice(&[4, 0, 0, 0, b'n', b'o', b'x', b'x', 0, 0, 0, 0]);
        let mut bytes = page(2, 0, 0, &head);
        bytes.extend(page(0, 1, 0, &tags));
        bytes.extend(page(4, 2, 960, &[0xfc, 0xff, 0xfe]));
        let len = bytes.len() as u64;
        let input = Input::Stream {
            reader: Box::new(std::io::Cursor::new(bytes)),
            len: Some(len),
            ext_hint: Some("opus".into()),
            seekable: true,
        };
        let e = open(input).err().expect("opus must not open");
        assert!(e.to_lowercase().contains("opus"), "{e}");
    }
}

/// What [`first_audio`] measured.
#[derive(Clone, Debug)]
pub struct FirstAudio {
    /// Container probe + decoder setup.
    pub probe: Duration,
    /// Bytes the probe read from the source.
    pub probe_bytes: u64,
    /// Until `secs` of audio were decoded (from the start, so it includes `probe`).
    pub decoded: Duration,
    pub decoded_bytes: u64,
    pub src_rate: u32,
    pub duration: Option<f64>,
}

struct Counting {
    inner: Box<dyn ReadSeek>,
    n: Arc<AtomicU64>,
}
impl Read for Counting {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let k = self.inner.read(buf)?;
        self.n.fetch_add(k as u64, Ordering::Relaxed);
        Ok(k)
    }
}
impl Seek for Counting {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// Opens `input` and decodes its first `secs` of audio without any output (diagnostics and
/// tests: how long from "stream open" to audio the engine could play).
pub fn first_audio(input: Input, secs: f64) -> Result<FirstAudio, String> {
    let n = Arc::new(AtomicU64::new(0));
    let input = match input {
        Input::Stream { reader, len, ext_hint, seekable } => {
            Input::Stream { reader: Box::new(Counting { inner: reader, n: n.clone() }), len, ext_hint, seekable }
        }
        f => f,
    };
    let t = std::time::Instant::now();
    let mut o = open(input)?;
    let probe = t.elapsed();
    let probe_bytes = n.load(Ordering::Relaxed);
    let want = (secs * o.src_rate as f64) as usize;
    let mut got = 0usize;
    while got < want {
        let packet = match o.format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => {
                o.decoder.reset();
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != o.track_id {
            continue;
        }
        match o.decoder.decode(&packet) {
            Ok(d) => got += d.frames(),
            Err(SymError::DecodeError(_)) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    if got == 0 {
        return Err("no audio decoded".into());
    }
    Ok(FirstAudio {
        probe,
        probe_bytes,
        decoded: t.elapsed(),
        decoded_bytes: n.load(Ordering::Relaxed),
        src_rate: o.src_rate,
        duration: o.duration,
    })
}
