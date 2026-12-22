//! Discover: artist pages, SoundCloud "For you" mixes, My Wave and song radio.
//!
//! Commands (JS: `riff.call('discover.<cmd>', args)`):
//! - `artist {id?, url?, trackId?, name?, refresh?}` → profile, popular tracks, latest uploads, albums, playlists
//!   (+ `banners`, `plays {trackId: count}`, `tracksNext`, `related` artists, `following` true/false/null)
//! - `artist_tracks {id, next?}` → one page of an artist's uploads `{tracks, plays, next}` (hydrated)
//! - `follow_state {id}` → `{loggedIn, following: bool|null}` for the signed-in account
//! - `follow {id, on}` → follows / unfollows an artist (needs login) → `{following}`
//! - `set {id}` → one album / playlist with hydrated tracks (order kept)
//! - `for_you {refresh?}` → SoundCloud system playlists (needs login)
//! - `system_playlist {urn}` → tracks of one system playlist (hydrated, order kept)
//! - `radio {seed, avoid?, limit?}` → songs like `seed` on its platform, in its genre and to the listener's taste
//! - `my_wave {sources?, avoid?, limit?, refresh?}` → `{tracks, basis}`: new songs from every interest of the listener
//! - `wave {seeds: [{id, weight}], heard?, avoid?, limit?, refresh?}` → related tracks of given seeds (for mixes)
//! - `sift {tracks}` → the ones worth offering as new, in order: not blocked, liked, saved or skipped, no
//!   edits, type beats or hour-long sets, two per artist
//! - `search_extras {q, artists?, albums?}` → artists and albums matching a search (riff's search rows)
//! - `style {text}` → genre families found in a piece of text (debug / selftest)
//!
//! Network results are cached in memory (artists / sets / mixes / related lists
//! for 10 min, radio style profiles for 6 h) so revisiting a page is instant.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::future::join_all;
use regex::Regex;
use serde_json::{json, Value};
use crate::AppHandle;

use super::mixes::taste::{self, Candidate, Rerank, Why};
use super::youtube::Yt;
use crate::soundcloud::{artwork, collection, id_of, listable, map_track, playable, str_of, unwrap_item, SoundCloud, Track};

const PAGE_TTL: Duration = Duration::from_secs(10 * 60);
const PROFILE_TTL: Duration = Duration::from_secs(6 * 60 * 60);
const WAVE_TTL: Duration = Duration::from_secs(10 * 60);


pub async fn handle(app: &AppHandle, cmd: &str, args: Value) -> super::Out {
    let sc: Arc<SoundCloud> = app.st().sc.clone();
    match cmd {
        "artist" => artist(&sc, &args).await,
        "artist_tracks" => artist_tracks(&sc, &args).await,
        "follow_state" => follow_state(&sc, &arg_str(&args, "id")).await,
        "follow" => follow(&sc, &arg_str(&args, "id"), args["on"].as_bool().unwrap_or(true)).await,
        "set" => set_tracks(&sc, &arg_str(&args, "id")).await,
        "for_you" => for_you(&sc, args["refresh"].as_bool().unwrap_or(false)).await,
        "system_playlist" => system_playlist(&sc, &arg_str(&args, "urn")).await,
        "radio" => radio(app, &sc, &args).await,
        "my_wave" => my_wave(app, &sc, &args).await,
        "wave" => wave(&sc, &args).await,
        "sift" => sift(app, &args).await,
        "search_extras" => search_extras(&sc, &args).await,
        "trending_for" => trending_for(&sc, &args).await,
        "style" => {
            let text = arg_str(&args, "text");
            Ok(json!({ "families": detect_families(&text), "edit": is_edit(&text), "notASong": is_not_a_song(&text) }))
        }
        _ => Err(format!("discover: unknown command {cmd}")),
    }
}

// ------------------------------------------------------------------
// trending in the user's own genres
// ------------------------------------------------------------------

static TREND_CACHE: LazyLock<Mutex<HashMap<String, (Instant, Vec<Track>)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const TREND_TTL: Duration = Duration::from_secs(60 * 60);

/// `trending_for {genres: ["hardtekk", "frenchcore", …], limit?}` → `[{genre, tracks}]`.
/// SoundCloud's global chart is mostly mainstream, so for each genre this searches tracks
/// uploaded in the last month and ranks them by plays (ties: likes). Cached for an hour.
async fn trending_for(sc: &SoundCloud, args: &Value) -> super::Out {
    let limit = args["limit"].as_u64().unwrap_or(24).clamp(5, 50) as usize;
    let genres: Vec<String> = args["genres"]
        .as_array()
        .map(|a| a.iter().filter_map(|g| g.as_str()).map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).take(4).collect())
        .unwrap_or_default();
    let rows = join_all(genres.iter().map(|g| async move {
        let key = g.to_lowercase();
        if let Some((at, list)) = TREND_CACHE.lock().unwrap().get(&key) {
            if at.elapsed() < TREND_TTL {
                return json!({ "genre": g, "tracks": list });
            }
        }
        let params = [
            ("q", g.clone()),
            ("filter.created_at", "last_month".to_string()),
            ("limit", "100".to_string()),
        ];
        let mut raw: Vec<Value> = match sc.api("/search/tracks", &params).await {
            Ok(v) => collection(&v).iter().map(|i| unwrap_item(i, "track").clone()).filter(|t| playable(t)).collect(),
            Err(_) => Vec::new(),
        };
        let score = |t: &Value| (t["playback_count"].as_u64().unwrap_or(0), t["likes_count"].as_u64().unwrap_or(0));
        raw.sort_by(|a, b| score(b).cmp(&score(a)));
        let mut seen = HashSet::new();
        let list: Vec<Track> = raw
            .iter()
            .map(map_track)
            .filter(|t| t.duration >= 60 && seen.insert(format!("{}|{}", t.artist.to_lowercase(), t.title.to_lowercase())))
            .take(limit)
            .collect();
        if !list.is_empty() {
            TREND_CACHE.lock().unwrap().insert(key, (Instant::now(), list.clone()));
        }
        json!({ "genre": g, "tracks": list })
    }))
    .await;
    Ok(Value::Array(rows))
}

// ------------------------------------------------------------------
// small helpers
// ------------------------------------------------------------------

fn arg_str(args: &Value, key: &str) -> String {
    match &args[key] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn is_num_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Ids from `["1", 2, {id}]`.
fn ids_of(v: &Value) -> HashSet<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => id_of(x),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn e(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// Small xorshift so ranking gets a bit of variety without a `rand` dependency.
fn random() -> f64 {
    static SEED: LazyLock<Mutex<u64>> = LazyLock::new(|| {
        let n = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x9e37_79b9_7f4a_7c15);
        Mutex::new(n | 1)
    });
    let mut s = SEED.lock().unwrap();
    let mut x = *s;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *s = x;
    (x >> 11) as f64 / (1u64 << 53) as f64
}

/// A small cache with one TTL; its lock is never held across an `.await`.
struct Ttl<V> {
    map: HashMap<String, (Instant, V)>,
    ttl: Duration,
    cap: usize,
}

impl<V: Clone> Ttl<V> {
    fn new(ttl: Duration, cap: usize) -> Self {
        Self { map: HashMap::new(), ttl, cap }
    }
    fn get(&self, key: &str) -> Option<V> {
        self.map.get(key).filter(|(at, _)| at.elapsed() < self.ttl).map(|(_, v)| v.clone())
    }
    fn put(&mut self, key: String, v: V) {
        if self.map.len() >= self.cap && !self.map.contains_key(&key) {
            let ttl = self.ttl;
            self.map.retain(|_, (at, _)| at.elapsed() < ttl);
            if self.map.len() >= self.cap {
                if let Some(oldest) = self.map.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone()) {
                    self.map.remove(&oldest);
                }
            }
        }
        self.map.insert(key, (Instant::now(), v));
    }
}

static PAGES: LazyLock<Mutex<Ttl<Value>>> = LazyLock::new(|| Mutex::new(Ttl::new(PAGE_TTL, 200)));

fn cached(key: &str) -> Option<Value> {
    PAGES.lock().unwrap().get(key)
}
fn remember(key: &str, v: &Value) {
    PAGES.lock().unwrap().put(key.to_string(), v.clone());
}

// Same matching key riff uses to spot one song uploaded twice.
static KEY_OFFICIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*\([^)]*official[^)]*\)").unwrap());
static KEY_BRACKET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\[[^\]]*\]").unwrap());
static KEY_MEDIA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*\([^)]*(video|audio|remaster(ed)?|lyrics?|visualizer)[^)]*\)").unwrap());
static KEY_FEAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*\b(feat\.?|ft\.?)\s+[^(\[-]+").unwrap());
static KEY_FEAT_PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*\((feat\.?|ft\.?)[^)]*\)").unwrap());
static KEY_FEAT_ARTIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*\b(feat\.?|ft\.?)\s+.*$").unwrap());
static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}\s]").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

fn squash(s: &str) -> String {
    SPACES.replace_all(&NON_WORD.replace_all(s, " "), " ").trim().to_string()
}

fn track_key(artist: &str, title: &str) -> String {
    let mut t = title.to_lowercase();
    for re in [&*KEY_OFFICIAL, &*KEY_BRACKET, &*KEY_MEDIA, &*KEY_FEAT_PAREN, &*KEY_FEAT] {
        t = re.replace_all(&t, "").into_owned();
    }
    let a = KEY_FEAT_ARTIST.replace_all(&artist.to_lowercase(), "").into_owned();
    format!("{}::{}", squash(&a), squash(&t))
}

static ARTIST_JUNK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(official|vevo|records|topic)\b").unwrap());
static ARTIST_SYM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w\s&-]").unwrap());

fn artist_key(name: &str) -> String {
    let s = ARTIST_JUNK.replace_all(name, "");
    SPACES.replace_all(&ARTIST_SYM.replace_all(&s, " "), " ").trim().to_lowercase()
}

// ------------------------------------------------------------------
// artist pages
// ------------------------------------------------------------------

async fn resolve_user_id(sc: &SoundCloud, args: &Value) -> Result<String, String> {
    let id = arg_str(args, "id");
    if is_num_id(&id) {
        return Ok(id);
    }
    let url = arg_str(args, "url");
    if url.starts_with("https://soundcloud.com/") || url.starts_with("http://soundcloud.com/") {
        if let Ok(v) = sc.api("/resolve", &[("url", url.clone())]).await {
            let uid = if v["kind"].as_str() == Some("user") { id_of(&v) } else { id_of(&v["user"]) };
            if let Some(uid) = uid {
                return Ok(uid);
            }
        }
    }
    let track_id = arg_str(args, "trackId");
    if is_num_id(&track_id) {
        if let Ok(v) = sc.api(&format!("/tracks/{track_id}"), &[]).await {
            if let Some(uid) = id_of(&v["user"]) {
                return Ok(uid);
            }
        }
    }
    let name = arg_str(args, "name");
    if !name.is_empty() && !name.eq_ignore_ascii_case("unknown artist") {
        let key = format!("name:{}", name.to_lowercase());
        if let Some(v) = cached(&key) {
            return v.as_str().map(String::from).ok_or_else(|| "Artist not found".to_string());
        }
        let data = sc.api("/search/users", &[("q", name.clone()), ("limit", "10".into())]).await.map_err(e)?;
        let users = collection(&data);
        let wanted = artist_key(&name);
        let best = users
            .iter()
            .find(|u| str_of(u, "username").is_some_and(|n| artist_key(&n) == wanted))
            .or_else(|| users.first());
        if let Some(uid) = best.and_then(id_of) {
            remember(&key, &json!(uid));
            return Ok(uid);
        }
    }
    Err("Artist not found".into())
}

