//! Whole public playlists without a Spotify account, the way open.spotify.com loads them:
//! an anonymous web-player token (TOTP signed with the secret shipped in the web player's
//! JS), then the `fetchPlaylistContents` pathfinder query, 100 tracks per page.
//! The secret, query hash and client version are read from the live web player, so a
//! Spotify deploy doesn't need a noxx release. This is not a public API: callers fall
//! back to the embed page (first 100 tracks) when it fails.
//!
//! Signed in (the `sp_dc` cookie from a Spotify login in noxx, see `web_login`), the same
//! token request returns the user's own web-player token, which also reads Liked Songs
//! (`fetchLibraryTracks`) and the profile name (`profileAttributes`).

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{json, Value};

use super::super::{http, Item, Skip, UA};
use super::{random, s, secs};

const PAGE: usize = 100;
const MAX_TRACKS: usize = 10_000;
/// Used only when the web player JS no longer names them.
const FALLBACK_HASH: &str = "21ea11a6ac75a5f3e01fd365d29c18e0a4a8b7dc09f89bbb5d73910190c6acaf";
const FALLBACK_VERSION: &str = "1.2.70.0";
const WEB_CLIENT_ID: &str = "d8a5ed958d274c2e8ee717e6a4b0971d";
const FALLBACK_LIKED_HASH: &str = "087278b20b743578a6262c2b0b4bcd20d879c503cc359a2285baf083ef944240";
const FALLBACK_PROFILE_HASH: &str = "08ffb4730af3746e04a8301396f20875dbbce10c75243803091a9274eacc8ac0";
const LIKED_PAGE: usize = 50;

static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"https://open\.spotifycdn\.com/cdn/build/(?:mobile-)?web-player/(?:mobile-)?web-player\.[a-f0-9]+\.js").unwrap()
});
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\{secret:(?:'((?:\\.|[^'\\])*)'|"((?:\\.|[^"\\])*)"),version:(\d+)\}"#).unwrap()
});
static UNESCAPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\(.)").unwrap());
static HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""fetchPlaylistContents","query","([a-f0-9]{64})""#).unwrap());
static LIKED_HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""fetchLibraryTracks","query","([a-f0-9]{64})""#).unwrap());
static PROFILE_HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""profileAttributes","query","([a-f0-9]{64})""#).unwrap());
static META_HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""fetchPlaylist","query","([a-f0-9]{64})""#).unwrap());
static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""?clientVersion"?:"([0-9][^"]{2,40})""#).unwrap());

#[derive(Clone)]
struct Guest {
    access: String,
    client_token: String,
    hash: String,
    liked_hash: String,
    profile_hash: String,
    meta_hash: String,
    version: String,
    expires_ms: u64,
}

static SESSION: LazyLock<Mutex<Option<Guest>>> = LazyLock::new(Default::default);
/// The signed-in session: (sp_dc it was made from, token).
static USER: LazyLock<Mutex<Option<(String, Guest)>>> = LazyLock::new(Default::default);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Newest `{secret, version}` in the web player JS.
fn extract_secret(js: &str) -> Option<(String, u32)> {
    SECRET
        .captures_iter(js)
        .filter_map(|c| {
            let raw = c.get(1).or(c.get(2))?.as_str();
            Some((UNESCAPE.replace_all(raw, "$1").into_owned(), c[3].parse::<u32>().ok()?))
        })
        .max_by_key(|(_, v)| *v)
}

fn secret_key(secret: &str) -> Vec<u8> {
    secret
        .chars()
        .enumerate()
        .map(|(i, c)| ((c as u32) ^ ((i as u32 % 33) + 9)).to_string())
        .collect::<String>()
        .into_bytes()
}

fn totp(key: &[u8], ms: u64) -> String {
    let h = hmac_sha1(key, &(ms / 1000 / 30).to_be_bytes());
    let o = (h[19] & 0xf) as usize;
    let code = u32::from_be_bytes([h[o] & 0x7f, h[o + 1], h[o + 2], h[o + 3]]);
    format!("{:06}", code % 1_000_000)
}

async fn get_text(url: &str) -> Result<String, String> {
    let r = http().get(url).header("User-Agent", UA).header("Accept-Language", "en-US,en;q=0.9").send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("{url}: HTTP {}", r.status().as_u16()));
    }
    r.text().await.map_err(|e| e.to_string())
}

