//! Playlist imports: Spotify, Apple Music, and SoundCloud / YouTube playlist links.
//!
//! `imports.fetch {url}` reads the remote list (title/artist/duration, or ready tracks
//! for SoundCloud/YouTube links). `imports.run {job, name, items, target?, prefer}` matches
//! each item to a playable track (preferred platform first, the other as fallback),
//! 6 at a time, in order, emits `import-progress`, and saves one local playlist.
//! Spotify account (own Client ID, PKCE): `spotify_status`, `spotify_login`, `spotify_logout`,
//! `spotify_library {likes, playlists}`.
//! Spotify sign-in in noxx (session cookie): `spotify_web_status {check?}`, `spotify_web_login`,
//! `spotify_web_logout`, `spotify_web_likes` -> { likes, total }.

mod apple;
pub(crate) mod matcher;
pub(crate) mod spotify;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::Duration;

use futures::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use crate::events::{ImportOutcome, ImportStep};
use crate::AppHandle;

use super::youtube::{Src, Yt};
use crate::soundcloud::{map_track, playable, SoundCloud, Track};

pub(crate) const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";
const PARALLEL: usize = 6;

pub(crate) fn http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .gzip(true)
            .brotli(true)
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(20))
            .build()
            .expect("reqwest client")
    })
}

/// One entry of a remote list. `track` is set when it is already playable (SoundCloud/YouTube links).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Item {
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub duration: u64,
    /// Cover art URL when the source gives one (Spotify likes).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artwork: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Track>,
}

impl Item {
    pub fn new(title: impl Into<String>, artist: impl Into<String>, duration: u64) -> Self {
        Self { title: title.into(), artist: artist.into(), duration, artwork: String::new(), track: None }
    }
    fn ready(t: Track) -> Self {
        Self { title: t.title.clone(), artist: t.artist.clone(), duration: t.duration, artwork: t.artwork.clone(), track: Some(t) }
    }
}

#[derive(Debug, Serialize)]
pub struct Remote {
    pub name: String,
    pub cover: String,
    pub source: &'static str,
    pub total: usize,
    /// The service exposed only part of the list.
    pub partial: bool,
    pub note: String,
    pub tracks: Vec<Item>,
    /// Entries that can't be imported at all (local files, removed songs): shown, not searched.
    #[serde(default)]
    pub skipped: Vec<Skip>,
}

/// An entry of a remote list that can't be imported, and why.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Skip {
    pub title: String,
    #[serde(default)]
    pub artist: String,
    pub reason: String,
}

/// Reading progress of a long list: (entries read, entries the service says there are).
pub type ReadProgress<'a> = &'a (dyn Fn(usize, usize) + Send + Sync);

// ------------------------------------------------------------ fetch

fn host_of(text: &str) -> String {
    url::Url::parse(text.trim()).ok().and_then(|u| u.host_str().map(|h| h.to_lowercase())).unwrap_or_default()
}

#[cfg(test)]
pub async fn fetch(sc: &SoundCloud, data_dir: &Path, text: &str) -> Result<Remote, String> {
    fetch_with(sc, data_dir, text, &|_, _| {}).await
}

/// [`fetch`], reporting how far a long list has been read.
pub async fn fetch_with(sc: &SoundCloud, data_dir: &Path, text: &str, progress: ReadProgress<'_>) -> Result<Remote, String> {
    let text = text.trim();
    if let Some((kind, id)) = spotify::parse_link(text) {
        return spotify::fetch(data_dir, &kind, &id, progress).await;
    }
    if apple::is_link(text) {
        return apple::fetch(text, progress).await;
    }
    let host = host_of(text);
    if host == "soundcloud.com" || host.ends_with(".soundcloud.com") || host == "snd.sc" {
        return soundcloud(sc, text).await;
    }
    if host == "youtu.be" || host == "youtube.com" || host.ends_with(".youtube.com") {
        let music = host == "music.youtube.com";
        let (title, tracks) = Yt::global().link_titled(text, progress).await?;
        if tracks.is_empty() {
            return Err("No tracks found in this YouTube link.".into());
        }
        let name = match title {
            Some(t) if !t.trim().is_empty() => t,
            _ if tracks.len() == 1 => tracks[0].title.clone(),
            _ if music => "YouTube Music playlist".into(),
            _ => "YouTube playlist".into(),
        };
        let cover = tracks[0].artwork.clone();
        return Ok(Remote { name, cover, source: if music { "ytmusic" } else { "youtube" }, total: tracks.len(), partial: false, note: String::new(), tracks: tracks.into_iter().map(Item::ready).collect(), skipped: Vec::new() });
    }
    Err("Paste a Spotify, Apple Music, SoundCloud or YouTube link.".into())
}