/// Album / playlist card data.
fn release_of(pl: &Value) -> Option<Value> {
    let id = id_of(pl)?;
    let tracks = pl["tracks"].as_array();
    let art = str_of(pl, "artwork_url")
        .or_else(|| tracks.and_then(|t| t.iter().find_map(|x| str_of(x, "artwork_url"))))
        .or_else(|| str_of(&pl["user"], "avatar_url"))
        .unwrap_or_default();
    let date = str_of(pl, "release_date")
        .or_else(|| str_of(pl, "display_date"))
        .or_else(|| str_of(pl, "published_at"))
        .or_else(|| str_of(pl, "created_at"))
        .unwrap_or_default();
    let kind = str_of(pl, "set_type").unwrap_or_else(|| {
        if pl["is_album"].as_bool() == Some(true) { "album".into() } else { "playlist".into() }
    });
    let count = pl["track_count"].as_u64().unwrap_or_else(|| tracks.map(|t| t.len() as u64).unwrap_or(0));
    Some(json!({
        "id": id,
        "title": str_of(pl, "title").unwrap_or_else(|| "Untitled".into()),
        "artist": str_of(&pl["user"], "username").unwrap_or_default(),
        "artwork": artwork(&art, "t300x300"),
        "trackCount": count,
        "year": date.get(..4).unwrap_or(""),
        "kind": kind,
        "url": str_of(pl, "permalink_url").unwrap_or_default(),
        "likes": pl["likes_count"].as_u64().unwrap_or(0),
    }))
}

/// Raw track objects of a list answer, stubs hydrated, order kept, unplayable ones dropped.
async fn raw_tracks_of(sc: &SoundCloud, v: &Result<Value, String>) -> Vec<Value> {
    let Ok(data) = v else { return Vec::new() };
    let items: Vec<Value> = collection(data).iter().map(|i| unwrap_item(i, "track").clone()).collect();
    if items.is_empty() {
        return Vec::new();
    }
    sc.hydrate(&Value::Array(items)).await.into_iter().filter(listable).collect()
}

/// Play counts by track id (riff's "plays" column on Popular).
fn plays_of(raw: &[Value], into: &mut serde_json::Map<String, Value>) {
    for t in raw {
        if let (Some(id), Some(n)) = (id_of(t), t["playback_count"].as_u64()) {
            into.insert(id, json!(n));
        }
    }
}

/// Round artist card (search rows, "Fans also like").
fn artist_card(u: &Value) -> Option<Value> {
    let id = id_of(u)?;
    let avatar = artwork(&str_of(u, "avatar_url").unwrap_or_default(), "t300x300");
    Some(json!({
        "id": id,
        "name": str_of(u, "username").unwrap_or_else(|| "Artist".into()),
        "avatar": if avatar.contains("default_avatar") { String::new() } else { avatar },
        "followers": u["followers_count"].as_u64().unwrap_or(0),
        "verified": u["verified"].as_bool().unwrap_or(false) || u["badges"]["verified"].as_bool().unwrap_or(false),
        "url": str_of(u, "permalink_url").unwrap_or_default(),
    }))
}

/// Every banner image of a profile (riff's banner carousel), first one = main banner.
fn banners_of(user: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in user["visuals"]["visuals"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        if let Some(u) = str_of(v, "visual_url") {
            if !out.contains(&u) {
                out.push(u);
            }
        }
    }
    out
}

