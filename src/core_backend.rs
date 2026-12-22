//! The real [`Backend`]: `noxx-core` for everything online and on disk, `noxx-audio`
//! for playback. Replaces `crate::demo::DemoBackend` (still used with `NOXX_BACKEND=demo`
//! or when the core can't start).
//!
//! Every query runs on the core's tokio runtime and comes back through a `JoinHandle`,
//! so the GPUI executor never has to be inside tokio. Engine commands go straight to the
//! engine through `player` (`core_player.rs`): which engine track id is which song,
//! opening streams off the UI thread, preloading for crossfade / gapless, retries.

use crate::app_state::{Backend, BackendEvent, Fut};
use crate::model::*;
use anyhow::{Context as _, anyhow};
use noxx_audio::{DspSettings, Engine, EngineConfig};
use noxx_core::{Core, CoreEvent, Paths, Track};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

#[path = "core_player.rs"]
mod player;
mod accounts;
mod browse;
mod imports;
mod likes;

pub struct CoreBackend {
    core: Arc<Core>,
    engine: Option<Arc<Engine>>,
    tx: flume::Sender<BackendEvent>,
    rx: flume::Receiver<BackendEvent>,
    /// key -> the core track it came from, so rows map back losslessly.
    tracks: Tracks,
    player: player::Player,
    /// Writes settings to the shared files and applies what changed.
    saver: crate::prefs_bridge::Saver,
}

type Tracks = Arc<Mutex<HashMap<String, Track>>>;

// ------------------------------------------------------------------ conversions

fn key_of(t: &Track) -> String {
    if t.id.contains(':') {
        t.id.clone()
    } else {
        format!("sc:{}", t.id)
    }
}

/// `sc:123` -> `123`; `yt:..` and `local:..` stay (that is the core id).
fn core_id(key: &str) -> String {
    key.strip_prefix("sc:").unwrap_or(key).to_string()
}

fn source_of(t: &Track) -> Source {
    match t.source.as_str() {
        "" | "soundcloud" => Source::SoundCloud,
        "ytm" | "ytmusic" => Source::YouTubeMusic,
        "local" | "file" => Source::Local,
        "spotify" => Source::Spotify,
        _ if t.id.starts_with("local:") || !t.path.is_empty() => Source::Local,
        _ if t.id.starts_with("yt:") => Source::YouTube,
        _ => Source::SoundCloud,
    }
}

/// SoundCloud hands out 100 px `-large` covers; the player shows them up to ~300 px.
fn big_art(url: &str) -> String {
    if url.contains("sndcdn.com") { url.replace("-large.", "-t500x500.") } else { url.to_string() }
}

