//! The player half of [`super::CoreBackend`]: which engine track id is which song, opening
//! streams off the UI thread, preloading the next song for crossfade / gapless, retries and
//! seeking by reopening.
//!
//! Skipping fast: every `play` bumps a generation, aborts the load in flight and tells the
//! engine at once (`Engine::prepare`), so the old song fades out right away and a stale load
//! never reaches the engine. The next song's stream link is resolved ahead (`prefetch`), and a
//! song the engine already preloaded starts from that preload.
//!
//! Errors (like the webview player's `recover`): a failed open or a stream that dies is
//! retried twice with fresh links from where it stopped, unless another try can't help (see
//! `trouble`); then `BackendEvent::Error` (the UI toasts and skips, or stays when there is no
//! connection). An open that takes over 15 s counts as failed.

#[path = "core_player/trouble.rs"]
mod trouble;

use super::key_of;
use crate::app_state::BackendEvent;
use noxx_audio::{Engine, EngineEvent, Input, PlayState, TrackId};
use noxx_core::{Core, Track};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Position ticks while playing.
const TICK: Duration = Duration::from_millis(250);
/// Listening time goes to Wrapped in pieces this long (at most this much is lost on a crash).
const LISTEN_CHUNK_MS: u64 = 30_000;
/// The webview player gave up on a stream after 15 s.
const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
/// Fresh-link retries before a song counts as unplayable (webview: `player.retries >= 2`).
const RETRIES: u32 = 2;
/// A song that played this long since the last retry may be retried twice again.
const STEADY_MS: u64 = 30_000;
const FALLBACK_TOAST: &str = "Not playable on SoundCloud, playing it from YouTube instead";

/// Which song the engine is on, and what comes next.
#[derive(Default)]
pub(super) struct Play {
    /// Bumped on every load / stop; stale opens are dropped.
    generation: u64,
    next_id: TrackId,
    cur: Option<Cur>,
    /// The song the UI says is next.
    want_next: Option<Track>,
    /// Loaded into the engine with `preload`, not started yet.
    pre: Option<Pre>,
    /// A preload is being opened for this key.
    pre_opening: Option<String>,
    /// The engine asked for the next song (`NeedNext`) for the current one.
    need_next: bool,
    /// The user paused (a song reloaded after an error or a seek then stays paused). The
    /// engine's state can't tell: it is `Stopped` after an error.
    paused: bool,
    /// The load in flight.
    task: Option<tokio::task::AbortHandle>,
}

struct Pre {
    id: TrackId,
    track: Track,
    opened: Opened,
}

/// What `open` learned about a stream besides the stream itself.
#[derive(Clone, Copy, Default)]
pub(super) struct Opened {
    pub seekable: bool,
    /// SoundCloud refused it; it plays from YouTube.
    pub fallback: bool,
    /// Streamed from the network (not a download, cached or local file): goes into the song cache.
    pub network: bool,
    /// Where the stream starts in the song (HLS reopened at a position), ms.
    pub starts_at_ms: u64,
}

struct Cur {
    id: TrackId,
    track: Track,
    key: String,
    seekable: bool,
    /// The stream is in the engine (a seek before that reopens it).
    loaded: bool,
    /// Where the load in flight starts.
    start_ms: u64,
    retries: u32,
    /// Playing time since it was loaded, ms.
    played_ms: u64,
    /// The engine played it to the end (nothing to seek in any more).
    ended: bool,
    /// Started by the engine itself (crossfade / gapless into the preloaded song). The UI's
    /// `play` for this song only confirms it.
    auto: bool,
    /// Streamed from the network and not handed to the song cache yet.
    cache: bool,
}

impl Cur {
    fn new(id: TrackId, track: Track, start_ms: u64, retries: u32) -> Cur {
        Cur {
            id,
            key: key_of(&track),
            track,
            seekable: true,
            loaded: false,
            start_ms,
            retries,
            played_ms: 0,
            ended: false,
            auto: false,
            cache: false,
        }
    }