/// A web-player token: anonymous, or the user's own with their `sp_dc` cookie.
async fn login(sp_dc: Option<&str>) -> Result<Guest, String> {
    let html = get_text("https://open.spotify.com/").await?;
    let script = SCRIPT.find(&html).ok_or("web player script not found")?.as_str().to_string();
    let js = get_text(&script).await?;
    let (secret, ver) = extract_secret(&js).ok_or("web player secret not found")?;
    let hash = HASH.captures(&js).map(|c| c[1].to_string()).unwrap_or_else(|| FALLBACK_HASH.into());
    let liked_hash = LIKED_HASH.captures(&js).map(|c| c[1].to_string()).unwrap_or_else(|| FALLBACK_LIKED_HASH.into());
    let profile_hash = PROFILE_HASH.captures(&js).map(|c| c[1].to_string()).unwrap_or_else(|| FALLBACK_PROFILE_HASH.into());
    let meta_hash = META_HASH.captures(&js).map(|c| c[1].to_string()).unwrap_or_default();
    let version = VERSION.captures(&html).or_else(|| VERSION.captures(&js)).map(|c| c[1].to_string()).unwrap_or_else(|| FALLBACK_VERSION.into());

    let key = secret_key(&secret);
    let local = totp(&key, now_ms());
    let server = match http().get("https://open.spotify.com/api/server-time").header("User-Agent", UA).send().await {
        Ok(r) => r.json::<Value>().await.ok().and_then(|v| v["serverTime"].as_f64()).map(|t| totp(&key, (t * 1000.0) as u64)),
        Err(_) => None,
    }
    .unwrap_or_else(|| "unavailable".into());

    let ver_s = ver.to_string();
    let mut req = http()
        .get("https://open.spotify.com/api/token")
        .query(&[("reason", "init"), ("productType", "web-player"), ("totp", local.as_str()), ("totpServer", server.as_str()), ("totpVer", ver_s.as_str())])
        .header("User-Agent", UA)
        .header("Accept", "application/json");
    if let Some(c) = sp_dc {
        req = req.header("Cookie", format!("sp_dc={c}"));
    }
    let r = req.send().await.map_err(|e| e.to_string())?;
    let st = r.status().as_u16();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    let access = s(&v["accessToken"]);
    if sp_dc.is_some() && matches!(st, 400 | 401 | 403) {
        return Err("SIGNED_OUT: your Spotify sign-in has expired. Sign in again.".into());
    }
    if access.is_empty() {
        return Err(format!("{} token: HTTP {st}", if sp_dc.is_some() { "Spotify sign-in" } else { "guest" }));
    }
    // A cookie Spotify no longer accepts gives an anonymous token instead of an error.
    if sp_dc.is_some() && v["isAnonymous"].as_bool() != Some(false) {
        return Err("SIGNED_OUT: your Spotify sign-in has expired. Sign in again.".into());
    }
    let expires_ms = v["accessTokenExpirationTimestampMs"].as_u64().unwrap_or_else(|| now_ms() + 3_500_000);
    let client_id = v["clientId"].as_str().filter(|c| !c.is_empty()).unwrap_or(WEB_CLIENT_ID);

    // Optional: pathfinder usually answers without it, but the web player always sends one.
    let body = json!({ "client_data": {
        "client_version": version,
        "client_id": client_id,
        "js_sdk_data": {
            "device_brand": "unknown", "device_model": "unknown", "os": "windows", "os_version": "NT 10.0",
            "device_id": random(32), "device_type": "computer"
        }
    }});
    let client_token = match http().post("https://clienttoken.spotify.com/v1/clienttoken").header("Accept", "application/json").json(&body).send().await {
        Ok(r) => r.json::<Value>().await.ok().map(|v| s(&v["granted_token"]["token"])).unwrap_or_default(),
        Err(_) => String::new(),
    };
    Ok(Guest { access, client_token, hash, liked_hash, profile_hash, meta_hash, version, expires_ms })
}

async fn session(fresh: bool) -> Result<Guest, String> {
    if !fresh {
        if let Some(g) = SESSION.lock().unwrap().clone().filter(|g| now_ms() + 60_000 < g.expires_ms) {
            return Ok(g);
        }
    }
    let g = login(None).await?;
    *SESSION.lock().unwrap() = Some(g.clone());
    Ok(g)
}