fn opt(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn row(t: &Track, liked: bool) -> TrackRow {
    TrackRow {
        key: key_of(t),
        title: t.title.clone(),
        artist: t.artist.clone(),
        artist_id: opt(&t.artist_id),
        album: None,
        duration_ms: t.duration * 1000,
        artwork: opt(&t.artwork).map(|a| big_art(&a)),
        source: source_of(t),
        liked,
        genre: opt(&t.genre),
        url: opt(&t.url),
    }
}

/// A row without a remembered core track (a saved session, another window).
fn track_from_row(r: &TrackRow) -> Track {
    let source = match r.source {
        Source::SoundCloud => "",
        Source::YouTube => "youtube",
        Source::YouTubeMusic => "ytm",
        Source::Local => "local",
        Source::Spotify => "spotify",
    };
    let id = core_id(&r.key);
    let path = if r.source == Source::Local {
        id.strip_prefix("local:").unwrap_or("").to_string()
    } else {
        String::new()
    };
    serde_json::from_value(json!({
        "id": id,
        "title": r.title,
        "artist": r.artist,
        "duration": r.duration_ms / 1000,
        "artwork": r.artwork.clone().unwrap_or_default(),
        "url": r.url.clone().unwrap_or_default(),
        "artist_id": r.artist_id.clone().unwrap_or_default(),
        "genre": r.genre.clone().unwrap_or_default(),
        "source": source,
        "path": path,
    }))
    .expect("track json")
}

/// Converts and remembers core tracks.
#[derive(Clone)]
pub(crate) struct Conv {
    tracks: Tracks,
    core: Arc<Core>,
}

impl Conv {
    pub(crate) fn rows(&self, list: &[Track]) -> Vec<TrackRow> {
        let lib = self.core.library();
        let mut map = self.tracks.lock().unwrap();
        // Bounded: rows not in the map fall back to `track_from_row`. A row doesn't hold the
        // path of a local file, so those stay.
        if map.len() > 20_000 {
            map.retain(|_, t| !t.path.is_empty());
        }
        list.iter()
            .map(|t| {
                let r = row(t, lib.is_favorite(&t.id));
                map.insert(r.key.clone(), t.clone());
                r
            })
            .collect()
    }

    /// Tracks inside JSON (`Track`-shaped objects).
    fn rows_of(&self, v: &Value) -> Vec<TrackRow> {
        let list: Vec<Track> = v
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| serde_json::from_value(x.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        self.rows(&list)
    }

    pub(crate) fn track(&self, r: &TrackRow) -> Track {
        self.tracks
            .lock()
            .unwrap()
            .get(&r.key)
            .cloned()
            .map(|mut t| {
                // A remembered track without a cover never drops the one the row shows.
                if t.artwork.trim().is_empty() {
                    if let Some(a) = &r.artwork {
                        t.artwork = a.clone();
                    }
                }
                t
            })
            .unwrap_or_else(|| track_from_row(r))
    }
}

fn s(v: &Value, k: &str) -> String {
    match &v[k] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn year(v: &Value) -> Option<u16> {
    v["year"]
        .as_u64()
        .map(|y| y as u16)
        .or_else(|| s(v, "year").get(..4).and_then(|y| y.parse().ok()))
}

fn account_of(st: &noxx_core::ScStatus, likes: noxx_core::LikesWaiting) -> AccountInfo {
    AccountInfo {
        signed_in: st.logged_in,
        expired: st.expired,
        name: opt(&st.username),
        avatar: opt(&st.avatar),
        ends_at: st.ends_at,
        likes_waiting: likes.count,
        likes_blocked: likes.blocked,
    }
}

fn local_card(p: &noxx_core::LocalPlaylist) -> PlaylistCard {
    PlaylistCard {
        id: p.id.clone(),
        title: p.name.clone(),
        subtitle: plural(p.tracks.len(), "song", "songs"),
        artwork: p.tracks.iter().find_map(|t| opt(&t.artwork)),
        track_count: p.tracks.len(),
        kind: PlaylistKind::Local,
        source: Source::SoundCloud,
    }
}

const SC_PLAYLIST: &str = "scpl:";

fn dsp_of(p: &SoundPrefs) -> DspSettings {
    let mut d = DspSettings::default();
    d.hq_on = p.enhancer_on;
    d.hq.engine = p.enhancer.label().to_string();
    d.hq.vocal = p.vocal;
    d.hq.air = p.air;
    d.hq.bass = p.bass;
    d.normalize = p.normalize;
    let a = &mut d.audio;
    a.eq.low = p.tone[0];
    a.eq.mid = p.tone[1];
    a.eq.high = p.tone[2];
    a.eq_bands = p.bands;
    a.distortion = p.distortion;
    a.echo = p.echo;
    a.reverb = p.reverb;
    a.speed = p.speed;
    a.speed_pitch = p.speed_pitch;
    a.pitch = p.pitch;
    a.volume = p.gain;
    d
}

// ------------------------------------------------------------------ backend

impl CoreBackend {
    pub fn start() -> anyhow::Result<CoreBackend> {
        let paths = Paths::detect().context("data folder")?;
        let core = Core::start(paths, crate::VERSION)?;
        let (tx, rx) = flume::unbounded();
        let engine = match Engine::start(EngineConfig::default()) {
            Ok((e, events)) => Some((Arc::new(e), events)),
            Err(e) => {
                log::error!("audio engine: {e:#}");
                let _ = tx.send(BackendEvent::ToastError(format!("No audio output: {e}")));
                None
            }
        };
        let me = CoreBackend {
            engine: engine.as_ref().map(|(e, _)| e.clone()),
            player: player::Player::new(core.clone(), engine, tx.clone()),
            core,
            tx,
            rx,
            tracks: Arc::default(),
            saver: Default::default(),
        };
        me.forward_core_events();
        Ok(me)
    }

    pub fn core(&self) -> &Arc<Core> {
        &self.core
    }

    pub(crate) fn conv(&self) -> Conv {
        Conv {
            tracks: self.tracks.clone(),
            core: self.core.clone(),
        }
    }

    /// The "Music from" setting. Not `load_prefs`: that also sets the engine up (it opened the
    /// chosen output device again, a gap in the music) and waits for the feature files.
    fn sources(&self) -> MusicSources {
        self.core.prefs().with(crate::prefs_bridge::sources_of)
    }

    /// Runs `f` on the core runtime.
    fn task<T: Send + 'static>(
        &self,
        f: impl Future<Output = anyhow::Result<T>> + Send + 'static,
    ) -> Fut<T> {
        let h = self.core.rt.spawn(f);
        Box::pin(async move { h.await.map_err(|e| anyhow!("task failed: {e}"))? })
    }

    fn forward_core_events(&self) {
        let mut rx = self.core.events.subscribe();
        let tx = self.tx.clone();
        let conv = self.conv();
        self.core.rt.spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let ev = match rx.recv().await {
                    Ok(ev) => ev,
                    Err(RecvError::Lagged(_)) => {
                        let _ = tx.send(BackendEvent::LibraryChanged);
                        continue;
                    }
                    Err(RecvError::Closed) => break,
                };
                let out = match ev {
                    CoreEvent::ScStatus(st) => BackendEvent::Account(account_of(&st, conv.core.soundcloud().likes_waiting())),
                    CoreEvent::SignInWindow(step) => BackendEvent::SignIn(match step {
                        noxx_core::signin_window::Step::Open { again } => crate::app_state::SignInStep::Open { again },
                        noxx_core::signin_window::Step::Finishing => crate::app_state::SignInStep::Finishing,
                    }),
                    CoreEvent::LibraryChanged(_) | CoreEvent::LocalFilesChanged { .. } => {
                        BackendEvent::LibraryChanged
                    }
                    CoreEvent::ScLikeError(e) => BackendEvent::ToastError(e),
                    CoreEvent::DownloadProgress(job) => {
                        let state = match job.state {
                            "done" => DownloadState::Done,
                            "error" | "cancelled" => {
                                DownloadState::Failed(if job.error.is_empty() {
                                    job.state.to_string()
                                } else {
                                    job.error.clone()
                                })
                            }
                            "queued" => DownloadState::Queued,
                            _ => DownloadState::Running {
                                done: job.done,
                                total: job.total,
                            },
                        };
                        let track = conv.rows(std::slice::from_ref(&job.track)).remove(0);
                        BackendEvent::Download(DownloadRow { track, state })
                    }
                    CoreEvent::MixesUpdated(Err(e)) => BackendEvent::ToastError(format!("Mixes: {e}")),
                    CoreEvent::MixesUpdated(Ok(_)) => BackendEvent::MixesChanged,
                    CoreEvent::DiscordStatus(st) => BackendEvent::Discord((&st).into()),
                    CoreEvent::ImportReading { job, read, total } => BackendEvent::ImportReading { job, read, total },
                    CoreEvent::ImportProgress { job, done, total, matched, step: Some(step) } => BackendEvent::ImportStep {
                        job,
                        done,
                        total,
                        matched,
                        index: step.index,
                        status: imports::status_of(step.outcome),
                    },
                    _ => continue,
                };
                if tx.send(out).is_err() {
                    break;
                }
            }
        });
    }
}