    fn from_pre(pre: Pre, auto: bool) -> Cur {
        let mut c = Cur::new(pre.id, pre.track, 0, 0);
        c.loaded = true;
        c.auto = auto;
        c.seekable = pre.opened.seekable;
        c.cache = pre.opened.network;
        c
    }
}

impl Cur {
    /// It played for `ms` more: a stream that ran fine for a while gets its retries back
    /// (hiccups an hour apart in a long mix are not the same trouble).
    fn heard(&mut self, ms: u64) {
        self.played_ms += ms;
        if self.played_ms >= STEADY_MS {
            self.retries = 0;
        }
    }
}

impl Play {
    fn new_id(&mut self) -> TrackId {
        self.next_id += 1;
        self.next_id
    }

    fn is_cur(&self, id: TrackId) -> bool {
        self.cur.as_ref().is_some_and(|c| c.id == id)
    }

    /// Forgets the preloaded song. True when the current one has ended and was waiting for
    /// it: nothing starts by itself any more, so the UI has to hear of the end.
    fn drop_pre(&mut self) -> bool {
        self.pre.take().is_some() && self.cur.as_ref().is_some_and(|c| c.ended)
    }

    /// Ends the load in flight (if any) and makes every open still running stale.
    fn invalidate(&mut self) {
        self.generation += 1;
        if let Some(t) = self.task.take() {
            t.abort();
        }
        self.pre = None;
        self.pre_opening = None;
        self.need_next = false;
    }
}

#[derive(Clone)]
pub(super) struct Player {
    core: Arc<Core>,
    engine: Option<Arc<Engine>>,
    tx: flume::Sender<BackendEvent>,
    play: Arc<Mutex<Play>>,
    /// The id of the song whose listening time goes to Wrapped (the one the UI played).
    listening: Arc<Mutex<Option<String>>>,
}