/// Artists and albums for a search query (riff's "Show artists in search" / "Albums").
async fn search_extras(sc: &SoundCloud, args: &Value) -> super::Out {
    let q = arg_str(args, "q");
    if q.trim().is_empty() || q.starts_with("http") {
        return Ok(json!({ "artists": [], "albums": [] }));
    }
    let key = format!("sx:{}", q.to_lowercase());
    if let Some(v) = cached(&key) {
        return Ok(v);
    }
    let want_artists = args["artists"].as_bool().unwrap_or(true);
    let want_albums = args["albums"].as_bool().unwrap_or(true);
    let lim = [("q", q.clone()), ("limit", "12".to_string())];
    let (users, albums) = futures::join!(
        async { if want_artists { sc.api("/search/users", &lim).await.map_err(e) } else { Ok(json!({})) } },
        async { if want_albums { sc.api("/search/albums", &lim).await.map_err(e) } else { Ok(json!({})) } },
    );
    let artists: Vec<Value> = users
        .as_ref()
        .map(|d| {
            collection(d)
                .iter()
                .filter_map(|u| {
                    let id = id_of(u)?;
                    let avatar = artwork(&str_of(u, "avatar_url").unwrap_or_default(), "t300x300");
                    Some(json!({
                        "id": id,
                        "name": str_of(u, "username").unwrap_or_else(|| "Artist".into()),
                        "avatar": if avatar.contains("default_avatar") { String::new() } else { avatar },
                        "followers": u["followers_count"].as_u64().unwrap_or(0),
                        "url": str_of(u, "permalink_url").unwrap_or_default(),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let albums: Vec<Value> = albums.as_ref().map(|d| collection(d).iter().filter_map(release_of).collect()).unwrap_or_default();
    let out = json!({ "artists": artists, "albums": albums });
    remember(&key, &out);
    Ok(out)
}

/// The artist page plus `following` (true / false for the signed-in account,
/// null when logged out or unknown). The page is cached; the flag has its own
/// short cache that `follow` updates.
async fn artist(sc: &SoundCloud, args: &Value) -> super::Out {
    let mut out = artist_page(sc, args).await?;
    let uid = out["id"].as_str().unwrap_or_default().to_string();
    let following = if sc.token().is_some() && is_num_id(&uid) {
        follow_state(sc, &uid).await.map(|s| s["following"].clone()).unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    out["following"] = following;
    Ok(out)
}

async fn artist_page(sc: &SoundCloud, args: &Value) -> super::Out {
    let uid = resolve_user_id(sc, args).await?;
    let key = format!("artist:{uid}");
    if !args["refresh"].as_bool().unwrap_or(false) {
        if let Some(v) = cached(&key) {
            return Ok(v);
        }
    }
    let (p_user, p_top, p_tracks, p_albums, p_lists) = (
        format!("/users/{uid}"),
        format!("/users/{uid}/toptracks"),
        format!("/users/{uid}/tracks"),
        format!("/users/{uid}/albums"),
        format!("/users/{uid}/playlists_without_albums"),
    );
    let p_related = format!("/users/{uid}/relatedartists");
    let q10 = [("limit", "10".to_string())];
    let q50 = [("limit", "50".to_string()), ("linked_partitioning", "1".to_string())];
    let q30 = [("limit", "30".to_string())];
    let q_rel = [("limit", "12".to_string()), ("page_items", "12".to_string()), ("creators_only", "false".to_string())];
    let (user, top, latest, albums, playlists, related) = futures::join!(
        sc.api(&p_user, &[]),
        sc.api(&p_top, &q10),
        sc.api(&p_tracks, &q50),
        sc.api(&p_albums, &q30),
        sc.api(&p_lists, &q30),
        sc.api(&p_related, &q_rel),
    );
    let user = user.map_err(|err| format!("Couldn't load this artist ({err})"))?;
    let (top, latest, albums, playlists) = (top.map_err(e), latest.map_err(e), albums.map_err(e), playlists.map_err(e));

    let (raw_latest, mut raw_top) = futures::join!(raw_tracks_of(sc, &latest), raw_tracks_of(sc, &top));
    if raw_top.is_empty() {
        // No "top tracks" for small artists: rank their uploads by plays instead.
        raw_top = raw_latest.clone();
        raw_top.sort_by_key(|t| std::cmp::Reverse(t["playback_count"].as_u64().unwrap_or(0)));
        raw_top.truncate(10);
    }
    let mut plays = serde_json::Map::new();
    plays_of(&raw_latest, &mut plays);
    plays_of(&raw_top, &mut plays);
    let latest_tracks: Vec<Track> = raw_latest.iter().map(map_track).collect();
    let top_tracks: Vec<Track> = raw_top.iter().map(map_track).collect();
    let tracks_next = latest.as_ref().ok().and_then(|d| str_of(d, "next_href")).unwrap_or_default();
    let related: Vec<Value> = related
        .as_ref()
        .map(|d| collection(d).iter().map(|i| unwrap_item(i, "user")).filter(|u| id_of(u).as_deref() != Some(uid.as_str())).filter_map(artist_card).collect())
        .unwrap_or_default();
    let releases =
        |r: &Result<Value, String>| -> Vec<Value> { r.as_ref().map(|d| collection(d).iter().filter_map(release_of).collect()).unwrap_or_default() };
    let banners = banners_of(&user);
    let banner = banners.first().cloned().unwrap_or_default();
    let avatar = artwork(&str_of(&user, "avatar_url").unwrap_or_default(), "t500x500");
    let out = json!({
        "id": uid,
        "name": str_of(&user, "username").unwrap_or_else(|| "Artist".into()),
        "fullName": str_of(&user, "full_name").unwrap_or_default(),
        "avatar": if avatar.contains("default_avatar") { String::new() } else { avatar },
        "banner": banner,
        "followers": user["followers_count"].as_u64().unwrap_or(0),
        "trackCount": user["track_count"].as_u64().unwrap_or(0),
        "description": str_of(&user, "description").unwrap_or_default(),
        "city": str_of(&user, "city").unwrap_or_default(),
        "country": str_of(&user, "country_code").unwrap_or_default(),
        "verified": user["verified"].as_bool().unwrap_or(false) || user["badges"]["verified"].as_bool().unwrap_or(false),
        "url": str_of(&user, "permalink_url").unwrap_or_default(),
        "top": top_tracks,
        "tracks": latest_tracks,
        "albums": releases(&albums),
        "playlists": releases(&playlists),
        "banners": banners,
        "plays": plays,
        "tracksNext": tracks_next,
        "related": related,
        "likes": user["likes_count"].as_u64().unwrap_or(0),
        "followings": user["followings_count"].as_u64().unwrap_or(0),
    });
    remember(&key, &out);
    Ok(out)
}

/// One page of an artist's uploads (the "All tracks" category). `next` is the
/// cursor from the previous page (`tracksNext` / `next`); it must point at this user's tracks.
async fn artist_tracks(sc: &SoundCloud, args: &Value) -> super::Out {
    let uid = arg_str(args, "id");
    if !is_num_id(&uid) {
        return Err("Not a SoundCloud artist id".into());
    }
    let next = arg_str(args, "next");
    let own = format!("api-v2.soundcloud.com/users/{uid}/tracks");
    let endpoint = if !next.is_empty() && next.contains(&own) { next } else { format!("/users/{uid}/tracks") };
    let key = format!("atracks:{endpoint}");
    if let Some(v) = cached(&key) {
        return Ok(v);
    }
    let page: Result<Value, String> =
        Ok(sc.api(&endpoint, &[("limit", "50".to_string()), ("linked_partitioning", "1".to_string())]).await.map_err(e)?);
    let raw = raw_tracks_of(sc, &page).await;
    let mut plays = serde_json::Map::new();
    plays_of(&raw, &mut plays);
    let tracks: Vec<Track> = raw.iter().map(map_track).collect();
    let next = page.as_ref().ok().and_then(|d| str_of(d, "next_href")).unwrap_or_default();
    let out = json!({ "tracks": tracks, "plays": plays, "next": next });
    remember(&key, &out);
    Ok(out)
}

// ---------------- follow / unfollow ----------------
//
// Own requests (not `sc.api`): a 401 here can mean "this token may not do
// that", which must not mark the whole session expired.

const API_V2: &str = "https://api-v2.soundcloud.com";

async fn me_request(sc: &SoundCloud, method: reqwest::Method, endpoint: &str) -> Result<(u16, Value), String> {
    let token = sc.token().ok_or("Connect SoundCloud first.")?;
    let client_id = sc.client_id(false).await.map_err(e)?;
    let sep = if endpoint.contains('?') { '&' } else { '?' };
    let url = format!("{API_V2}{endpoint}{sep}client_id={client_id}");
    let res = sc
        .http
        .request(method, url)
        .header(reqwest::header::ACCEPT, "application/json")
        .header(reqwest::header::AUTHORIZATION, format!("OAuth {token}"))
        .header(reqwest::header::ORIGIN, "https://soundcloud.com")
        .header(reqwest::header::REFERER, "https://soundcloud.com/")
        .send()
        .await
        .map_err(|err| format!("SoundCloud request failed: {err}"))?;
    let status = res.status().as_u16();
    let body = res.json::<Value>().await.unwrap_or(Value::Null);
    Ok((status, body))
}

fn follow_key(uid: &str) -> String {
    format!("follow:{uid}")
}

/// Whether the signed-in account follows `uid`. `following` is null when it can't tell.
async fn follow_state(sc: &SoundCloud, uid: &str) -> super::Out {
    if !is_num_id(uid) {
        return Err("Not a SoundCloud artist id".into());
    }
    let (Some(_), Ok(me)) = (sc.token(), sc.user_id()) else {
        return Ok(json!({ "loggedIn": false, "following": null }));
    };
    if me == uid {
        return Ok(json!({ "loggedIn": true, "following": null, "self": true }));
    }
    if let Some(v) = cached(&follow_key(uid)) {
        return Ok(v);
    }
    // Direct check first: 200 = following, 404 = not.
    let mut following: Option<bool> = None;
    let mut via = "me/followings";
    if let Ok((status, _)) = me_request(sc, reqwest::Method::GET, &format!("/me/followings/{uid}")).await {
        if (200..300).contains(&status) {
            following = Some(true);
        } else if status == 404 {
            following = Some(false);
        }
    }
    if following.is_none() {
        // Fall back to the id list of everyone the account follows.
        via = "followings/ids";
        if let Ok((200, body)) = me_request(sc, reqwest::Method::GET, &format!("/users/{me}/followings/ids?limit=5000")).await {
            following = Some(ids_of(&body["collection"]).contains(uid));
        }
    }
    let out = json!({ "loggedIn": true, "following": following, "via": via });
    if following.is_some() {
        remember(&follow_key(uid), &out);
    }
    Ok(out)
}

async fn follow(sc: &SoundCloud, uid: &str, on: bool) -> super::Out {
    if !is_num_id(uid) {
        return Err("Not a SoundCloud artist id".into());
    }
    if sc.token().is_none() {
        return Err("Connect SoundCloud to follow artists.".into());
    }
    let path = format!("/me/followings/{uid}");
    let mut status = 0u16;
    // PUT / DELETE /me/followings/{uid}; POST is the web player's older verb, tried if PUT isn't accepted.
    let methods: &[reqwest::Method] =
        if on { &[reqwest::Method::PUT, reqwest::Method::POST] } else { &[reqwest::Method::DELETE] };
    for m in methods {
        status = me_request(sc, m.clone(), &path).await?.0;
        if (200..300).contains(&status) || (!on && status == 404) || !(status == 404 || status == 405) {
            break;
        }
    }
    if (200..300).contains(&status) || (!on && status == 404) {
        let out = json!({ "loggedIn": true, "following": on, "via": "set" });
        remember(&follow_key(uid), &out);
        return Ok(json!({ "following": on }));
    }
    Err(match status {
        401 | 403 => "SoundCloud didn't allow that. Reconnect your account and try again.".to_string(),
        429 => "SoundCloud is rate limiting. Try again in a minute.".to_string(),
        s => format!("SoundCloud answered {s}"),
    })
}

async fn set_tracks(sc: &SoundCloud, id: &str) -> super::Out {
    if !is_num_id(id) {
        return Err("Not a SoundCloud playlist id".into());
    }
    let key = format!("set:{id}");
    if let Some(v) = cached(&key) {
        return Ok(v);
    }
    let data = sc.api(&format!("/playlists/{id}"), &[]).await.map_err(e)?;
    let tracks: Vec<Track> = sc.hydrate(&data["tracks"]).await.iter().filter(|t| listable(t)).map(map_track).collect();
    let mut out = release_of(&data).unwrap_or_else(|| json!({ "id": id }));
    out["tracks"] = json!(tracks);
    out["description"] = json!(str_of(&data, "description").unwrap_or_default());
    out["artistId"] = json!(id_of(&data["user"]).unwrap_or_default());
    remember(&key, &out);
    Ok(out)
}

// ------------------------------------------------------------------
// For you (system playlists)
// ------------------------------------------------------------------

/// Made for you (Daily Drops, Weekly Wave, mixes), Your moods and artist
/// Stations. Only listed here; tracks are fetched on demand.
const FOR_YOU_SELECTIONS: [&str; 3] = ["made-for-you", "your-moods", "artist-stations"];

fn parse_for_you(data: &Value) -> Vec<Value> {
    let mut out: Vec<(u8, Value)> = Vec::new();
    for sel in collection(data) {
        let urn = sel["urn"].as_str().unwrap_or("");
        let Some(group) = FOR_YOU_SELECTIONS.iter().find(|g| urn.contains(&format!("selections:{g}"))) else { continue };
        let group = if *group == "artist-stations" { "station" } else { "mix" };
        for item in collection(&sel["items"]) {
            if item["kind"].as_str() != Some("system-playlist") {
                continue;
            }
            let Some(item_urn) = str_of(item, "urn") else { continue };
            let art = str_of(item, "calculated_artwork_url").or_else(|| str_of(item, "artwork_url")).unwrap_or_default();
            let count = item["tracks"].as_array().map(|t| t.len() as u64).or_else(|| item["track_count"].as_u64()).unwrap_or(0);
            // Daily Drops and Weekly Wave first, then mixes, then stations.
            let rank = if item_urn.contains("new-for-you") {
                0
            } else if item_urn.contains(":weekly:") {
                1
            } else if group == "mix" {
                2
            } else {
                3
            };
            out.push((
                rank,
                json!({
                    "urn": item_urn,
                    "group": group,
                    "featured": rank < 2,
                    "title": str_of(item, "title").or_else(|| str_of(item, "short_title")).unwrap_or_else(|| "SoundCloud mix".into()),
                    "description": str_of(item, "short_description").unwrap_or_default(),
                    "trackCount": count,
                    "artwork": artwork(&art, "t300x300"),
                }),
            ));
        }
    }
    out.sort_by_key(|(r, _)| *r);
    out.into_iter().map(|(_, v)| v).collect()
}

async fn for_you(sc: &SoundCloud, refresh: bool) -> super::Out {
    if sc.token().is_none() {
        return Err("Connect SoundCloud to see mixes made for you.".into());
    }
    if !refresh {
        if let Some(v) = cached("for_you") {
            return Ok(v);
        }
    }
    let data = sc.api("/mixed-selections", &[("limit", "20".into())]).await.map_err(e)?;
    let out = Value::Array(parse_for_you(&data));
    remember("for_you", &out);
    Ok(out)
}

static URN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^soundcloud:system-playlists:[\w:-]+$").unwrap());

async fn system_playlist(sc: &SoundCloud, urn: &str) -> super::Out {
    if sc.token().is_none() {
        return Err("Connect SoundCloud to play this mix.".into());
    }
    if !URN_RE.is_match(urn) {
        return Err("Not a SoundCloud system playlist".into());
    }
    let key = format!("sys:{urn}");
    if let Some(v) = cached(&key) {
        return Ok(v);
    }
    let data = sc.api(&format!("/system-playlists/{}", urn.replace(':', "%3A")), &[]).await.map_err(e)?;
    // The playlist only carries track ids: hydrate them, keeping order.
    let tracks: Vec<Track> = sc.hydrate(&data["tracks"]).await.iter().filter(|t| playable(t)).map(map_track).collect();
    let art = str_of(&data, "calculated_artwork_url").or_else(|| str_of(&data, "artwork_url")).unwrap_or_default();
    let out = json!({
        "urn": urn,
        "title": str_of(&data, "title").unwrap_or_else(|| "SoundCloud mix".into()),
        "description": str_of(&data, "short_description").or_else(|| str_of(&data, "description")).unwrap_or_default(),
        "artwork": artwork(&art, "t300x300"),
        "tracks": tracks,
    });
    remember(&key, &out);
    Ok(out)
}

// ------------------------------------------------------------------
// genre families (port of riff's radio-style.js)
// ------------------------------------------------------------------

const FAMILIES: &[(&str, &[&str])] = &[
    ("harddance", &["tekk", "tekno", "hardstyle", "jumpstyle", "rawstyle", "schranz", "gabber", "hardcore", "frenchcore", "uptempo", "speedcore", "hard dance", "harddance", "hardbass", "hard techno", "hardtechno", "mylancore", "rave", "hardcore techno", "happy hardcore", "terrorcore", "hardtek", "gabba"]),
    ("techno", &["techno", "minimal", "acid", "industrial", "ebm"]),
    ("house", &["house", "deep house", "tech house", "garage", "ukg", "disco", "baile", "jersey club", "jersey", "club", "amapiano", "gqom", "eurodance"]),
    ("trance", &["trance", "psytrance", "psy", "goa"]),
    ("dnb", &["drum and bass", "drum & bass", "drum n bass", "dnb", "jungle", "breakcore", "breakbeat", "breaks", "liquid", "neurofunk", "jump up"]),
    ("bass", &["dubstep", "riddim", "bass music", "brostep", "trap edm", "future bass", "wave", "drift"]),
    ("phonk", &["phonk", "drift phonk", "cowbell", "montagem", "funk", "brazilian funk", "baile funk"]),
    ("rap", &["hip hop", "hip-hop", "hiphop", "rap", "trap", "drill", "grime", "plugg", "pluggnb", "rage", "opium", "opiumcore", "jerk", "hoodtrap", "boom bap", "cloud rap"]),
    ("hyperpop", &["hyperpop", "digicore", "glitchcore", "nightcore", "pc music"]),
    ("pop", &["pop", "dance pop", "k-pop", "kpop", "j-pop", "synthpop", "electropop"]),
    ("rnb", &["r&b", "rnb", "soul", "neo soul"]),
    ("rock", &["rock", "punk", "emo", "grunge", "shoegaze", "post-punk", "indie rock", "alternative", "indie", "post-hardcore", "post hardcore", "hardcore punk", "melodic hardcore", "screamo"]),
    ("metal", &["metal", "metalcore", "deathcore", "djent", "nu metal", "black metal", "doom"]),
    ("ambient", &["ambient", "lofi", "lo-fi", "chill", "downtempo", "drone", "piano", "classical", "soundtrack", "cinematic", "psybient", "psychill", "psydub", "chillout", "trip hop", "trip-hop", "new age"]),
    ("latin", &["reggaeton", "latin", "cumbia", "bachata", "salsa", "dembow", "corrido"]),
    ("jazz", &["jazz", "swing", "blues", "bossa"]),
    ("folk", &["folk", "country", "acoustic", "singer-songwriter", "bluegrass"]),
    ("reggae", &["reggae", "dub", "dancehall", "ska", "ragga"]),
    ("synthwave", &["synthwave", "retrowave", "darksynth", "vaporwave", "darkwave", "coldwave", "chillwave"]),
    ("afro", &["afrobeat", "afropop"]),
];

/// Stems artists glue into names and titles ("tekk" in "HUMPSTEKK"): matched anywhere.
const INSIDE_WORD: &[&str] = &[
    "tekk", "tekno", "hardstyle", "jumpstyle", "rawstyle", "schranz", "gabber", "frenchcore", "speedcore", "mylancore", "hardbass", "phonk", "dubstep",
    "breakcore", "techno", "trance", "psytrance", "hyperpop", "digicore", "glitchcore", "reggaeton", "metalcore", "deathcore", "opiumcore", "hoodtrap",
];

/// Families close enough that a radio may move between them.
const NEIGHBOURS: &[(&str, &[&str])] = &[
    ("harddance", &["techno"]),
    ("techno", &["harddance", "house", "trance"]),
    ("house", &["techno"]),
    ("trance", &["techno"]),
    ("dnb", &["bass"]),
    ("bass", &["dnb"]),
    ("phonk", &["rap"]),
    ("rap", &["phonk", "rnb"]),
    ("rnb", &["rap", "pop"]),
    ("pop", &["rnb", "hyperpop"]),
    ("hyperpop", &["pop"]),
    ("rock", &["metal"]),
    ("metal", &["rock"]),
];

enum Stem {
    Inside(&'static str),
    Word(&'static str),
}

/// `stem` as a whole word in `t`, allowing a plural "s". Letters / digits on either side don't
/// count (the old per-stem Unicode regexes did the same, but 105 of them held ~70 MB).
pub(crate) fn has_word(t: &str, stem: &str) -> bool {
    let alnum = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    t.match_indices(stem).any(|(i, m)| {
        if alnum(t[..i].chars().next_back()) {
            return false;
        }
        let mut rest = t[i + m.len()..].chars();
        let mut next = rest.next();
        if next == Some('s') && !alnum(rest.clone().next()) {
            next = rest.next();
        }
        !alnum(next)
    })
}

static STEMS: LazyLock<Vec<(&'static str, Vec<Stem>)>> = LazyLock::new(|| {
    FAMILIES
        .iter()
        .map(|(family, stems)| {
            let list = stems
                .iter()
                .map(|stem| {
                    if INSIDE_WORD.contains(stem) {
                        Stem::Inside(stem)
                    } else {
                        Stem::Word(stem) // whole word, allowing a plural "s"
                    }
                })
                .collect();
            (*family, list)
        })
        .collect()
});

static SEPARATORS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[_/|•·]+").unwrap());
/// Re-uploaded edits ("slowed + reverb", "sped up"…) form their own crowd on SoundCloud.
static EDIT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(slowed|sped[\s._-]*up|speed[\s._-]*up|bass[\s._-]*boost(ed)?|reverb|nightcore|8d[\s._-]*audio|daycore|tiktok[\s._-]*(ver(sion)?|edit)?)\b").unwrap()
});
/// Uploads that are not songs: sample packs, preset demos, tutorials.
static NOT_A_SONG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(sample\s*pack|soundbank|sound\s*bank|presets?|sylenth1?|serum\s*presets?|drum\s*kit|loop\s*kit|construction\s*kit|tutorial|stems?\s*pack)\b").unwrap()
});

type Profile = HashMap<String, f64>;

pub(crate) fn detect_families(text: &str) -> Profile {
    let t = format!(" {} ", SEPARATORS.replace_all(&text.to_lowercase(), " "));
    let mut found = Profile::new();
    for (family, stems) in STEMS.iter() {
        let hit = stems.iter().any(|s| match s {
            Stem::Inside(stem) => t.contains(stem),
            Stem::Word(stem) => has_word(&t, stem),
        });
        if hit {
            found.insert((*family).to_string(), 1.0);
        }
    }
    found
}

pub(crate) fn is_edit(text: &str) -> bool {
    EDIT_RE.is_match(text)
}

pub(crate) fn is_not_a_song(text: &str) -> bool {
    NOT_A_SONG_RE.is_match(text)
}

/// Words that turn up as tags on every kind of song: alone they say next to nothing.
const WEAK: &[&str] = &[
    "rave", "club", "wave", "funk", "chill", "alternative", "minimal", "acid", "industrial", "drift", "breaks", "breakbeat", "liquid", "rage", "jerk",
    "piano", "soul", "garage", "drone", "doom", "swing", "jersey", "psy", "dub", "soundtrack", "cinematic", "opium", "cowbell", "acoustic", "indie", "pop",
    "dance pop", "disco", "bass music", "country", "trap", "latin",
];

/// Words that name a whole family, not a scene within it.
const BROAD: &[&str] = &["hard dance", "harddance", "techno", "house", "trance", "bass music", "phonk", "hip hop", "hip-hop", "hiphop", "rap", "pop", "rock", "metal", "ambient", "latin", "jazz", "folk"];

/// Scenes: words of one family that sound alike.
const SCENES: &[&[&str]] = &[
    &["frenchcore", "uptempo", "hardcore", "gabber", "gabba", "speedcore", "terrorcore", "hardcore techno", "happy hardcore"],
    &["hardstyle", "rawstyle", "jumpstyle"],
    &["tekk", "tekno", "hardtek", "mylancore"],
    &["schranz", "hard techno", "hardtechno"],
    &["plugg", "pluggnb", "rage", "opium", "opiumcore", "hoodtrap", "jerk"],
    &["drill", "grime"],
    &["drift phonk", "phonk"],
    &["montagem", "brazilian funk", "baile funk", "funk"],
    &["drum and bass", "drum & bass", "drum n bass", "dnb", "neurofunk", "liquid", "jump up"],
    &["jungle", "breakcore", "breaks", "breakbeat"],
    &["dubstep", "riddim", "brostep"],
    &["psytrance", "psy", "goa"],
    &["psybient", "psychill", "psydub"],
    &["lofi", "lo-fi", "chill"],
    &["piano", "classical", "soundtrack", "cinematic"],
];

/// Every stem, longest first, so "hardcore techno" is read as one genre and not also as techno.
static BY_LENGTH: LazyLock<Vec<(&'static str, &'static str)>> = LazyLock::new(|| {
    let mut v: Vec<(&str, &str)> = FAMILIES.iter().flat_map(|(f, l)| l.iter().map(move |s| (*f, *s))).collect();
    v.sort_by_key(|(_, s)| std::cmp::Reverse(s.len()));
    v
});
static BPM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(\d{2,3})\s*bpm\b").unwrap());

/// What a song says about its genre: its genre field first, then the title, then the tags.
#[derive(Clone, Debug, Default)]
pub(crate) struct Reading {
    /// Family -> how sure (1 = the genre field says so).
    pub fams: HashMap<&'static str, f64>,
    /// The genre words behind it, with their family.
    words: HashMap<&'static str, (&'static str, f64)>,
    /// A genre field naming a genre noxx doesn't know.
    unknown: Option<String>,
    bpm: Option<f64>,
    /// Only everyday words of the title ("House of ...") hint at a genre.
    vague: bool,
}

/// Below this only weak words speak for a family.
const SURE: f64 = 0.5;

impl Reading {
    pub fn of(t: &Track) -> Self {
        let field = t.genre.trim().to_lowercase();
        // The style text is title, genre and tags in a row.
        let style = t.style.to_lowercase();
        let title = t.title.trim().to_lowercase();
        let rest = style.trim().strip_prefix(title.as_str()).unwrap_or(style.trim()).trim();
        let tags = rest.strip_prefix(field.as_str()).unwrap_or(rest).to_string();
        let mut r = Reading { bpm: BPM_RE.captures(&format!("{title} {style}")).and_then(|c| c[1].parse().ok()).filter(|b| (50.0..=400.0).contains(b)), ..Default::default() };
        r.add(&field, 1.0, 1.0, 0.6);
        let named = !r.fams.is_empty();
        if !named && !field.is_empty() && !super::mixes::engine::is_generic(&field) {
            r.unknown = Some(field);
        }
        let less = if named { 0.5 } else { 1.0 };
        let broad_field = named && r.words.keys().all(|w| BROAD.contains(w));
        r.add(&tags, 0.6 * less, 0.6 * less, 0.15 * less);
        r.vague = r.fams.is_empty() && r.unknown.is_none();
        r.add(&title, 0.7 * less, 0.25 * less, 0.2 * less);
        r.vague &= r.top() < SURE;
        // SoundCloud's own genre list stops at "Techno": tags naming a scene next to it know better.
        if broad_field {
            let near = |f: &str| NEIGHBOURS.iter().any(|(n, l)| r.fams.get(n) == Some(&1.0) && l.contains(&f));
            let scenes: Vec<&'static str> = r.words.iter().filter(|(s, (f, _))| near(f) && !BROAD.contains(s) && !WEAK.contains(s)).map(|(_, (f, _))| *f).collect();
            for f in scenes {
                r.fams.insert(f, 1.0);
            }
        }
        r
    }

    /// The families `text` names: `strong` for a scene, `broad` for a family's own name.
    fn add(&mut self, text: &str, strong: f64, broad: f64, weak: f64) {
        let mut t = format!(" {} ", SEPARATORS.replace_all(text, " "));
        for (family, stem) in BY_LENGTH.iter() {
            let hit = if INSIDE_WORD.contains(stem) { t.contains(stem) } else { has_word(&t, stem) };
            if !hit {
                continue;
            }
            t = t.replace(stem, &" ".repeat(stem.len()));
            let w = if WEAK.contains(stem) { weak } else if BROAD.contains(stem) { broad } else { strong };
            let f = self.fams.entry(family).or_insert(0.0);
            *f = f.max(w);
            let e = self.words.entry(stem).or_insert((family, 0.0));
            e.1 = e.1.max(w);
        }
    }

    fn top(&self) -> f64 {
        self.fams.values().copied().fold(0.0, f64::max)
    }

    /// The families that count, surest first: not the ones only a stray tag names.
    pub fn families(&self) -> Vec<&'static str> {
        let top = self.top();
        let mut v: Vec<(&str, f64)> = self.fams.iter().map(|(f, w)| (*f, *w)).filter(|(_, w)| *w >= top * 0.5).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then(super::mixes::engine::family_rank(a.0).cmp(&super::mixes::engine::family_rank(b.0))));
        v.into_iter().map(|x| x.0).collect()
    }
}

/// The style of a radio: its song, and what else the uploader makes.
#[derive(Clone, Debug, Default)]
struct Style {
    fams: HashMap<&'static str, f64>,
    words: HashMap<&'static str, (&'static str, f64)>,
    unknown: Option<String>,
    bpm: Option<f64>,
}

impl Style {
    fn of(song: &Track, others: &[Track]) -> Self {
        let own = Reading::of(song);
        let mut s = Style { unknown: own.unknown.clone(), bpm: own.bpm, ..Default::default() };
        // A song that names its genre is the measure; the other uploads only fill in. Without
        // one they are all there is to go by.
        let share = if own.top() >= SURE { 0.25 } else { 1.0 };
        s.add(&own, 1.0);
        for o in others {
            s.add(&Reading::of(o), share / others.len() as f64);
        }
        s
    }

    fn add(&mut self, r: &Reading, weight: f64) {
        for (f, w) in &r.fams {
            *self.fams.entry(f).or_insert(0.0) += w * weight;
        }
        for (s, (f, w)) in &r.words {
            self.words.entry(s).or_insert((f, 0.0)).1 += w * weight;
        }
    }

    fn is_empty(&self) -> bool {
        self.fams.is_empty() && self.unknown.is_none()
    }

    /// How well a song fits: 1 = the same kind, about 0.7 = another scene of the family,
    /// 0.4 = a neighbouring family, less = hardly or not. None = nothing to compare.
    fn fit(&self, r: &Reading) -> Option<f64> {
        if self.unknown.is_some() && self.unknown == r.unknown {
            return Some(1.0);
        }
        if r.fams.is_empty() || r.vague || self.fams.is_empty() {
            return None;
        }
        let total = self.fams.values().sum::<f64>().max(1e-9);
        let top = r.top();
        let part = |f: &str| self.fams.get(f).copied().unwrap_or(0.0) / total;
        let mut best: f64 = 0.0;
        for (f, w) in &r.fams {
            let near = NEIGHBOURS.iter().find(|(n, _)| n == f).map(|(_, l)| *l).unwrap_or(&[]);
            let mut v = 0.0;
            if part(f) > 0.0 {
                // A family only a stray tag of the seed names is no real part of its style.
                v = (0.5 * (part(f) / 0.15).min(1.0) + part(f)).min(1.0) * self.scene(f, r);
            }
            // A neighbour counts only if it is a real part of the style, not a stray tag.
            if near.iter().any(|n| part(n) >= 0.25) {
                v = v.max(0.4);
            }
            best = best.max(v * w / top);
        }
        if top < SURE {
            best *= 0.3;
        }
        if let (Some(a), Some(b)) = (self.bpm, r.bpm) {
            // Half and double time are the same beat.
            let d = [0.5, 1.0, 2.0].iter().map(|m| (a / b * m).ln().abs()).fold(f64::MAX, f64::min);
            if d > 0.18 {
                best *= 0.9;
            }
        }
        Some(best)
    }

    /// Within one family: the same scene first.
    fn scene(&self, family: &str, r: &Reading) -> f64 {
        let max = self.words.values().filter(|(f, _)| *f == family).map(|x| x.1).fold(0.0, f64::max);
        let mine: Vec<&str> = self.words.iter().filter(|(s, (f, w))| *f == family && *w >= max * 0.3 && !BROAD.contains(s)).map(|x| *x.0).collect();
        let theirs: Vec<&str> = r.words.iter().filter(|(s, (f, _))| *f == family && !BROAD.contains(s)).map(|x| *x.0).collect();
        if mine.is_empty() && theirs.is_empty() {
            return 1.0;
        }
        if mine.iter().any(|w| theirs.contains(w)) {
            return 1.0;
        }
        if mine.is_empty() || theirs.is_empty() {
            return 0.85;
        }
        let alike = SCENES.iter().any(|g| mine.iter().any(|w| g.contains(w)) && theirs.iter().any(|w| g.contains(w)));
        if alike { 0.93 } else { 0.7 }
    }
}

/// How far from the radio's style a song is: 0 = the same kind, 1 = the same family,
/// 2 = a neighbour or no genre given, 3 = hardly related, 4 = something else.
fn step_of(fit: Option<f64>) -> u8 {
    match fit {
        None => 2,
        Some(f) if f >= 0.8 => 0,
        Some(f) if f >= 0.6 => 1,
        Some(f) if f >= 0.32 => 2,
        Some(f) if f > 0.0 => 3,
        Some(_) => 4,
    }
}

/// The check before `Style` and the step now, for the offline report.
#[cfg(test)]
pub(crate) fn fits(seed: &Track, cand: &Track) -> (Option<f64>, u8) {
    let (p, c) = (detect_families(&seed.style), detect_families(&cand.style));
    let total = p.values().sum::<f64>().max(1.0);
    let old = (!c.is_empty() && !p.is_empty()).then(|| {
        c.keys()
            .map(|f| match p.get(f) {
                Some(w) => 0.5 + 0.5 * (w / total * 2.0).min(1.0),
                None => {
                    let near = NEIGHBOURS.iter().find(|(n, _)| n == f).map(|(_, l)| *l).unwrap_or(&[]);
                    if near.iter().any(|n| p.get(*n).copied().unwrap_or(0.0) / total >= 0.25) { 0.4 } else { 0.0 }
                }
            })
            .fold(0.0, f64::max)
    });
    (old, step_of(Style::of(seed, &[]).fit(&Reading::of(cand))))
}

// ------------------------------------------------------------------
// song radio (port of riff's recommendRadioTracks)
// ------------------------------------------------------------------

#[derive(Clone)]
struct Anchor {
    style: Style,
    is_edit: bool,
    duration: u64,
}

/// Bounded insertion-ordered set.
struct Recent {
    order: VecDeque<String>,
    set: HashSet<String>,
    cap: usize,
}

impl Recent {
    fn new(cap: usize) -> Self {
        Self { order: VecDeque::new(), set: HashSet::new(), cap }
    }
    fn has(&self, k: &str) -> bool {
        self.set.contains(k)
    }
    fn add(&mut self, k: String) {
        if self.set.insert(k.clone()) {
            self.order.push_back(k);
            while self.order.len() > self.cap {
                if let Some(old) = self.order.pop_front() {
                    self.set.remove(&old);
                }
            }
        }
    }
}

struct RadioMem {
    anchors: Ttl<Anchor>,
    /// Songs radio and My Wave handed out, by id (oldest dropped first).
    handed: HashMap<String, Track>,
    order: VecDeque<String>,
    recent_ids: Recent,
}

static RADIO: LazyLock<Mutex<RadioMem>> = LazyLock::new(|| {
    Mutex::new(RadioMem {
        anchors: Ttl::new(PROFILE_TTL, 50),
        handed: HashMap::new(),
        order: VecDeque::new(),
        recent_ids: Recent::new(100),
    })
});

/// SoundCloud's "related tracks" for one track (cached).
async fn related(sc: &SoundCloud, id: &str, limit: u32) -> Vec<Track> {
    let key = format!("rel:{id}:{limit}");
    if let Some(v) = cached(&key) {
        return serde_json::from_value(v).unwrap_or_default();
    }
    let endpoint = format!("/tracks/{id}/related");
    let params = [("limit", limit.to_string())];
    let fetch = |data: Result<Value, _>| -> Vec<Track> {
        data.map(|d| collection(&d).iter().filter(|t| playable(t)).map(map_track).collect()).unwrap_or_default()
    };
    let mut list = fetch(sc.api(&endpoint, &params).await);
    // Signed in, SoundCloud sometimes returns only a handful of related songs for a track that has
    // dozens; the public list is the full one.
    if list.len() < 10 && sc.token().is_some() {
        let public = fetch(sc.api_public(&endpoint, &params).await);
        if public.len() > list.len() {
            list = public;
        }
    }
    // An empty answer may be a failed request: ask again next time instead of in ten minutes.
    if !list.is_empty() {
        remember(&key, &json!(list));
    }
    list
}

/// Style profile for the anchor plus its uploader's other tracks: many uploads
/// have no genre of their own, but the artist's catalogue usually does.
async fn anchor_for(sc: &SoundCloud, id: &str) -> Anchor {
    let hit = RADIO.lock().unwrap().anchors.get(id);
    if let Some(a) = hit {
        return a;
    }
    let mut style = Style::default();
    let mut anchor_edit = false;
    let mut duration = 0;
    if let Ok(track) = sc.api(&format!("/tracks/{id}"), &[]).await {
        let t = map_track(&track);
        anchor_edit = is_edit(&t.style);
        duration = t.duration;
        let mut others = Vec::new();
        if let Some(uid) = id_of(&track["user"]) {
            if let Ok(data) = sc.api(&format!("/users/{uid}/tracks"), &[("limit", "30".into())]).await {
                others = collection(&data).iter().map(map_track).collect();
            }
        }
        style = Style::of(&t, &others);
    }
    let a = Anchor { style, is_edit: anchor_edit, duration };
    RADIO.lock().unwrap().anchors.put(id.to_string(), a.clone());
    a
}

/// How long one platform may take before the other's songs are used alone.
const SIDE_BUDGET: Duration = Duration::from_secs(10);
/// A radio leaves out what was heard this recently.
const RADIO_REST_MS: u64 = 12 * 60 * 60 * 1000;

async fn within<T: Default>(f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(SIDE_BUDGET, f).await.unwrap_or_default()
}

fn seed_arg(args: &Value) -> u64 {
    args["seed"].as_u64().unwrap_or_else(|| (random() * u64::MAX as f64) as u64)
}

/// Songs near a SoundCloud song that stay in its genre: its related tracks, and those of up to
/// two songs of this radio that were heard in full (`liked`, newest last). `loose` also takes
/// songs with no genre words from anywhere in the lists.
async fn radio_pool(sc: &SoundCloud, anchor_id: &str, liked: &[String], loose: bool) -> Vec<Candidate> {
    let anchor = anchor_for(sc, anchor_id).await;
    let has_style = !anchor.style.is_empty();
    // Hour-long DJ sets sit in the same genre but aren't songs; skip them unless the radio started from one.
    let max_duration = 600u64.max(anchor.duration * 3 / 2);
    // Branch out only from songs that clearly fit the style (a song with no genre info would
    // pull its own off-genre list in).
    let branch: Vec<String> = {
        let mem = RADIO.lock().unwrap();
        let fits = |id: &str| {
            has_style && mem.handed.get(id).is_some_and(|t| step_of(anchor.style.fit(&Reading::of(t))) == 0)
        };
        liked.iter().rev().filter(|id| is_num_id(id) && *id != anchor_id && fits(id)).take(2).cloned().collect()
    };
    let mut sources: Vec<(String, f64)> = vec![(anchor_id.to_string(), 1.0)];
    sources.extend(branch.into_iter().map(|id| (id, 0.6)));
    let lists = join_all(sources.iter().map(|(id, _)| related(sc, id, 50))).await;
    let mut out: Vec<Candidate> = Vec::new();
    for (li, list) in lists.into_iter().enumerate() {
        let weight = sources[li].1;
        for (rank, t) in list.into_iter().enumerate() {
            if t.id == anchor_id || t.duration > max_duration || (!anchor.is_edit && taste::is_junk(&t)) {
                continue;
            }
            let fit = anchor.style.fit(&Reading::of(&t));
            if fit.is_some() && step_of(fit) >= if loose { 4 } else { 3 } {
                continue; // a different genre
            }
            // No genre info: trust only the anchor's own list, and only near its top.
            if fit.is_none() && !loose && (li > 0 || rank >= 12) {
                continue;
            }
            out.push(Candidate { near: (fit.unwrap_or(0.3) + (1.0 - rank as f64 / 50.0) * 0.5) * weight, track: t, step: 0 });
        }
    }
    out
}

/// Songs near any song: `radio_pool` on SoundCloud, YouTube Music's radio on YouTube.
async fn near(sc: &SoundCloud, id: &str, liked: &[String], weight: f64, loose: bool) -> Vec<Candidate> {
    let mut v = if is_num_id(id) {
        within(radio_pool(sc, id, liked, loose)).await
    } else if id.starts_with("yt:") {
        let list = within(async { Yt::global().related(id, 50).await.unwrap_or_default() }).await;
        taste::merge(&[(1.0, list)])
    } else {
        Vec::new()
    };
    for c in &mut v {
        c.near *= weight;
    }
    v
}

/// The same song on YouTube Music (found once, then remembered).
async fn twins_of(app: &AppHandle, songs: &[Track], max: usize) -> Vec<String> {
    let reqs: Vec<(String, String, String, u64)> =
        songs.iter().filter(|t| is_num_id(&t.id)).take(max).map(|t| (t.id.clone(), t.title.clone(), t.artist.clone(), t.duration)).collect();
    if reqs.is_empty() {
        return Vec::new();
    }
    let (found, _) = Yt::global().song_twins(&app.data_dir, &reqs, max, Duration::from_secs(5)).await;
    reqs.iter().filter_map(|r| found.get(&r.0)).map(|v| format!("yt:{v}")).collect()
}

/// Song radio and autoplay. Close to the seed first, then to the listener's taste; when the
/// seed's own lists are thin the search widens step by step instead of ending the music.
async fn radio(app: &AppHandle, sc: &SoundCloud, args: &Value) -> super::Out {
    let song: Track = serde_json::from_value(args["seed"].clone()).map_err(|_| "Song radio needs a song")?;
    let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 40) as usize;
    let avoid: Vec<String> = args["avoid"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let taste = super::mixes::taste(app).await;
    let liked: Vec<String> = taste.session.iter().filter(|(_, v)| *v > 0.0).map(|(t, _)| t.id.clone()).collect();
    let edits_ok = taste::is_junk(&song);
    let gone: HashSet<&str> = avoid.iter().map(String::as_str).chain([song.id.as_str()]).collect();
    let mut songs = songs_of(avoid.iter().map(String::as_str));
    songs.extend(taste::versions(&song));
    let allowed = |t: &Track, rested: bool| {
        !gone.contains(t.id.as_str())
            && (edits_ok || !taste::is_junk(t))
            && !taste::versions(t).iter().any(|k| songs.contains(k))
            && !taste.skipped_lately(t)
            && (!rested || !taste.heard_within(t, RADIO_REST_MS))
    };
    let order = |pool: &[Candidate], rested: bool| -> Vec<Track> {
        let c = {
            let mem = RADIO.lock().unwrap();
            pool.iter()
                .filter(|c| allowed(&c.track, rested))
                .cloned()
                .map(|mut c| {
                    // Handed out lately: later, not never (small lists ran dry).
                    if mem.recent_ids.has(&c.track.id) {
                        c.near -= 0.5;
                        c.step += 1;
                    }
                    c
                })
                .collect()
        };
        taste::rerank(&taste, c, &Rerank { limit, ..Default::default() })
    };
    // The closest songs that make a radio of decent length: a wider step opens only when the
    // ones before it are too few.
    let enough = (limit / 2).max(5);
    let pick = |pool: &mut Vec<Candidate>, judge: &Judge, widest: u8| -> Vec<Track> {
        judge.steps(pool);
        order(&up_to(pool, widest, enough, |c| allowed(&c.track, true)), true)
    };

    // The queue's first song keeps a long radio from drifting away song by song.
    let first = avoid.first().filter(|id| **id != song.id);
    let (mut pool, more, judge) = futures::join!(
        near(sc, &song.id, &liked, 1.0, false),
        async {
            match first {
                Some(id) => near(sc, id, &[], 0.6, false).await,
                None => Vec::new(),
            }
        },
        Judge::new(sc, &song, first)
    );
    pool.extend(more);
    let mut out = pick(&mut pool, &judge, 1);
    if out.len() < enough && is_num_id(&song.id) {
        // An upload with few usable related songs: the same song's radio on YouTube Music.
        if let Some(v) = twins_of(app, std::slice::from_ref(&song), 1).await.first() {
            pool.extend(near(sc, v, &[], 0.9, true).await);
        }
        pool.extend(near(sc, &song.id, &liked, 0.7, true).await);
    }
    if out.len() < enough {
        out = pick(&mut pool, &judge, 2);
    }
    if out.len() < enough {
        // Still thin: songs near the listener's favourites of the same kind, else of any kind.
        let kind = taste.interest(&song);
        let mut seeds = taste.seeds(3, |t| playable_seed(t) && taste.interest(t) == kind);
        if seeds.is_empty() {
            seeds = taste.seeds(3, playable_seed);
        }
        for list in join_all(seeds.iter().map(|(t, _)| near(sc, &t.id, &[], 0.4, false))).await {
            pool.extend(list);
        }
        out = pick(&mut pool, &judge, u8::MAX);
    }
    if out.is_empty() {
        out = order(&pool, false);
    }
    hand_out(&out);
    Ok(json!(out))
}

/// Measures every song of a radio against the song it started from, whichever list it came from.
struct Judge {
    song: Style,
    /// The queue's first song, when it is of the same kind.
    first: Option<Style>,
}

impl Judge {
    async fn new(sc: &SoundCloud, song: &Track, first: Option<&String>) -> Self {
        let style = if is_num_id(&song.id) { within(async { Some(anchor_for(sc, &song.id).await.style) }).await } else { None };
        // Offline or on YouTube: what the song itself says.
        let style = style.filter(|s| !s.is_empty()).unwrap_or_else(|| Style::of(song, &[]));
        let first = match first.filter(|id| is_num_id(id)) {
            Some(id) => within(async { Some(anchor_for(sc, id).await.style) }).await,
            None => None,
        };
        let own = Reading::of(song);
        Judge { song: style, first: first.filter(|f| step_of(f.fit(&own)) <= 1 && !f.is_empty()) }
    }

    fn fit(&self, t: &Track) -> Option<f64> {
        let r = Reading::of(t);
        let a = self.song.fit(&r)?;
        Some(match self.first.as_ref().and_then(|f| f.fit(&r)) {
            Some(b) => 0.7 * a + 0.3 * b,
            None => a,
        })
    }

    fn steps(&self, pool: &mut [Candidate]) {
        for c in pool {
            // Without a genre to go by, every song the lists offer is as good.
            c.step = if self.song.is_empty() { 0 } else { step_of(self.fit(&c.track)) };
        }
    }
}

/// The songs up to the first step at which there are `enough` different ones, `widest` at most.
fn up_to(pool: &[Candidate], widest: u8, enough: usize, ok: impl Fn(&Candidate) -> bool) -> Vec<Candidate> {
    let mut last = 1.min(widest);
    while last < widest.min(4) {
        let n: HashSet<String> = pool.iter().filter(|c| c.step <= last && ok(c)).map(|c| taste::versions(&c.track).swap_remove(0)).collect();
        if n.len() >= enough {
            break;
        }
        last += 1;
    }
    pool.iter().filter(|c| c.step <= last).cloned().collect()
}

fn hand_out(list: &[Track]) {
    let mut mem = RADIO.lock().unwrap();
    for t in list {
        if mem.handed.insert(t.id.clone(), t.clone()).is_none() {
            mem.order.push_back(t.id.clone());
        }
        mem.recent_ids.add(t.id.clone());
    }
    while mem.order.len() > 1000 {
        if let Some(old) = mem.order.pop_front() {
            mem.handed.remove(&old);
        }
    }
}

/// The songs behind ids handed out before, so other uploads of them are repeats too.
fn songs_of<'a>(ids: impl Iterator<Item = &'a str>) -> HashSet<String> {
    let mem = RADIO.lock().unwrap();
    ids.filter_map(|id| mem.handed.get(id)).flat_map(taste::versions).collect()
}