async fn user_session(sp_dc: &str, fresh: bool) -> Result<Guest, String> {
    if !fresh {
        if let Some((c, g)) = USER.lock().unwrap().clone() {
            if c == sp_dc && now_ms() + 60_000 < g.expires_ms {
                return Ok(g);
            }
        }
    }
    let g = login(Some(sp_dc)).await?;
    *USER.lock().unwrap() = Some((sp_dc.to_string(), g.clone()));
    Ok(g)
}

/// One pathfinder query as the signed-in user (retries a stale token, waits out 429s).
async fn user_query(sp_dc: &str, op: &str, hash_of: fn(&Guest) -> &str, vars: Value) -> Result<Value, String> {
    query(Some(sp_dc), op, hash_of, vars).await
}

/// One pathfinder query, anonymous (`None`) or as the signed-in user. Retries a stale token,
/// waits out 429s, and re-reads the query hashes after a Spotify deploy.
async fn query(who: Option<&str>, op: &str, hash_of: fn(&Guest) -> &str, vars: Value) -> Result<Value, String> {
    let mut g = match who {
        Some(c) => user_session(c, false).await?,
        None => session(false).await?,
    };
    let mut last = String::new();
    for attempt in 1..=3u64 {
        let ext = json!({ "persistedQuery": { "version": 1, "sha256Hash": hash_of(&g) } }).to_string();
        let vars_s = vars.to_string();
        let mut req = http()
            .get("https://api-partner.spotify.com/pathfinder/v1/query")
            .query(&[("operationName", op), ("variables", vars_s.as_str()), ("extensions", ext.as_str())])
            .bearer_auth(&g.access)
            .header("Accept", "application/json")
            .header("App-Platform", "WebPlayer")
            .header("Spotify-App-Version", &g.version);
        if !g.client_token.is_empty() {
            req = req.header("Client-Token", &g.client_token);
        }
        let r = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                last = e.to_string();
                tokio::time::sleep(Duration::from_millis(500 * attempt)).await;
                continue;
            }
        };
        let st = r.status().as_u16();
        match st {
            429 => {
                let wait = r.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(3).min(15);
                tokio::time::sleep(Duration::from_secs(wait)).await;
                last = "rate limited".into();
                continue;
            }
            401 | 403 => {
                g = match who {
                    Some(c) => user_session(c, true).await?,
                    None => session(true).await?,
                };
                last = format!("HTTP {st}");
                continue;
            }
            _ => {}
        }
        let v: Value = r.json().await.unwrap_or(Value::Null);
        if v["data"].is_object() {
            return Ok(v);
        }
        if v["errors"].is_array() {
            // A new hash after a Spotify deploy: the next session re-reads the JS.
            match who {
                Some(_) => *USER.lock().unwrap() = None,
                None => *SESSION.lock().unwrap() = None,
            }
        }
        last = format!("HTTP {st}: {}", v.to_string().chars().take(200).collect::<String>());
        tokio::time::sleep(Duration::from_millis(500 * attempt)).await;
    }
    Err(format!("spotify {op}: {last}"))
}

/// A Liked Songs entry: `{ addedAt, track: { _uri, data: Track } }`.
#[cfg(test)]
fn map_liked(it: &Value) -> Option<Item> {
    liked_entry(it).ok()
}

/// A Liked Songs entry as a song to look up, or why it can't be one. A song Spotify can't
/// play any more (region locked, taken down: `__typename` other than "Track") is still looked
/// up by its name, and so is a local file (its name is in the uri); only podcast episodes and
/// nameless entries are skipped.
fn liked_entry(it: &Value) -> Result<Item, Skip> {
    let t = &it["track"]["data"];
    let uri = s(&it["track"]["_uri"]);
    let mut item = song_of(t, &uri)?;
    item.artwork = cover_url(&t["albumOfTrack"]["coverArt"]["sources"]);
    Ok(item)
}

