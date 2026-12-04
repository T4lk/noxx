//! Typed facades over the core, one per module: `core.soundcloud().search("q", 0).await`.
//! Every async method runs on the core runtime, so it can be awaited from any executor
//! (GPUI's included). Errors are `anyhow::Error` with the same user-facing messages the
//! Tauri app showed.
//!
//! The JSON entry points of the old `riff.call('module.cmd', args)` stay reachable through
//! `core.call("module.cmd", args)` for anything not wrapped here yet.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::events::CoreEvent;
use crate::features::{discord, downloads};
use crate::library::{LibraryData, LocalPlaylist, SyncResult};
use crate::settings::{CacheSize, MemoryUsage, SettingKey, Settings};
use crate::soundcloud::{PlaylistSummary, ScError, Status, StreamInfo, Track};
use crate::Core;

fn err(e: impl std::fmt::Display) -> anyhow::Error {
    anyhow!(e.to_string())
}

impl Core {
    /// The old generic feature call (`"module.cmd"`, JSON args) for anything without a typed
    /// wrapper yet.
    pub async fn call(&self, name: &str, args: Value) -> Result<Value> {
        let core = self.arc();
        let name = name.to_string();
        self.run(async move { crate::features::dispatch(&core, &name, args).await }).await.map_err(err)
    }

    async fn call_as<T: DeserializeOwned>(&self, name: &str, args: Value) -> Result<T> {
        let v = self.call(name, args).await?;
        serde_json::from_value(v).map_err(|e| anyhow!("{name}: unexpected answer: {e}"))
    }

    pub fn soundcloud(&self) -> SoundCloudApi {
        SoundCloudApi(self.arc())
    }
    pub fn library(&self) -> LibraryApi {
        LibraryApi(self.arc())
    }
    pub fn youtube(&self) -> YoutubeApi {
        YoutubeApi(self.arc())
    }
    pub fn discover(&self) -> DiscoverApi {
        DiscoverApi(self.arc())
    }
    pub fn mixes(&self) -> MixesApi {
        MixesApi(self.arc())
    }
    pub fn history(&self) -> HistoryApi {
        HistoryApi(self.arc())
    }
    pub fn wrapped(&self) -> WrappedApi {
        WrappedApi(self.arc())
    }
    pub fn lyrics(&self) -> LyricsApi {
        LyricsApi(self.arc())
    }
    pub fn audiocache(&self) -> AudioCacheApi {
        AudioCacheApi(self.arc())
    }
    pub fn downloads(&self) -> DownloadsApi {
        DownloadsApi(self.arc())
    }
    pub fn localfiles(&self) -> LocalFilesApi {
        LocalFilesApi(self.arc())
    }
    pub fn imports(&self) -> ImportsApi {
        ImportsApi(self.arc())
    }
    pub fn discord(&self) -> DiscordApi {
        DiscordApi(self.arc())
    }
    pub fn settings(&self) -> SettingsApi {
        SettingsApi(self.arc())
    }
    pub fn prefs(&self) -> PrefsApi {
        PrefsApi(self.arc())
    }
    pub fn updater(&self) -> UpdaterApi {
        UpdaterApi(self.arc())
    }
    pub fn about(&self) -> AboutApi {
        AboutApi(self.arc())
    }
}

// ====================================================================== SoundCloud

pub struct SoundCloudApi(Arc<Core>);

impl SoundCloudApi {
    pub fn status(&self) -> Status {
        self.0.sc.status()
    }

    pub fn is_logged_in(&self) -> bool {
        self.0.sc.is_logged_in()
    }

    /// Validates a pasted OAuth token with /me, saves it and starts a likes sync.
    pub async fn use_token(&self, token: &str) -> Result<Status> {
        let c = self.0.clone();
        let token = token.to_string();
        self.0
            .run(async move {
                let st = c.sc.login_with_token(&token).await?;
                c.after_login();
                Ok::<_, ScError>(st)
            })
            .await
            .map_err(err)
    }

    /// "Sign in with your browser": loopback page + bookmarklet (10 minutes at most).
    pub async fn login_browser(&self) -> Result<Status> {
        let c = self.0.clone();
        self.0
            .run(async move {
                let a = c.clone();
                tokio::task::spawn_blocking(move || crate::browser_login::run(a)).await.map_err(|e| e.to_string())??;
                c.after_login();
                Ok::<_, String>(c.sc.status())
            })
            .await
            .map_err(err)
    }

    /// NOT AVAILABLE YET: the in-app SoundCloud sign-in window (and its silent token renewal)
    /// needs a webview. Use `login_browser` or `use_token`.
    pub async fn login_webview(&self, _force: bool) -> Result<Status> {
        Err(anyhow!("In-app SoundCloud sign-in is not available yet in this version. Use \"Sign in with your browser\" or paste a token."))
    }

