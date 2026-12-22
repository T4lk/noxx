//! noxx's audio engine: symphonia decoding, cpal output and the DSP chain that used to be Web Audio in
//! `ui/features/fx.js` (see docs/PARITY.md, "Audio engine").
//!
//! Threads: the caller talks to an [`Engine`] handle (cheap to clone) which sends commands to a control
//! thread. The control thread owns the cpal stream and one decoder thread per track; decoders fill
//! lock-free ring buffers that the cpal callback drains through the render pipeline.
//!
//! Event order the app can rely on:
//! - `load` → `TrackStarted(id)` once audio is ready (then `Duration(id, _)` if known).
//! - `NeedNext(id)` fires once per track, `crossfade + 10 s` before its end (or when the whole stream is
//!   decoded if the length is unknown). Answer with [`Engine::preload`].
//! - With a preloaded track the engine advances by itself: `Ended(old)` immediately followed by
//!   `TrackStarted(new)` (at the start of the crossfade, or at the gapless boundary). Without one,
//!   `Ended(id)` comes alone and the state goes to `Stopped`; the app then loads the next track.
//! - `Error(id, msg)` is terminal for that load (no `Ended` follows); for a mid-stream network error the
//!   app re-loads with `start_at` = the last position.

pub mod dsp;

mod decode;
mod output;
mod render;
mod voice;

pub use decode::{FirstAudio, first_audio};
pub use dsp::{AudioFx, DspSettings, HqSettings, Preset, Tone, builtin_presets};

use decode::{DecCmd, DecMsg, VoiceShared};
use dsp::analyser::Analyser;
use dsp::convolver::Kernel;
use parking_lot::Mutex;
use render::{Renderer, RtEvent, VizRing};
use std::collections::HashMap;
use std::io::{Read, Seek};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use voice::VoiceRt;

/// A blocking byte source (file, HTTP range reader, HLS assembler …) for [`Input::Stream`].
pub trait ReadSeek: Read + Seek + Send + Sync {}
impl<T: Read + Seek + Send + Sync> ReadSeek for T {}

pub enum Input {
    File(PathBuf),
    Stream {
        reader: Box<dyn ReadSeek>,
        /// total byte length if known (helps seeking in some formats)
        len: Option<u64>,
        /// container/codec extension hint: "mp3", "m4a", "aac", "flac", "ogg", "webm" …
        ext_hint: Option<String>,
        /// false → `seek` is rejected with an `Error` event; reload with `start_at` instead
        seekable: bool,
    },
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Input::File(p) => f.debug_tuple("File").field(p).finish(),
            Input::Stream { len, ext_hint, seekable, .. } => f
                .debug_struct("Stream")
                .field("len", len)
                .field("ext_hint", ext_hint)
                .field("seekable", seekable)
                .finish_non_exhaustive(),
        }
    }
}

pub type TrackId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlayState {
    /// nothing loaded (or the queue ran out)
    Stopped,
    /// wants to play but waiting for data (opening, seeking over the network, stalled stream)
    Buffering,
    Playing,
    Paused,
}

impl PlayState {
    fn to_u8(self) -> u8 {
        self as u8
    }
    fn from_u8(v: u8) -> Self {
        match v {
            1 => PlayState::Buffering,
            2 => PlayState::Playing,
            3 => PlayState::Paused,
            _ => PlayState::Stopped,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    State(PlayState),
    TrackStarted(TrackId),
    Duration(TrackId, Duration),
    Ended(TrackId),
    /// Time to `preload` the following track (crossfade + 10 s before the end).
    NeedNext(TrackId),
    Error(TrackId, String),
    /// The output device changed (unplugged → default, default switched, or `set_output_device`).
    DeviceChanged,
    /// The output device went away while playing (headphones unplugged) and playback is paused
    /// ([`Engine::set_pause_on_unplug`]).
    Unplugged,
}

#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// output device name (`Engine::output_devices()`), None = system default
    pub device: Option<String>,
    /// volume slider 0..1 (applied as slider³)
    pub volume: f32,
    pub muted: bool,
    /// crossfade seconds 0..12 (JS default 4)
    pub crossfade: f32,
    pub dsp: DspSettings,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig { device: None, volume: 0.8, muted: false, crossfade: 4.0, dsp: DspSettings::default() }
    }
}

/// The JS volume curve: gain = slider³ (riff's curve), slider clamped to 0..1.
pub fn volume_gain(slider: f32) -> f32 {
    let s = if slider.is_finite() { slider.clamp(0.0, 1.0) } else { 0.0 };
    s * s * s
}

enum Cmd {
    Load { id: TrackId, input: Input, start_at: f64, stream_start: f64, autoplay: bool },
    Preload { id: TrackId, input: Input },
    Prepare { id: TrackId, start_at: f64, autoplay: bool },
    ClearNext,
    Play,
    Pause,
    Toggle,
    Stop,
    Seek(f64),
    Volume(f32),
    Muted(bool),
    Dsp(Box<DspSettings>),
    Crossfade(f32),
    Device(Option<String>),
    PauseOnUnplug(bool),
    DurationHint(TrackId, f64),
}

enum Msg {
    Cmd(Cmd),
    Dec { uid: u64, msg: DecMsg },
    Shutdown,
}

struct SpecState {
    an: Analyser,
    seq: u64,
    last: Vec<f32>,
}

struct Status {
    pos: AtomicU64,
    dur: AtomicU64,
    state: AtomicU8,
    viz: Arc<Mutex<VizRing>>,
    spec: Mutex<SpecState>,
    /// The mini player's levels and when they were last read.
    meter: Mutex<(dsp::bands::BandMeter, Option<Instant>)>,
    device: Mutex<Option<String>>,
}

impl Status {
    fn set_pos(&self, p: f64) {
        self.pos.store(p.max(0.0).to_bits(), Ordering::Relaxed);
    }
    fn set_dur(&self, d: Option<f64>) {
        self.dur.store(d.unwrap_or(f64::NAN).to_bits(), Ordering::Relaxed);
    }
}

struct Inner {
    tx: flume::Sender<Msg>,
    status: Arc<Status>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
    }
}

/// Handle to the audio engine. Cloning is cheap; the engine shuts down when the last clone is dropped.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

