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
use noxx_core::{Core, CoreEvent, Paths, Track, YtSource};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[path = "core_player.rs"]
mod player;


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
        // Bounded: rows not in the map fall back to `track_from_row`.
        if map.len() > 20_000 {
            map.clear();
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

fn artist_card(v: &Value, source: Source) -> Option<ArtistCard> {
    let id = s(v, "id");
    (!id.is_empty()).then(|| ArtistCard {
        id,
        name: s(v, "name"),
        avatar: opt(&s(v, "avatar")),
        followers: v["followers"].as_u64(),
        source,
    })
}

fn album_card(v: &Value) -> Option<AlbumCard> {
    let id = s(v, "id");
    let source = if id.starts_with("MPREb") {
        Source::YouTubeMusic
    } else {
        Source::SoundCloud
    };
    (!id.is_empty()).then(|| AlbumCard {
        id,
        title: s(v, "title"),
        artist: s(v, "artist"),
        year: year(v),
        artwork: opt(&s(v, "artwork")),
        source,
    })
}

fn mix_kind(k: &str) -> MixKind {
    match k {
        "daily" => MixKind::Daily,
        "genre" => MixKind::Genre,
        "era" | "rewind" => MixKind::Era,
        "artist" => MixKind::Artist,
        "repeat" => MixKind::Repeat,
        _ => MixKind::Station,
    }
}

/// A stable hue per mix title, for the band colour.
fn hue_of(s: &str) -> f32 {
    let h = s
        .bytes()
        .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    (h % 360) as f32
}

fn mix_card(v: &Value) -> Option<MixCard> {
    let id = s(v, "id");
    if id.is_empty() {
        return None;
    }
    let mut covers: Vec<String> = v["covers"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| c.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    if covers.is_empty() {
        covers.extend(opt(&s(v, "cover")));
    }
    let title = s(v, "title");
    Some(MixCard {
        hue: hue_of(&title),
        id,
        title,
        subtitle: s(v, "subtitle"),
        covers,
        kind: mix_kind(&s(v, "kind")),
    })
}

fn account_of(st: &noxx_core::ScStatus) -> AccountInfo {
    AccountInfo {
        signed_in: st.logged_in,
        expired: st.expired,
        name: opt(&st.username),
        avatar: opt(&st.avatar),
    }
}

fn local_card(p: &noxx_core::LocalPlaylist) -> PlaylistCard {
    PlaylistCard {
        id: p.id.clone(),
        title: p.name.clone(),
        subtitle: format!("{} songs", p.tracks.len()),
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
    d
}

// ------------------------------------------------------------------ backend

impl CoreBackend {
    pub fn start() -> anyhow::Result<CoreBackend> {
        let paths = Paths::detect().context("data folder")?;
        let core = Core::start(paths)?;
        let (tx, rx) = flume::unbounded();
        let engine = match Engine::start(EngineConfig::default()) {
            Ok((e, events)) => Some((Arc::new(e), events)),
            Err(e) => {
                log::error!("audio engine: {e:#}");
                let _ = tx.send(BackendEvent::Toast(format!("No audio output: {e}")));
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
                    CoreEvent::ScStatus(st) => BackendEvent::Account(account_of(&st)),
                    CoreEvent::LibraryChanged(_) | CoreEvent::LocalFilesChanged { .. } => {
                        BackendEvent::LibraryChanged
                    }
                    CoreEvent::ScLikeError(e) => BackendEvent::Toast(e),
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
                    CoreEvent::MixesUpdated(Err(e)) => BackendEvent::Toast(format!("Mixes: {e}")),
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

    fn load_prefs(&self) -> Prefs {
        let p = crate::prefs_bridge::load(&self.core);
        if let Some(e) = &self.engine {
            if p.output_device.is_some() {
                e.set_output_device(p.output_device.clone());
            }
            e.set_crossfade(p.crossfade);
        }
        self.saver.started(&p);
        p
    }

    fn save_prefs(&self, prefs: &Prefs) {
        self.saver.save(&self.core, self.engine.as_deref(), &self.tx, prefs);
    }

    fn restore_player(&self) -> Option<crate::prefs_bridge::SavedPlayer> {
        let conv = self.conv();
        Some(crate::prefs_bridge::restore(&self.core.prefs().get(), |l| conv.rows(l)))
    }

    fn output_devices(&self) -> Vec<String> {
        Engine::output_devices()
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

    fn account(&self) -> Fut<AccountInfo> {
        let st = self.core.soundcloud().status();
        Box::pin(async move { Ok(account_of(&st)) })
    }

    fn sign_in(&self) -> Fut<AccountInfo> {
        let c = self.core.clone();
        self.task(async move { Ok(account_of(&c.soundcloud().login_browser().await?)) })
    }

    fn sign_out(&self) -> Fut<AccountInfo> {
        let sc = self.core.soundcloud();
        sc.logout();
        let st = sc.status();
        Box::pin(async move { Ok(account_of(&st)) })
    }

    // ---- browsing

    fn home(&self) -> Fut<HomeFeed> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { home_feed(&c, &conv).await })
    }

    fn refresh_mixes(&self) -> Fut<HomeFeed> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move {
            c.mixes().refresh(true).await?;
            home_feed(&c, &conv).await
        })
    }

    fn search(&self, source: Source, query: String, offset: usize) -> Fut<SearchPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move {
            let mut page = SearchPage {
                query: query.clone(),
                source,
                ..Default::default()
            };
            match source {
                Source::SoundCloud | Source::Local => {
                    let (tracks, extras) = tokio::join!(
                        async { c.soundcloud().search(&query, offset as u32).await },
                        async {
                            if offset == 0 {
                                c.discover().search_extras(&query, true, true).await.ok()
                            } else {
                                None
                            }
                        }
                    );
                    page.tracks = conv.rows(&tracks?);
                    if let Some(x) = extras {
                        page.artists = x["artists"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|a| artist_card(a, Source::SoundCloud))
                            .collect();
                        page.albums = x["albums"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(album_card)
                            .collect();
                    }
                }
                Source::YouTube => {
                    page.tracks = conv.rows(
                        &c.youtube()
                            .search(YtSource::YouTube, &query, offset)
                            .await?,
                    )
                }
                Source::YouTubeMusic => {
                    let (tracks, albums) = tokio::join!(
                        async { c.youtube().search(YtSource::Music, &query, offset).await },
                        async {
                            if offset == 0 {
                                c.youtube().albums(&query, 12).await.ok()
                            } else {
                                None
                            }
                        }
                    );
                    page.tracks = conv.rows(&tracks?);
                    page.albums = albums
                        .unwrap_or_default()
                        .iter()
                        .filter_map(album_card)
                        .collect();
                }
            }
            page.has_more = !page.tracks.is_empty();
            Ok(page)
        })
    }

    fn discover(&self) -> Fut<DiscoverFeed> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move {
            let (wave, for_you, mixes) = tokio::join!(
                wave(&c, false, &[]),
                async { c.discover().for_you(false).await },
                async { c.mixes().list().await }
            );
            let mut feed = DiscoverFeed {
                wave_basis: "Picked from the songs you like".into(),
                ..Default::default()
            };
            feed.wave = wave.map(|w| conv.rows_of(&w)).unwrap_or_default();
            feed.for_you = for_you
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|m| {
                    let urn = s(m, "urn");
                    (!urn.is_empty()).then(|| PlaylistCard {
                        id: urn,
                        title: s(m, "title"),
                        subtitle: s(m, "description"),
                        artwork: opt(&s(m, "artwork")),
                        track_count: m["trackCount"].as_u64().unwrap_or(0) as usize,
                        kind: PlaylistKind::Mix,
                        source: Source::SoundCloud,
                    })
                })
                .collect();
            if let Ok(m) = mixes {
                feed.stations = m["mixes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|x| !matches!(s(x, "kind").as_str(), "daily"))
                    .filter_map(mix_card)
                    .collect();
                feed.artists = m["artists"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| artist_card(a, Source::SoundCloud))
                    .collect();
            }
            Ok(feed)
        })
    }

    fn library(&self) -> Fut<LibrarySnapshot> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move {
            let data = c.library().get();
            let mut lib = LibrarySnapshot {
                likes: conv.rows(&data.favorites),
                local_playlists: data.playlists.iter().map(local_card).collect(),
                ..Default::default()
            };
            let sc = c.soundcloud();
            let (remote, history, downloads, local) = tokio::join!(
                async {
                    if sc.is_logged_in() {
                        sc.playlists().await.ok()
                    } else {
                        None
                    }
                },
                async { c.history().list(Some(200)).await },
                async { c.downloads().list().await },
                async { c.localfiles().tracks().await },
            );
            lib.playlists = remote
                .unwrap_or_default()
                .into_iter()
                .map(|p| PlaylistCard {
                    id: format!("{SC_PLAYLIST}{}", p.id),
                    title: p.title,
                    subtitle: format!("{} songs", p.track_count),
                    artwork: opt(&p.artwork),
                    track_count: p.track_count as usize,
                    kind: PlaylistKind::Remote,
                    source: Source::SoundCloud,
                })
                .collect();
            if let Ok(h) = history {
                let tracks: Vec<Track> = h.into_iter().map(|e| e.track).collect();
                let mut seen = std::collections::HashSet::new();
                lib.history = conv
                    .rows(&tracks)
                    .into_iter()
                    .filter(|r| seen.insert(r.key.clone()))
                    .collect();
            }
            if let Ok(d) = downloads {
                for item in d.items.iter().filter(|i| i.exists) {
                    let track = conv.rows(std::slice::from_ref(&item.track)).remove(0);
                    lib.downloads.push(DownloadRow {
                        track,
                        state: DownloadState::Done,
                    });
                }
            }
            if let Ok(l) = local {
                let tracks: Vec<Track> = l.into_iter().map(Track::from).collect();
                lib.local_files = conv.rows(&tracks);
            }
            Ok(lib)
        })
    }

    fn playlist(&self, id: String) -> Fut<PlaylistPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move {
            if let Some(sc_id) = id.strip_prefix(SC_PLAYLIST) {
                let tracks = conv.rows(&c.soundcloud().playlist_tracks(sc_id).await?);
                let summary = c
                    .soundcloud()
                    .playlists()
                    .await
                    .ok()
                    .and_then(|l| l.into_iter().find(|p| p.id == sc_id));
                let card = PlaylistCard {
                    id: id.clone(),
                    title: summary
                        .as_ref()
                        .map(|p| p.title.clone())
                        .unwrap_or_else(|| "Playlist".into()),
                    subtitle: format!("{} songs", tracks.len()),
                    artwork: summary
                        .as_ref()
                        .and_then(|p| opt(&p.artwork))
                        .or_else(|| tracks.iter().find_map(|t| t.artwork.clone())),
                    track_count: tracks.len(),
                    kind: PlaylistKind::Remote,
                    source: Source::SoundCloud,
                };
                return Ok(PlaylistPage {
                    card,
                    kicker: "PLAYLIST".into(),
                    description: None,
                    tracks,
                });
            }
            if id.starts_with("soundcloud:system-playlists:") {
                return mix_page(&c, &conv, &id).await;
            }
            let data = c.library().get();
            let p = data
                .playlists
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| anyhow!("This playlist is gone"))?;
            Ok(PlaylistPage {
                card: local_card(p),
                kicker: "PLAYLIST".into(),
                description: None,
                tracks: conv.rows(&p.tracks),
            })
        })
    }

    fn album(&self, id: String) -> Fut<PlaylistPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move {
            let v = if id.starts_with("MPREb") {
                c.youtube().album(&id).await?
            } else {
                c.discover().set(&id).await?
            };
            let tracks = conv.rows_of(&v["tracks"]);
            let source = if id.starts_with("MPREb") {
                Source::YouTubeMusic
            } else {
                Source::SoundCloud
            };
            let kind = s(&v, "kind");
            let kicker = match (kind.as_str(), year(&v)) {
                ("single", Some(y)) => format!("SINGLE · {y}"),
                ("ep", Some(y)) => format!("EP · {y}"),
                ("playlist", _) => "PLAYLIST".into(),
                (_, Some(y)) => format!("ALBUM · {y}"),
                _ => "ALBUM".into(),
            };
            let card = PlaylistCard {
                id: id.clone(),
                title: s(&v, "title"),
                subtitle: s(&v, "artist"),
                artwork: opt(&s(&v, "artwork")),
                track_count: tracks.len(),
                kind: PlaylistKind::Album,
                source,
            };
            Ok(PlaylistPage {
                card,
                kicker,
                description: opt(&s(&v, "description")),
                tracks,
            })
        })
    }

    fn mix(&self, id: String) -> Fut<PlaylistPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { mix_page(&c, &conv, &id).await })
    }

    fn artist(&self, id: String) -> Fut<ArtistPage> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move {
            let v = c.discover().artist(json!({ "id": core_id(&id) })).await?;
            let releases: Vec<AlbumCard> = v["albums"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(album_card)
                .collect();
            let (singles, albums): (Vec<AlbumCard>, Vec<AlbumCard>) =
                releases.into_iter().partition(|a| {
                    v["albums"].as_array().into_iter().flatten().any(|x| {
                        s(x, "id") == a.id && matches!(s(x, "kind").as_str(), "single" | "ep")
                    })
                });
            let mut popular = conv.rows_of(&v["top"]);
            if popular.is_empty() {
                popular = conv.rows_of(&v["tracks"]);
            }
            Ok(ArtistPage {
                artist: ArtistCard {
                    id: s(&v, "id"),
                    name: s(&v, "name"),
                    avatar: opt(&s(&v, "avatar")),
                    followers: v["followers"].as_u64(),
                    source: Source::SoundCloud,
                },
                banner: opt(&s(&v, "banner")),
                verified: v["verified"].as_bool().unwrap_or(false),
                popular,
                albums,
                singles,
                related: v["related"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| artist_card(a, Source::SoundCloud))
                    .collect(),
                bio: opt(&s(&v, "description")),
                following: v["following"].as_bool().unwrap_or(false),
            })
        })
    }

    fn lyrics(&self, track: TrackRow) -> Fut<Lyrics> {
        let c = self.core.clone();
        self.task(async move {
            let q = noxx_core::LyricsQuery {
                title: track.title,
                artist: track.artist,
                duration: track.duration_ms as f64 / 1000.0,
            };
            let l = c.lyrics().get(&q, true).await?;
            if !l.found && l.lines.is_empty() && l.plain.is_empty() {
                return Err(anyhow!(if l.instrumental {
                    "Instrumental"
                } else {
                    "No lyrics for this song"
                }));
            }
            Ok(Lyrics {
                synced: l.synced,
                lines: l
                    .lines
                    .iter()
                    .map(|x| LyricsLine {
                        t_ms: (x.t * 1000.0).max(0.0) as u64,
                        text: x.text.clone(),
                    })
                    .collect(),
                plain: l.plain,
                ..Default::default()
            })
        })
    }

    fn radio(&self, seed: TrackRow, avoid: Vec<String>) -> Fut<Vec<TrackRow>> {
        let (c, conv) = (self.core.clone(), self.conv());
        let seed_track = conv.track(&seed);
        self.task(async move {
            let avoid: Vec<String> = avoid.iter().map(|k| core_id(k)).collect();
            if let Some(vid) = seed_track.id.strip_prefix("yt:") {
                let list = c.youtube().related(vid, 20).await?;
                let list: Vec<Track> = list
                    .into_iter()
                    .filter(|t| !avoid.contains(&t.id))
                    .collect();
                return Ok(conv.rows(&list));
            }
            let v = c
                .discover()
                .radio(json!({ "seed": seed_track, "avoid": avoid, "limit": 20 }))
                .await?;
            Ok(conv.rows_of(&v))
        })
    }

    fn wave(&self, refresh: bool) -> Fut<Vec<TrackRow>> {
        let (c, conv) = (self.core.clone(), self.conv());
        self.task(async move { Ok(conv.rows_of(&wave(&c, refresh, &[]).await?)) })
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

    fn import_playlist(&self, url: String) -> Fut<PlaylistCard> {
        let c = self.core.clone();
        self.task(async move {
            let list = c.imports().fetch(&url).await?;
            let name = opt(&s(&list, "name")).unwrap_or_else(|| "Imported playlist".into());
            let job = format!(
                "import-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
            let out = c
                .imports()
                .run(&job, &name, list["tracks"].clone(), None, "soundcloud")
                .await?;
            let id = s(&out, "playlistId");
            let data = c.library().get();
            let p = data
                .playlists
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| anyhow!("No songs from that list could be found"))?;
            Ok(local_card(p))
        })
    }

    fn download(&self, tracks: Vec<TrackRow>) -> Fut<()> {
        let c = self.core.clone();
        let list: Vec<Track> = tracks.iter().map(|r| self.conv().track(r)).collect();
        self.task(async move {
            c.downloads().start(&list, None).await?;
            Ok(())
        })
    }

    fn follow(&self, artist_id: String, on: bool) -> Fut<bool> {
        let c = self.core.clone();
        self.task(async move {
            let v = c.discover().follow(&core_id(&artist_id), on).await?;
            Ok(v["following"].as_bool().unwrap_or(on))
        })
    }

    fn clear_history(&self) -> Fut<()> {
        let c = self.core.clone();
        self.task(async move { c.history().clear().await })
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
}

// ------------------------------------------------------------------ helpers

/// My Wave from the liked SoundCloud songs (newest weigh most).
async fn wave(c: &Arc<Core>, refresh: bool, avoid: &[String]) -> anyhow::Result<Value> {
    let favs = c.library().favorites();
    let seeds: Vec<Value> = favs
        .iter()
        .filter(|t| t.source.is_empty() && !t.id.contains(':'))
        .take(40)
        .enumerate()
        .map(|(i, t)| json!({ "id": t.id, "weight": 1.0 / (1.0 + i as f64 / 10.0) }))
        .collect();
    let heard: Vec<String> = c
        .history()
        .list(Some(100))
        .await
        .map(|h| h.into_iter().map(|e| e.track.id).collect())
        .unwrap_or_default();
    c.discover().wave(json!({ "seeds": seeds, "heard": heard, "avoid": avoid, "refresh": refresh, "limit": 30 })).await
}

async fn mix_page(c: &Arc<Core>, conv: &Conv, id: &str) -> anyhow::Result<PlaylistPage> {
    let v = if id.starts_with("soundcloud:system-playlists:") {
        c.discover().system_playlist(id).await?
    } else {
        c.mixes().get(id).await?
    };
    let tracks = conv.rows_of(&v["tracks"]);
    let card = PlaylistCard {
        id: id.to_string(),
        title: s(&v, "title"),
        subtitle: opt(&s(&v, "subtitle")).unwrap_or_else(|| format!("{} songs", tracks.len())),
        artwork: opt(&s(&v, "cover"))
            .or_else(|| opt(&s(&v, "artwork")))
            .or_else(|| tracks.iter().find_map(|t| t.artwork.clone())),
        track_count: tracks.len(),
        kind: PlaylistKind::Mix,
        source: Source::SoundCloud,
    };
    Ok(PlaylistPage {
        card,
        kicker: "MIX".into(),
        description: opt(&s(&v, "description")),
        tracks,
    })
}

async fn home_feed(c: &Arc<Core>, conv: &Conv) -> anyhow::Result<HomeFeed> {
    let (trending, mixes, history) = tokio::join!(
        async { c.soundcloud().trending().await },
        async { c.mixes().list().await },
        async { c.history().list(Some(60)).await }
    );
    let mut feed = HomeFeed::default();
    match trending {
        Ok(t) => feed.trending = conv.rows(&t),
        Err(e) => log::warn!("trending: {e:#}"),
    }
    let data = c.library().get();
    if !data.favorites.is_empty() {
        feed.quick_picks.push(PlaylistCard {
            id: "likes".into(),
            title: "Liked songs".into(),
            subtitle: format!("{} songs", data.favorites.len()),
            artwork: data.favorites.iter().find_map(|t| opt(&t.artwork)),
            track_count: data.favorites.len(),
            kind: PlaylistKind::Liked,
            source: Source::SoundCloud,
        });
    }
    feed.quick_picks
        .extend(data.playlists.iter().take(7).map(local_card));
    if let Ok(m) = mixes {
        feed.made_for_you = m["mixes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(mix_card)
            .collect();
        feed.artists = m["artists"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| artist_card(a, Source::SoundCloud))
            .collect();
        feed.mixes_pending = feed.made_for_you.is_empty();
    } else {
        feed.mixes_pending = true;
    }
    if let Ok(h) = history {
        let tracks: Vec<Track> = h.into_iter().map(|e| e.track).collect();
        let mut seen = std::collections::HashSet::new();
        feed.jump_back = conv
            .rows(&tracks)
            .into_iter()
            .filter(|r| seen.insert(r.key.clone()))
            .take(12)
            .collect();
    }
    if feed.trending.is_empty() && feed.made_for_you.is_empty() && feed.jump_back.is_empty() {
        return Err(anyhow!("Couldn't reach SoundCloud. Check your connection."));
    }
    Ok(feed)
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
