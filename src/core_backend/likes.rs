//! Likes from other services, on the real core: the signed-in Spotify account's Liked songs
//! (the same reader as Settings > Integrations > "Import Liked songs"), kept in
//! `spotify-likes.json` in the data folder so the Likes page shows them at once, and played
//! through the import matcher's "alt" search (YouTube Music first, then YouTube). Each match is
//! remembered in the same file.
//!
//! The file holds titles, artists, lengths and matched tracks only, never the sign-in.

use crate::integrations::SpotifyInfo;
use crate::model::{LikeInfo, LikeSource, Source, TrackRow};
use anyhow::anyhow;
use noxx_core::{Core, LibraryData, Track};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const FILE: &str = "spotify-likes.json";

/// One writer at a time (a refresh and a match can finish together).
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Cache {
    /// Newest like first, as Spotify lists them.
    pub items: Vec<Entry>,
    /// Unix ms of the last successful read.
    pub fetched_at: u64,
    /// `sp:` key -> the playable track it was matched to.
    pub matched: HashMap<String, Track>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub title: String,
    pub artist: String,
    /// Seconds.
    pub duration: u64,
    /// Spotify's album cover ("" in caches written before covers were kept).
    pub artwork: String,
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub fn load(dir: &Path) -> Cache {
    std::fs::read(path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(dir: &Path, c: &Cache) {
    let p = path(dir);
    let tmp = p.with_extension("json.tmp");
    match serde_json::to_vec(c) {
        Ok(b) => {
            if let Err(e) = std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, &p)) {
                log::warn!("save {FILE}: {e}");
            }
        }
        Err(e) => log::warn!("{FILE}: {e}"),
    }
}

fn forget(dir: &Path) {
    let _g = LOCK.lock().unwrap();
    let _ = std::fs::remove_file(path(dir));
}

/// The `sp:` key of each entry, None for a repeat of an entry above (the same song twice).
///
/// [`crate::likes::spotify_key`] folds "(Live)", "(Acoustic)", "- Remastered" and featured
/// artists away, so different recordings of one song ("Song" and "Song (Acoustic)") share it;
/// they used to collapse into one row and the other song vanished from Likes. Now one of
/// them keeps the plain key (the one with the shortest title, so it doesn't depend on the
/// list's order) and the others get a key of their own from their full title and length.
pub fn keys(items: &[Entry]) -> Vec<Option<String>> {
    let base: Vec<String> = items.iter().map(|e| crate::likes::spotify_key(&e.title, &e.artist)).collect();
    let ident = |e: &Entry| (e.title.trim().to_lowercase(), e.artist.trim().to_lowercase());
    // Per base key: the distinct songs (full title, artist, length) that share it.
    let mut songs: HashMap<&str, Vec<&Entry>> = HashMap::new();
    let same = |a: &Entry, b: &Entry| ident(a) == ident(b) && a.duration.abs_diff(b.duration) <= 3;
    for (e, k) in items.iter().zip(&base) {
        if e.title.trim().is_empty() {
            continue;
        }
        let v = songs.entry(k.as_str()).or_default();
        if !v.iter().any(|o| same(o, e)) {
            v.push(e);
        }
    }
    let owner = |k: &str| songs.get(k).and_then(|v| v.iter().min_by_key(|e| (e.title.trim().len(), e.duration, e.title.clone())).copied());
    let mut seen: Vec<(String, &Entry)> = Vec::new();
    items
        .iter()
        .zip(&base)
        .map(|(e, k)| {
            if e.title.trim().is_empty() || seen.iter().any(|(sk, o)| sk == k && same(o, e)) {
                return None;
            }
            seen.push((k.clone(), e));
            let plain = owner(k).is_none_or(|o| same(o, e));
            Some(if plain { k.clone() } else { variant_key(k, e) })
        })
        .collect()
}

/// The key of a song whose plain key another recording has.
fn variant_key(base: &str, e: &Entry) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in format!("{base}|{}|{}|{}", e.title.trim().to_lowercase(), e.artist.trim().to_lowercase(), e.duration).bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("sp:{h:016x}")
}

/// The Spotify list as rows (matched ones borrow their match's cover).
pub fn rows(c: &Cache) -> Vec<TrackRow> {
    c.items
        .iter()
        .zip(keys(&c.items))
        .filter_map(|(e, key)| {
            let key = key?;
            // Spotify's own cover, else the matched track's.
            let art = Some(e.artwork.trim())
                .filter(|a| !a.is_empty())
                .or_else(|| c.matched.get(&key).map(|t| t.artwork.trim()).filter(|a| !a.is_empty()))
                .map(String::from);
            Some(TrackRow {
                key,
                title: e.title.clone(),
                artist: e.artist.clone(),
                duration_ms: e.duration * 1000,
                artwork: art,
                source: Source::Spotify,
                liked: true,
                ..Default::default()
            })
        })
        .collect()
}