impl Engine {
    pub fn start(cfg: EngineConfig) -> anyhow::Result<(Engine, flume::Receiver<EngineEvent>)> {
        let (tx, rx) = flume::unbounded::<Msg>();
        let (ev_tx, ev_rx) = flume::unbounded::<EngineEvent>();
        let viz = Arc::new(Mutex::new(VizRing::default()));
        let status = Arc::new(Status {
            pos: AtomicU64::new(0f64.to_bits()),
            dur: AtomicU64::new(f64::NAN.to_bits()),
            state: AtomicU8::new(PlayState::Stopped.to_u8()),
            viz: viz.clone(),
            spec: Mutex::new(SpecState { an: Analyser::new(), seq: u64::MAX, last: vec![] }),
            meter: Mutex::default(),
            device: Mutex::new(None),
        });
        let (ready_tx, ready_rx) = flume::bounded::<()>(1);
        let ctl_tx = tx.clone();
        let ctl_status = status.clone();
        std::thread::Builder::new().name("noxx-audio".into()).spawn(move || {
            let mut c = Control::new(cfg, viz, ctl_status, ev_tx, ctl_tx);
            c.reopen(false);
            let _ = ready_tx.send(());
            c.run(rx);
        })?;
        let _ = ready_rx.recv_timeout(Duration::from_secs(10));
        Ok((Engine { inner: Arc::new(Inner { tx, status }) }, ev_rx))
    }

    fn send(&self, c: Cmd) {
        let _ = self.inner.tx.send(Msg::Cmd(c));
    }

    /// Load and (optionally) start a track at `start_at`. Replaces what is playing (short fade).
    /// If `id` is the preloaded track and `start_at` is zero, the preloaded decoder is used and `input`
    /// is dropped.
    pub fn load(&self, id: TrackId, input: Input, start_at: Duration, autoplay: bool) {
        self.load_from(id, input, start_at, Duration::ZERO, autoplay);
    }

    /// `load` for a stream that doesn't start at the beginning of the song: a non-seekable
    /// stream reopened at `stream_start` (an HLS segment boundary), whose own timestamps begin
    /// at 0 there. Audio before `start_at` is decoded and dropped; positions count from the song's start.
    pub fn load_from(&self, id: TrackId, input: Input, start_at: Duration, stream_start: Duration, autoplay: bool) {
        let stream_start = stream_start.min(start_at).as_secs_f64();
        self.send(Cmd::Load { id, input, start_at: start_at.as_secs_f64(), stream_start, autoplay });
    }

    /// Open and pre-buffer the next track; the engine crossfades / hands over to it by itself.
    pub fn preload(&self, id: TrackId, input: Input) {
        self.send(Cmd::Preload { id, input });
    }

    /// `id` is about to be `load`ed (its stream is still being resolved): fade out what plays now,
    /// drop the preloaded track and report `Buffering` (or `Paused`) until the load arrives. Play and
    /// pause in between apply to it; the `autoplay` of the `load` that follows is ignored.
    pub fn prepare(&self, id: TrackId, start_at: Duration, autoplay: bool) {
        self.send(Cmd::Prepare { id, start_at: start_at.as_secs_f64(), autoplay });
    }

    /// Forgets the preloaded track (the queue changed), so the engine won't advance into it.
    pub fn clear_next(&self) {
        self.send(Cmd::ClearNext);
    }

    pub fn play(&self) {
        self.send(Cmd::Play);
    }
    /// User pause: 10 ms fade, and the echo/reverb tails are dropped (fx.js `flushEffects`).
    pub fn pause(&self) {
        self.send(Cmd::Pause);
    }
    pub fn toggle(&self) {
        self.send(Cmd::Toggle);
    }
    pub fn stop(&self) {
        self.send(Cmd::Stop);
    }
    /// Accurate seek with an 8 ms dip. Non-seekable streams get an `Error` event instead.
    pub fn seek(&self, pos: Duration) {
        self.inner.status.set_pos(pos.as_secs_f64());
        self.send(Cmd::Seek(pos.as_secs_f64()));
    }
    /// Volume slider 0..1; the gain is slider³ like the JS player.
    pub fn set_volume(&self, slider: f32) {
        self.send(Cmd::Volume(slider));
    }
    pub fn set_muted(&self, m: bool) {
        self.send(Cmd::Muted(m));
    }
    pub fn set_dsp(&self, dsp: DspSettings) {
        self.send(Cmd::Dsp(Box::new(dsp)));
    }
    /// Crossfade length in seconds (0 = gapless), clamped to 0..12.
    pub fn set_crossfade(&self, secs: f32) {
        self.send(Cmd::Crossfade(secs));
    }
    /// Length the app knows (API metadata) for streams whose container does not say.
    pub fn set_duration_hint(&self, id: TrackId, d: Duration) {
        self.send(Cmd::DurationHint(id, d.as_secs_f64()));
    }
    pub fn set_output_device(&self, name: Option<String>) {
        self.send(Cmd::Device(name));
    }
    /// Pause when the output device goes away instead of playing on through another one.
    pub fn set_pause_on_unplug(&self, on: bool) {
        self.send(Cmd::PauseOnUnplug(on));
    }
    pub fn output_devices() -> Vec<String> {
        output::device_names()
    }
    /// Name of the device in use, if any.
    pub fn current_device(&self) -> Option<String> {
        self.inner.status.device.lock().clone()
    }
    pub fn position(&self) -> Duration {
        Duration::from_secs_f64(f64::from_bits(self.inner.status.pos.load(Ordering::Relaxed)).max(0.0))
    }
    pub fn duration(&self) -> Option<Duration> {
        let d = f64::from_bits(self.inner.status.dur.load(Ordering::Relaxed));
        (d.is_finite() && d > 0.0).then(|| Duration::from_secs_f64(d))
    }
    pub fn state(&self) -> PlayState {
        PlayState::from_u8(self.inner.status.state.load(Ordering::Relaxed))
    }
    /// Visualizer bins (64, 0..1) like `AnalyserNode.getByteFrequencyData` / 255 with fftSize 128 and
    /// smoothing 0.8, tapped after the DSP chain (before the volume).
    pub fn spectrum(&self) -> Vec<f32> {
        let st = &self.inner.status;
        let (samples, seq) = {
            let v = st.viz.lock();
            (v.ordered(), v.seq)
        };
        let mut s = st.spec.lock();
        if s.seq != seq || s.last.is_empty() {
            s.last = s.an.frame(&samples);
            s.seq = seq;
        }
        s.last.clone()
    }