async fn sift(app: &AppHandle, args: &Value) -> super::Out {
    let list: Vec<Track> = serde_json::from_value(args["tracks"].clone()).map_err(e)?;
    let taste = super::mixes::taste(app).await;
    Ok(json!(taste::worth_offering(&taste, list)))
}

/// A song the services can find others like.
fn playable_seed(t: &Track) -> bool {
    (t.source.is_empty() && is_num_id(&t.id)) || t.id.starts_with("yt:")
}

/// My Wave: new songs near what the listener finishes, repeats and likes, from every interest
/// and both platforms, ranked together.
async fn my_wave(app: &AppHandle, sc: &SoundCloud, args: &Value) -> super::Out {
    let limit = args["limit"].as_u64().unwrap_or(30).clamp(1, 60) as usize;
    let sources = args["sources"].as_str().unwrap_or("both");
    let (use_sc, use_yt) = (sources != "yt", sources != "sc");
    let avoid = ids_of(&args["avoid"]);
    let offered = songs_of(avoid.iter().map(String::as_str));
    // The same list all day (minus what was heard) until a refresh asks for another.
    let day = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0);
    let nonce = if args["refresh"].as_bool().unwrap_or(false) { seed_arg(args) } else { args["seed"].as_u64().unwrap_or(day) };
    let taste = super::mixes::taste(app).await;

    let usable = |t: &Track| playable_seed(t) && if is_num_id(&t.id) { use_sc || use_yt } else { use_yt };
    let good = taste.seeds(24, usable);
    let tuned = good.len() >= 5;
    let mut rounds = [taste::rotate(&good, nonce, 0), taste::rotate(&good, nonce, 1)];
    if !tuned {
        // New here: what is popular now, until there is something to go by.
        let popular = within(async { sc.trending().await.unwrap_or_default() }).await;
        rounds[0].extend(popular.iter().filter(|t| playable_seed(t)).take(6).map(|t| (t.clone(), 0.5)));
        rounds[1].extend(popular.into_iter().filter(playable_seed).skip(6).take(6).map(|t| (t, 0.5)));
    }
    let mut lists: Vec<(f64, Vec<Track>)> = Vec::new();
    let mut out: Vec<Track> = Vec::new();
    for (round, seeds) in rounds.iter().enumerate() {
        if seeds.is_empty() {
            continue;
        }
        let songs: Vec<Track> = seeds.iter().map(|s| s.0.clone()).collect();
        let own_yt: Vec<(String, f64)> = seeds.iter().filter(|s| s.0.id.starts_with("yt:")).map(|s| (s.0.id.clone(), s.1)).collect();
        let (a, b) = futures::join!(
            within(join_all(seeds.iter().filter(|s| use_sc && is_num_id(&s.0.id)).map(|(t, w)| async move { (*w, related(sc, &t.id, 30).await) }))),
            within(async {
                let mut ids = own_yt;
                if use_yt && ids.len() < 3 {
                    ids.extend(twins_of(app, &songs, 3).await.into_iter().map(|v| (v, 1.0)));
                }
                join_all(ids.iter().map(|(id, w)| async move { (*w, Yt::global().related(id, 30).await.unwrap_or_default()) })).await
            }),
        );
        lists.extend(a);
        lists.extend(b);
        let pick = |days: u64| {
            let edits = taste.likes_edits();
            let c = taste::merge(&lists)
                .into_iter()
                .filter(|c| !avoid.contains(&c.track.id) && !taste::versions(&c.track).iter().any(|k| offered.contains(k)))
                .filter(|c| !taste.is_stale(&c.track, days) && (edits || !taste::is_junk(&c.track)))
                .collect();
            let yt_share = (use_sc && use_yt).then_some(super::mixes::new_share(&good));
            taste::rerank(&taste, c, &Rerank { limit, seed: nonce, yt_share, ..Default::default() })
        };
        out = pick(14);
        if out.len() * 3 < limit * 2 && round == 1 {
            out = pick(3);
        }
        if out.len() * 3 >= limit * 2 {
            break;
        }
    }
    if out.is_empty() {
        return Err("Nothing for My Wave right now. Try again in a moment.".into());
    }
    hand_out(&out);
    // What decided for each song, as counts only: titles don't belong in the log.
    let mut why = [0usize; 4];
    for t in &out {
        why[match taste.score(t).why {
            Why::Song => 0,
            Why::Artist(_) => 1,
            Why::Style(_) => 2,
            Why::New => 3,
        }] += 1;
    }
    log::debug!("My Wave: {} songs, by song {}, artist {}, style {}, nothing known {}", out.len(), why[0], why[1], why[2], why[3]);
    let basis = if tuned { "Songs picked from your likes and what you play" } else { "Picked from what's trending. Like a few songs to make it yours" };
    Ok(json!({ "tracks": out, "basis": basis }))
}