/// A new read of the list against the cached one. A read that stopped early (`partial`)
/// keeps the cached songs it didn't get to, after the new ones, instead of dropping them.
pub fn merged_items(old: &[Entry], new: Vec<Entry>, partial: bool) -> Vec<Entry> {
    if !partial {
        return new;
    }
    let have: HashSet<(String, String, u64)> = new.iter().map(|e| (e.title.to_lowercase(), e.artist.to_lowercase(), e.duration)).collect();
    let mut out = new;
    out.extend(old.iter().filter(|e| !have.contains(&(e.title.to_lowercase(), e.artist.to_lowercase(), e.duration))).cloned());
    out
}

/// Gives Spotify entries (`sp:` ids) without a cover the one the cache holds: sessions saved
/// before covers were kept would otherwise come back without art on every launch.
pub fn fill_art<'a>(c: &Cache, tracks: impl IntoIterator<Item = &'a mut Track>) {
    let art: HashMap<String, String> = rows(c).into_iter().filter_map(|r| Some((r.key, r.artwork?))).collect();
    if art.is_empty() {
        return;
    }
    for t in tracks {
        if t.id.starts_with("sp:") && t.artwork.trim().is_empty() {
            if let Some(a) = art.get(&t.id) {
                t.artwork = a.clone();
            }
        }
    }
}

/// Parses the core's `spotify_web_likes` answer (`{likes: [{title, artist, duration}], total}`).
pub fn entries(v: &serde_json::Value) -> Vec<Entry> {
    v["likes"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| serde_json::from_value::<Entry>(x.clone()).ok()).filter(|e| !e.title.trim().is_empty()).collect())
        .unwrap_or_default()
}

/// What the Likes page gets: the Spotify list and whether an account is signed in.
pub struct SpotifyLikes {
    pub rows: Vec<TrackRow>,
    pub connected: bool,
}