    /// The mini player's visualizer levels now (`dsp::bands`): call once per drawn frame.
    pub fn levels(&self) -> [f32; dsp::bands::BANDS] {
        let st = &self.inner.status;
        let mut m = st.meter.lock();
        let now = Instant::now();
        let dt = m.1.replace(now).map_or(0.0, |t| (now - t).as_secs_f32()).min(0.25);
        let rate = {
            let ring = st.viz.lock();
            m.0.take(&ring, dt);
            ring.rate
        };
        m.0.levels(rate as f32, dt)
    }
}

struct VoiceInfo {
    id: TrackId,
    shared: Arc<VoiceShared>,
    cmd: flume::Sender<DecCmd>,
    src_rate: u32,
    seekable: bool,
    generation: u64,
    start_at: f64,
}

struct Pending {
    uid: u64,
    id: TrackId,
    autoplay: bool,
    seek_after: Option<f64>,
}

struct Control {
    renderer: Arc<Mutex<Renderer>>,
    status: Arc<Status>,
    events: flume::Sender<EngineEvent>,
    tx: flume::Sender<Msg>,
    output: Option<output::Output>,
    device_failed: Arc<AtomicBool>,
    device_pref: Option<String>,
    pause_on_unplug: bool,
    last_device_check: Instant,
    next_uid: u64,
    pending: Option<Pending>,
    pending_next: Option<(u64, TrackId)>,
    voices: HashMap<u64, VoiceInfo>,
    volume: f32,
    muted: bool,
    dsp: DspSettings,
    state: PlayState,
    hints: HashMap<TrackId, f64>,
    spare_events: Vec<RtEvent>,
    spare_garbage: Vec<VoiceRt>,
    park: Park,
}

impl Control {
    fn new(
        cfg: EngineConfig,
        viz: Arc<Mutex<VizRing>>,
        status: Arc<Status>,
        events: flume::Sender<EngineEvent>,
        tx: flume::Sender<Msg>,
    ) -> Self {
        let mut r = Renderer::new(48000, viz);
        let dsp = cfg.dsp.clean();
        r.chain.set(&dsp);
        let (tempo, tape) = rates(&dsp);
        r.set_rate(tempo, tape);
        r.crossfade = cfg.crossfade.clamp(0.0, 12.0);
        r.set_volume(if cfg.muted { 0.0 } else { volume_gain(cfg.volume) });
        Control {
            renderer: Arc::new(Mutex::new(r)),
            status,
            events,
            tx,
            output: None,
            device_failed: Arc::new(AtomicBool::new(false)),
            device_pref: cfg.device,
            pause_on_unplug: false,
            last_device_check: Instant::now(),
            next_uid: 1,
            pending: None,
            pending_next: None,
            voices: HashMap::new(),
            volume: cfg.volume,
            muted: cfg.muted,
            dsp,
            state: PlayState::Stopped,
            hints: HashMap::new(),
            spare_events: Vec::with_capacity(64),
            spare_garbage: Vec::with_capacity(16),
            park: Park { on: cfg!(target_os = "android"), ..Default::default() },
        }
    }

    fn emit(&self, e: EngineEvent) {
        let _ = self.events.send(e);
    }

    fn run(&mut self, rx: flume::Receiver<Msg>) {
        loop {
            match rx.recv_timeout(self.park.poll()) {
                Ok(Msg::Shutdown) | Err(flume::RecvTimeoutError::Disconnected) => break,
                Ok(Msg::Cmd(c)) => self.command(c),
                Ok(Msg::Dec { uid, msg }) => self.decoder_msg(uid, msg),
                Err(flume::RecvTimeoutError::Timeout) => {}
            }
            self.tick();
        }
        // shut down: stop the stream first, then let the voices (and their decoders) go
        self.output = None;
        let mut r = self.renderer.lock();
        r.replace_current(None);
        r.set_next(None);
        r.fading.clear();
        r.garbage.clear();
        for v in self.voices.values() {
            v.shared.stop.store(true, Ordering::Relaxed);
        }
    }

    fn reopen(&mut self, announce: bool) {
        self.output = None;
        self.device_failed.store(false, Ordering::Relaxed);
        match output::open(self.device_pref.as_deref(), self.renderer.clone(), self.device_failed.clone()) {
            Ok(o) => {
                *self.status.device.lock() = Some(o.name.clone());
                self.output = Some(o);
            }
            Err(e) => {
                log::warn!("no audio output: {e:#}");
                *self.status.device.lock() = None;
            }
        }
        self.last_device_check = Instant::now();
        if announce {
            self.emit(EngineEvent::DeviceChanged);
        }
    }

    fn spawn_decoder(&mut self, id: TrackId, input: Input, start_at: f64, stream_start: f64) -> u64 {
        let uid = self.next_uid;
        self.next_uid += 1;
        let shared = VoiceShared::new();
        let (ctx, crx) = flume::unbounded();
        let tx = self.tx.clone();
        let sh = shared.clone();
        let spawned = std::thread::Builder::new().name(format!("noxx-decode-{uid}")).spawn(move || {
            let dead = tx.clone();
            // A decoder that panics on a broken file must not leave the player buffering forever.
            let run = std::panic::AssertUnwindSafe(|| {
                decode::run(input, start_at, stream_start, crx, sh, move |msg| {
                    let _ = tx.send(Msg::Dec { uid, msg });
                })
            });
            if std::panic::catch_unwind(run).is_err() {
                let _ = dead.send(Msg::Dec { uid, msg: DecMsg::Error("the file is damaged".into()) });
            }
        });
        if let Err(e) = spawned {
            self.emit(EngineEvent::Error(id, format!("could not start the decoder: {e}")));
        }
        self.voices.insert(uid, VoiceInfo { id, shared, cmd: ctx, src_rate: 0, seekable: false, generation: 0, start_at });
        uid
    }

    fn drop_voice(&mut self, uid: u64) {
        if let Some(v) = self.voices.remove(&uid) {
            v.shared.stop.store(true, Ordering::Relaxed);
        }
    }

    fn cancel_pending(&mut self) {
        if let Some(p) = self.pending.take() {
            self.drop_voice(p.uid);
        }
    }