    pub fn logout(&self) {
        self.0.sc.logout();
        // Next sign-in starts from a clean cookie jar instead of reusing this login.
        let _ = std::fs::write(self.0.reset_marker(), b"1");
        self.0.events.emit(CoreEvent::ScStatus(self.0.sc.status()));
    }

    pub async fn search(&self, query: &str, offset: u32) -> Result<Vec<Track>> {
        let (c, q) = (self.0.clone(), query.to_string());
        self.0.run(async move { c.sc.search(&q, offset).await }).await.map_err(err)
    }

    pub async fn trending(&self) -> Result<Vec<Track>> {
        let c = self.0.clone();
        self.0.run(async move { c.sc.trending().await }).await.map_err(err)
    }

    /// Tracks behind a soundcloud.com link (track or playlist).
    pub async fn resolve_link(&self, link: &str) -> Result<Vec<Track>> {
        let (c, l) = (self.0.clone(), link.to_string());
        self.0.run(async move { c.sc.resolve(&l).await }).await.map_err(err)
    }

    pub async fn playlists(&self) -> Result<Vec<PlaylistSummary>> {
        let c = self.0.clone();
        self.0.run(async move { c.sc.my_playlists().await }).await.map_err(err)
    }

    pub async fn playlist_tracks(&self, id: &str) -> Result<Vec<Track>> {
        let (c, id) = (self.0.clone(), id.to_string());
        self.0.run(async move { c.sc.playlist_tracks(&id).await }).await.map_err(err)
    }

    /// `{url, protocol: progressive|hls, preset}` (cached 60 s; `fresh` drops the cache).
    pub async fn stream_info(&self, id: &str, fresh: bool) -> Result<StreamInfo> {
        let (c, id) = (self.0.clone(), id.to_string());
        self.0
            .run(async move {
                if fresh {
                    c.sc.forget_stream(&id);
                }
                c.sc.stream(&id).await
            })
            .await
            .map_err(err)
    }

    /// Pulls up to 5000 likes into favorites (emits `LibraryChanged` when something changed).
    pub async fn sync_likes(&self) -> Result<SyncResult> {
        let c = self.0.clone();
        self.0.run(async move { c.sync_likes_inner().await }).await.map_err(err)
    }

    /// When the likes were last read from SoundCloud (on launch, every 30 minutes, or
    /// `sync_likes`); `None` until the first sync of this run.
    pub fn last_sync(&self) -> Option<std::time::SystemTime> {
        let ms = self.0.likes_synced_at.load(std::sync::atomic::Ordering::Relaxed);
        (ms > 0).then(|| std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms))
    }
}

// ====================================================================== library

pub struct LibraryApi(Arc<Core>);

impl LibraryApi {
    pub fn get(&self) -> LibraryData {
        self.0.lib.lock().unwrap().data.clone()
    }

    pub fn favorites(&self) -> Vec<Track> {
        self.0.lib.lock().unwrap().data.favorites.clone()
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.0.lib.lock().unwrap().is_favorite(id)
    }

    /// Local heart: noxx always does what was asked. SoundCloud tracks are also liked /
    /// unliked on SoundCloud in the background while the login works (an expired one is
    /// left alone); an unlike only goes there for songs liked there. When SoundCloud refuses,
    /// the heart stays as set here, then `LibraryChanged` and `ScLikeError` say so.
    /// Returns the new state.
    pub fn toggle_favorite(&self, track: Track) -> bool {
        let core = &self.0;
        let id = track.id.clone();
        let from_sc = track.source.is_empty() || track.source == "soundcloud";
        let (on, on_sc) = {
            let mut lib = core.lib.lock().unwrap();
            let on_sc = lib.is_synced_like(&id);
            (lib.toggle_favorite(track), on_sc)
        };
        core.events.emit(CoreEvent::LibraryChanged(None));
        let login_works = core.sc.token().is_some() && core.sc.user_id().is_ok();
        if from_sc && login_works && (on || on_sc) && id.bytes().all(|b| b.is_ascii_digit()) {
            let c = core.clone();
            core.rt.spawn(async move {
                match c.sc.set_like(&id, on).await {
                    Ok(()) => {
                        c.lib.lock().unwrap().mark_synced_like(&id, on);
                        c.events.emit(CoreEvent::LibraryChanged(None));
                    }
                    // A refused like stays a noxx-only like (not marked synced, so the
                    // Likes page shows it as noxx's); SoundCloud just doesn't have it.
                    Err(e) if on => {
                        c.events.emit(CoreEvent::LibraryChanged(None));
                        c.events.emit(CoreEvent::ScLikeError(format!("Liked in noxx only. {e}")));
                    }
                    // A refused unlike stays unliked here; SoundCloud still has it, so a
                    // later likes sync may bring it back.
                    Err(e) => {
                        c.events.emit(CoreEvent::LibraryChanged(None));
                        c.events.emit(CoreEvent::ScLikeError(format!("Unliked in noxx only. {e}")));
                    }
                }
            });
        }
        on
    }