async fn soundcloud(sc: &SoundCloud, url: &str) -> Result<Remote, String> {
    let data = sc.api("/resolve", &[("url", url.to_string())]).await.map_err(|e| e.to_string())?;
    let (name, cover, tracks) = match data["kind"].as_str() {
        Some("track") => {
            let t = map_track(&data);
            (t.title.clone(), t.artwork.clone(), vec![t])
        }
        Some("playlist") | Some("system-playlist") => {
            let listed = data["tracks"].as_array().map_or(0, Vec::len);
            let full = sc.hydrate(&data["tracks"]).await;
            // A song SoundCloud won't stream here (Go+ preview, region) is still imported: it is
            // looked up like a Spotify song instead of being dropped.
            let items: Vec<Item> = full
                .iter()
                .map(|t| {
                    let m = map_track(t);
                    if playable(t) { Item::ready(m) } else { Item::new(m.title, m.artist, m.duration) }
                })
                .collect();
            let cover = data["artwork_url"].as_str().map(|a| crate::soundcloud::artwork(a, "t500x500")).or_else(|| items.iter().find_map(|i| i.track.as_ref().map(|t| t.artwork.clone()))).unwrap_or_default();
            let total = (data["track_count"].as_u64().unwrap_or(0) as usize).max(listed);
            let name = data["title"].as_str().unwrap_or("SoundCloud playlist").to_string();
            if items.is_empty() {
                return Err("This SoundCloud playlist has no tracks noxx can read.".into());
            }
            let partial = items.len() < total;
            let note = if partial { format!("SoundCloud returned {} of {total} tracks (the rest are private or removed).", items.len()) } else { String::new() };
            return Ok(Remote { name, cover, source: "soundcloud", total, partial, note, tracks: items, skipped: Vec::new() });
        }
        other => return Err(format!("This SoundCloud link is a {}, not a playlist or track.", other.unwrap_or("page"))),
    };
    if tracks.is_empty() {
        return Err("This SoundCloud playlist has no playable tracks.".into());
    }
    Ok(Remote { name, cover, source: "soundcloud", total: tracks.len(), partial: false, note: String::new(), tracks: tracks.into_iter().map(Item::ready).collect(), skipped: Vec::new() })
}

// ------------------------------------------------------------ matching

#[derive(Clone, Copy, PartialEq, Debug)]
enum Plat {
    Sc,
    Yt(Src),
}

async fn search(sc: &SoundCloud, p: Plat, q: &str) -> Result<Vec<Track>, String> {
    match p {
        Plat::Sc => sc.search(q, 0).await.map(|mut v| {
            v.truncate(10);
            v
        }).map_err(|e| e.to_string()),
        Plat::Yt(src) => Yt::global().search(src, q, 0).await.map(|mut v| {
            v.truncate(10);
            v
        }),
    }
}

fn order(prefer: &str) -> [Plat; 2] {
    match prefer {
        "youtube" => [Plat::Yt(Src::Youtube), Plat::Sc],
        "ytmusic" => [Plat::Yt(Src::Music), Plat::Sc],
        // Stand-in for a SoundCloud track with no playable stream: never SoundCloud again.
        "alt" => [Plat::Yt(Src::Music), Plat::Yt(Src::Youtube)],
        _ => [Plat::Sc, Plat::Yt(Src::Music)],
    }
}

/// The same song on YouTube Music / YouTube, for SoundCloud tracks that won't stream
/// (playback fallback and downloads). An error is a search that failed, not a missing song.
pub async fn youtube_alt(sc: &SoundCloud, title: &str, artist: &str, duration: u64) -> Result<Option<Track>, String> {
    if title.trim().is_empty() {
        return Ok(None);
    }
    match_one(sc, "alt", &Item::new(title.to_string(), artist.to_string(), duration)).await
}

