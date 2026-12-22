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

/// Where to look, best first: the preferred platform, then the others as fallbacks.
fn order(prefer: &str) -> Vec<Plat> {
    match prefer {
        "youtube" => vec![Plat::Yt(Src::Youtube), Plat::Yt(Src::Music), Plat::Sc],
        "ytmusic" => vec![Plat::Yt(Src::Music), Plat::Yt(Src::Youtube), Plat::Sc],
        // Stand-in for a SoundCloud track with no playable stream: never SoundCloud again.
        "alt" => vec![Plat::Yt(Src::Music), Plat::Yt(Src::Youtube)],
        _ => vec![Plat::Sc, Plat::Yt(Src::Music), Plat::Yt(Src::Youtube)],
    }
}

/// The searches for one song, in order: "artist title" on each platform, then a relaxed
/// "lead artist + clean title" (no "feat.", brackets or "- 2011 Remaster"), the clean title
/// alone, and a transliterated query for Cyrillic names.
fn queries(prefer: &str, it: &Item) -> Vec<(Plat, String)> {
    let plats = order(prefer);
    let full = format!("{} {}", it.artist, it.title).split_whitespace().collect::<Vec<_>>().join(" ");
    let lead = matcher::lead_artist(&it.artist);
    let clean = matcher::clean_query(&it.title);
    // Keeps a named version ("(Slowed)", "- Someone Remix"): that is the song to look for.
    let relaxed = matcher::query(&it.title, &it.artist);
    let mut tries: Vec<(Plat, String)> = Vec::new();
    let mut push = |p: Plat, q: String| {
        if !q.trim().is_empty() && !tries.iter().any(|(tp, tq)| *tp == p && tq.eq_ignore_ascii_case(&q)) {
            tries.push((p, q));
        }
    };
    for &p in &plats {
        push(p, full.clone());
    }
    for &p in plats.iter().take(2) {
        push(p, relaxed.clone());
    }
    push(plats[0], clean.clone());
    if matcher::has_cyrillic(&full) {
        push(plats[0], matcher::normalize(&format!("{lead} {clean}")));
    }
    tries
}

/// The same song on YouTube Music / YouTube, for SoundCloud tracks that won't stream
/// (playback fallback and downloads). An error is a search that failed, not a missing song.
pub async fn youtube_alt(sc: &SoundCloud, title: &str, artist: &str, duration: u64) -> Result<Option<Track>, String> {
    if title.trim().is_empty() {
        return Ok(None);
    }
    match_one(sc, "alt", &Item::new(title.to_string(), artist.to_string(), duration)).await
}

/// How looking up one song ended.
#[derive(Debug, Clone)]
enum Looked {
    Found(Track),
    /// Every search answered; nothing was the same song (the closest refusal, as a reason).
    Missed(String),
    /// Nothing found and some search failed (`all`: every one of them), so it may still be
    /// there: retried at the end of the import.
    Failed { error: String, all: bool },
}

impl Looked {
    fn result(&self) -> Result<Option<Track>, String> {
        match self {
            Looked::Found(t) => Ok(Some(t.clone())),
            Looked::Missed(_) => Ok(None),
            Looked::Failed { error, .. } => Err(error.clone()),
        }
    }
}

/// Ok(None) = searched fine but nothing close enough. Err = nothing found, and a search failed:
/// the song may well be there.
async fn match_one(sc: &SoundCloud, prefer: &str, it: &Item) -> Result<Option<Track>, String> {
    look_up(sc, prefer, it).await.result()
}