    fn cancel_pending_next(&mut self) {
        if let Some((uid, _)) = self.pending_next.take() {
            self.drop_voice(uid);
        }
    }

    /// The last song ended before the next one was ready: go on with it now that it is there.
    fn carry_on(&mut self) {
        let mut r = self.renderer.lock();
        if !r.ran_out {
            return;
        }
        if let Some((uid, id)) = self.pending_next.take() {
            r.ran_out = false;
            r.play();
            drop(r);
            self.pending = Some(Pending { uid, id, autoplay: true, seek_after: None });
            self.status.set_pos(0.0);
            self.status.set_dur(self.hints.get(&id).copied());
        } else if let Some(v) = r.next.take() {
            r.replace_current(Some(v));
            r.play();
        }
    }

    fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Load { id, input, start_at, stream_start, mut autoplay } => {
                // A `prepare` for this id: play/pause since then win.
                let mut seek_after = None;
                if let Some(p) = self.pending.as_ref().filter(|p| p.uid == 0 && p.id == id) {
                    autoplay = p.autoplay;
                    seek_after = p.seek_after;
                }
                self.cancel_pending();
                // The preloaded track, still opening: it becomes the current one.
                if start_at <= 0.0 && self.pending_next.is_some_and(|(_, nid)| nid == id) {
                    drop(input);
                    let (uid, _) = self.pending_next.take().unwrap();
                    {
                        let mut r = self.renderer.lock();
                        r.replace_current(None);
                        r.set_next(None);
                        if autoplay {
                            r.play();
                        } else {
                            r.pause(None);
                        }
                    }
                    self.pending = Some(Pending { uid, id, autoplay, seek_after });
                    self.status.set_pos(0.0);
                    self.status.set_dur(self.hints.get(&id).copied());
                    return;
                }
                let reuse = start_at <= 0.0 && self.renderer.lock().next.as_ref().is_some_and(|v| v.id == id);
                if reuse {
                    drop(input);
                    let mut r = self.renderer.lock();
                    let v = r.next.take();
                    r.replace_current(v);
                    if autoplay {
                        r.play();
                    } else {
                        r.pause(None);
                    }
                    return;
                }
                self.cancel_pending_next();
                {
                    let mut r = self.renderer.lock();
                    r.replace_current(None);
                    r.set_next(None);
                    if autoplay {
                        r.play();
                    } else {
                        r.pause(None);
                    }
                }
                let uid = self.spawn_decoder(id, input, start_at, stream_start);
                self.pending = Some(Pending { uid, id, autoplay, seek_after });
                self.status.set_pos(start_at);
                self.status.set_dur(self.hints.get(&id).copied());
            }
            Cmd::Prepare { id, start_at, autoplay } => {
                self.cancel_pending();
                self.cancel_pending_next();
                {
                    let mut r = self.renderer.lock();
                    r.replace_current(None);
                    r.set_next(None);
                    if autoplay {
                        r.play();
                    } else {
                        r.pause(None);
                    }
                }
                // uid 0: no decoder yet (real voices start at 1).
                self.pending = Some(Pending { uid: 0, id, autoplay, seek_after: None });
                self.status.set_pos(start_at);
                self.status.set_dur(self.hints.get(&id).copied());
            }
            Cmd::ClearNext => {
                self.cancel_pending_next();
                self.renderer.lock().set_next(None);
            }
            Cmd::Preload { id, input } => {
                self.cancel_pending_next();
                self.renderer.lock().set_next(None);
                let uid = self.spawn_decoder(id, input, 0.0, 0.0);
                self.pending_next = Some((uid, id));
            }
            Cmd::Play => {
                if let Some(p) = self.pending.as_mut() {
                    p.autoplay = true;
                }
                let mut r = self.renderer.lock();
                if r.current.is_some() || self.pending.is_some() {
                    r.play();
                }
            }
            Cmd::Pause => self.pause(),
            Cmd::Toggle => {
                let playing = match &self.pending {
                    Some(p) => p.autoplay,
                    None => self.renderer.lock().wants_play(),
                };
                if playing {
                    self.pause();
                } else {
                    self.command(Cmd::Play);
                }
            }
            Cmd::Stop => {
                self.cancel_pending();
                self.cancel_pending_next();
                let mut r = self.renderer.lock();
                r.replace_current(None);
                r.set_next(None);
                r.pause(None);
                drop(r);
                self.status.set_pos(0.0);
                self.status.set_dur(None);
            }
            Cmd::Seek(pos) => self.seek(pos),
            Cmd::Volume(v) => {
                self.volume = v;
                self.apply_volume();
            }
            Cmd::Muted(m) => {
                self.muted = m;
                self.apply_volume();
            }
            Cmd::Dsp(s) => {
                let s = s.clean();
                let (tempo, tape) = rates(&s);
                let mut r = self.renderer.lock();
                r.chain.set(&s);
                r.set_rate(tempo, tape);
                drop(r);
                self.dsp = s;
            }
            Cmd::Crossfade(x) => {
                self.renderer.lock().crossfade = if x.is_finite() { x.clamp(0.0, 12.0) } else { 0.0 };
            }
            Cmd::Device(name) => {
                self.device_pref = name;
                // Parked: the next play opens it.
                if !self.park.parked {
                    self.reopen(true);
                }
            }
            Cmd::PauseOnUnplug(on) => self.pause_on_unplug = on,
            Cmd::DurationHint(id, d) => {
                self.hints.insert(id, d);
                let announce = {
                    let mut r = self.renderer.lock();
                    let r = &mut *r;
                    for v in r.current.iter_mut().chain(r.next.iter_mut()) {
                        if v.id == id {
                            v.duration_hint = Some(d);
                        }
                    }
                    r.current.as_ref().is_some_and(|cur| cur.id == id && cur.shared.duration().is_none())
                };
                if self.pending.as_ref().is_some_and(|p| p.id == id) {
                    self.status.set_dur(Some(d));
                }
                if announce {
                    self.emit(EngineEvent::Duration(id, Duration::from_secs_f64(d)));
                }
            }
        }
    }

    fn apply_volume(&self) {
        let g = if self.muted { 0.0 } else { volume_gain(self.volume) };
        self.renderer.lock().set_volume(g);
    }

    fn pause(&mut self) {
        if let Some(p) = self.pending.as_mut() {
            p.autoplay = false;
        }
        // fresh random impulse built off the lock (fx.js flushEffects on a user pause)
        let rate = self.renderer.lock().dev_rate;
        let k = Kernel::reverb(rate as f32);
        self.renderer.lock().pause(Some(k));
    }

    fn seek(&mut self, pos: f64) {
        if let Some(p) = self.pending.as_mut() {
            p.seek_after = Some(pos);
            self.status.set_pos(pos);
            return;
        }
        let (uid, dur) = {
            let r = self.renderer.lock();
            match r.current.as_ref() {
                Some(v) => (v.uid, v.duration()),
                None => return,
            }
        };
        let Some(info) = self.voices.get_mut(&uid) else { return };
        if !info.seekable {
            let id = info.id;
            self.emit(EngineEvent::Error(id, "stream is not seekable".into()));
            return;
        }
        let pos = match dur {
            Some(d) => pos.clamp(0.0, (d - 0.05).max(0.0)),
            None => pos.max(0.0),
        };
        let (prod, cons) = rtrb::RingBuffer::new(decode::ring_capacity(info.src_rate));
        info.generation += 1;
        let generation = info.generation;
        let _ = info.cmd.send(DecCmd::Seek { pos, prod, generation });
        let mut r = self.renderer.lock();
        let fade = r.playing;
        let short = voice::SHORT_FADE_SECS * r.dev_rate as f32;
        // a crossfade tail of the previous track goes away with the seek
        for f in r.fading.iter_mut() {
            f.env = f.env.to(0.0, short);
        }
        if let Some(v) = r.current.as_mut() {
            if v.uid == uid {
                v.seek(cons, pos, generation, fade);
            }
        }
        drop(r);
        self.status.set_pos(pos);
    }

    fn decoder_msg(&mut self, uid: u64, msg: DecMsg) {
        match msg {
            DecMsg::Ready { cons, src_rate, seekable } => {
                let Some(info) = self.voices.get_mut(&uid) else { return };
                info.src_rate = src_rate;
                info.seekable = seekable;
                let (id, shared, start_at) = (info.id, info.shared.clone(), info.start_at);
                let dev_rate = self.renderer.lock().dev_rate;
                let (tempo, tape) = rates(&self.dsp);
                let mut v = VoiceRt::new(uid, id, shared, cons, src_rate, dev_rate, start_at, tempo, tape);
                v.duration_hint = self.hints.get(&id).copied();
                if self.pending.as_ref().is_some_and(|p| p.uid == uid) {
                    let p = self.pending.take().unwrap();
                    {
                        let mut r = self.renderer.lock();
                        r.replace_current(Some(v));
                        if p.autoplay {
                            r.play();
                        }
                    }
                    if let Some(pos) = p.seek_after {
                        self.seek(pos);
                    }
                } else if self.pending_next.is_some_and(|(u, _)| u == uid) {
                    self.pending_next = None;
                    self.renderer.lock().set_next(Some(v));
                } else {
                    drop(v);
                    self.voices.remove(&uid);
                }
            }
            DecMsg::Error(e) => {
                let Some(info) = self.voices.remove(&uid) else { return };
                info.shared.stop.store(true, Ordering::Relaxed);
                log::warn!("track {}: {e}", info.id);
                if self.pending.as_ref().is_some_and(|p| p.uid == uid) {
                    self.pending = None;
                    self.renderer.lock().pause(None);
                }
                if self.pending_next.is_some_and(|(u, _)| u == uid) {
                    self.pending_next = None;
                }
                {
                    let mut r = self.renderer.lock();
                    if r.current.as_ref().is_some_and(|v| v.uid == uid) {
                        r.replace_current(None);
                        r.pause(None);
                    }
                    if r.next.as_ref().is_some_and(|v| v.uid == uid) {
                        r.set_next(None);
                    }
                }
                self.emit(EngineEvent::Error(info.id, e));
            }
        }
    }

    fn tick(&mut self) {
        self.carry_on();
        let (cur, wants_play, underrun) = {
            let mut r = self.renderer.lock();
            std::mem::swap(&mut r.events, &mut self.spare_events);
            std::mem::swap(&mut r.garbage, &mut self.spare_garbage);
            (r.position(), r.wants_play(), r.underrun)
        };
        let garbage: Vec<VoiceRt> = self.spare_garbage.drain(..).collect();
        for v in &garbage {
            self.voices.remove(&v.uid);
        }
        drop(garbage);
        let events: Vec<RtEvent> = self.spare_events.drain(..).collect();
        for e in events {
            match e {
                RtEvent::Started(id) => {
                    self.emit(EngineEvent::TrackStarted(id));
                    if let Some((_, _, Some(d))) = cur.filter(|c| c.0 == id) {
                        self.emit(EngineEvent::Duration(id, Duration::from_secs_f64(d)));
                    }
                }
                RtEvent::Ended(id) => self.emit(EngineEvent::Ended(id)),
                RtEvent::NeedNext(id) => self.emit(EngineEvent::NeedNext(id)),
            }
        }
        if self.pending.is_none() {
            match cur {
                Some((_, pos, dur)) => {
                    self.status.set_pos(pos);
                    self.status.set_dur(dur);
                }
                None => self.status.set_dur(None),
            }
        }
        let state = match (&self.pending, cur) {
            (Some(p), _) => {
                if p.autoplay {
                    PlayState::Buffering
                } else {
                    PlayState::Paused
                }
            }
            (None, None) => PlayState::Stopped,
            (None, Some(_)) if !wants_play => PlayState::Paused,
            (None, Some(_)) if underrun => PlayState::Buffering,
            _ => PlayState::Playing,
        };
        if state != self.state {
            self.state = state;
            self.status.state.store(state.to_u8(), Ordering::Relaxed);
            self.emit(EngineEvent::State(state));
        }

        // A phone closes the output while nothing plays, and opens it again for the next play.
        match self.park.update(matches!(state, PlayState::Playing | PlayState::Buffering), Instant::now()) {
            Some(true) => {
                log::info!("nothing plays, closing the audio output");
                self.output = None;
            }
            Some(false) => self.reopen(false),
            None => {}
        }
        if self.park.parked {
            return;
        }

        // device loss / default device switch
        if self.device_failed.load(Ordering::Relaxed) {
            log::info!("audio device lost, reopening");
            self.switch_device();
        } else if self.last_device_check.elapsed() > Duration::from_secs(2) {
            self.last_device_check = Instant::now();
            match &self.output {
                None => {
                    self.reopen(false);
                    if self.output.is_some() {
                        self.emit(EngineEvent::DeviceChanged);
                    }
                }
                Some(o) => {
                    let to = match &self.device_pref {
                        // The chosen device is back (it was unplugged or off).
                        Some(want) if *want != o.name => output::device_names().into_iter().find(|n| n == want),
                        Some(_) => None,
                        None => output::default_device_name().filter(|def| *def != o.name),
                    };
                    if let Some(to) = to {
                        log::info!("audio output moves to {to}");
                        self.switch_device();
                    }
                }
            }
        }
    }

    /// Open the output again after the device failed or another one took over. Playback holds
    /// while the devices change, so unplugged headphones don't blast out of the speakers.
    fn switch_device(&mut self) {
        let old = self.output.as_ref().map(|o| o.name.clone());
        let held = self.hold();
        self.reopen(true);
        let now = self.output.as_ref().map(|o| o.name.clone());
        // Still listed: it was only set up anew, or the user picked another default device.
        let gone = old != now && old.is_some_and(|old| !output::device_names().contains(&old));
        self.release(held, gone);
    }

    /// Stops the sound for a device change; true when something was playing.
    fn hold(&mut self) -> bool {
        let mut r = self.renderer.lock();
        let playing = r.current.is_some() && r.wants_play();
        if playing {
            r.halt();
        }
        playing || self.pending.as_ref().is_some_and(|p| p.autoplay)
    }

    /// After a device change: play on, or stay paused when the old device is `gone`.
    fn release(&mut self, held: bool, gone: bool) {
        if !held {
            return;
        }
        if gone && self.pause_on_unplug {
            if let Some(p) = self.pending.as_mut() {
                p.autoplay = false;
            }
            self.renderer.lock().halt();
            self.emit(EngineEvent::Unplugged);
        } else {
            self.renderer.lock().play();
        }
    }
}