    fn changed<T>(&self, v: T) -> T {
        self.0.events.emit(CoreEvent::LibraryChanged(None));
        v
    }

    pub fn playlist_create(&self, name: &str) -> LocalPlaylist {
        let p = self.0.lib.lock().unwrap().create_playlist(name);
        self.changed(p)
    }

    pub fn playlist_delete(&self, id: &str) {
        self.0.lib.lock().unwrap().delete_playlist(id);
        self.changed(())
    }

    pub fn playlist_rename(&self, id: &str, name: &str) {
        self.0.lib.lock().unwrap().rename_playlist(id, name);
        self.changed(())
    }

    /// False when the track is already in the playlist.
    pub fn playlist_add(&self, id: &str, track: Track) -> bool {
        let added = self.0.lib.lock().unwrap().add_to_playlist(id, track);
        self.changed(added)
    }

    pub fn playlist_add_many(&self, id: &str, tracks: Vec<Track>) -> usize {
        let n = self.0.lib.lock().unwrap().add_many(id, tracks);
        self.changed(n)
    }

    pub fn playlist_remove(&self, id: &str, track_id: &str) {
        self.0.lib.lock().unwrap().remove_from_playlist(id, track_id);
        self.changed(())
    }
}

// ====================================================================== YouTube

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YtSource {
    YouTube,
    Music,
}