// ------------------------------------------------------------------
// My Wave: a personal mix from the related tracks of a few weighted seeds
// ------------------------------------------------------------------

static WAVES: LazyLock<Mutex<Ttl<Vec<Track>>>> = LazyLock::new(|| Mutex::new(Ttl::new(WAVE_TTL, 20)));

/// Weighted pick without replacement (like riff's pickWeightedSeeds).
fn pick_weighted(mut pool: Vec<(String, f64)>, count: usize, roll: impl Fn() -> f64) -> Vec<(String, f64)> {
    let mut picked = Vec::new();
    while picked.len() < count && !pool.is_empty() {
        let total: f64 = pool.iter().map(|(_, w)| w).sum();
        let mut r = roll() * total;
        let mut idx = pool.len() - 1;
        for (i, (_, w)) in pool.iter().enumerate() {
            r -= w;
            if r <= 0.0 {
                idx = i;
                break;
            }
        }
        picked.push(pool.swap_remove(idx));
    }
    picked
}

/// Merges related lists into one ranked, de-duplicated wave.
pub(crate) fn rank_wave(lists: &[(f64, Vec<Track>)], skip: &HashSet<String>, limit: usize, jitter: impl Fn() -> f64) -> Vec<Track> {
    let mut best: HashMap<String, (f64, Track)> = HashMap::new();
    for (weight, list) in lists {
        let n = list.len().max(1) as f64;
        for (rank, t) in list.iter().enumerate() {
            if skip.contains(&t.id) || is_edit(&t.style) || is_not_a_song(&t.style) || t.duration > 900 || t.duration < 45 {
                continue;
            }
            let key = track_key(&t.artist, &t.title);
            let score = weight * (1.0 - rank as f64 / n) + jitter() * 0.35;
            // Showing up in several seeds' lists is a strong signal.
            best.entry(key).and_modify(|e| e.0 = e.0.max(score) + 0.3).or_insert((score, t.clone()));
        }
    }
    let mut v: Vec<(f64, Track)> = best.into_values().collect();
    v.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut per_artist: HashMap<String, u32> = HashMap::new();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (_, t) in v {
        let n = per_artist.entry(artist_key(&t.artist)).or_insert(0);
        if *n >= 2 || !seen.insert(t.id.clone()) {
            continue;
        }
        *n += 1;
        out.push(t);
        if out.len() >= limit {
            break;
        }
    }
    out
}