impl Player {
    pub(super) fn new(
        core: Arc<Core>,
        engine: Option<(Arc<Engine>, flume::Receiver<EngineEvent>)>,
        tx: flume::Sender<BackendEvent>,
    ) -> Player {
        let p = Player {
            core,
            engine: engine.as_ref().map(|(e, _)| e.clone()),
            tx,
            play: Arc::default(),
            listening: Arc::default(),
        };
        if let Some((_, events)) = engine {
            p.forward_engine_events(events);
            p.tick_position();
        }
        p
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Play> {
        self.play.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, ev: BackendEvent) {
        let _ = self.tx.send(ev);
    }

    fn history(&self, t: &Track) {
        *self.listening.lock().unwrap_or_else(|e| e.into_inner()) = Some(t.id.clone());
        let (c, t) = (self.core.clone(), t.clone());
        self.core.rt.spawn(async move {
            let _ = c.history().add(&t).await;
            let _ = c.wrapped().start(&t).await;
        });
    }

    /// Hands `ms` heard of `id` to Wrapped.
    fn listened(&self, id: String, ms: u64) {
        let c = self.core.clone();
        self.core.rt.spawn(async move {
            if let Err(e) = c.wrapped().listen(&id, ms).await {
                log::debug!("wrapped listen: {e:#}");
            }
        });
    }

    // ------------------------------------------------------------ commands

    pub(super) fn play(&self, t: Track, start_ms: u64) {
        let key = key_of(&t);
        let mut p = self.lock();
        p.paused = false;
        if start_ms == 0 {
            if let Some(cur) = p.cur.as_mut().filter(|c| c.auto && c.key == key) {
                // Already playing: the engine crossfaded / went gapless into it. The UI set
                // `loading` for it, and the engine's state doesn't change: clear it here.
                cur.auto = false;
                drop(p);
                if let Some(e) = &self.engine {
                    e.play();
                }
                self.send(BackendEvent::State { playing: true, loading: false });
                self.history(&t);
                return;
            }
            // Skipped to the song that is already preloaded: start that.
            if let Some(pre) = p.pre.take().filter(|pre| key_of(&pre.track) == key) {
                p.invalidate();
                let (id, fallback) = (pre.id, pre.opened.fallback);
                p.cur = Some(Cur::from_pre(pre, false));
                drop(p);
                if let Some(e) = &self.engine {
                    // The input is dropped: the engine promotes its preloaded voice.
                    e.load(id, Input::File(PathBuf::new()), Duration::ZERO, true);
                }
                // Ready already: the engine stays Playing and says nothing, so no `loading`.
                // Still opening: it reports Buffering, then Playing.
                self.send(BackendEvent::State { playing: true, loading: false });
                if fallback {
                    self.send(BackendEvent::Toast(FALLBACK_TOAST.into()));
                }
                self.history(&t);
                return;
            }
        }
        drop(p);
        self.history(&t);
        self.load(t, start_ms, false, 0, true);
    }

    pub(super) fn pause(&self) {
        self.lock().paused = true;
        if let Some(e) = &self.engine {
            e.pause();
        }
    }

    pub(super) fn resume(&self) {
        let reload = {
            let mut p = self.lock();
            p.paused = false;
            p.cur.as_ref().filter(|c| c.ended).map(|c| c.track.clone())
        };
        match reload {
            // Played to the end (last song of the queue): play it again.
            Some(t) => self.load(t, 0, false, 0, true),
            None => {
                if let Some(e) = &self.engine {
                    e.play();
                }
            }
        }
    }

    pub(super) fn seek(&self, ms: u64) {
        let Some(engine) = self.engine.clone() else { return };
        let reload = {
            let mut p = self.lock();
            let autoplay = !p.paused;
            let Some(c) = p.cur.as_mut() else { return };
            // Still opening (start there instead: the stream may have to start elsewhere), HLS
            // can't seek, and a song that ended has nothing left in the engine (repeat one):
            // open it again from there.
            (!c.loaded || !c.seekable || c.ended).then(|| (c.track.clone(), c.retries, autoplay))
        };
        match reload {
            Some((t, retries, autoplay)) => self.load(t, ms, false, retries, autoplay),
            None => engine.seek(Duration::from_millis(ms)),
        }
    }

    pub(super) fn stop(&self) {
        {
            let mut p = self.lock();
            p.invalidate();
            p.cur = None;
        }
        if let Some(e) = &self.engine {
            e.stop();
        }
    }

    pub(super) fn set_pause_on_unplug(&self, on: bool) {
        if let Some(e) = &self.engine {
            e.set_pause_on_unplug(on);
        }
    }

    pub(super) fn set_crossfade(&self, secs: f32) {
        if let Some(e) = &self.engine {
            e.set_crossfade(secs);
        }
    }

    /// The song after the current one changed (or was confirmed).
    pub(super) fn preload(&self, next: Option<Track>) {
        let mut p = self.lock();
        let next_key = next.as_ref().map(key_of);
        let mut over = false;
        // A different next song than the one preloaded: the engine must not advance into it.
        if p.pre.as_ref().is_some_and(|pre| Some(key_of(&pre.track)) != next_key) {
            over = p.drop_pre();
            if let Some(e) = &self.engine {
                e.clear_next();
            }
        }
        if p.pre_opening.is_some() && p.pre_opening != next_key {
            p.pre_opening = None;
        }
        p.want_next = next.clone();
        // The engine already asked for it (or the queue was refilled after it did).
        let ask = p.need_next && p.pre.is_none() && p.pre_opening.is_none();
        drop(p);
        if over {
            self.send(BackendEvent::Ended);
        }
        if ask {
            self.start_preload();
        } else if let Some(t) = next {
            self.prefetch(t);
        }
    }

    /// Resolves the stream link of a song that will probably play soon, so starting it skips
    /// the API round trips (the core caches links).
    fn prefetch(&self, t: Track) {
        if self.engine.is_none() {
            return;
        }
        let c = self.core.clone();
        self.core.rt.spawn(async move {
            // A Spotify Liked song: finding its match is the slow part.
            let t = if t.id.starts_with("sp:") {
                match super::likes::playable(&c, &t).await {
                    Ok(m) => m,
                    Err(e) => return log::debug!("prefetch {}: {e:#}", t.id),
                }
            } else {
                t
            };
            let info: noxx_core::TrackInfo = (&t).into();
            if let Err(e) = c.resolve(&info, false).await {
                log::debug!("prefetch {}: {e:#}", t.id);
            }
        });
    }

    // ------------------------------------------------------------ loading

    /// Resolves and loads `track` into the engine as the current song.
    fn load(&self, track: Track, start_ms: u64, fresh: bool, retries: u32, autoplay: bool) {
        self.load_after(Duration::ZERO, None, track, start_ms, fresh, retries, autoplay);
    }

    /// `load`, opening the stream after `wait`. `only_for`: only while this load is still the
    /// current one (the user may have moved on).
    #[allow(clippy::too_many_arguments)]
    fn load_after(&self, wait: Duration, only_for: Option<TrackId>, track: Track, start_ms: u64, fresh: bool, retries: u32, autoplay: bool) {
        let Some(engine) = self.engine.clone() else {
            self.send(BackendEvent::Error { key: key_of(&track), message: "There is no audio output to play on".into(), stay: true });
            return;
        };
        let (id, generation) = {
            let mut p = self.lock();
            if only_for.is_some_and(|id| !p.is_cur(id)) {
                return;
            }
            p.invalidate();
            p.paused = !autoplay;
            let id = p.new_id();
            p.cur = Some(Cur::new(id, track.clone(), start_ms, retries));
            if track.duration > 0 {
                engine.set_duration_hint(id, Duration::from_secs(track.duration));
            }
            // The old song fades out now, not when the new one is ready. Sent under the lock,
            // like `start_preload`: a preload for the old song can't slip in behind it.
            engine.prepare(id, Duration::from_millis(start_ms), autoplay);
            (id, p.generation)
        };
        self.send(BackendEvent::State { playing: autoplay, loading: true });
        let me = self.clone();
        let task = self.core.rt.spawn(async move {
            let stale = || me.lock().generation != generation;
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            let res = tokio::time::timeout(OPEN_TIMEOUT, open(&me.core, &track, fresh, start_ms, &stale)).await;
            let res = match res {
                Ok(r) => r,
                Err(_) => Err(anyhow::anyhow!("no stream after 15 s")),
            };
            match res {
                Ok(Some((input, opened))) => {
                    let start = {
                        let mut p = me.lock();
                        if p.generation != generation {
                            return;
                        }
                        p.task = None;
                        let Some(c) = p.cur.as_mut() else { return };
                        c.seekable = opened.seekable;
                        c.cache = opened.network;
                        c.loaded = true;
                        c.start_ms
                    };
                    let ms = Duration::from_millis;
                    engine.load_from(id, input, ms(start), ms(opened.starts_at_ms), true);
                    if opened.fallback && retries == 0 && start_ms == 0 {
                        me.send(BackendEvent::Toast(FALLBACK_TOAST.into()));
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    if stale() {
                        return;
                    }
                    log::warn!("open {}: {e:#}", track.id);
                    me.failed(id, format!("{e:#}"));
                }
            }
        });
        let mut p = self.lock();
        if p.generation == generation {
            p.task = Some(task.abort_handle());
        }
    }

    /// The current song failed (open or mid-stream): retry with a fresh link from where it
    /// was, or give up and tell the UI.
    fn failed(&self, id: TrackId, message: String) {
        let trouble = trouble::of(&message);
        let retry = {
            let mut p = self.lock();
            let autoplay = !p.paused;
            let Some(c) = p.cur.as_mut().filter(|c| c.id == id) else { return };
            let waits = trouble.waits();
            match waits.get(c.retries as usize) {
                Some(&wait) => {
                    let at = if c.loaded {
                        self.engine.as_ref().map(|e| e.position().as_millis() as u64).unwrap_or(0)
                    } else {
                        c.start_ms
                    };
                    Ok((c.track.clone(), at, c.retries + 1, wait, autoplay))
                }
                None => {
                    // The engine has nothing of it any more: play opens it again.
                    c.ended = true;
                    Err(c.key.clone())
                }
            }
        };
        match retry {
            Ok((t, at, n, wait, autoplay)) => {
                log::info!("retrying {} at {at} ms with a fresh link ({n}/{RETRIES}): {message}", t.id);
                self.load_after(wait, Some(id), t, at, true, n, autoplay);
            }
            Err(key) => {
                // Nothing will play: leave Buffering, or the spinner stays.
                if let Some(e) = &self.engine {
                    e.stop();
                }
                self.send(BackendEvent::Error { key, message: trouble.text(&message), stay: trouble == trouble::Trouble::Offline })
            }
        }
    }

    /// Opens `want_next` and hands it to the engine as the preloaded song.
    fn start_preload(&self) {
        let Some(engine) = self.engine.clone() else { return };
        let (id, track, generation, cur_id) = {
            let mut p = self.lock();
            let Some(track) = p.want_next.clone() else { return };
            let Some(cur_id) = p.cur.as_ref().filter(|c| c.loaded && !c.ended).map(|c| c.id) else { return };
            p.pre_opening = Some(key_of(&track));
            let id = p.new_id();
            (id, track, p.generation, cur_id)
        };
        let me = self.clone();
        self.core.rt.spawn(async move {
            let key = key_of(&track);
            let ok = |p: &Play| {
                p.generation == generation
                    && p.cur.as_ref().is_some_and(|c| c.id == cur_id && !c.ended)
                    && p.pre.is_none()
                    && p.pre_opening.as_deref() == Some(key.as_str())
            };
            let stale = || !ok(&me.lock());
            match open(&me.core, &track, false, 0, &stale).await {
                Ok(Some((input, opened))) => {
                    let mut p = me.lock();
                    if !ok(&p) {
                        return;
                    }
                    p.pre_opening = None;
                    p.pre = Some(Pre { id, track: track.clone(), opened });
                    if track.duration > 0 {
                        engine.set_duration_hint(id, Duration::from_secs(track.duration));
                    }
                    engine.preload(id, input);
                }
                Ok(None) => {}
                Err(e) => {
                    log::warn!("preload {}: {e:#}", track.id);
                    let mut p = me.lock();
                    if p.pre_opening.as_deref() == Some(key.as_str()) {
                        p.pre_opening = None;
                    }
                }
            }
        });
    }

    // ------------------------------------------------------------ engine → UI

    fn forward_engine_events(&self, events: flume::Receiver<EngineEvent>) {
        let me = self.clone();
        let _ = std::thread::Builder::new()
            .name("noxx-engine-events".into())
            .spawn(move || {
                while let Ok(ev) = events.recv() {
                    me.engine_event(ev);
                }
            });
    }

    fn engine_event(&self, ev: EngineEvent) {
        let mut p = self.lock();
        match ev {
            EngineEvent::State(st) => {
                let (playing, loading) = match st {
                    PlayState::Playing => (true, false),
                    PlayState::Buffering => (true, true),
                    PlayState::Paused | PlayState::Stopped => (false, false),
                };
                drop(p);
                self.send(BackendEvent::State { playing, loading });
            }
            EngineEvent::TrackStarted(id) => {
                if p.pre.as_ref().is_some_and(|pre| pre.id == id) {
                    // The engine moved on to the preloaded song by itself: tell the UI the old
                    // one ended; its `play` for the next one only confirms it.
                    let pre = p.pre.take().unwrap();
                    let fallback = pre.opened.fallback;
                    p.need_next = false;
                    p.cur = Some(Cur::from_pre(pre, true));
                    drop(p);
                    self.send(BackendEvent::Ended);
                    if fallback {
                        self.send(BackendEvent::Toast(FALLBACK_TOAST.into()));
                    }
                }
            }
            EngineEvent::Duration(id, d) => {
                if p.is_cur(id) {
                    drop(p);
                    if let Some(e) = &self.engine {
                        self.send(BackendEvent::Position {
                            ms: e.position().as_millis() as u64,
                            duration_ms: d.as_millis() as u64,
                        });
                    }
                }
            }
            EngineEvent::Ended(id) => {
                if let Some(c) = p.cur.as_mut().filter(|c| c.id == id) {
                    c.ended = true;
                    // With a preloaded song the engine starts it next, also when it is still
                    // opening (`TrackStarted` reports the end).
                    if p.pre.is_none() {
                        drop(p);
                        self.send(BackendEvent::Ended);
                    }
                }
            }
            EngineEvent::NeedNext(id) => {
                if p.is_cur(id) {
                    p.need_next = true;
                    let go = p.pre.is_none() && p.pre_opening.is_none() && p.want_next.is_some();
                    drop(p);
                    if go {
                        self.start_preload();
                    }
                }
            }
            EngineEvent::Error(id, msg) => {
                if p.is_cur(id) {
                    drop(p);
                    self.failed(id, msg);
                } else if p.pre.as_ref().is_some_and(|pre| pre.id == id) {
                    // Not again for this song: it gets its own tries when it is its turn.
                    if p.drop_pre() {
                        drop(p);
                        self.send(BackendEvent::Ended);
                    }
                }
            }
            EngineEvent::DeviceChanged => {}
            EngineEvent::Unplugged => {
                p.paused = true;
                drop(p);
                self.send(BackendEvent::Toast("Paused: the audio output was disconnected".into()));
            }
        }
    }

    fn tick_position(&self) {
        let me = self.clone();
        let Some(engine) = self.engine.clone() else { return };
        let _ = std::thread::Builder::new()
            .name("noxx-position".into())
            .spawn(move || {
                // Time heard of one song, handed over every 30 s, on a pause and on a change.
                let mut heard: Option<(String, u64)> = None;
                loop {
                    std::thread::sleep(TICK);
                    let playing = engine.state() == PlayState::Playing;
                    let id = me.listening.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    if let Some((was, ms)) = heard.take() {
                        if playing && Some(&was) == id.as_ref() && ms < LISTEN_CHUNK_MS {
                            heard = Some((was, ms));
                        } else {
                            me.listened(was, ms);
                        }
                    }
                    if !playing {
                        continue;
                    }
                    if let Some(id) = id {
                        heard.get_or_insert((id, 0)).1 += TICK.as_millis() as u64;
                    }
                    let ms = engine.position().as_millis() as u64;
                    let duration_ms = engine.duration().map(|d| d.as_millis() as u64).unwrap_or(0);
                    if me.tx.send(BackendEvent::Position { ms, duration_ms }).is_err() {
                        break;
                    }
                    if let Some(c) = me.lock().cur.as_mut() {
                        c.heard(TICK.as_millis() as u64);
                    }
                    me.song_cache(ms, duration_ms);
                }
            });
    }

    /// Like the webview's cache.js: a streamed song that played for 30 s (or half of a short
    /// one) goes into the song cache, so it starts instantly next time.
    fn song_cache(&self, ms: u64, duration_ms: u64) {
        let track = {
            let mut p = self.lock();
            let Some(c) = p.cur.as_mut().filter(|c| c.cache && c.loaded) else { return };
            let need = if duration_ms > 0 { 30_000.min(duration_ms / 2) } else { 30_000 };
            if ms < need {
                return;
            }
            c.cache = false;
            c.track.clone()
        };
        if !self.core.prefs().with(|p| p.song_cache) || track.id.is_empty() || track.source == "local" {
            return;
        }
        let c = self.core.clone();
        self.core.rt.spawn(async move {
            if let Err(e) = c.call("audiocache.add", serde_json::json!({ "track": track })).await {
                log::warn!("audiocache add: {e:#}");
            }
        });
    }
}

/// Resolve (downloads, cache, local file, SoundCloud, YouTube fallback) and open the stream.
/// `Ok(None)`: `stale()` turned true on the way (a newer load won), nothing was opened.
pub(super) async fn open(
    core: &Arc<Core>,
    track: &Track,
    fresh: bool,
    start_ms: u64,
    stale: &(dyn Fn() -> bool + Sync),
) -> anyhow::Result<Option<(Input, Opened)>> {
    // A Spotify Liked song: play its match (found once, then remembered).
    let matched;
    let track = if track.id.starts_with("sp:") {
        matched = super::likes::playable(core, track).await?;
        &matched
    } else {
        track
    };
    let info: noxx_core::TrackInfo = track.into();
    let res = core.resolve(&info, fresh).await?;
    let fallback = res.via == noxx_core::stream::Via::YouTubeFallback;
    if let noxx_core::ResolvedStream::File(p) = &res.stream {
        let opened = Opened { seekable: true, fallback, network: false, starts_at_ms: 0 };
        return Ok(Some((Input::File(PathBuf::from(p)), opened)));
    }
    if stale() {
        return Ok(None);
    }
    let c = core.clone();
    let stream = res.stream.clone();
    let start = start_ms as f64 / 1000.0;
    let s = tokio::task::spawn_blocking(move || c.open_stream_at(&stream, start)).await??;
    let starts_at_ms = (s.starts_at * 1000.0) as u64;
    let opened = Opened { seekable: s.seekable, fallback, network: true, starts_at_ms };
    Ok(Some((
        Input::Stream {
            reader: Box::new(s.reader),
            len: s.len,
            ext_hint: s.ext_hint,
            seekable: s.seekable,
        },
        opened,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        serde_json::from_value(serde_json::json!({ "id": id, "title": id, "artist": "a", "duration": 100, "artwork": "", "url": "" })).unwrap()
    }

    /// No engine, no network: only the bookkeeping.
    fn player() -> (Player, flume::Receiver<BackendEvent>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("noxx-player-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        let core = Core::start_quiet(noxx_core::Paths::at(dir.clone(), false)).expect("core");
        let (tx, rx) = flume::unbounded();
        (Player::new(core, None, tx), rx, dir)
    }

    /// The spinner bug: after the engine crossfades into the preloaded song, the UI's `play`
    /// for it (which set `loading`) must hear that it is playing.
    #[test]
    fn crossfade_into_preloaded_song_clears_loading() {
        let (p, rx, dir) = player();
        {
            let mut g = p.lock();
            let mut c = Cur::new(1, track("1"), 0, 0);
            c.loaded = true;
            g.cur = Some(c);
            g.pre = Some(Pre { id: 2, track: track("2"), opened: Opened { seekable: true, ..Default::default() } });
        }
        p.engine_event(EngineEvent::TrackStarted(2));
        assert!(matches!(rx.try_recv(), Ok(BackendEvent::Ended)));
        assert!(p.lock().cur.as_ref().is_some_and(|c| c.id == 2 && c.auto));
        p.play(track("2"), 0);
        let evs: Vec<_> = rx.try_iter().collect();
        assert!(
            evs.iter().any(|e| matches!(e, BackendEvent::State { playing: true, loading: false })),
            "{evs:?}"
        );
        assert!(!p.lock().cur.as_ref().unwrap().auto);
        p.core.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The engine must not advance into a song that is no longer next, and a stale preload
    /// can't come back.
    #[test]
    fn changed_next_song_drops_the_preload() {
        let (p, _rx, dir) = player();
        {
            let mut g = p.lock();
            let mut c = Cur::new(1, track("1"), 0, 0);
            c.loaded = true;
            g.cur = Some(c);
            g.pre = Some(Pre { id: 2, track: track("2"), opened: Opened::default() });
            g.want_next = Some(track("2"));
        }
        // Same song: kept.
        p.preload(Some(track("2")));
        assert!(p.lock().pre.is_some());
        p.preload(Some(track("3")));
        assert!(p.lock().pre.is_none());
        assert_eq!(p.lock().want_next.as_ref().map(|t| t.id.clone()), Some("3".into()));
        // A TrackStarted for the dropped preload is ignored (no Ended for the UI).
        p.engine_event(EngineEvent::TrackStarted(2));
        assert!(p.lock().cur.as_ref().is_some_and(|c| c.id == 1));
        p.core.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ended without a preload marks the song ended (a seek / resume then reopens it).
    #[test]
    fn end_of_queue_is_reported_once() {
        let (p, rx, dir) = player();
        {
            let mut g = p.lock();
            let mut c = Cur::new(1, track("1"), 0, 0);
            c.loaded = true;
            g.cur = Some(c);
        }
        p.engine_event(EngineEvent::Ended(7)); // not ours
        assert!(rx.try_recv().is_err());
        p.engine_event(EngineEvent::Ended(1));
        assert!(matches!(rx.try_recv(), Ok(BackendEvent::Ended)));
        assert!(p.lock().cur.as_ref().unwrap().ended);
        p.core.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A song whose next one is preloaded in the engine; `ended`: it has played out.
    fn with_pre(p: &Player, ended: bool) {
        let mut g = p.lock();
        let mut c = Cur::new(1, track("1"), 0, 0);
        c.loaded = true;
        c.ended = ended;
        g.cur = Some(c);
        g.pre = Some(Pre { id: 2, track: track("2"), opened: Opened::default() });
    }

    /// The current song ended while the preloaded one was still opening. The engine starts it
    /// when it is ready; if it never will be, the UI has to hear of the end or the music stops.
    #[test]
    fn end_with_a_preload_is_reported_when_it_starts_or_fails() {
        let (p, rx, dir) = player();
        // It starts.
        with_pre(&p, false);
        p.engine_event(EngineEvent::Ended(1));
        assert!(rx.try_recv().is_err(), "the next song is about to start");
        p.engine_event(EngineEvent::TrackStarted(2));
        assert!(matches!(rx.try_recv(), Ok(BackendEvent::Ended)));
        // It fails.
        with_pre(&p, false);
        p.engine_event(EngineEvent::Ended(1));
        p.engine_event(EngineEvent::Error(2, "broken".into()));
        assert!(matches!(rx.try_recv(), Ok(BackendEvent::Ended)));
        // The queue changes.
        with_pre(&p, true);
        p.preload(None);
        assert!(matches!(rx.try_recv(), Ok(BackendEvent::Ended)));
        // While the song still plays, neither is an end.
        with_pre(&p, false);
        p.engine_event(EngineEvent::Error(2, "broken".into()));
        with_pre(&p, false);
        p.preload(None);
        assert!(rx.try_recv().is_err());
        p.core.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retries_come_back_after_steady_playback() {
        let mut c = Cur::new(1, track("1"), 0, 2);
        c.heard(STEADY_MS - 1);
        assert_eq!(c.retries, 2);
        c.heard(1);
        assert_eq!(c.retries, 0);
    }

    /// Another try can't help: the UI hears of it at once, in plain words.
    #[test]
    fn hopeless_errors_are_not_retried() {
        let (p, rx, dir) = player();
        with_pre(&p, false);
        p.lock().pre = None;
        p.engine_event(EngineEvent::Error(1, "No playable stream for this track. (no YouTube match either)".into()));
        match rx.try_recv() {
            Ok(BackendEvent::Error { key, message, stay }) => {
                assert_eq!(key, "sc:1");
                assert!(!stay && !message.contains("stream"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        assert!(p.lock().cur.as_ref().unwrap().ended, "play opens it again");
        p.core.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