async fn look_up(sc: &SoundCloud, prefer: &str, it: &Item) -> Looked {
    if let Some(t) = &it.track {
        return Looked::Found(t.clone());
    }
    let tries = queries(prefer, it);
    let primary = order(prefer).len();
    let (mut ok, mut failed) = (0usize, 0usize);
    let mut last = String::new();
    // Best so far; an exact-length hit ends the search, otherwise the other platforms get a
    // look with the first query too.
    let mut best: Option<(Track, f64)> = None;
    let mut near: Option<(Track, matcher::Reject)> = None;
    for (i, (p, q)) in tries.into_iter().enumerate() {
        if best.is_some() && i >= primary {
            break;
        }
        match search(sc, p, &q).await {
            Ok(list) => {
                ok += 1;
                match matcher::pick_scored(&it.title, &it.artist, it.duration, &list) {
                    Some((t, _, true)) => return Looked::Found(t.clone()),
                    Some((t, score, false)) => {
                        if best.as_ref().map_or(true, |(_, s)| score > *s) {
                            best = Some((t.clone(), score));
                        }
                    }
                    None => {
                        if let Some(n) = matcher::near_miss(&it.title, &it.artist, it.duration, &list) {
                            let better = near.as_ref().map_or(true, |(_, old)| n.1.rank() > old.rank());
                            if better {
                                near = Some(n);
                            }
                        }
                    }
                }
            }
            Err(e) => {
                failed += 1;
                last = e;
            }
        }
    }
    if let Some((t, _)) = best {
        return Looked::Found(t);
    }
    if failed > 0 {
        return Looked::Failed { error: if last.is_empty() { "Search failed".into() } else { format!("Search failed: {last}") }, all: ok == 0 };
    }
    Looked::Missed(matcher::miss_reason(near.as_ref()))
}

/// A song that didn't make it into the playlist, and why.
#[derive(Debug, Clone, Serialize)]
pub struct Missed {
    /// Its position in the list that was imported.
    pub index: usize,
    #[serde(flatten)]
    pub item: Item,
    pub reason: String,
    /// A search failed (it may be found on another try), rather than nothing matching.
    pub failed: bool,
}

/// A matched song, by its position in the list.
#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub index: usize,
    pub title: String,
    pub artist: String,
    pub source: &'static str,
}