/// Closes the audio output after a while without playback. On for Android only: an open stream
/// keeps the phone's audio hardware and the control thread's 10 ms poll awake.
#[derive(Default)]
struct Park {
    on: bool,
    parked: bool,
    idle_since: Option<Instant>,
}

/// Long enough for a reverb tail to ring out, and for a short pause to resume at once.
const PARK_AFTER: Duration = Duration::from_secs(8);

impl Park {
    /// How long the control thread waits for a message (one wakes it at once).
    fn poll(&self) -> Duration {
        Duration::from_millis(if self.parked { 1000 } else { 10 })
    }

    /// `Some(true)`: close the output now. `Some(false)`: open it again.
    fn update(&mut self, active: bool, now: Instant) -> Option<bool> {
        if !self.on {
            return None;
        }
        if active {
            self.idle_since = None;
            return std::mem::take(&mut self.parked).then_some(false);
        }
        let since = *self.idle_since.get_or_insert(now);
        if self.parked || now.duration_since(since) < PARK_AFTER {
            return None;
        }
        self.parked = true;
        Some(true)
    }
}

/// (tempo for the time-stretcher, tape factor for the resampler) from the fx settings.
fn rates(s: &DspSettings) -> (f64, f64) {
    let (tape, rate) = s.audio.rate();
    if tape { (1.0, rate) } else { (rate, 1.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_curve_is_cubic() {
        assert_eq!(volume_gain(0.0), 0.0);
        assert_eq!(volume_gain(1.0), 1.0);
        assert!((volume_gain(0.8) - 0.512).abs() < 1e-6);
        assert!((volume_gain(0.5) - 0.125).abs() < 1e-7);
        assert_eq!(volume_gain(2.0), 1.0);
        assert_eq!(volume_gain(-1.0), 0.0);
        assert_eq!(volume_gain(f32::NAN), 0.0);
    }

    #[test]
    fn idle_output_parks_and_comes_back() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let mut p = Park { on: true, ..Default::default() };
        assert_eq!(p.update(true, t), None);
        assert_eq!(p.update(false, s(1)), None, "a short pause keeps the output");
        assert_eq!(p.update(true, s(5)), None);
        assert_eq!(p.update(false, s(6)), None);
        assert_eq!(p.update(false, s(13)), None, "counted from the last pause");
        assert_eq!(p.update(false, s(14)), Some(true));
        assert_eq!(p.update(false, s(60)), None, "closed once");
        assert_eq!(p.poll(), Duration::from_secs(1));
        assert_eq!(p.update(true, s(61)), Some(false));
        assert_eq!(p.poll(), Duration::from_millis(10));
        let mut off = Park::default();
        assert_eq!((off.update(false, t), off.update(false, s(100))), (None, None), "off never parks");
    }

    #[test]
    fn only_a_phone_parks() {
        assert_eq!(Rig::new().c.park.on, cfg!(target_os = "android"));
    }

    /// Parked, a paused song keeps its place, a seek still counts and no device is looked for.
    #[test]
    fn a_parked_engine_keeps_the_song() {
        let mut rig = Rig::new();
        load(&mut rig, 1, 5.0);
        rig.settle(false);
        rig.render(0.2);
        rig.cmd(Cmd::Pause);
        rig.render(0.1);
        rig.c.park.on = true;
        rig.c.park.idle_since = Instant::now().checked_sub(PARK_AFTER);
        rig.c.tick();
        assert!(rig.c.park.parked);
        rig.cmd(Cmd::Device(None));
        rig.cmd(Cmd::Seek(2.0));
        rig.settle(false);
        assert!(rig.c.output.is_none() && rig.c.park.parked);
        assert_eq!(rig.c.state, PlayState::Paused);
        let (id, pos, _) = rig.c.renderer.lock().position().unwrap();
        assert_eq!(id, 1);
        assert!((pos - 2.0).abs() < 0.1, "{pos}");
    }

    // ---- headless control-thread harness: real decoder threads, no output device

    fn wav(secs: f64, rate: u32) -> Input {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
            let mut w = hound::WavWriter::new(&mut buf, spec).unwrap();
            for i in 0..(secs * rate as f64) as usize {
                let v = ((i as f32 * 0.05).sin() * 8000.0) as i16;
                w.write_sample(v).unwrap();
                w.write_sample(v).unwrap();
            }
            w.finalize().unwrap();
        }
        buf.set_position(0);
        Input::Stream { reader: Box::new(buf), len: None, ext_hint: Some("wav".into()), seekable: true }
    }

    struct Rig {
        c: Control,
        rx: flume::Receiver<Msg>,
        _ev: flume::Receiver<EngineEvent>,
    }

    impl Rig {
        fn new() -> Rig {
            let (tx, rx) = flume::unbounded::<Msg>();
            let (ev_tx, ev) = flume::unbounded();
            let viz = Arc::new(Mutex::new(VizRing::default()));
            let status = Arc::new(Status {
                pos: AtomicU64::new(0),
                dur: AtomicU64::new(0),
                state: AtomicU8::new(0),
                viz: viz.clone(),
                spec: Mutex::new(SpecState { an: Analyser::new(), seq: u64::MAX, last: vec![] }),
            meter: Mutex::default(),
                device: Mutex::new(None),
            });
            let c = Control::new(EngineConfig::default(), viz, status, ev_tx, tx);
            Rig { c, rx, _ev: ev }
        }

        fn pump(&mut self, ms: u64) {
            let until = Instant::now() + Duration::from_millis(ms);
            while let Ok(m) = self.rx.recv_deadline(until) {
                match m {
                    Msg::Cmd(c) => self.c.command(c),
                    Msg::Dec { uid, msg } => self.c.decoder_msg(uid, msg),
                    Msg::Shutdown => {}
                }
            }
            self.c.tick();
        }

        fn cmd(&mut self, c: Cmd) {
            self.c.command(c);
            self.c.tick();
        }

        /// Wait for the current (and, with `next`, the preloaded) voice to have audio.
        fn settle(&mut self, next: bool) {
            for _ in 0..400 {
                self.pump(5);
                let r = self.c.renderer.lock();
                let cur = r.current.as_ref().is_some_and(|v| v.is_ready());
                let nxt = !next || r.next.as_ref().is_some_and(|v| v.is_ready());
                if cur && nxt {
                    return;
                }
            }
            panic!("no audio");
        }

        /// Render `secs` of output (waiting for the decoders when starved).
        fn render(&mut self, secs: f64) {
            let (mut l, mut rr) = (vec![0.0; 480], vec![0.0; 480]);
            let mut blocks = 0;
            let total = (secs * 100.0) as usize;
            let mut guard = 0;
            while blocks < total {
                guard += 1;
                assert!(guard < 10_000, "starved");
                let underrun = {
                    let mut r = self.c.renderer.lock();
                    r.render(&mut l, &mut rr);
                    r.underrun
                };
                if underrun {
                    self.pump(5);
                } else {
                    blocks += 1;
                }
            }
            self.pump(1);
        }

        /// Render `secs`; returns (track id, source seconds per second, chain active).
        fn speed(&mut self, secs: f64) -> (TrackId, f64, bool) {
            let (id, p0) = {
                let r = self.c.renderer.lock();
                let v = r.current.as_ref().unwrap();
                (v.id, v.position())
            };
            self.render(secs);
            let r = self.c.renderer.lock();
            let v = r.current.as_ref().unwrap();
            assert_eq!(v.id, id, "track changed while measuring");
            (id, (v.position() - p0) / secs, r.chain.is_active())
        }
    }

    fn preset(speed: f32, speed_pitch: f32, reverb: f32, echo: f32) -> DspSettings {
        let mut d = DspSettings::default();
        d.audio.speed = speed;
        d.audio.speed_pitch = speed_pitch;
        d.audio.reverb = reverb;
        d.audio.echo = echo;
        d
    }

    fn load(rig: &mut Rig, id: TrackId, secs: f64) {
        rig.cmd(Cmd::Load { id, input: wav(secs, 44100), start_at: 0.0, stream_start: 0.0, autoplay: true });
    }

    /// "Skipping through songs, the sound preset stops working": every way the engine can move to
    /// another track must keep the tempo / tape speed and the effect chain.
    #[test]
    fn preset_survives_track_changes() {
        for (name, d, want) in [
            ("speedup", preset(1.35, 1.0, 0.0, 0.0), 1.35),
            ("speedup_tape", preset(1.0, 1.30, 0.0, 0.0), 1.30),
            ("slowed", preset(1.0, 0.82, 65.0, 15.0), 0.82),
        ] {
            let fx = d.needs_graph();
            let check = |rig: &mut Rig, what: &str, id: TrackId| {
                let _ = rig.speed(0.2); // past the stretcher's look-ahead
                let (got_id, sp, active) = rig.speed(0.5);
                assert_eq!(got_id, id, "{name} {what}");
                assert!((sp - want).abs() < 0.03, "{name} {what}: speed {sp}, want {want}");
                assert_eq!(active, fx, "{name} {what}: chain active");
            };
            for crossfade in [0.0f32, 1.0] {
                let mut rig = Rig::new();
                rig.cmd(Cmd::Crossfade(crossfade));
                rig.cmd(Cmd::Dsp(Box::new(d.clone())));
                // plain load
                load(&mut rig, 1, 6.0);
                rig.settle(false);
                check(&mut rig, "first track", 1);
                // prepare + load (the app's normal skip)
                rig.cmd(Cmd::Prepare { id: 2, start_at: 0.0, autoplay: true });
                load(&mut rig, 2, 6.0);
                rig.settle(false);
                check(&mut rig, "prepare+load", 2);
                // skip to the preloaded track (reuses its voice)
                rig.cmd(Cmd::Preload { id: 3, input: wav(6.0, 48000) });
                rig.settle(true);
                load(&mut rig, 3, 6.0);
                rig.settle(false);
                check(&mut rig, "skip to preloaded", 3);
                // skip to the preloaded track while it is still opening
                rig.cmd(Cmd::Preload { id: 4, input: wav(6.0, 44100) });
                load(&mut rig, 4, 6.0);
                rig.settle(false);
                check(&mut rig, "skip to opening preload", 4);
                // let it run into the preloaded next one by itself (gapless / crossfade)
                rig.cmd(Cmd::Preload { id: 5, input: wav(6.0, 48000) });
                rig.settle(true);
                for _ in 0..40 {
                    let done = rig.c.renderer.lock().current.as_ref().is_some_and(|v| v.id == 5);
                    if done && rig.c.renderer.lock().fading.is_empty() {
                        break;
                    }
                    rig.render(0.25);
                }
                check(&mut rig, "auto advance", 5);
                // skip back (plain load of an earlier track)
                load(&mut rig, 1, 6.0);
                rig.settle(false);
                check(&mut rig, "previous", 1);
                // "previous" a few seconds in restarts the song: a seek
                rig.cmd(Cmd::Seek(0.0));
                rig.settle(false);
                check(&mut rig, "restart (seek)", 1);
                // resume where it stopped: prepare at a position, then the load seeks there
                rig.cmd(Cmd::Prepare { id: 6, start_at: 2.0, autoplay: true });
                rig.cmd(Cmd::Seek(2.0));
                load(&mut rig, 6, 6.0);
                rig.settle(false);
                check(&mut rig, "load + seek", 6);
            }
        }
    }

    /// Let the current song play to its end.
    fn play_out(rig: &mut Rig) {
        let (mut l, mut r) = (vec![0.0; 480], vec![0.0; 480]);
        for _ in 0..20_000 {
            let done = {
                let mut rr = rig.c.renderer.lock();
                rr.render(&mut l, &mut r);
                rr.current.is_none()
            };
            if done {
                return;
            }
            rig.pump(0);
        }
        panic!("never ended");
    }

    /// The next song was still opening when the current one ended: the music stopped for good.
    #[test]
    fn late_preload_plays_after_the_end() {
        // Preloaded in time, but still opening at the end; and handed over only after the end.
        for handed_over_late in [false, true] {
            let mut rig = Rig::new();
            load(&mut rig, 1, 0.3);
            rig.settle(false);
            if !handed_over_late {
                rig.c.command(Cmd::Preload { id: 2, input: wav(3.0, 44100) });
            }
            // Only rendering: the decoder's `Ready` for the next song waits in the channel.
            let (mut l, mut r) = (vec![0.0; 480], vec![0.0; 480]);
            for _ in 0..200 {
                rig.c.renderer.lock().render(&mut l, &mut r);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(rig.c.renderer.lock().current.is_none(), "ended");
            rig.c.tick();
            if handed_over_late {
                rig.cmd(Cmd::Preload { id: 2, input: wav(3.0, 44100) });
            }
            assert_eq!(rig.c.state, PlayState::Buffering);
            rig.settle(false);
            rig.render(0.2);
            assert_eq!(rig.c.renderer.lock().current.as_ref().unwrap().id, 2);
            assert_eq!(rig.c.state, PlayState::Playing);
            let evs: Vec<_> = rig._ev.try_iter().collect();
            let at = |e: &EngineEvent| evs.iter().position(|x| x == e).unwrap_or_else(|| panic!("{e:?} in {evs:?}"));
            assert!(at(&EngineEvent::Ended(1)) < at(&EngineEvent::TrackStarted(2)));
        }
    }

    #[test]
    fn nothing_starts_by_itself_after_a_stop_or_pause() {
        for c in [Cmd::Stop, Cmd::Pause] {
            let mut rig = Rig::new();
            load(&mut rig, 1, 0.2);
            rig.settle(false);
            play_out(&mut rig);
            rig.cmd(c);
            rig.cmd(Cmd::Preload { id: 2, input: wav(1.0, 44100) });
            rig.pump(100);
            assert!(rig.c.renderer.lock().current.is_none());
            assert_ne!(rig.c.state, PlayState::Playing);
        }
    }

    /// "Pause when headphones disconnect" did nothing.
    #[test]
    fn unplugging_pauses_only_when_asked_and_when_the_device_is_gone() {
        for (setting, gone, paused) in [(true, true, true), (true, false, false), (false, true, false)] {
            let mut rig = Rig::new();
            rig.cmd(Cmd::PauseOnUnplug(setting));
            load(&mut rig, 1, 5.0);
            rig.settle(false);
            rig.render(0.1);
            let held = rig.c.hold();
            assert!(held && !rig.c.renderer.lock().playing, "silent while the devices change");
            rig.c.release(held, gone);
            rig.c.tick();
            assert_eq!(rig.c.state, if paused { PlayState::Paused } else { PlayState::Playing });
            assert_eq!(rig._ev.try_iter().any(|e| e == EngineEvent::Unplugged), paused);
            // Play goes on where it was.
            rig.cmd(Cmd::Play);
            rig.render(0.1);
            assert_eq!(rig.c.state, PlayState::Playing);
        }
        // Paused by the user: a device change never starts it.
        let mut rig = Rig::new();
        load(&mut rig, 1, 5.0);
        rig.settle(false);
        rig.cmd(Cmd::Pause);
        let held = rig.c.hold();
        rig.c.release(held, false);
        rig.c.tick();
        assert_eq!(rig.c.state, PlayState::Paused);
    }

    /// A reader that panics stands in for a decoder bug on a broken file.
    #[test]
    fn a_panicking_decoder_is_an_error() {
        struct Bad;
        impl Read for Bad {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                panic!("boom")
            }
        }
        impl Seek for Bad {
            fn seek(&mut self, _: std::io::SeekFrom) -> std::io::Result<u64> {
                Ok(0)
            }
        }
        let mut rig = Rig::new();
        let input = Input::Stream { reader: Box::new(Bad), len: None, ext_hint: Some("mp3".into()), seekable: true };
        rig.cmd(Cmd::Load { id: 1, input, start_at: 0.0, stream_start: 0.0, autoplay: true });
        for _ in 0..200 {
            rig.pump(5);
            if rig.c.state != PlayState::Buffering {
                break;
            }
        }
        assert_eq!(rig.c.state, PlayState::Stopped);
        assert!(rig._ev.try_iter().any(|e| matches!(e, EngineEvent::Error(1, _))));
    }

    #[test]
    fn rates_split_tempo_and_tape() {
        let mut s = DspSettings::default();
        s.audio.speed = 1.35;
        assert_eq!(rates(&s), (1.35f32 as f64, 1.0));
        s.audio.speed_pitch = 1.25;
        assert_eq!(rates(&s), (1.0, 1.25));
    }
}