/// The cached list; with `refresh`, read from Spotify first (signed out: the cache is dropped).
pub async fn spotify_likes(c: Arc<Core>, refresh: bool) -> anyhow::Result<SpotifyLikes> {
    let dir = c.data_dir().to_path_buf();
    let status = c.imports().spotify_web_status(false).await?;
    let connected = SpotifyInfo::from_json(&status, false).signed_in();
    if !connected {
        forget(&dir);
        return Ok(SpotifyLikes { rows: Vec::new(), connected });
    }
    if refresh {
        let v = c.imports().spotify_web_likes().await?;
        let items = entries(&v);
        let partial = v["error"].is_string();
        if let Some(e) = v["error"].as_str() {
            log::warn!("spotify likes: read stopped early ({e}); keeping the songs it didn't reach");
        }
        let _g = LOCK.lock().unwrap();
        let mut cache = load(&dir);
        // Never wipe the list on an empty answer (like the SoundCloud sync).
        if !items.is_empty() || cache.items.is_empty() {
            let items = merged_items(&cache.items, items, partial);
            let keep: HashSet<String> = keys(&items).into_iter().flatten().collect();
            cache.matched.retain(|k, _| keep.contains(k));
            cache.items = items;
        }
        cache.fetched_at = now_ms();
        save(&dir, &cache);
        return Ok(SpotifyLikes { rows: rows(&cache), connected });
    }
    Ok(SpotifyLikes { rows: rows(&load(&dir)), connected })
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A Spotify entry (`sp:` id) -> the track that plays it: the remembered match, or a new
/// search ("alt": YouTube Music, then YouTube), remembered for next time.
pub async fn playable(core: &Arc<Core>, t: &Track) -> anyhow::Result<Track> {
    let dir = core.data_dir().to_path_buf();
    if let Some(m) = load(&dir).matched.get(&t.id) {
        return Ok(m.clone());
    }
    let found = core
        .imports()
        .alt(&t.title, &t.artist, t.duration)
        .await?
        .ok_or_else(|| anyhow!("Couldn't find “{}” to play", t.title))?;
    {
        let _g = LOCK.lock().unwrap();
        let mut cache = load(&dir);
        if keys(&cache.items).iter().flatten().any(|k| *k == t.id) {
            cache.matched.insert(t.id.clone(), found.clone());
            save(&dir, &cache);
        }
    }
    Ok(found)
}

/// Where each favorite comes from: a synced SoundCloud like, or noxx only (the Tauri app's
/// `syncedLikeIds` split), and when it was liked.
pub fn like_info(data: &LibraryData, key_of: impl Fn(&Track) -> String) -> HashMap<String, LikeInfo> {
    let synced: HashSet<&str> = data.synced_like_ids.iter().map(String::as_str).collect();
    data.favorites
        .iter()
        .map(|t| {
            let source = if synced.contains(t.id.as_str()) { LikeSource::SoundCloud } else { LikeSource::Noxx };
            (key_of(t), LikeInfo { source, liked_at: data.liked_at.get(&t.id).copied().filter(|&at| at > 0) })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("noxx-likes-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn track(id: &str, artwork: &str) -> Track {
        serde_json::from_value(json!({ "id": id, "title": "T", "artist": "A", "duration": 1, "artwork": artwork, "url": "" })).unwrap()
    }

    #[test]
    fn cache_round_trip_and_rows() {
        let d = temp_dir("cache");
        let v = json!({ "likes": [
            { "title": "One More Time", "artist": "Daft Punk", "duration": 320 },
            { "title": "", "artist": "Nobody", "duration": 1 },
            { "title": "One More Time", "artist": "Daft Punk", "duration": 320 },
            { "title": "Halo", "artist": "Beyoncé", "duration": 261 }
        ], "total": 4 });
        let mut c = Cache { items: entries(&v), fetched_at: 1, ..Default::default() };
        assert_eq!(c.items.len(), 3);
        let k = crate::likes::spotify_key("Halo", "Beyoncé");
        c.matched.insert(k.clone(), track("yt:abc", "https://i/cover.jpg"));
        save(&d, &c);
        let back = load(&d);
        assert_eq!(back, c);
        let r = rows(&back);
        assert_eq!(r.len(), 2, "the duplicate is dropped");
        assert_eq!(r[0].title, "One More Time");
        assert_eq!(r[0].duration_ms, 320_000);
        assert!(r.iter().all(|t| t.source == Source::Spotify && t.liked && t.key.starts_with("sp:")));
        assert_eq!(r[1].key, k);
        assert_eq!(r[1].artwork.as_deref(), Some("https://i/cover.jpg"));
        forget(&d);
        assert!(load(&d).items.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn fill_art_restores_spotify_covers_only() {
        let k = crate::likes::spotify_key("Halo", "Beyoncé");
        let c = Cache {
            items: vec![Entry { title: "Halo".into(), artist: "Beyoncé".into(), duration: 261, artwork: "https://i/sp.jpg".into() }],
            ..Default::default()
        };
        let mut v = vec![track(&k, ""), track("sp:other", ""), track("123", ""), {
            let mut t = track(&k, "https://i/keep.jpg");
            t.title = "kept".into();
            t
        }];
        fill_art(&c, v.iter_mut());
        assert_eq!(v[0].artwork, "https://i/sp.jpg");
        assert_eq!(v[1].artwork, "", "not in the cache");
        assert_eq!(v[2].artwork, "", "not a Spotify entry");
        assert_eq!(v[3].artwork, "https://i/keep.jpg", "an existing cover stays");
    }

    #[test]
    fn favorites_split_by_synced_ids() {
        let data = LibraryData {
            favorites: vec![track("1", ""), track("yt:x", ""), track("2", "")],
            synced_like_ids: vec!["1".into()],
            liked_at: [("1".to_string(), 50i64), ("yt:x".to_string(), 0)].into_iter().collect(),
            ..Default::default()
        };
        let info = like_info(&data, |t| if t.id.contains(':') { t.id.clone() } else { format!("sc:{}", t.id) });
        assert_eq!(info["sc:1"], LikeInfo { source: LikeSource::SoundCloud, liked_at: Some(50) });
        assert_eq!(info["yt:x"], LikeInfo { source: LikeSource::Noxx, liked_at: None });
        // A SoundCloud track hearted while signed out is a noxx like (as in the Tauri app).
        assert_eq!(info["sc:2"].source, LikeSource::Noxx);
    }

    fn e(title: &str, artist: &str, duration: u64) -> Entry {
        Entry { title: title.into(), artist: artist.into(), duration, artwork: String::new() }
    }

    #[test]
    fn different_recordings_with_one_plain_key_all_show() {
        // "Song (Acoustic)" and "Song - Live" fold to the same plain key as "Song": they used to
        // be dropped from Likes as duplicates.
        let items = vec![e("Song (Acoustic)", "Band", 190), e("Song", "Band", 200), e("Song - Live", "Band", 260), e("Song", "Band", 200), e("Other", "Band", 100)];
        let c = Cache { items: items.clone(), ..Default::default() };
        let r = rows(&c);
        assert_eq!(r.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Song (Acoustic)", "Song", "Song - Live", "Other"]);
        let ks: HashSet<&str> = r.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(ks.len(), 4, "every song has its own key");
        // The plain song keeps the plain key, whatever the order.
        let plain = crate::likes::spotify_key("Song", "Band");
        assert_eq!(r[1].key, plain);
        let mut rev = items;
        rev.reverse();
        let r2 = rows(&Cache { items: rev, ..Default::default() });
        let by_title = |rs: &[TrackRow], t: &str| rs.iter().find(|x| x.title == t).unwrap().key.clone();
        for t in ["Song", "Song (Acoustic)", "Song - Live", "Other"] {
            assert_eq!(by_title(&r, t), by_title(&r2, t), "{t} keeps its key");
        }
    }

    #[test]
    fn a_partial_read_keeps_the_songs_it_did_not_reach() {
        let old = vec![e("A", "X", 1), e("B", "Y", 2), e("C", "Z", 3)];
        let new = vec![e("New", "N", 4), e("A", "X", 1)];
        assert_eq!(merged_items(&old, new.clone(), false), new);
        let m = merged_items(&old, new, true);
        assert_eq!(m.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["New", "A", "B", "C"]);
    }
}