/// A track object of a pathfinder answer (`name`, `artists.items`, a duration) as an [`Item`].
/// Err says why it isn't a song that can be looked up.
fn song_of(t: &Value, uri: &str) -> Result<Item, Skip> {
    let kind = t["__typename"].as_str().unwrap_or("");
    let title = s(&t["name"]);
    let artist = t["artists"]["items"]
        .as_array()
        .map(|a| a.iter().map(|x| if x["profile"]["name"].is_string() { s(&x["profile"]["name"]) } else { s(&x["name"]) }).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    let ms = [&t["duration"]["totalMilliseconds"], &t["trackDuration"]["totalMilliseconds"]].into_iter().find(|v| v.is_number()).cloned().unwrap_or(Value::Null);
    if kind == "Episode" || kind == "Chapter" || kind == "Audiobook" || uri.starts_with("spotify:episode:") {
        return Err(Skip { title: if title.is_empty() { "Unknown entry".into() } else { title }, artist, reason: "Podcast episode".into() });
    }
    if uri.starts_with("spotify:local:") {
        // spotify:local:artist:album:title:secs
        let parts: Vec<String> = uri.split(':').map(decode_part).collect();
        let l_title = if title.is_empty() { parts.get(4).cloned().unwrap_or_default() } else { title };
        let l_artist = if artist.is_empty() { parts.get(2).cloned().unwrap_or_default() } else { artist };
        let l_secs = parts.get(5).and_then(|x| x.parse::<u64>().ok()).unwrap_or_else(|| secs(&ms));
        if l_title.trim().is_empty() {
            return Err(Skip { title: "Unknown entry".into(), artist: l_artist, reason: "Local file on someone's computer".into() });
        }
        return Ok(Item::new(l_title, l_artist, l_secs));
    }
    if title.is_empty() {
        let reason = if kind.contains("Unavailable") || kind == "NotFound" || kind.is_empty() { "No longer on Spotify" } else { "Not a song" };
        return Err(Skip { title: "Unknown entry".into(), artist, reason: reason.into() });
    }
    Ok(Item::new(title, artist, secs(&ms)))
}

/// One part of a local file uri ("Some+Artist", "Caf%C3%A9").
fn decode_part(p: &str) -> String {
    let b = p.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).ok_or(()) {
                Ok(x) => {
                    out.push(x);
                    i += 2;
                }
                Err(_) => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).trim().to_string()
}

/// A `fetchLibraryTracks` answer as one [`Page`].
pub(crate) fn parse_liked(v: &Value) -> Result<Page, String> {
    let page = &v["data"]["me"]["library"]["tracks"];
    if !page.is_object() {
        return Err(format!("spotify liked songs: unexpected answer {}", v.to_string().chars().take(200).collect::<String>()));
    }
    let raw = page["items"].as_array().cloned().unwrap_or_default();
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    for it in &raw {
        match liked_entry(it) {
            Ok(t) => items.push(t),
            Err(k) => skipped.push(k),
        }
    }
    Ok(Page { items, entries: raw.len(), total: page["totalCount"].as_u64().unwrap_or(0) as usize, skipped })
}

