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

/// The Spotify list as rows (matched ones borrow their match's cover).
pub fn rows(c: &Cache) -> Vec<TrackRow> {
    let mut seen = HashSet::new();
    c.items
        .iter()
        .filter(|e| !e.title.trim().is_empty())
        .filter_map(|e| {
            let key = crate::likes::spotify_key(&e.title, &e.artist);
            if !seen.insert(key.clone()) {
                return None;
            }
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
        let _g = LOCK.lock().unwrap();
        let mut cache = load(&dir);
        // Never wipe the list on an empty answer (like the SoundCloud sync).
        if !items.is_empty() || cache.items.is_empty() {
            let keep: HashSet<String> = items.iter().map(|e| crate::likes::spotify_key(&e.title, &e.artist)).collect();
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
        if cache.items.iter().any(|e| crate::likes::spotify_key(&e.title, &e.artist) == t.id) {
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
}