impl Backend for CoreBackend {
    fn events(&self) -> flume::Receiver<BackendEvent> {
        self.rx.clone()
    }

    // ---- settings and account

    /// Once, at start: it also hands the sound settings to the engine.
    fn load_prefs(&self) -> Prefs {
        let p = crate::prefs_bridge::load(&self.core);
        if let Some(e) = &self.engine {
            if p.output_device.is_some() {
                e.set_output_device(p.output_device.clone());
            }
            e.set_crossfade(p.crossfade);
        }
        self.player.set_pause_on_unplug(p.pause_on_unplug);
        self.saver.started(&p);
        p
    }

    fn save_prefs(&self, prefs: &Prefs) {
        self.saver.save(&self.core, self.engine.as_deref(), &self.tx, prefs);
    }

    fn restore_player(&self) -> Option<crate::prefs_bridge::SavedPlayer> {
        let conv = self.conv();
        let mut prefs = self.core.prefs().get();
        if let Some(s) = &mut prefs.session {
            let cache = likes::load(self.core.data_dir());
            likes::fill_art(&cache, s.tracks.iter_mut().chain(s.user_queue.iter_mut()).chain(s.current.iter_mut()));
        }
        Some(crate::prefs_bridge::restore(&prefs, |l| conv.rows(l)))
    }