pub struct Outcome {
    pub tracks: Vec<Track>,
    /// Where each of `tracks` came from.
    pub found: Vec<Hit>,
    pub unmatched: Vec<Missed>,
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

/// Rounds of retries for songs whose searches failed (rate limits, a dropped connection),
/// and the pause before each.
const RETRY_WAITS: [Duration; 2] = [Duration::from_secs(3), Duration::from_secs(10)];

/// Matches every item, PARALLEL at a time, keeping the original order. Songs whose searches
/// failed are tried again, fewer at a time, after the others.
pub async fn match_all(sc: &SoundCloud, prefer: &str, items: Vec<Item>, cancel: &AtomicBool, progress: impl Fn(Step<'_>)) -> Result<Outcome, String> {
    match_all_with(&|it: Item| async move { look_up(sc, prefer, &it).await }, items, cancel, &progress, &RETRY_WAITS).await
}

async fn match_all_with<F, Fut, P>(look: &F, items: Vec<Item>, cancel: &AtomicBool, progress: &P, waits: &[Duration]) -> Result<Outcome, String>
where
    P: Fn(Step<'_>),
    F: Fn(Item) -> Fut,
    Fut: std::future::Future<Output = Looked>,
{
    let total = items.len();
    let done = AtomicUsize::new(0);
    let found = AtomicUsize::new(0);
    let errs = AtomicUsize::new(0);
    let abort = AtomicBool::new(false);
    let mut results: Vec<Option<Looked>> = stream::iter(items.iter().cloned().enumerate())
        .map(|(index, it)| {
            let (done, found, errs, abort) = (&done, &found, &errs, &abort);
            async move {
                if cancel.load(Ordering::Relaxed) || abort.load(Ordering::Relaxed) {
                    return None;
                }
                let r = look(it).await;
                let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                match &r {
                    Looked::Found(_) => {
                        found.fetch_add(1, Ordering::Relaxed);
                    }
                    Looked::Failed { all, .. } => {
                        let e = if *all { errs.fetch_add(1, Ordering::Relaxed) + 1 } else { 0 };
                        // The first 8 all failing on every platform means search itself is down.
                        if d == 8 && e == 8 {
                            abort.store(true, Ordering::Relaxed);
                        }
                    }
                    Looked::Missed(_) => {}
                }
                progress(Step { done: d, total, matched: found.load(Ordering::Relaxed), index, result: &r.result() });
                Some(r)
            }
        })
        .buffered(PARALLEL)
        .collect()
        .await;
    if abort.load(Ordering::Relaxed) {
        return Err("Search isn't responding, so nothing could be matched. Check your connection and try again.".into());
    }
    // Failed searches get another go once the rest is done (rate limits ease off by then).
    for wait in waits {
        let again: Vec<usize> = (0..total).filter(|&i| matches!(results[i], Some(Looked::Failed { .. }))).collect();
        if again.is_empty() || cancel.load(Ordering::Relaxed) {
            break;
        }
        tokio::time::sleep(*wait).await;
        let redo: Vec<(usize, Looked)> = stream::iter(again)
            .map(|i| {
                let it = items[i].clone();
                async move {
                    if cancel.load(Ordering::Relaxed) {
                        return None;
                    }
                    Some((i, look(it).await))
                }
            })
            .buffered((PARALLEL / 3).max(1))
            .filter_map(|x| async move { x })
            .collect()
            .await;
        for (i, r) in redo {
            if matches!(r, Looked::Found(_)) {
                found.fetch_add(1, Ordering::Relaxed);
            }
            progress(Step { done: total, total, matched: found.load(Ordering::Relaxed), index: i, result: &r.result() });
            results[i] = Some(r);
        }
    }
    let mut out = Outcome { tracks: Vec::new(), found: Vec::new(), unmatched: Vec::new(), duplicates: Vec::new(), errors: 0, common_error: String::new(), cancelled: cancel.load(Ordering::Relaxed) };
    let mut counts: HashMap<String, usize> = HashMap::new();
    // Track id -> the item it was first matched for.
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (i, r) in results.into_iter().enumerate() {
        let it = items[i].clone();
        match r {
            Some(Looked::Found(t)) => match seen.get(&t.id) {
                None => {
                    seen.insert(t.id.clone(), i);
                    out.found.push(Hit { index: i, title: t.title.clone(), artist: t.artist.clone(), source: source_name(&t) });
                    out.tracks.push(t);
                }
                // The same song twice in the list (a single and its album version): saved once.
                Some(&first) if same_song(&items[first], &it) => out.duplicates.push(i),
                // Two different songs matched the same upload: one of them is wrong, so the
                // second isn't hidden as a duplicate.
                Some(_) => out.unmatched.push(Missed {
                    reason: format!("Only found “{}” by {}, already matched to another song in the list", t.title, t.artist),
                    index: i,
                    item: it,
                    failed: false,
                }),
            },
            Some(Looked::Missed(reason)) => out.unmatched.push(Missed { index: i, item: it, reason, failed: false }),
            Some(Looked::Failed { error, .. }) => {
                out.errors += 1;
                *counts.entry(error.clone()).or_default() += 1;
                out.unmatched.push(Missed { index: i, item: it, reason: error, failed: true });
            }
            None => out.unmatched.push(Missed { index: i, item: it, reason: "Not searched (the import stopped)".into(), failed: false }),
        }
    }
    out.common_error = counts.into_iter().max_by_key(|(_, n)| *n).map(|(e, _)| e).unwrap_or_default();
    Ok(out)
}

/// Are these the same song (title and lead artist), so one import of it is enough?
fn same_song(a: &Item, b: &Item) -> bool {
    matcher::normalize(&a.title) == matcher::normalize(&b.title) && matcher::lead_artist_key(&a.artist) == matcher::lead_artist_key(&b.artist)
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
    for m in &out.unmatched {
        eprintln!("[imports] not imported #{}: {} - {} ({}s): {}", m.index, m.item.artist, m.item.title, m.item.duration, m.reason);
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
        // Every song that isn't in the playlist, by index, with the reason; and every match,
        // so the result alone settles each row (progress events can be dropped).
        "unmatched": out.unmatched,
        "found": out.found,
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

    fn track(id: &str, title: &str, artist: &str) -> Track {
        serde_json::from_value(json!({ "id": id, "title": title, "artist": artist, "duration": 200, "artwork": "", "url": "" })).unwrap()
    }

    #[test]
    fn every_platform_and_a_relaxed_query_are_tried() {
        let it = Item::new("Get Lucky (feat. Pharrell Williams) - Radio Edit", "Daft Punk, Pharrell Williams", 248);
        let q = queries("soundcloud", &it);
        let plats: Vec<Plat> = q.iter().map(|(p, _)| *p).collect();
        // YouTube is a fallback too now, not only SoundCloud and YouTube Music.
        assert!(plats.contains(&Plat::Sc) && plats.contains(&Plat::Yt(Src::Music)) && plats.contains(&Plat::Yt(Src::Youtube)));
        assert_eq!(q[0], (Plat::Sc, "Daft Punk, Pharrell Williams Get Lucky (feat. Pharrell Williams) - Radio Edit".to_string()));
        assert!(q.iter().any(|(_, s)| s == "Daft Punk Get Lucky"), "{q:?}");
        assert!(q.iter().any(|(_, s)| s == "Get Lucky"));
        assert!(queries("alt", &it).iter().all(|(p, _)| *p != Plat::Sc));
    }

    #[tokio::test]
    async fn failed_searches_are_retried_and_every_miss_has_a_reason() {
        let calls = Mutex::new(HashMap::<String, usize>::new());
        let items = vec![
            Item::new("One", "A", 200),
            Item::new("Flaky", "B", 200),
            Item::new("Nowhere", "C", 200),
            Item::new("Down", "D", 200),
            Item::new("One", "A", 201),
            Item::new("Other Song", "E", 200),
        ];
        let look = |it: Item| {
            let n = {
                let mut c = calls.lock().unwrap();
                let n = c.entry(it.title.clone()).or_default();
                *n += 1;
                *n
            };
            async move {
                match it.title.as_str() {
                    "One" => Looked::Found(track("t1", "One", "A")),
                    // Rate limited the first time only.
                    "Flaky" if n == 1 => Looked::Failed { error: "Search failed: HTTP 429".into(), all: true },
                    "Flaky" => Looked::Found(track("t2", "Flaky", "B")),
                    "Nowhere" => Looked::Missed("Closest was “Nowhere” by C, 40 s longer (another version?)".into()),
                    // Matched the same upload as "One": a wrong match, not a duplicate.
                    "Other Song" => Looked::Found(track("t1", "One", "A")),
                    _ => Looked::Failed { error: "Search failed: timeout".into(), all: false },
                }
            }
        };
        let steps = Mutex::new(Vec::new());
        let none = AtomicBool::new(false);
        let out = match_all_with(&look, items, &none, &|s: Step<'_>| steps.lock().unwrap().push((s.index, s.result.is_ok())), &[Duration::ZERO, Duration::ZERO])
            .await
            .expect("match");
        assert_eq!(out.tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t1", "t2"]);
        assert_eq!(out.found.iter().map(|h| h.index).collect::<Vec<_>>(), [0, 1]);
        assert_eq!(out.duplicates, [4], "the same song twice is saved once");
        let missed: Vec<(usize, bool)> = out.unmatched.iter().map(|m| (m.index, m.failed)).collect();
        assert_eq!(missed, [(2, false), (3, true), (5, false)]);
        assert!(out.unmatched.iter().all(|m| !m.reason.is_empty()));
        assert!(out.unmatched[2].reason.contains("already matched"));
        assert_eq!(out.errors, 1);
        // "Down" was tried three times (first pass + two retries), "Flaky" twice.
        let c = calls.lock().unwrap();
        assert_eq!((c["Down"], c["Flaky"], c["Nowhere"]), (3, 2, 1));
        // The retry's success was reported for its row.
        assert!(steps.lock().unwrap().iter().any(|&(i, ok)| i == 1 && ok));
    }

    #[tokio::test]
    async fn one_platform_down_does_not_abort_the_import() {
        let items: Vec<Item> = (0..12).map(|i| Item::new(format!("S{i}"), "A", 200)).collect();
        let look = |_: Item| async { Looked::Failed { error: "Search failed: YouTube Music down".into(), all: false } };
        let none = AtomicBool::new(false);
        let out = match_all_with(&look, items.clone(), &none, &|_: Step<'_>| {}, &[]).await.expect("not aborted");
        assert_eq!((out.unmatched.len(), out.errors), (12, 12));
        // Every search failing on every platform still stops it with a clear error.
        let look = |_: Item| async { Looked::Failed { error: "offline".into(), all: true } };
        assert!(match_all_with(&look, items, &none, &|_: Step<'_>| {}, &[]).await.is_err());
    }
}