async fn wave(sc: &SoundCloud, args: &Value) -> super::Out {
    let limit = args["limit"].as_u64().unwrap_or(30).clamp(1, 60) as usize;
    let refresh = args["refresh"].as_bool().unwrap_or(false);
    let avoid = ids_of(&args["avoid"]);
    let pool: Vec<(String, f64)> = args["seeds"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    let id = arg_str(s, "id");
                    is_num_id(&id).then(|| (id, s["weight"].as_f64().unwrap_or(1.0).max(0.1)))
                })
                .collect()
        })
        .unwrap_or_default();
    if pool.is_empty() {
        return Err("Like or play a few SoundCloud tracks to tune My Wave.".into());
    }
    let mut ids: Vec<&str> = pool.iter().map(|(id, _)| id.as_str()).collect();
    ids.sort_unstable();
    let cache_key = ids.join(",");
    if !refresh && avoid.is_empty() {
        let hit = WAVES.lock().unwrap().get(&cache_key);
        if let Some(v) = hit {
            return Ok(json!(v));
        }
    }
    // With a `seed` argument the same lists give the same wave.
    let seed = seed_arg(args);
    let n = std::sync::atomic::AtomicU64::new(0);
    let roll = || taste::noise(&n.fetch_add(1, std::sync::atomic::Ordering::Relaxed).to_string(), seed);
    let seeds = pick_weighted(pool, 4, &roll);
    let lists: Vec<(f64, Vec<Track>)> = join_all(seeds.iter().map(|(id, w)| async move { (*w, related(sc, id, 30).await) })).await;
    let mut skip = ids_of(&args["heard"]);
    skip.extend(avoid.iter().cloned());
    skip.extend(seeds.iter().map(|(id, _)| id.clone()));
    let out = rank_wave(&lists, &skip, limit, &roll);
    if out.is_empty() {
        return Err("Couldn't tune My Wave right now. Try again in a moment.".into());
    }
    if avoid.is_empty() {
        WAVES.lock().unwrap().put(cache_key, out.clone());
    }
    Ok(json!(out))
}