    fn output_devices(&self) -> Fut<Vec<String>> {
        let h = self.core.rt.spawn_blocking(Engine::output_devices);
        Box::pin(async move { h.await.map_err(|e| anyhow::anyhow!("listing output devices failed: {e}")) })
    }

    fn cache_info(&self, clear: bool) -> Fut<crate::prefs_bridge::CacheInfo> {
        crate::prefs_bridge::cache_info(&self.core, clear)
    }

    fn ytdlp(&self, install: bool) -> Fut<crate::prefs_bridge::ToolsInfo> {
        crate::prefs_bridge::ytdlp(&self.core, install)
    }

    fn rescan_local(&self) -> Fut<()> {
        crate::prefs_bridge::rescan_local(&self.core)
    }

    fn check_update(&self) -> Fut<crate::prefs_bridge::UpdateCheck> {
        crate::prefs_bridge::check_update(&self.core)
    }

    fn download_update(&self) -> Fut<std::path::PathBuf> {
        crate::prefs_bridge::download_update(&self.core)
    }

    // ---- integrations (accounts.rs)

    fn spotify(&self, check: bool) -> Fut<crate::integrations::SpotifyInfo> {
        self.task(accounts::spotify(self.core.clone(), check))
    }

    fn spotify_cookie(&self, sp_dc: String) -> Fut<crate::integrations::SpotifyInfo> {
        self.task(accounts::spotify_cookie(self.core.clone(), sp_dc))
    }

    fn spotify_sign_out(&self) -> Fut<crate::integrations::SpotifyInfo> {
        self.task(accounts::spotify_sign_out(self.core.clone()))
    }

    fn sync_likes(&self) -> Fut<crate::integrations::LikesSync> {
        self.task(accounts::sync_likes(self.core.clone()))
    }

    fn spotify_likes(&self, refresh: bool) -> Fut<(Vec<TrackRow>, bool)> {
        let c = self.core.clone();
        self.task(async move {
            let r = likes::spotify_likes(c, refresh).await?;
            Ok((r.rows, r.connected))
        })
    }

    fn likes_synced_at(&self) -> Option<std::time::SystemTime> {
        self.core.soundcloud().last_sync()
    }

    fn discord(&self) -> Option<(crate::integrations::DiscordInfo, crate::integrations::DiscordConfig)> {
        Some(accounts::discord(&self.core))
    }

    fn set_discord_config(&self, cfg: crate::integrations::DiscordConfig) -> Fut<crate::integrations::DiscordConfig> {
        self.task(accounts::set_discord_config(self.core.clone(), cfg))
    }

    fn account(&self) -> Fut<AccountInfo> {
        let sc = self.core.soundcloud();
        let a = account_of(&sc.status(), sc.likes_waiting());
        Box::pin(async move { Ok(a) })
    }

    fn sign_in(&self, browser: bool) -> Fut<AccountInfo> {
        let c = self.core.clone();
        self.task(async move {
            let sc = c.soundcloud();
            let st = if browser { sc.login_browser().await? } else { sc.login_window().await? };
            Ok(account_of(&st, sc.likes_waiting()))
        })
    }

    fn has_sign_in_window(&self) -> bool {
        self.core.soundcloud().has_login_window()
    }

    fn show_sign_in_window(&self) -> bool {
        self.core.soundcloud().show_login_window()
    }

    fn finish_sign_in(&self) {
        self.core.soundcloud().finish_login_window();
    }