/// Ok(None) = searched fine but nothing close enough. Err = nothing found, and a search failed:
/// the song may well be there.
async fn match_one(sc: &SoundCloud, prefer: &str, it: &Item) -> Result<Option<Track>, String> {
    if let Some(t) = &it.track {
        return Ok(Some(t.clone()));
    }
    let [first, second] = order(prefer);
    let q1 = format!("{} {}", it.artist, it.title).trim().to_string();
    let mut tries: Vec<(Plat, String)> = vec![(first, q1.clone()), (second, q1.clone())];
    let clean = matcher::query(&it.title, &it.artist);
    if clean != q1 {
        tries.push((first, clean));
    }
    let q2 = it.title.trim().to_string();
    if !q2.is_empty() && q2 != q1 {
        tries.push((first, q2));
    }
    let full = format!("{} {}", it.artist, it.title);
    if matcher::has_cyrillic(&full) {
        let q3 = matcher::normalize(&full);
        if !q3.is_empty() && q3 != q1 {
            tries.push((first, q3));
        }
    }
    let mut last = String::new();
    // Best so far; an exact-length hit ends the search, otherwise the other platform gets a look too.
    let mut best: Option<(Track, f64)> = None;
    for (p, q) in tries {
        if q.is_empty() {
            continue;
        }
        if best.is_some() && q != q1 {
            break;
        }
        match search(sc, p, &q).await {
            Ok(list) => {
                if let Some((t, score, exact)) = matcher::pick_scored(&it.title, &it.artist, it.duration, &list) {
                    if exact {
                        return Ok(Some(t.clone()));
                    }
                    if best.as_ref().map_or(true, |(_, s)| score > *s) {
                        best = Some((t.clone(), score));
                    }
                }
            }
            Err(e) => last = e,
        }
    }
    if let Some((t, _)) = best {
        return Ok(Some(t));
    }
    if last.is_empty() { Ok(None) } else { Err(last) }
}

pub struct Outcome {
    pub tracks: Vec<Track>,
    pub unmatched: Vec<Item>,
    /// Indexes of items that matched a song already in the list (saved once).
    pub duplicates: Vec<usize>,
    pub errors: usize,
    pub common_error: String,
    pub cancelled: bool,
}

/// One finished item, for progress: (done, total, matched so far, index, its result).
pub struct Step<'a> {
    pub done: usize,
    pub total: usize,
    pub matched: usize,
    pub index: usize,
    pub result: &'a Result<Option<Track>, String>,
}

/// Matches every item, PARALLEL at a time, keeping the original order.
pub async fn match_all(sc: &SoundCloud, prefer: &str, items: Vec<Item>, cancel: &AtomicBool, progress: impl Fn(Step<'_>)) -> Result<Outcome, String> {
    let total = items.len();
    let done = AtomicUsize::new(0);
    let found = AtomicUsize::new(0);
    let errs = AtomicUsize::new(0);
    let abort = AtomicBool::new(false);
    let results: Vec<(Item, Result<Option<Track>, String>)> = stream::iter(items.into_iter().enumerate())
        .map(|(index, it)| {
            let (done, found, errs, abort, progress) = (&done, &found, &errs, &abort, &progress);
            async move {
                if cancel.load(Ordering::Relaxed) || abort.load(Ordering::Relaxed) {
                    return (it, Ok(None));
                }
                let r = match_one(sc, prefer, &it).await;
                let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                match &r {
                    Ok(Some(_)) => {
                        found.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        let e = errs.fetch_add(1, Ordering::Relaxed) + 1;
                        // The first 8 all failing means search itself is down.
                        if d == 8 && e == 8 {
                            abort.store(true, Ordering::Relaxed);
                        }
                    }
                    _ => {}
                }
                progress(Step { done: d, total, matched: found.load(Ordering::Relaxed), index, result: &r });
                (it, r)
            }
        })
        .buffered(PARALLEL)
        .collect()
        .await;
    if abort.load(Ordering::Relaxed) {
        return Err("Search isn't responding, so nothing could be matched. Check your connection and try again.".into());
    }
    let mut out = Outcome { tracks: Vec::new(), unmatched: Vec::new(), duplicates: Vec::new(), errors: 0, common_error: String::new(), cancelled: cancel.load(Ordering::Relaxed) };
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for (i, (it, r)) in results.into_iter().enumerate() {
        match r {
            Ok(Some(t)) => {
                if seen.insert(t.id.clone()) {
                    out.tracks.push(t);
                } else {
                    out.duplicates.push(i);
                }
            }
            Ok(None) => out.unmatched.push(it),
            Err(e) => {
                out.errors += 1;
                *counts.entry(e).or_default() += 1;
                out.unmatched.push(it);
            }
        }
    }
    out.common_error = counts.into_iter().max_by_key(|(_, n)| *n).map(|(e, _)| e).unwrap_or_default();
    Ok(out)
}

/// "soundcloud" | "youtube" | "ytmusic" for a matched track.
fn source_name(t: &Track) -> &'static str {
    match t.source.as_str() {
        "ytm" | "ytmusic" => "ytmusic",
        _ if t.id.starts_with("yt:") => "youtube",
        _ => "soundcloud",
    }
}

// ------------------------------------------------------------ jobs

static JOBS: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = LazyLock::new(Default::default);