// ------------------------------------------------------------------
// tests
// ------------------------------------------------------------------

#[cfg(test)]
mod tests {
    #[test]
    fn discover_has_word() {
        use super::has_word;
        assert!(has_word(" hard techno ", "techno"));
        assert!(has_word("techno", "techno"));
        assert!(has_word(" techno, ", "techno"));
        assert!(has_word(" remixes remix ", "remix"));
        assert!(has_word(" synths ", "synth"));
        assert!(!has_word(" technology ", "techno"));
        assert!(!has_word(" protechno ", "techno"));
        assert!(!has_word(" technos1 ", "techno"));
        assert!(has_word(" rap ", "rap"));
        assert!(!has_word(" trap ", "rap"));
        assert!(has_word(" pop/rock ", "pop"));
        assert!(has_word(" pöp rap ", "rap"));
        assert!(!has_word(" räp ", "p"));
    }

    use super::*;

    fn fam(text: &str) -> Vec<String> {
        let mut v: Vec<String> = detect_families(text).into_keys().collect();
        v.sort();
        v
    }

    fn track(id: &str, artist: &str, title: &str, style: &str) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            duration: 200,
            artwork: String::new(),
            url: String::new(),
            artist_id: String::new(),
            artist_url: String::new(),
            genre: String::new(),
            style: style.into(),
            source: String::new(),
            path: String::new(),
        }
    }

    #[test]
    fn detects_families_like_riff() {
        assert_eq!(fam("HUMPSTEKK"), vec!["harddance"]);
        assert_eq!(fam("Deep House Mix"), vec!["house"]);
        assert!(fam("housewife").is_empty());
        assert_eq!(fam("drum & bass liquid"), vec!["dnb"]);
        assert_eq!(fam("lofi_beats/chill"), vec!["ambient"]);
        assert!(fam("hip-hop").contains(&"rap".to_string()));
        assert!(fam("Raps").contains(&"rap".to_string()));
    }

    #[test]
    fn spots_edits_and_non_songs() {
        assert!(is_edit("Song (Slowed + Reverb)"));
        assert!(is_edit("track sped up"));
        assert!(!is_edit("Speed of light"));
        assert!(is_not_a_song("Free Serum Presets Vol 2"));
        assert!(!is_not_a_song("Presence"));
    }

    /// A made-up song: genre field, title, tags.
    fn song(genre: &str, title: &str, tags: &str) -> Track {
        Track { genre: genre.into(), ..track("1", "someone", title, &format!("{title} {genre} {tags}")) }
    }

    fn fit(seed: &Track, cand: &Track) -> Option<f64> {
        Style::of(seed, &[]).fit(&Reading::of(cand))
    }

    fn step(seed: &Track, cand: &Track) -> u8 {
        step_of(fit(seed, cand))
    }

    fn frenchcore() -> Track {
        song("frenchcore", "Loud", "hardcore \"hardcore techno\" 215bpm")
    }

    fn psybient() -> Track {
        song("Psybient", "Slow Crossing", "psychedelic dub reggae rave psybient breakbeat electronic")
    }

    #[test]
    fn a_stray_rave_tag_is_not_frenchcore() {
        let good = song("osu!", "someone and other - Sleep", "osu! Hardcore 230 Sleep Frenchcore");
        assert_eq!(step(&frenchcore(), &good), 0);
        assert!(step(&frenchcore(), &psybient()) >= 3, "{:?}", fit(&frenchcore(), &psybient()));
        assert!(step(&psybient(), &frenchcore()) >= 3, "{:?}", fit(&psybient(), &frenchcore()));
    }

    #[test]
    fn the_genre_field_outweighs_stray_tags() {
        let house = song("Deep House", "Evening", "house");
        assert_eq!(step(&house, &song("Tech House", "Night", "")), 1);
        assert_eq!(step(&house, &song("", "Night", "\"deep house\"")), 0);
        for t in [song("Metal", "Night", "club"), song("Zorbcore", "Night", "club"), song("", "Night", "club"), song("Electronic", "Night", "club chill")] {
            assert!(step(&house, &t) >= 3, "{} {:?}", t.style, fit(&house, &t));
        }
        // Words of a family inside another genre's name.
        assert!(step(&frenchcore(), &song("Post-Hardcore", "Night", "")) >= 3);
        assert_eq!(Reading::of(&song("", "Night", "\"hardcore techno\"")).families(), ["harddance"]);
        // SoundCloud's list has "Techno" but no frenchcore: the tags say which it is.
        assert_eq!(step(&frenchcore(), &song("Techno", "Night", "frenchcore techno hardtekk")), 0);
        assert_eq!(step(&frenchcore(), &song("Techno", "Night", "rave")), 2);
        // Everyday words in a title are no genre.
        assert_eq!(fit(&frenchcore(), &song("", "House of the Morning", "")), None);
        assert_eq!(step(&house, &song("", "Morning (Deep House Remix)", "")), 0);
        // A weak word is a genre when the field says so.
        assert_eq!(step(&song("Alternative", "A", ""), &song("Alternative", "B", "")), 0);
        assert_eq!(Reading::of(&song("Pop", "Rave Night", "pop rave")).families(), ["pop"]);
    }

    #[test]
    fn unknown_genres_match_their_own_kind() {
        let seed = song("Zorbcore", "A", "");
        assert_eq!(step(&seed, &song("zorbcore", "B", "rave")), 0);
        assert_eq!(fit(&seed, &song("Techno", "B", "")), None, "nothing to compare");
        assert_eq!(fit(&frenchcore(), &song("", "B", "")), None);
        assert_eq!(step(&frenchcore(), &song("Zorbcore", "B", "rave")), 3);
    }

    #[test]
    fn the_same_scene_comes_first() {
        let f = |g: &str| fit(&frenchcore(), &song(g, "B", "")).unwrap();
        for near in ["Frenchcore", "Uptempo", "Hardcore"] {
            for far in ["Hardstyle", "Schranz", "Hardtekk"] {
                assert!(f(near) > f(far) + 0.15, "{near} {far}");
            }
        }
        assert!(f("Hardstyle") > f("Techno") && f("Techno") > f("Reggae"));
        let bpm = |b: &str| fit(&frenchcore(), &song("Frenchcore", "B", b)).unwrap();
        assert_eq!(bpm("108bpm"), bpm("215 BPM"), "half time");
        assert!(bpm("150bpm") < bpm("210bpm") && bpm("150bpm") > 0.8, "a soft sign only");
    }

    #[test]
    fn a_seed_without_a_genre_uses_the_uploader() {
        let seed = song("", "Untitled", "");
        assert!(Style::of(&seed, &[]).is_empty());
        let others = [song("Techno", "x", ""), song("Techno", "y", ""), song("Pop", "z", "")];
        let s = Style::of(&seed, &others);
        assert!(s.fit(&Reading::of(&song("Techno", "B", ""))) > s.fit(&Reading::of(&song("Pop", "B", ""))));
        // A seed with one is not outvoted by thirty other uploads.
        let many: Vec<Track> = (0..30).map(|_| song("Pop", "z", "")).collect();
        let s = Style::of(&frenchcore(), &many);
        assert_eq!(step_of(s.fit(&Reading::of(&song("Frenchcore", "B", "")))), 0);
        assert!(step_of(s.fit(&Reading::of(&song("Pop", "B", "")))) >= 1);
    }

    fn pool(genres: &[(&str, usize)]) -> Vec<Candidate> {
        let mut v = Vec::new();
        for (g, n) in genres {
            for _ in 0..*n {
                let i = v.len();
                let t = Track { id: format!("{}", 100 + i), artist: format!("artist {i}"), ..song(g, &format!("Song {i}"), "") };
                // The furthest songs come from the best places of the lists.
                v.push(Candidate { near: 1.0 + i as f64 * 0.02, track: t, step: 0 });
            }
        }
        Judge { song: Style::of(&frenchcore(), &[]), first: None }.steps(&mut v);
        v
    }

    #[test]
    fn a_radio_widens_step_by_step() {
        let full = up_to(&pool(&[("Frenchcore", 6), ("Hardstyle", 6), ("Techno", 6), ("Reggae", 6)]), 4, 10, |_| true);
        assert_eq!(full.len(), 12, "good fits remain: nothing wider");
        let thin = pool(&[("Frenchcore", 2), ("Techno", 2), ("Reggae", 3)]);
        assert_eq!(up_to(&thin, 1, 10, |_| true).len(), 2);
        assert_eq!(up_to(&thin, 2, 10, |_| true).len(), 4);
        let all = up_to(&thin, u8::MAX, 10, |_| true);
        assert_eq!(all.len(), 7, "never dry");
        // New artists everywhere, but only closest first.
        let taste = taste::Taste::learn(&[], &[], &[], 1_000_000_000_000, Default::default());
        let out = taste::rerank(&taste, all, &Rerank::default());
        let g: Vec<&str> = out.iter().map(|t| t.genre.as_str()).collect();
        assert_eq!(g, ["Frenchcore", "Frenchcore", "Techno", "Techno", "Reggae", "Reggae", "Reggae"]);
    }

    #[test]
    fn track_keys_match_reuploads() {
        assert_eq!(track_key("Artist feat. X", "Song (Official Video)"), track_key("Artist", "Song"));
        assert_eq!(track_key("A", "Song [HQ] ft. B"), "a::song");
        assert_eq!(track_key("A", "Left Behind"), "a::left behind");
    }

    #[test]
    fn for_you_parsing_orders_featured_first() {
        let data = json!({ "collection": [
            { "urn": "soundcloud:selections:artist-stations", "items": { "collection": [
                { "kind": "system-playlist", "urn": "soundcloud:system-playlists:artist-stations:1", "title": "Station A", "tracks": [{"id": 1}] }
            ]}},
            { "urn": "soundcloud:selections:made-for-you", "items": { "collection": [
                { "kind": "system-playlist", "urn": "soundcloud:system-playlists:your-mix:9", "title": "Mix 1" },
                { "kind": "system-playlist", "urn": "soundcloud:system-playlists:weekly:5", "title": "Weekly Wave" },
                { "kind": "system-playlist", "urn": "soundcloud:system-playlists:new-for-you:5", "title": "Daily Drops" },
                { "kind": "playlist", "urn": "x" }
            ]}},
            { "urn": "soundcloud:selections:charts", "items": { "collection": [
                { "kind": "system-playlist", "urn": "soundcloud:system-playlists:charts:1", "title": "Ignored" }
            ]}}
        ]});
        let list = parse_for_you(&data);
        let titles: Vec<&str> = list.iter().map(|p| p["title"].as_str().unwrap()).collect();
        assert_eq!(titles, vec!["Daily Drops", "Weekly Wave", "Mix 1", "Station A"]);
        assert_eq!(list[3]["group"], "station");
        assert_eq!(list[3]["trackCount"], 1);
        assert!(URN_RE.is_match("soundcloud:system-playlists:weekly:5"));
        assert!(!URN_RE.is_match("soundcloud:system-playlists:../x"));
    }

    #[test]
    fn wave_ranking_dedupes_and_caps_artists() {
        let a = vec![
            track("1", "A", "One", "house"),
            track("2", "A", "Two", "house"),
            track("3", "A", "Three", "house"),
            track("4", "B", "Four (slowed)", "Four slowed"),
            track("5", "C", "Five", "house"),
        ];
        let b = vec![track("5", "C", "Five", "house"), track("6", "D", "Six", "")];
        let skip: HashSet<String> = ["6".to_string()].into();
        let out = rank_wave(&[(1.0, a), (1.0, b)], &skip, 10, || 0.0);
        let ids: Vec<&str> = out.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids.iter().filter(|i| ["1", "2", "3"].contains(i)).count(), 2, "max two per artist");
        assert!(!ids.contains(&"4"), "edits are skipped");
        assert!(!ids.contains(&"6"), "heard tracks are skipped");
        assert_eq!(ids[0], "5", "a track in several lists ranks first");
    }

    #[test]
    fn weighted_pick_takes_distinct() {
        let pool = vec![("1".to_string(), 3.0), ("2".to_string(), 1.0), ("3".to_string(), 1.0)];
        let mut got: Vec<String> = pick_weighted(pool, 5, || 0.3).into_iter().map(|(id, _)| id).collect();
        got.sort();
        assert_eq!(got, vec!["1", "2", "3"]);
    }

    #[test]
    fn release_card_fields() {
        let r = release_of(&json!({ "id": 7, "title": "LP", "set_type": "album", "release_date": "2021-03-01T00:00:00Z",
            "tracks": [{ "id": 1 }, { "id": 2, "artwork_url": "https://i1.sndcdn.com/artworks-x-large.jpg" }], "user": { "username": "U" } }))
        .unwrap();
        assert_eq!(r["year"], "2021");
        assert_eq!(r["kind"], "album");
        assert_eq!(r["trackCount"], 2);
        assert_eq!(r["artwork"], "https://i1.sndcdn.com/artworks-x-t300x300.jpg");
    }

    #[test]
    fn artist_page_parts() {
        let user = json!({ "visuals": { "visuals": [{ "visual_url": "https://a/1.jpg" }, { "visual_url": "https://a/2.jpg" }, { "visual_url": "https://a/1.jpg" }] } });
        assert_eq!(banners_of(&user), vec!["https://a/1.jpg", "https://a/2.jpg"]);
        assert!(banners_of(&json!({})).is_empty());
        let c = artist_card(&json!({ "id": 5, "username": "Fan", "avatar_url": "https://i1.sndcdn.com/default_avatar_large.png",
            "followers_count": 12, "badges": { "verified": true } }))
        .unwrap();
        assert_eq!(c["name"], "Fan");
        assert_eq!(c["avatar"], "");
        assert_eq!(c["verified"], true);
        let mut plays = serde_json::Map::new();
        plays_of(&[json!({ "id": 1, "playback_count": 900 }), json!({ "id": 2 })], &mut plays);
        assert_eq!(plays.get("1"), Some(&json!(900)));
        assert!(plays.get("2").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live_artist_radio_and_wave() {
        let dir = std::env::temp_dir().join("noxx-discover-test");
        let _ = std::fs::create_dir_all(&dir);
        let sc = SoundCloud::new(dir);
        let trending = sc.trending().await.expect("trending");
        let seed = &trending[0];
        let a = artist(&sc, &json!({ "id": seed.artist_id })).await.expect("artist");
        println!(
            "artist {} followers {} top {} latest {} albums {} playlists {}",
            a["name"],
            a["followers"],
            a["top"].as_array().unwrap().len(),
            a["tracks"].as_array().unwrap().len(),
            a["albums"].as_array().unwrap().len(),
            a["playlists"].as_array().unwrap().len()
        );
        assert!(!a["top"].as_array().unwrap().is_empty() || !a["tracks"].as_array().unwrap().is_empty());
        let by_name = resolve_user_id(&sc, &json!({ "name": seed.artist })).await.expect("by name");
        println!("by name {} -> {by_name}", seed.artist);
        let r = radio_pool(&sc, &seed.id, &[], false).await;
        println!("radio from {} ({}): {} tracks", seed.title, seed.genre, r.len());
        let seeds: Vec<Value> = trending.iter().take(6).map(|t| json!({ "id": t.id, "weight": 1 })).collect();
        let w = wave(&sc, &json!({ "seeds": seeds })).await.expect("wave");
        println!("wave {} tracks", w.as_array().unwrap().len());
        assert!(!w.as_array().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live_radio_probe() {
        let q = std::env::var("PROBE").unwrap_or_else(|_| "rise against give it all".into());
        let dir = std::env::temp_dir().join("noxx-discover-test");
        let _ = std::fs::create_dir_all(&dir);
        let sc = SoundCloud::new(dir);
        let hits = sc.search(&q, 0).await.expect("search");
        for h in hits.iter().take(5) { println!("SC HIT {} | {} | {} | {}s", h.id, h.artist, h.title, h.duration); }
        let seed = &hits[0];
        for c in radio_pool(&sc, &seed.id, &[], false).await { println!("SC RADIO {} | {} | {}", c.track.artist, c.track.title, c.track.genre); }
        let yt = crate::features::youtube::Yt::global();
        let yh = yt.search(crate::features::youtube::Src::Music, &q, 0).await.expect("yt search");
        for h in yh.iter().take(3) { println!("YT HIT {} | {} | {}", h.id, h.artist, h.title); }
        let rel = yt.related(&yh[0].id, 40).await.expect("related");
        for t in rel { println!("YT REL {} | {}", t.artist, t.title); }
    }
}