    fn cancel_sign_in(&self) {
        self.core.soundcloud().cancel_login();
    }

    fn sign_out(&self) -> Fut<AccountInfo> {
        self.core.soundcloud().logout();
        self.account()
    }

    // ---- browsing

    fn home(&self) -> Fut<HomeFeed> {
        let (c, conv, src) = (self.core.clone(), self.conv(), self.sources());
        self.task(async move { browse::home(&c, &conv, src).await })
    }

    fn refresh_mixes(&self) -> Fut<HomeFeed> {
        let (c, conv, src) = (self.core.clone(), self.conv(), self.sources());
        self.task(async move {
            c.mixes().refresh(true).await?;
            browse::home(&c, &conv, src).await
        })
    }

    fn search(&self, source: Source, query: String, offset: usize) -> Fut<SearchPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { browse::search(&c, &conv, source, query, offset).await })
    }

    fn discover(&self) -> Fut<DiscoverFeed> {
        let (c, conv, src) = (self.core.clone(), self.conv(), self.sources());
        self.task(async move { browse::discover(&c, &conv, src).await })
    }

    fn library(&self) -> Fut<LibrarySnapshot> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { browse::library(&c, &conv).await })
    }

    fn playlist(&self, id: String) -> Fut<PlaylistPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { browse::playlist(&c, &conv, id).await })
    }

    fn album(&self, id: String) -> Fut<PlaylistPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { browse::album(&c, &conv, id).await })
    }

    fn mix(&self, id: String) -> Fut<PlaylistPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { browse::mix(&c, &conv, &id).await })
    }

    fn artist(&self, id: String) -> Fut<ArtistPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { browse::artist(&c, &conv, id).await })
    }

    fn artist_tracks(&self, id: String, next: String) -> Fut<ArtistTracks> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { browse::artist_tracks(&c, &conv, id, next).await })
    }

    fn lyrics(&self, track: TrackRow) -> Fut<Lyrics> {
        let (c, online) = (self.core.clone(), self.core.prefs().with(|p| p.lyrics.online));
        self.task(async move { browse::lyrics(&c, track, online).await })
    }

    fn translate_lyrics(&self, lines: Vec<String>, to: String) -> Fut<Vec<String>> {
        let c = self.core.clone();
        self.task(async move { browse::translate(&c, lines, to).await })
    }

    fn radio(&self, seed: TrackRow, avoid: Vec<String>) -> Fut<Vec<TrackRow>> {
        let (c, conv) = (self.core.clone(), self.conv());
        let seed_track = conv.track(&seed);
        self.task(async move {
            let avoid: Vec<String> = avoid.iter().map(|k| core_id(k)).collect();
            Ok(conv.rows(&browse::radio(&c, seed_track, avoid).await?))
        })
    }

    fn wave(&self, refresh: bool) -> Fut<Vec<TrackRow>> {
        let (c, conv, src) = (self.core.clone(), self.conv(), self.sources());
        self.task(async move { Ok(conv.rows(&browse::wave(&c, refresh, src, &[]).await?.0)) })
    }

    fn wave_more(&self, avoid: Vec<String>) -> Fut<Vec<TrackRow>> {
        let (c, conv, src) = (self.core.clone(), self.conv(), self.sources());
        self.task(async move {
            let avoid: Vec<String> = avoid.iter().map(|k| core_id(k)).collect();
            Ok(conv.rows(&browse::wave(&c, true, src, &avoid).await?.0))
        })
    }

    // ---- library changes

    fn set_liked(&self, track: TrackRow, liked: bool) -> Fut<bool> {
        let lib = self.core.library();
        let t = self.conv().track(&track);
        let now = if lib.is_favorite(&t.id) == liked {
            liked
        } else {
            lib.toggle_favorite(t)
        };
        Box::pin(async move { Ok(now) })
    }

    fn create_playlist(&self, name: String) -> Fut<PlaylistCard> {
        let card = local_card(&self.core.library().playlist_create(&name));
        Box::pin(async move { Ok(card) })
    }

    fn add_to_playlist(&self, playlist_id: String, track: TrackRow) -> Fut<bool> {
        let added = self
            .core
            .library()
            .playlist_add(&playlist_id, self.conv().track(&track));
        Box::pin(async move { Ok(added) })
    }

    fn remove_from_playlist(&self, playlist_id: String, track_key: String) -> Fut<()> {
        self.core
            .library()
            .playlist_remove(&playlist_id, &core_id(&track_key));
        Box::pin(async { Ok(()) })
    }

    fn rename_playlist(&self, playlist_id: String, name: String) -> Fut<()> {
        self.core.library().playlist_rename(&playlist_id, &name);
        Box::pin(async { Ok(()) })
    }

    fn delete_playlist(&self, playlist_id: String) -> Fut<()> {
        self.core.library().playlist_delete(&playlist_id);
        Box::pin(async { Ok(()) })
    }

    fn import_fetch(&self, job: String, link: crate::imports::ImportLink) -> Fut<crate::imports::ImportPreview> {
        self.task(imports::fetch(self.core.clone(), job, link))
    }

    fn import_run(&self, job: String, name: String, target: Option<String>, prefer: String) -> Fut<crate::imports::ImportResult> {
        self.task(imports::run(self.core.clone(), job, name, target, prefer))
    }

    fn import_cancel(&self, job: String) {
        let c = self.core.clone();
        self.core.rt.spawn(async move {
            let _ = c.imports().cancel(&job).await;
        });
    }

    fn download(&self, tracks: Vec<TrackRow>) -> Fut<crate::model::DownloadStart> {
        let c = self.core.clone();
        let list: Vec<Track> = tracks.iter().map(|r| self.conv().track(r)).collect();
        self.task(async move {
            let r = c.downloads().start(&list, None).await?;
            Ok(crate::model::DownloadStart { queued: r.queued, already: r.already, skipped: r.skipped })
        })
    }

    fn follow(&self, artist_id: String, on: bool) -> Fut<bool> {
        let c = self.core.clone();
        self.task(async move { browse::follow(&c, artist_id, on).await })
    }

    fn clear_history(&self) -> Fut<()> {
        let c = self.core.clone();
        self.task(async move { c.history().clear().await })
    }

    fn wrapped(&self, period: WrapPeriod, back: u32) -> Fut<Wrapped> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move {
            use noxx_core::WrappedPeriod as P;
            let p = match period {
                WrapPeriod::Week => P::Week,
                WrapPeriod::Month => P::Month,
                WrapPeriod::Year => P::Year,
                WrapPeriod::All => P::All,
            };
            let w = c.wrapped().summary(p, back).await?;
            let one = |t: &Track| conv.rows(std::slice::from_ref(t)).remove(0);
            Ok(Wrapped {
                period,
                title: w.title,
                from: w.from,
                to: w.to,
                minutes: w.minutes,
                plays: w.plays,
                skips: w.skips,
                songs: w.songs,
                artists: w.artists,
                top_songs: w.top_songs.iter().map(|s| one(&s.track)).collect(),
                top_counts: w.top_songs.iter().map(|s| (s.plays, s.minutes)).collect(),
                top_artists: w
                    .top_artists
                    .into_iter()
                    .map(|a| WrapArtist {
                        name: a.name,
                        artist_id: opt(&a.artist_id),
                        artwork: opt(&a.artwork).map(|u| big_art(&u)),
                        minutes: a.minutes,
                        plays: a.plays,
                        top_song: a.top_song,
                    })
                    .collect(),
                genres: w.genres.into_iter().map(|s| (s.name, s.pct)).collect(),
                sources: w.sources.into_iter().map(|s| (s.name, s.pct)).collect(),
                timeline: w.timeline.into_iter().map(|b| (b.label, b.minutes)).collect(),
                hours: w.hours,
                weekdays: w.weekdays,
                top_day: w.top_day.map(|d| (d.date, d.minutes)),
                streak: w.streak,
                first_song: w.first_song.as_ref().map(one),
                on_repeat: w.on_repeat.map(|r| (one(&r.track), r.plays, r.date)),
                personality: (w.personality.key, w.personality.name, w.personality.blurb),
                estimated: w.estimated,
            })
        })
    }

    // ---- engine

    fn play(&self, track: &TrackRow, start_ms: u64) {
        self.player.play(self.conv().track(track), start_ms);
    }

    fn pause(&self) {
        self.player.pause();
    }

    fn resume(&self) {
        self.player.resume();
    }

    fn seek(&self, ms: u64) {
        self.player.seek(ms);
    }

    fn stop(&self) {
        self.player.stop();
    }

    fn set_volume(&self, volume: f32) {
        if let Some(e) = &self.engine {
            e.set_volume(volume / 100.0);
        }
    }

    fn set_sound(&self, sound: &SoundPrefs) {
        if let Some(e) = &self.engine {
            e.set_dsp(dsp_of(sound));
        }
    }

    fn preload(&self, next: Option<&TrackRow>, crossfade_secs: f32) {
        self.player.set_crossfade(crossfade_secs);
        self.player.preload(next.map(|r| self.conv().track(r)));
    }

    fn spectrum(&self) -> Vec<f32> {
        self.engine.as_ref().map(|e| e.spectrum()).unwrap_or_default()
    }

    fn levels(&self) -> Vec<f32> {
        self.engine.as_ref().map(|e| e.levels().to_vec()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        let t: Track = serde_json::from_value(json!({ "id": "123", "title": "a", "artist": "b", "duration": 61, "artwork": "", "url": "" })).unwrap();
        let r = row(&t, true);
        assert_eq!(r.key, "sc:123");
        assert_eq!(r.duration_ms, 61_000);
        assert_eq!(r.source, Source::SoundCloud);
        assert_eq!(core_id(&r.key), "123");
        let back = track_from_row(&r);
        assert_eq!(back.id, "123");
        assert_eq!(back.duration, 61);

        let y: Track = serde_json::from_value(json!({ "id": "yt:abc", "title": "a", "artist": "b", "duration": 1, "artwork": "", "url": "", "source": "ytm" })).unwrap();
        let r = row(&y, false);
        assert_eq!(r.key, "yt:abc");
        assert_eq!(r.source, Source::YouTubeMusic);
        assert_eq!(track_from_row(&r).source, "ytm");
    }

    #[test]
    fn sound_prefs_reach_the_dsp() {
        let p = SoundPrefs { speed: 1.5, speed_pitch: 0.8, ..Default::default() };
        let d = dsp_of(&p);
        assert_eq!(d.audio.speed, 1.5);
        assert_eq!(d.audio.speed_pitch, 0.8);
    }

    /// Live: real SoundCloud, an isolated data folder, no window, nothing played.
    /// `cargo test --release live_backend -- --ignored`
    #[test]
    #[ignore]
    fn live_backend() {
        let dir = std::env::temp_dir().join(format!("noxx-live-{}", std::process::id()));
        // SAFETY: set before any other thread reads the environment in this test.
        unsafe { std::env::set_var("NOXX_DATA_DIR", &dir) };
        let b = CoreBackend::start().expect("core");
        let rt = b.core.rt.clone();
        let page = rt
            .block_on(b.search(Source::SoundCloud, "daft punk".into(), 0))
            .expect("search");
        println!(
            "search: {} tracks, {} artists, {} albums",
            page.tracks.len(),
            page.artists.len(),
            page.albums.len()
        );
        assert!(!page.tracks.is_empty());
        let home = rt.block_on(b.home()).expect("home");
        println!("home: {} trending", home.trending.len());
        let yt = rt
            .block_on(b.search(Source::YouTubeMusic, "daft punk".into(), 0))
            .expect("ytm search");
        println!(
            "ytm: {} tracks, {} albums",
            yt.tracks.len(),
            yt.albums.len()
        );
        for r in [&page.tracks[0], &yt.tracks[0]] {
            let t = b.conv().track(r);
            let (input, opened) = rt
                .block_on(player::open(&b.core, &t, false, 0, &|| false))
                .expect("stream")
                .expect("not stale");
            println!("{} -> {input:?} seekable={}", r.key, opened.seekable);
        }
        let lib = rt.block_on(b.library()).expect("library");
        println!(
            "library: {} likes, {} history",
            lib.likes.len(),
            lib.history.len()
        );
        b.core.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