async fn run(app: &AppHandle, args: Value) -> super::Out {
    let job = args["job"].as_str().unwrap_or("import").to_string();
    let items: Vec<Item> = serde_json::from_value(args["items"].clone()).map_err(|e| format!("bad items: {e}"))?;
    if items.is_empty() {
        return Err("Nothing to import.".into());
    }
    let name = args["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Imported playlist").to_string();
    let target = args["target"].as_str().filter(|t| !t.is_empty() && *t != "new").map(str::to_string);
    let prefer = args["prefer"].as_str().unwrap_or("soundcloud").to_string();
    let cancel = Arc::new(AtomicBool::new(false));
    JOBS.lock().unwrap().insert(job.clone(), cancel.clone());
    let state = app.st();
    let sc = state.sc.clone();
    let emit_app = app.clone();
    let job_id = job.clone();
    let res = match_all(&sc, &prefer, items, &cancel, move |st: Step<'_>| {
        let outcome = match st.result {
            Ok(Some(t)) => ImportOutcome::Found { title: t.title.clone(), artist: t.artist.clone(), source: source_name(t).into() },
            Ok(None) => ImportOutcome::NotFound,
            Err(e) => ImportOutcome::Failed { error: e.clone() },
        };
        emit_app.events.emit(crate::CoreEvent::ImportProgress {
            job: job_id.clone(),
            done: st.done,
            total: st.total,
            matched: st.matched,
            step: Some(ImportStep { index: st.index, outcome }),
        });
    })
    .await;
    JOBS.lock().unwrap().remove(&job);
    let out = res?;
    if out.cancelled {
        return Ok(json!({ "cancelled": true, "matched": out.tracks.len() }));
    }
    let matched = out.tracks.len();
    let (playlist_id, playlist_name, added) = if matched == 0 {
        (String::new(), name, 0)
    } else {
        let mut lib = state.lib.lock().unwrap();
        let existing = target.as_deref().and_then(|t| lib.data.playlists.iter().find(|p| p.id == t).map(|p| (p.id.clone(), p.name.clone())));
        let (id, pname) = existing.unwrap_or_else(|| {
            let p = lib.create_playlist(&name);
            (p.id, p.name)
        });
        let added = lib.add_many(&id, out.tracks);
        (id, pname, added)
    };
    if matched > 0 {
        app.events.emit(crate::CoreEvent::LibraryChanged(None));
    }
    Ok(json!({
        "playlistId": playlist_id,
        "name": playlist_name,
        "matched": matched,
        "added": added,
        "unmatched": out.unmatched,
        "duplicates": out.duplicates,
        "errors": out.errors,
        "commonError": out.common_error,
    }))
}