/// One page query, tried again (after 2 s, then 6 s) when Spotify fails: rate limits and
/// server errors pass, and one bad page shouldn't cost the rest of the list. A sign-in
/// Spotify refuses is not retried.
async fn with_retries<F, Fut>(mut f: F) -> Result<Value, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    let mut last = String::new();
    for wait in [0u64, 2, 6] {
        if wait > 0 {
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
        match f().await {
            Ok(v) => return Ok(v),
            Err(e) if e.contains("SIGNED_OUT") => return Err(e),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// What [`liked`] read.
#[derive(Debug, Default)]
pub struct Liked {
    pub items: Vec<Item>,
    /// Entries Spotify says the list has.
    pub total: usize,
    /// Entries that can't be looked up, and why.
    pub skipped: Vec<Skip>,
    /// Why reading stopped before the end, when it did (the rest is still returned).
    pub error: Option<String>,
}

/// The signed-in user's Liked Songs, newest first. Read page by page to the end (the next
/// offset is what each page really held); a failing page is retried, and if it still fails
/// what was read so far comes back with `error` set instead of nothing. If the list changed
/// while it was read (a song liked or unliked meanwhile shifts every later offset), it is read
/// once more, so no song falls between two pages.
pub async fn liked(sp_dc: &str) -> Result<Liked, String> {
    let read = || walk(|offset| async move {
        let v = with_retries(|| user_query(sp_dc, "fetchLibraryTracks", |g| &g.liked_hash, json!({ "offset": offset, "limit": LIKED_PAGE }))).await?;
        parse_liked(&v)
    }, MAX_TRACKS, &|_, _| {});
    let mut w = read().await?;
    if w.changed && w.error.is_none() {
        eprintln!("[imports] spotify liked songs changed while reading ({} entries); reading again", w.total);
        w = read().await?;
    }
    Ok(liked_of(w))
}

fn liked_of(w: Walked) -> Liked {
    // A song can still show twice when the list moved under the read: keep the first.
    let mut seen = std::collections::HashSet::new();
    let items: Vec<Item> = w.items.into_iter().filter(|t| seen.insert((t.title.to_lowercase(), t.artist.to_lowercase(), t.duration))).collect();
    if !w.skipped.is_empty() {
        eprintln!("[imports] spotify liked songs: {} entries can't be looked up", w.skipped.len());
    }
    Liked { items, total: w.total, skipped: w.skipped, error: w.error }
}

/// The smallest album cover at least 300 px wide (else the largest), "" when there is none.
fn cover_url(sources: &Value) -> String {
    let mut all: Vec<(u64, String)> = sources
        .as_array()
        .map(|a| a.iter().filter_map(|x| Some((x["width"].as_u64().unwrap_or(0), x["url"].as_str()?.to_string()))).collect())
        .unwrap_or_default();
    all.sort_by_key(|(w, _)| *w);
    all.iter().find(|(w, _)| *w >= 300).or(all.last()).map(|(_, u)| u.clone()).unwrap_or_default()
}

/// Display name and picture URL of the signed-in user ("" when Spotify doesn't say).
pub async fn profile(sp_dc: &str) -> Result<(String, String), String> {
    let v = user_query(sp_dc, "profileAttributes", |g| &g.profile_hash, json!({})).await?;
    let p = &v["data"]["me"]["profile"];
    // The smallest picture that is still sharp at 34 px (sources come in several sizes).
    let avatar = p["avatar"]["sources"]
        .as_array()
        .and_then(|a| a.iter().filter(|x| x["url"].is_string()).min_by_key(|x| x["width"].as_u64().map(|w| if w >= 64 { w } else { w + 10_000 }).unwrap_or(5_000)))
        .map(|x| s(&x["url"]))
        .unwrap_or_default();
    Ok((s(&p["name"]), avatar))
}

/// One page of a paged list as Spotify sent it.
#[derive(Debug, Clone)]
pub(crate) struct Page {
    /// The importable tracks on the page.
    pub items: Vec<Item>,
    /// Entries on the page, importable or not (local files, removed songs, episodes).
    pub entries: usize,
    /// How many entries the whole list has (`totalCount`).
    pub total: usize,
    /// The entries that can't be imported, and why.
    pub skipped: Vec<Skip>,
}

/// A `fetchPlaylistContents` / `fetchPlaylist` answer as one [`Page`]. Err(kind) when Spotify
/// didn't send a playlist (`NotFound`, a private list for this token, a changed schema).
pub(crate) fn parse_contents(v: &Value) -> Result<Page, String> {
    let content = &v["data"]["playlistV2"]["content"];
    if !content.is_object() {
        return Err(v["data"]["playlistV2"]["__typename"].as_str().unwrap_or("no playlistV2").to_string());
    }
    let total = content["totalCount"].as_u64().unwrap_or(0) as usize;
    let raw = content["items"].as_array().cloned().unwrap_or_default();
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    for it in &raw {
        match song_of(&it["itemV2"]["data"], &s(&it["itemV2"]["_uri"])) {
            Ok(t) => items.push(t),
            Err(k) => skipped.push(k),
        }
    }
    Ok(Page { items, entries: raw.len(), total, skipped })
}

/// What [`walk`] read.
#[derive(Debug, Default)]
pub(crate) struct Walked {
    pub items: Vec<Item>,
    pub skipped: Vec<Skip>,
    /// Entries Spotify says the list has.
    pub total: usize,
    /// Entries read (importable or not).
    pub read: usize,
    /// Why reading stopped before the end, when it did.
    pub error: Option<String>,
    /// The list's length changed while it was read (entries may have shifted between pages).
    pub changed: bool,
}

/// Reads a paged list from offset 0 to its `totalCount`. The next offset is always the
/// entries actually returned, so a server that pages smaller than asked (or a page holding
/// unimportable entries) never skips songs. A failing first page is an error; a later one
/// keeps what was read and says why in `error`.
pub(crate) async fn walk<F, Fut>(mut fetch: F, cap: usize, progress: &(dyn Fn(usize, usize) + Send + Sync)) -> Result<Walked, String>
where
    F: FnMut(usize) -> Fut,
    Fut: std::future::Future<Output = Result<Page, String>>,
{
    let mut w = Walked::default();
    let mut total = usize::MAX;
    while w.read < total.min(cap) {
        match fetch(w.read).await {
            Ok(p) => {
                if total != usize::MAX && p.total != total {
                    w.changed = true;
                }
                total = p.total;
                w.total = p.total;
                if p.entries == 0 {
                    if w.read < total {
                        w.error = Some(format!("Spotify sent an empty page at {} of {total}", w.read));
                    }
                    break;
                }
                w.read += p.entries;
                w.items.extend(p.items);
                w.skipped.extend(p.skipped);
                progress(w.read.min(total), total);
            }
            Err(e) if w.read == 0 => return Err(e),
            Err(e) => {
                w.error = Some(e);
                break;
            }
        }
    }
    Ok(w)
}

/// One page of a playlist, anonymous or as the signed-in user.
async fn page(who: Option<&str>, id: &str, offset: usize) -> Result<Page, String> {
    let vars = json!({ "uri": format!("spotify:playlist:{id}"), "offset": offset, "limit": PAGE });
    let v = with_retries(|| query(who, "fetchPlaylistContents", |g| &g.hash, vars.clone())).await.map_err(|e| format!("spotify pathfinder page {offset}: {e}"))?;
    parse_contents(&v).map_err(|kind| format!("spotify pathfinder page {offset}: {kind}"))
}

/// Every track of a playlist: public ones anonymously (`sp_dc` None), the user's own and
/// private ones with their sign-in (the same session Liked Songs use).
pub async fn playlist(sp_dc: Option<&str>, id: &str, progress: &(dyn Fn(usize, usize) + Send + Sync)) -> Result<Walked, String> {
    let w = walk(|o| page(sp_dc, id, o), MAX_TRACKS, progress).await?;
    if !w.skipped.is_empty() {
        eprintln!("[imports] spotify {id}: {} local/unavailable entries skipped ({} of {} read)", w.skipped.len(), w.read, w.total);
    }
    Ok(w)
}

/// Name and cover of a playlist as the signed-in user (private playlists have no embed page).
pub async fn playlist_meta(sp_dc: &str, id: &str) -> Result<(String, String), String> {
    let vars = json!({ "uri": format!("spotify:playlist:{id}"), "offset": 0, "limit": 1, "enableWatchFeedEntrypoint": false });
    let v = user_query(sp_dc, "fetchPlaylist", |g| &g.meta_hash, vars).await?;
    let p = &v["data"]["playlistV2"];
    let cover = p["images"]["items"][0]["sources"]
        .as_array()
        .and_then(|a| a.iter().max_by_key(|x| x["width"].as_u64().unwrap_or(0)))
        .map(|x| s(&x["url"]))
        .unwrap_or_default();
    Ok((s(&p["name"]), cover))
}

// ------------------------------------------------------------ HMAC-SHA1 (RFC 2104 / FIPS 180-1)

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..20].copy_from_slice(&sha1(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    inner.extend_from_slice(msg);
    let mut outer: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    outer.extend_from_slice(&sha1(&inner));
    sha1(&outer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha1_vectors() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(&[b'a'; 1000])), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
    }

    #[test]
    fn totp_rfc6238() {
        // RFC 6238 appendix B, SHA-1, last 6 digits.
        let key = b"12345678901234567890";
        assert_eq!(totp(key, 59_000), "287082");
        assert_eq!(totp(key, 1_111_111_109_000), "081804");
        assert_eq!(totp(key, 2_000_000_000_000), "279037");
    }

    #[test]
    fn liked_items_map() {
        let it = json!({ "addedAt": { "isoString": "2024-01-01T00:00:00Z" }, "track": { "_uri": "spotify:track:x", "data": {
            "__typename": "Track", "name": "Get Lucky", "duration": { "totalMilliseconds": 248413 },
            "artists": { "items": [{ "profile": { "name": "Daft Punk" } }, { "profile": { "name": "Pharrell Williams" } }] },
            "albumOfTrack": { "coverArt": { "sources": [
                { "url": "https://i/640", "width": 640 }, { "url": "https://i/64", "width": 64 }, { "url": "https://i/300", "width": 300 } ] } } } } });
        let t = map_liked(&it).expect("track");
        assert_eq!((t.title.as_str(), t.artist.as_str(), t.duration), ("Get Lucky", "Daft Punk, Pharrell Williams", 248));
        assert_eq!(t.artwork, "https://i/300");
        assert!(map_liked(&json!({ "track": { "data": { "__typename": "Episode", "name": "x" } } })).is_none());
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn live_signed_out_cookie_is_refused() {
        let e = user_session("not-a-real-cookie", true).await.err().unwrap_or_default();
        println!("{e}");
        assert!(e.contains("SIGNED_OUT") || e.contains("token"), "{e}");
    }

    #[test]
    fn secret_from_js() {
        let js = r#"x=[{secret:'a\'b',version:3},{secret:"zz",version:7},{secret:'q',version:5}]"#;
        assert_eq!(extract_secret(js), Some(("zz".into(), 7)));
        assert_eq!(extract_secret(r#"{secret:'a\'b',version:3}"#), Some(("a'b".into(), 3)));
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn live_big_playlist() {
        let w = playlist(None, "6yPiKpy7evrwvZodByKvM9", &|_, _| {}).await.expect("pathfinder");
        let t = &w.items;
        println!("{} of {} tracks ({} skipped); first: {} / {} / {}s", t.len(), w.total, w.skipped.len(), t[0].title, t[0].artist, t[0].duration);
        assert!(t.len() > 100);
        assert_eq!(t.len() + w.skipped.len(), w.total, "every entry read");
    }

    /// A `fetchPlaylistContents` answer like Spotify's: `n` entries from `offset`, the
    /// entry at `local` a local file, the one at `gone` a removed song.
    fn fixture(offset: usize, n: usize, total: usize, local: Option<usize>, gone: Option<usize>) -> Value {
        let items: Vec<Value> = (offset..(offset + n).min(total))
            .map(|i| {
                if Some(i) == local {
                    json!({ "itemV2": { "_uri": "spotify:local:Some+Artist:Album:Home+Recording:200", "data": { "__typename": "LocalTrack" } } })
                } else if Some(i) == gone {
                    json!({ "itemV2": { "_uri": "spotify:track:x", "data": { "__typename": "NotFound" } } })
                } else {
                    json!({ "itemV2": { "_uri": format!("spotify:track:{i}"), "data": {
                        "__typename": "Track", "name": format!("Song {i}"),
                        "trackDuration": { "totalMilliseconds": 180_000 + i },
                        "artists": { "items": [{ "profile": { "name": "Artist" } }] } } } })
                }
            })
            .collect();
        json!({ "data": { "playlistV2": { "__typename": "Playlist", "content": { "totalCount": total, "items": items } } } })
    }

    fn walk_fixture(page: usize, total: usize, fail_at: Option<usize>) -> Walked {
        let seen = std::sync::Mutex::new(Vec::new());
        let w = futures::executor::block_on(walk(
            |o| {
                seen.lock().unwrap().push(o);
                let v = fixture(o, page, total, Some(3), Some(250));
                async move {
                    if Some(o) == fail_at {
                        return Err("HTTP 500".to_string());
                    }
                    parse_contents(&v)
                }
            },
            MAX_TRACKS,
            &|_, _| {},
        ))
        .expect("walk");
        // Offsets follow what each page really held.
        let offs = seen.into_inner().unwrap();
        assert!(offs.windows(2).all(|p| p[1] - p[0] == page), "{offs:?}");
        w
    }

    #[test]
    fn whole_playlist_past_the_first_100() {
        let w = walk_fixture(100, 1234, None);
        assert_eq!((w.items.len(), w.skipped.len(), w.read, w.total), (1233, 1, 1234, 1234));
        assert!(w.error.is_none() && !w.changed);
        assert_eq!(w.items.last().unwrap().title, "Song 1233");
        // A local file is looked up by the name in its uri instead of being dropped.
        let local = &w.items[3];
        assert_eq!((local.title.as_str(), local.artist.as_str(), local.duration), ("Home Recording", "Some Artist", 200));
        assert_eq!(w.skipped[0].reason, "No longer on Spotify");
    }

    fn liked_fixture(offset: usize, n: usize, total: usize) -> Value {
        let items: Vec<Value> = (offset..(offset + n).min(total))
            .map(|i| match i {
                // Region locked / taken down: no longer a playable "Track", still has its name.
                5 => json!({ "track": { "_uri": "spotify:track:gone", "data": { "__typename": "RestrictedContent", "name": "Locked Song",
                    "artists": { "items": [{ "profile": { "name": "Some Band" } }] }, "duration": { "totalMilliseconds": 201_000 } } } }),
                7 => json!({ "track": { "_uri": "spotify:episode:e1", "data": { "__typename": "Episode", "name": "Pod 1" } } }),
                9 => json!({ "track": { "_uri": "spotify:local:Caf%C3%A9+Band:Album:Late+Night:245", "data": { "__typename": "LocalTrack" } } }),
                _ => json!({ "track": { "_uri": format!("spotify:track:{i}"), "data": { "__typename": "Track", "name": format!("Liked {i}"),
                    "artists": { "items": [{ "profile": { "name": "Artist" } }] }, "duration": { "totalMilliseconds": 180_000 } } } }),
            })
            .collect();
        json!({ "data": { "me": { "library": { "tracks": { "totalCount": total, "items": items } } } } })
    }

    #[test]
    fn liked_songs_keep_unplayable_and_local_entries() {
        let p = parse_liked(&liked_fixture(0, 50, 120)).expect("page");
        assert_eq!((p.entries, p.total, p.items.len(), p.skipped.len()), (50, 120, 49, 1));
        assert!(p.items.iter().any(|t| t.title == "Locked Song" && t.artist == "Some Band" && t.duration == 201));
        assert!(p.items.iter().any(|t| t.title == "Late Night" && t.artist == "Café Band" && t.duration == 245));
        assert_eq!((p.skipped[0].title.as_str(), p.skipped[0].reason.as_str()), ("Pod 1", "Podcast episode"));
        assert!(parse_liked(&json!({ "data": { "me": null } })).is_err());
    }

    #[test]
    fn liked_songs_read_to_the_end_and_report_a_failed_page() {
        let w = futures::executor::block_on(walk(|o| async move { parse_liked(&liked_fixture(o, 50, 260)) }, MAX_TRACKS, &|_, _| {})).unwrap();
        assert_eq!((w.items.len() + w.skipped.len(), w.read, w.error.is_none()), (260, 260, true));
        let l = liked_of(w);
        assert_eq!((l.items.len(), l.total, l.skipped.len()), (259, 260, 1));
        // A page that keeps failing: what was read before it comes back, with the reason.
        let w = futures::executor::block_on(walk(
            |o| async move { if o >= 100 { Err("HTTP 502".to_string()) } else { parse_liked(&liked_fixture(o, 50, 260)) } },
            MAX_TRACKS,
            &|_, _| {},
        ))
        .unwrap();
        assert_eq!((w.read, w.error.as_deref()), (100, Some("HTTP 502")));
    }

    #[test]
    fn a_list_that_changes_while_read_is_flagged() {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let w = futures::executor::block_on(walk(
            |o| {
                // A song liked after the first page: every later offset moved by one.
                let total = if calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 { 120 } else { 121 };
                async move { parse_liked(&liked_fixture(o, 50, total)) }
            },
            MAX_TRACKS,
            &|_, _| {},
        ))
        .unwrap();
        assert!(w.changed);
    }

    #[test]
    fn retries_a_failing_page_query() {
        let n = std::sync::atomic::AtomicUsize::new(0);
        let r = tokio_test_block_on(with_retries(|| {
            let k = n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            async move { if k < 1 { Err("HTTP 503".to_string()) } else { Ok(json!({ "ok": k })) } }
        }));
        assert_eq!(r.unwrap()["ok"], 1);
        let r = tokio_test_block_on(with_retries(|| async { Err::<Value, _>("SIGNED_OUT: expired".to_string()) }));
        assert!(r.unwrap_err().contains("SIGNED_OUT"));
    }

    fn tokio_test_block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(f)
    }

    #[test]
    fn server_paging_smaller_than_asked_skips_nothing() {
        // Asked for 100, Spotify sends 25 a page: the old fixed 100-step read lost 75 of every 100.
        let w = walk_fixture(25, 260, None);
        assert_eq!((w.items.len() + w.skipped.len(), w.read), (260, 260));
    }

    #[test]
    fn a_failing_later_page_is_reported_not_hidden() {
        let w = walk_fixture(100, 450, Some(300));
        assert_eq!(w.read, 300);
        assert!(w.error.is_some());
        // The first page failing is an error.
        let r = futures::executor::block_on(walk(|_| async { Err::<Page, _>("down".to_string()) }, 10, &|_, _| {}));
        assert!(r.is_err());
    }

    #[test]
    fn contents_errors_name_the_kind() {
        let v = json!({ "data": { "playlistV2": { "__typename": "NotFound" } } });
        assert_eq!(parse_contents(&v).err().as_deref(), Some("NotFound"));
    }
}