impl YtSource {
    fn as_str(self) -> &'static str {
        match self {
            YtSource::YouTube => "youtube",
            YtSource::Music => "ytmusic",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YtResolved {
    /// The googlevideo URL (play it through `core.open_stream`).
    pub url: String,
    pub method: String,
    pub itag: Option<u32>,
    pub mime: String,
    pub clen: Option<u64>,
    pub ms: u64,
}

pub struct YoutubeApi(Arc<Core>);

impl YoutubeApi {
    /// 20 per page; a pasted link returns its tracks.
    pub async fn search(&self, source: YtSource, query: &str, offset: usize) -> Result<Vec<Track>> {
        self.0.call_as("youtube.search", json!({ "source": source.as_str(), "query": query, "offset": offset })).await
    }

    pub async fn link(&self, text: &str) -> Result<Vec<Track>> {
        self.0.call_as("youtube.link", json!({ "text": text })).await
    }

    /// YouTube Music albums `[{id, title, artist, year, artwork, ...}]`.
    pub async fn albums(&self, query: &str, limit: usize) -> Result<Vec<Value>> {
        self.0.call_as("youtube.albums", json!({ "query": query, "limit": limit })).await
    }

    /// One album with its tracks.
    pub async fn album(&self, id: &str) -> Result<Value> {
        self.0.call("youtube.album", json!({ "id": id })).await
    }

    /// `[{genre, tracks}]`: most viewed recent uploads per genre.
    pub async fn trending_for(&self, genres: &[String], limit: usize) -> Result<Value> {
        self.0.call("youtube.trending_for", json!({ "genres": genres, "limit": limit })).await
    }

    /// YouTube Music radio for a video.
    pub async fn related(&self, id: &str, limit: usize) -> Result<Vec<Track>> {
        self.0.call_as("youtube.related", json!({ "id": id, "limit": limit })).await
    }

    /// The YouTube Music song of a music video (length ±2 s).
    pub async fn album_version(&self, id: &str, title: &str, artist: &str, duration: u64) -> Result<Option<Track>> {
        self.0.call_as("youtube.album_version", json!({ "id": id, "title": title, "artist": artist, "duration": duration })).await
    }

    pub async fn resolve(&self, id: &str, fresh: bool) -> Result<YtResolved> {
        self.0.call_as("youtube.resolve", json!({ "id": id, "fresh": fresh })).await
    }

    pub async fn prefetch(&self, id: &str) -> Result<()> {
        self.0.call("youtube.prefetch", json!({ "id": id })).await.map(|_| ())
    }

    /// Saves the audio to `path`: `{path, bytes, mime, itag}`.
    pub async fn download(&self, id: &str, path: &std::path::Path) -> Result<Value> {
        self.0.call("youtube.download", json!({ "id": id, "path": path })).await
    }

    /// yt-dlp state `{ytdlp, status, percent, error, target, source}`.
    pub async fn tools(&self) -> Result<Value> {
        self.0.call("youtube.tools", Value::Null).await
    }

    /// Downloads yt-dlp (progress as `CoreEvent::YoutubeTools`).
    pub async fn install_ytdlp(&self) -> Result<Value> {
        self.0.call("youtube.install", Value::Null).await
    }

    /// Opens a youtube.com / music.youtube.com page in the browser.
    pub async fn open(&self, url: &str) -> Result<()> {
        self.0.call("youtube.open", json!({ "url": url })).await.map(|_| ())
    }
}

// ====================================================================== discover

/// Discover returns the Tauri app's JSON shapes (artist pages, system playlists...).
pub struct DiscoverApi(Arc<Core>);

impl DiscoverApi {
    /// Artist page by `{id?, url?, trackId?, name?, refresh?}`.
    pub async fn artist(&self, args: Value) -> Result<Value> {
        self.0.call("discover.artist", args).await
    }
    pub async fn artist_tracks(&self, id: &str, next: Option<&str>) -> Result<Value> {
        self.0.call("discover.artist_tracks", json!({ "id": id, "next": next })).await
    }
    pub async fn follow_state(&self, id: &str) -> Result<Value> {
        self.0.call("discover.follow_state", json!({ "id": id })).await
    }
    pub async fn follow(&self, id: &str, on: bool) -> Result<Value> {
        self.0.call("discover.follow", json!({ "id": id, "on": on })).await
    }
    /// A SoundCloud set (album / playlist) with its tracks.
    pub async fn set(&self, id: &str) -> Result<Value> {
        self.0.call("discover.set", json!({ "id": id })).await
    }
    pub async fn for_you(&self, refresh: bool) -> Result<Value> {
        self.0.call("discover.for_you", json!({ "refresh": refresh })).await
    }
    pub async fn system_playlist(&self, urn: &str) -> Result<Value> {
        self.0.call("discover.system_playlist", json!({ "urn": urn })).await
    }
    /// Song radio `{seed, played?, avoid?, limit?}`.
    pub async fn radio(&self, args: Value) -> Result<Value> {
        self.0.call("discover.radio", args).await
    }
    /// My Wave `{seeds, heard?, avoid?, limit?, refresh?}`.
    pub async fn wave(&self, args: Value) -> Result<Value> {
        self.0.call("discover.wave", args).await
    }
    pub async fn search_extras(&self, q: &str, artists: bool, albums: bool) -> Result<Value> {
        self.0.call("discover.search_extras", json!({ "q": q, "artists": artists, "albums": albums })).await
    }
    pub async fn trending_for(&self, genres: &[String], limit: usize) -> Result<Value> {
        self.0.call("discover.trending_for", json!({ "genres": genres, "limit": limit })).await
    }
    /// `{families, edit, notASong}` for a title / genre text.
    pub async fn style(&self, text: &str) -> Result<Value> {
        self.0.call("discover.style", json!({ "text": text })).await
    }
}

// ====================================================================== mixes

pub struct MixesApi(Arc<Core>);

impl MixesApi {
    /// `{builtAt, building, error, sources, mixes: [summary], artists}` (starts a build when none).
    pub async fn list(&self) -> Result<Value> {
        self.0.call("mixes.list", Value::Null).await
    }
    /// One mix with its tracks.
    pub async fn get(&self, id: &str) -> Result<Value> {
        self.0.call("mixes.get", json!({ "id": id })).await
    }
    /// Rebuild now; with `wait` resolves with the new list.
    pub async fn refresh(&self, wait: bool) -> Result<Value> {
        self.0.call("mixes.refresh", json!({ "wait": wait })).await
    }
    /// Where new songs come from: "both" | "sc" | "yt". `None` reads it.
    pub async fn sources(&self, value: Option<&str>) -> Result<String> {
        let v = self.0.call("mixes.sources", json!({ "value": value })).await?;
        Ok(v["value"].as_str().unwrap_or("both").to_string())
    }
}

// ====================================================================== history

pub use crate::features::history::Entry as HistoryEntry;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryAdded {
    pub added: bool,
    pub count: usize,
    pub played_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopPlayed {
    pub track: Track,
    pub count: usize,
    pub last_played: u64,
}

pub struct HistoryApi(Arc<Core>);

impl HistoryApi {
    /// Newest first (at most 1000).
    pub async fn list(&self, limit: Option<usize>) -> Result<Vec<HistoryEntry>> {
        self.0.call_as("history.list", json!({ "limit": limit })).await
    }
    /// Records a play (a repeat of the newest entry only refreshes it).
    pub async fn add(&self, track: &Track) -> Result<HistoryAdded> {
        self.0.call_as("history.add", json!({ "track": track })).await
    }
    /// One play (`played_at`) or every play of `id`.
    pub async fn remove(&self, id: &str, played_at: Option<u64>) -> Result<usize> {
        let v = self.0.call("history.remove", json!({ "id": id, "playedAt": played_at })).await?;
        Ok(v["removed"].as_u64().unwrap_or(0) as usize)
    }
    pub async fn clear(&self) -> Result<()> {
        self.0.call("history.clear", Value::Null).await.map(|_| ())
    }
    pub async fn top(&self, limit: usize) -> Result<Vec<TopPlayed>> {
        self.0.call_as("history.top", json!({ "limit": limit })).await
    }
    pub async fn counts(&self) -> Result<HashMap<String, usize>> {
        self.0.call_as("history.counts", Value::Null).await
    }
}

// ====================================================================== wrapped

pub use crate::features::wrapped::{Bucket as WrappedBucket, Period as WrappedPeriod, Wrapped};

pub struct WrappedApi(Arc<Core>);

impl WrappedApi {
    /// A play started (goes into the listening log).
    pub async fn start(&self, track: &Track) -> Result<()> {
        self.0.call("wrapped.start", json!({ "track": track })).await.map(|_| ())
    }
    /// `ms` of the song `id` heard.
    pub async fn listen(&self, id: &str, ms: u64) -> Result<()> {
        self.0.call("wrapped.listen", json!({ "id": id, "ms": ms })).await.map(|_| ())
    }
    /// The `back`-th period before the current one (0 = this week / month / year).
    pub async fn summary(&self, period: WrappedPeriod, back: u32) -> Result<Wrapped> {
        self.0.call_as("wrapped.summary", json!({ "period": period, "back": back })).await
    }
    pub async fn clear(&self) -> Result<()> {
        self.0.call("wrapped.clear", Value::Null).await.map(|_| ())
    }
}

// ====================================================================== lyrics

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LyricsQuery {
    pub title: String,
    pub artist: String,
    /// seconds
    pub duration: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    /// seconds
    pub t: f64,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Lyrics {
    pub found: bool,
    pub synced: bool,
    #[serde(default)]
    pub instrumental: bool,
    #[serde(default)]
    pub custom: bool,
    #[serde(default)]
    pub lines: Vec<LyricLine>,
    #[serde(default)]
    pub plain: Vec<String>,
    #[serde(default)]
    pub source: String,
    /// `{artist, title, duration}` of the lrclib record used.
    #[serde(default)]
    pub matched: Option<Value>,
    #[serde(default)]
    pub fetched: u64,
}

pub struct LyricsApi(Arc<Core>);

impl LyricsApi {
    /// Custom lyrics first, then cache, then lrclib.net (when `online`).
    pub async fn get(&self, q: &LyricsQuery, online: bool) -> Result<Lyrics> {
        self.0.call_as("lyrics.get", json!({ "title": q.title, "artist": q.artist, "duration": q.duration, "online": online })).await
    }
    pub async fn prefetch(&self, q: &LyricsQuery) -> Result<()> {
        self.0.call("lyrics.prefetch", json!(q)).await.map(|_| ())
    }
    /// Saves custom lyrics (LRC or plain); empty text removes them.
    pub async fn save(&self, q: &LyricsQuery, text: &str) -> Result<Lyrics> {
        self.0.call_as("lyrics.save", json!({ "title": q.title, "artist": q.artist, "duration": q.duration, "text": text })).await
    }
    /// Google Translate (unofficial endpoint), line by line.
    pub async fn translate(&self, lines: &[String], to: &str) -> Result<Vec<String>> {
        let v = self.0.call("lyrics.translate", json!({ "lines": lines, "to": to })).await?;
        serde_json::from_value(v["translations"].clone()).map_err(err)
    }
    /// Parses LRC / plain text: `{synced, lines, plain}`.
    pub async fn parse(&self, text: &str) -> Result<Value> {
        self.0.call("lyrics.parse", json!({ "text": text })).await
    }
    /// Cleaned (artist, title) candidates for a messy title.
    pub async fn clean(&self, title: &str, artist: &str) -> Result<Value> {
        self.0.call("lyrics.clean", json!({ "title": title, "artist": artist })).await
    }
    pub async fn clear_cache(&self) -> Result<usize> {
        let v = self.0.call("lyrics.clear_cache", Value::Null).await?;
        Ok(v["removed"].as_u64().unwrap_or(0) as usize)
    }
    /// `{files, bytes, memory}`
    pub async fn stats(&self) -> Result<Value> {
        self.0.call("lyrics.stats", Value::Null).await
    }
}

// ====================================================================== song cache

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedFile {
    pub path: PathBuf,
    pub track: Track,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheList {
    /// Most recently played first.
    pub tracks: Vec<Track>,
    pub count: usize,
    pub bytes: u64,
    pub limit: u64,
}

pub struct AudioCacheApi(Arc<Core>);

impl AudioCacheApi {
    /// The cached file (marks it as just played).
    pub async fn get(&self, id: &str) -> Result<Option<CachedFile>> {
        self.0.call_as("audiocache.get", json!({ "id": id })).await
    }
    /// Queues a background fetch (local tracks are skipped). True when queued.
    pub async fn add(&self, track: &Track) -> Result<bool> {
        let v = self.0.call("audiocache.add", json!({ "track": track })).await?;
        Ok(v["queued"].as_bool().unwrap_or(false))
    }
    pub async fn list(&self) -> Result<CacheList> {
        self.0.call_as("audiocache.list", Value::Null).await
    }
    /// At least 250 MB.
    pub async fn set_limit(&self, bytes: u64) -> Result<CacheList> {
        self.0.call_as("audiocache.set_limit", json!({ "bytes": bytes })).await
    }
    pub async fn remove(&self, id: &str) -> Result<CacheList> {
        self.0.call_as("audiocache.remove", json!({ "id": id })).await
    }
    pub async fn clear(&self) -> Result<CacheList> {
        self.0.call_as("audiocache.clear", Value::Null).await
    }
}

// ====================================================================== downloads

pub use downloads::JobView;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadStart {
    pub queued: usize,
    pub already: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadedItem {
    pub id: String,
    pub track: Track,
    pub path: String,
    pub size: u64,
    /// unix seconds
    pub at: u64,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadFolder {
    pub folder: String,
    pub default: String,
    pub custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadList {
    pub folder: String,
    pub default: String,
    pub custom: bool,
    pub items: Vec<DownloadedItem>,
    /// Running / queued / failed jobs, as in `CoreEvent::DownloadProgress`.
    pub jobs: Vec<Value>,
}

pub struct DownloadsApi(Arc<Core>);

impl DownloadsApi {
    /// Queues SoundCloud tracks (2 download at once). `album` is written as the album tag.
    pub async fn start(&self, tracks: &[Track], album: Option<&str>) -> Result<DownloadStart> {
        self.0.call_as("downloads.start", json!({ "tracks": tracks, "album": album.unwrap_or("") })).await
    }
    pub async fn list(&self) -> Result<DownloadList> {
        self.0.call_as("downloads.list", Value::Null).await
    }
    pub async fn get(&self, id: &str) -> Result<Option<CachedFile>> {
        self.0.call_as("downloads.get", json!({ "id": id })).await
    }
    /// Cancels one job, or all with `None`.
    pub async fn cancel(&self, id: Option<&str>) -> Result<usize> {
        let v = self.0.call("downloads.cancel", json!({ "id": id.unwrap_or("") })).await?;
        Ok(v["cancelled"].as_u64().unwrap_or(0) as usize)
    }
    pub async fn remove(&self, id: &str, keep_file: bool) -> Result<bool> {
        let v = self.0.call("downloads.remove", json!({ "id": id, "keepFile": keep_file })).await?;
        Ok(v["removed"].as_bool().unwrap_or(false))
    }
    /// Reads the download folder, or sets it (`Some("")` = back to the default).
    pub async fn folder(&self, set: Option<&str>) -> Result<DownloadFolder> {
        self.0.call_as("downloads.folder", json!({ "path": set })).await
    }
    /// Shows the file (or the folder) in the file manager.
    pub async fn reveal(&self, id: Option<&str>) -> Result<()> {
        self.0.call("downloads.reveal", json!({ "id": id.unwrap_or("") })).await.map(|_| ())
    }
}

// ====================================================================== local files

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalList {
    pub folders: Vec<String>,
    pub files: Vec<String>,
    /// Local tracks (`source: "local"`, `path`); `album`, `cover` and `added` are in the JSON
    /// of `core.call("localfiles.list")` too.
    pub tracks: Vec<Track>,
    pub scanning: bool,
}

pub struct LocalFilesApi(Arc<Core>);

impl LocalFilesApi {
    pub async fn list(&self) -> Result<LocalList> {
        self.0.call_as("localfiles.list", Value::Null).await
    }
    /// The full local tracks (album, cover file, added time).
    pub async fn tracks(&self) -> Result<Vec<crate::track::TrackInfo>> {
        let v = self.0.call("localfiles.list", Value::Null).await?;
        let list: Vec<crate::features::localfiles::LocalTrack> = serde_json::from_value(v["tracks"].clone()).map_err(err)?;
        Ok(list.into_iter().map(Into::into).collect())
    }
    /// Adds folders / files and scans them.
    pub async fn add(&self, folders: &[String], files: &[String]) -> Result<LocalList> {
        self.0.call_as("localfiles.add", json!({ "folders": folders, "files": files })).await
    }
    pub async fn remove(&self, path: &str) -> Result<LocalList> {
        self.0.call_as("localfiles.remove", json!({ "path": path })).await
    }
    pub async fn rescan(&self) -> Result<LocalList> {
        self.0.call_as("localfiles.rescan", Value::Null).await
    }
    pub async fn reveal(&self, path: &str) -> Result<()> {
        self.0.call("localfiles.reveal", json!({ "path": path })).await.map(|_| ())
    }
}

// ====================================================================== imports

pub struct ImportsApi(Arc<Core>);

impl ImportsApi {
    /// Reads a Spotify / Apple Music / SoundCloud / YouTube list:
    /// `{name, cover, source, total, partial, note, tracks: [{title, artist, duration, track?}]}`.
    pub async fn fetch(&self, url: &str) -> Result<Value> {
        self.0.call("imports.fetch", json!({ "url": url })).await
    }
    /// [`ImportsApi::fetch`] that reports long reads as `ImportReading { job, .. }` events.
    /// Entries that can't be imported come back in `skipped: [{title, artist, reason}]`.
    pub async fn fetch_job(&self, url: &str, job: &str) -> Result<Value> {
        self.0.call("imports.fetch", json!({ "url": url, "job": job })).await
    }
    /// Matches items (6 at a time, `ImportProgress` events) and saves a local playlist.
    /// `target`: an existing playlist id, or None for a new one. `prefer`: soundcloud | youtube | ytmusic.
    pub async fn run(&self, job: &str, name: &str, items: Value, target: Option<&str>, prefer: &str) -> Result<Value> {
        self.0.call("imports.run", json!({ "job": job, "name": name, "items": items, "target": target, "prefer": prefer })).await
    }
    pub async fn cancel(&self, job: &str) -> Result<()> {
        self.0.call("imports.cancel", json!({ "job": job })).await.map(|_| ())
    }
    /// The same song on YouTube Music / YouTube (for SoundCloud tracks that won't stream).
    pub async fn alt(&self, title: &str, artist: &str, duration: u64) -> Result<Option<Track>> {
        self.0.call_as("imports.alt", json!({ "title": title, "artist": artist, "duration": duration })).await
    }
    /// Spotify with the user's own Client ID (PKCE, browser + loopback).
    pub async fn spotify_status(&self) -> Result<Value> {
        self.0.call("imports.spotify_status", Value::Null).await
    }
    pub async fn spotify_login(&self, client_id: &str) -> Result<Value> {
        self.0.call("imports.spotify_login", json!({ "clientId": client_id })).await
    }
    pub async fn spotify_logout(&self) -> Result<Value> {
        self.0.call("imports.spotify_logout", Value::Null).await
    }
    pub async fn spotify_library(&self, likes: bool, playlists: bool) -> Result<Value> {
        self.0.call("imports.spotify_library", json!({ "likes": likes, "playlists": playlists })).await
    }
    /// Spotify session cookie (`sp_dc`): status (`check` asks Spotify), pasted cookie, likes.
    pub async fn spotify_web_status(&self, check: bool) -> Result<Value> {
        self.0.call("imports.spotify_web_status", json!({ "check": check })).await
    }
    /// NOT AVAILABLE YET (needs a webview); use `spotify_web_cookie`.
    pub async fn spotify_web_login(&self) -> Result<Value> {
        self.0.call("imports.spotify_web_login", Value::Null).await
    }
    pub async fn spotify_web_cookie(&self, sp_dc: &str) -> Result<Value> {
        self.0.call("imports.spotify_web_cookie", json!({ "spDc": sp_dc })).await
    }
    pub async fn spotify_web_logout(&self) -> Result<Value> {
        self.0.call("imports.spotify_web_logout", Value::Null).await
    }
    pub async fn spotify_web_likes(&self) -> Result<Value> {
        self.0.call("imports.spotify_web_likes", Value::Null).await
    }
}

// ====================================================================== discord

pub struct DiscordApi(Arc<Core>);

impl DiscordApi {
    pub fn status(&self) -> discord::Status {
        discord::status_now()
    }
    pub fn config(&self) -> discord::Config {
        discord::config_now()
    }
    pub async fn set_enabled(&self, enabled: bool) -> Result<discord::Status> {
        self.0.call("discord.setEnabled", json!({ "enabled": enabled })).await?;
        Ok(discord::status_now())
    }
    /// Shows the current track (sent to the Discord IPC thread; never blocks).
    pub async fn update(&self, p: &discord::Presence) -> Result<()> {
        let v = json!({ "title": p.title, "artist": p.artist, "artwork": p.artwork, "url": p.url, "source": p.source,
                        "duration": p.duration, "position": p.position, "paused": p.paused });
        self.0.call("discord.update", json!({ "track": v })).await.map(|_| ())
    }
    pub async fn clear(&self) -> Result<()> {
        self.0.call("discord.clear", Value::Null).await.map(|_| ())
    }
    pub async fn set_config(&self, c: &discord::Config) -> Result<discord::Config> {
        self.0.call_as("discord.setConfig", json!({ "config": c })).await
    }
    /// The activity `update` would send (null = presence cleared), with an optional unsaved config.
    pub async fn preview(&self, p: &discord::Presence, config: Option<&discord::Config>) -> Result<Value> {
        let mut v = json!({ "track": { "title": p.title, "artist": p.artist, "artwork": p.artwork, "url": p.url, "source": p.source,
                        "duration": p.duration, "position": p.position, "paused": p.paused } });
        if let Some(c) = config {
            v["config"] = json!(c);
        }
        self.0.call("discord.preview", v).await
    }
}

// ====================================================================== settings / prefs

pub struct SettingsApi(Arc<Core>);

impl SettingsApi {
    pub fn get(&self) -> Settings {
        self.0.settings.get()
    }
    /// Saves `settings.json` and emits `SettingsChanged` (the app applies tray / media keys).
    pub fn set(&self, key: SettingKey, on: bool) -> Settings {
        let s = self.0.settings.set(&self.0.data_dir, key, on);
        self.0.events.emit(CoreEvent::SettingsChanged(s.clone()));
        s
    }
    pub async fn cache_size(&self) -> CacheSize {
        let dir = self.0.data_dir.clone();
        self.0.run(async move { crate::settings::cache_size(&dir).await }).await
    }
    /// Clears lyrics cache, stream links, the client id and partial downloads.
    pub async fn clear_cache(&self) -> CacheSize {
        let c = self.0.clone();
        self.0.run(async move { crate::settings::clear_cache(&c).await }).await
    }
    pub async fn memory(&self) -> MemoryUsage {
        self.0.run(async { tokio::task::spawn_blocking(crate::settings::memory_usage).await.unwrap_or_default() }).await
    }
}

pub struct PrefsApi(Arc<Core>);

impl PrefsApi {
    pub fn get(&self) -> crate::prefs::Prefs {
        self.0.prefs.get()
    }
    /// Reads without cloning everything.
    pub fn with<R>(&self, f: impl FnOnce(&crate::prefs::Prefs) -> R) -> R {
        self.0.prefs.with(f)
    }
    /// Changes prefs; `prefs.json` is written after 300 ms without further changes.
    pub fn update<R>(&self, f: impl FnOnce(&mut crate::prefs::Prefs) -> R) -> R {
        let (r, generation) = self.0.prefs.update(f);
        self.0.events.emit(CoreEvent::PrefsChanged);
        let c = self.0.clone();
        self.0.rt.spawn(async move {
            tokio::time::sleep(crate::prefs::PrefsState::save_delay()).await;
            if c.prefs.current_gen() == generation {
                let c2 = c.clone();
                let _ = tokio::task::spawn_blocking(move || c2.prefs.flush(&c2.data_dir)).await;
            }
        });
        r
    }
    /// Writes `prefs.json` now (e.g. before exit).
    pub fn save_now(&self) {
        self.0.prefs.flush(&self.0.data_dir);
    }
}

// ====================================================================== updater / about

pub use crate::features::updater::UpdateInfo;

pub struct UpdaterApi(Arc<Core>);

impl UpdaterApi {
    pub fn self_updatable(&self) -> bool {
        crate::features::updater::self_updatable()
    }
    pub async fn check(&self) -> Result<UpdateInfo> {
        self.0.run(async { crate::features::updater::check(crate::logging::VERSION).await }).await.map_err(err)
    }
    /// Downloads and verifies the update (progress as `UpdateProgress`); returns the installer /
    /// AppImage path and the new version. Installing it is up to the app.
    pub async fn download(&self) -> Result<(PathBuf, String)> {
        let c = self.0.clone();
        self.0.run(async move { crate::features::updater::download(&c, crate::logging::VERSION).await }).await.map_err(err)
    }
}

pub struct AboutApi(Arc<Core>);

impl AboutApi {
    pub fn info(&self) -> crate::logging::AppInfo {
        crate::logging::info(&self.0.data_dir)
    }
    pub fn log(&self, level: &str, message: &str) {
        crate::logging::line(&self.0.data_dir, level, message);
    }
    pub fn log_tail(&self, lines: usize) -> String {
        crate::logging::tail(&self.0.data_dir, lines)
    }
    pub fn open_logs(&self) -> Result<()> {
        crate::logging::open_logs(&self.0.data_dir)
    }
}