pub async fn handle(app: &AppHandle, cmd: &str, args: Value) -> super::Out {
    let state = app.st();
    let dir = state.data_dir.clone();
    match cmd {
        "fetch" => {
            let url = args["url"].as_str().unwrap_or("");
            let sc = state.sc.clone();
            // With a job id, long lists report how far they have been read.
            let job = args["job"].as_str().filter(|j| !j.is_empty()).map(str::to_string);
            let bus = app.events.clone();
            let progress = move |read: usize, total: usize| {
                if let Some(job) = &job {
                    bus.emit(crate::CoreEvent::ImportReading { job: job.clone(), read, total });
                }
            };
            Ok(json!(fetch_with(&sc, &dir, url, &progress).await?))
        }
        "run" => run(app, args).await,
        // Same song on YouTube Music / YouTube, used when SoundCloud has no playable stream.
        "alt" => {
            let title = args["title"].as_str().unwrap_or("").to_string();
            let artist = args["artist"].as_str().unwrap_or("").to_string();
            let duration = args["duration"].as_u64().unwrap_or(0);
            if title.trim().is_empty() {
                return Ok(Value::Null);
            }
            let sc = state.sc.clone();
            Ok(json!(match_one(&sc, "alt", &Item::new(title, artist, duration)).await?))
        }
        "cancel" => {
            if let Some(c) = JOBS.lock().unwrap().get(args["job"].as_str().unwrap_or("")) {
                c.store(true, Ordering::Relaxed);
            }
            Ok(Value::Null)
        }
        // Sign in to Spotify inside noxx (no developer app): Liked Songs.
        "spotify_web_status" => Ok(if args["check"].as_bool() == Some(true) { spotify::web::check(app, &dir).await } else { spotify::web::status(&dir) }),
        "spotify_web_login" => spotify::web::login(app, &dir).await,
        "spotify_web_cookie" => spotify::web::login_with_cookie(&dir, args["spDc"].as_str().unwrap_or("")).await,
        "spotify_web_logout" => {
            spotify::web::logout(app, &dir);
            Ok(spotify::web::status(&dir))
        }
        "spotify_web_likes" => spotify::web::likes(app, &dir).await,
        "spotify_status" => Ok(spotify::Auth::status(&dir)),
        "spotify_login" => spotify::login(&dir, args["clientId"].as_str().unwrap_or("")).await,
        "spotify_logout" => {
            spotify::Auth::logout(&dir);
            Ok(spotify::Auth::status(&dir))
        }
        "spotify_library" => spotify::library(&dir, args["likes"].as_bool().unwrap_or(true), args["playlists"].as_bool().unwrap_or(true)).await,
        _ => Err(format!("unknown imports command: {cmd}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn dirs() -> (SoundCloud, std::path::PathBuf) {
        let d = std::env::temp_dir().join("noxx-import-test");
        let _ = std::fs::create_dir_all(&d);
        (SoundCloud::new(d.clone()), d)
    }

    /// cargo test imports -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_spotify_playlist_and_album() {
        let (sc, d) = dirs();
        let t0 = Instant::now();
        let r = fetch(&sc, &d, "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M").await.expect("spotify playlist");
        println!("spotify playlist '{}': {} tracks (partial={}) in {:?}; first: {} / {} / {}s", r.name, r.tracks.len(), r.partial, t0.elapsed(), r.tracks[0].title, r.tracks[0].artist, r.tracks[0].duration);
        assert!(r.tracks.len() >= 20 && r.tracks.iter().all(|t| !t.title.is_empty() && !t.artist.is_empty()));
        let a = fetch(&sc, &d, "https://open.spotify.com/album/4m2880jivSbbyEGAKfITCa").await.expect("spotify album");
        println!("spotify album '{}': {} tracks; cover={}", a.name, a.tracks.len(), !a.cover.is_empty());
        assert!(a.tracks.len() >= 10);

        let t0 = Instant::now();
        let none = AtomicBool::new(false);
        let items: Vec<Item> = r.tracks.into_iter().take(20).collect();
        let n = items.len();
        for it in &items {
            let m = match_one(&sc, "soundcloud", it).await;
            println!("  {} - {} ({}s)
      -> {}", it.artist, it.title, it.duration, match m {
                Ok(Some(t)) => format!("{} / {} ({}s) [{}]", t.title, t.artist, t.duration, if t.source.is_empty() { "sc" } else { &t.source }),
                Ok(None) => "no match".into(),
                Err(e) => format!("error {e}"),
            });
        }
        let out = match_all(&sc, "soundcloud", items, &none, |_| {}).await.expect("match");
        println!("match_all: {}/{n} in {:?}", out.tracks.len(), t0.elapsed());
        assert!(out.tracks.len() * 2 >= n, "at least half should match");
    }

    #[tokio::test]
    #[ignore]
    async fn live_apple_playlist_and_album() {
        let (sc, d) = dirs();
        let t0 = Instant::now();
        let r = fetch(&sc, &d, "https://music.apple.com/us/playlist/todays-hits/pl.f4d106fed2bd41149aaacabb233eb5eb").await.expect("apple playlist");
        println!("apple playlist '{}': {}/{} tracks in {:?}; first: {} / {} / {}s; cover={}", r.name, r.tracks.len(), r.total, t0.elapsed(), r.tracks[0].title, r.tracks[0].artist, r.tracks[0].duration, r.cover);
        assert!(r.tracks.len() >= 20);
        let a = fetch(&sc, &d, "https://music.apple.com/us/album/random-access-memories/617154241").await.expect("apple album");
        println!("apple album '{}': {} tracks; first {} / {}", a.name, a.tracks.len(), a.tracks[0].title, a.tracks[0].artist);
        assert!(a.tracks.len() >= 10);
    }

    #[tokio::test]
    #[ignore]
    async fn live_soundcloud_and_youtube_links() {
        let (sc, d) = dirs();
        let r = fetch(&sc, &d, "https://soundcloud.com/lofi_girl/sets/lofi-hip-hop-radio-beats-to-relax-study-to").await;
        match &r {
            Ok(r) => println!("soundcloud set '{}': {} tracks", r.name, r.tracks.len()),
            Err(e) => println!("soundcloud set: {e}"),
        }
        let y = fetch(&sc, &d, "https://www.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI").await.expect("youtube playlist");
        println!("youtube playlist '{}': {} tracks; first {}", y.name, y.tracks.len(), y.tracks[0].title);
        assert!(y.tracks.iter().all(|t| t.track.is_some()));
    }
}
