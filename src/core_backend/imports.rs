//! Playlist imports on the real core: `imports.fetch` (with a job id, so long lists report
//! reading progress), then `imports.run` (per-song `ImportProgress` events). The items read
//! are kept here by job until they are matched; the UI only sees titles and artists.

use crate::imports::{ImportLink, ImportPreview, ImportResult, ImportTrack, RowStatus};
use crate::model::Source;
use anyhow::anyhow;
use noxx_core::{Core, ImportOutcome};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

/// job -> the items `imports.run` gets.
static ITEMS: LazyLock<Mutex<HashMap<String, Value>>> = LazyLock::new(Default::default);

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").trim().to_string()
}

fn track(v: &Value) -> ImportTrack {
    ImportTrack { title: text(v, "title"), artist: text(v, "artist"), duration: v["duration"].as_u64().unwrap_or(0) }
}

fn source_label(s: &str) -> &'static str {
    match s {
        "spotify" => "Spotify",
        "apple" => "Apple Music",
        "youtube" => "YouTube",
        "ytmusic" => "YouTube Music",
        "soundcloud" => "SoundCloud",
        _ => "Import",
    }
}

/// The core's `{name, cover, source, total, partial, note, tracks, skipped}` as a preview.
pub(crate) fn preview_of(v: &Value) -> ImportPreview {
    let tracks: Vec<ImportTrack> = v["tracks"].as_array().map(|a| a.iter().map(track).collect()).unwrap_or_default();
    let skipped = v["skipped"]
        .as_array()
        .map(|a| a.iter().map(|x| (track(x), text(x, "reason"))).collect())
        .unwrap_or_default();
    let cover = text(v, "cover");
    ImportPreview {
        name: text(v, "name"),
        cover: (!cover.is_empty()).then_some(cover),
        source: source_label(&text(v, "source")).to_string(),
        total: v["total"].as_u64().unwrap_or(0) as usize,
        partial: v["partial"].as_bool().unwrap_or(false),
        note: text(v, "note"),
        tracks,
        skipped,
    }
}

/// The core's `spotify_web_likes` answer (`{likes, total, skipped, error?}`) as an import
/// list: entries that can't be looked up are listed as skipped with their reason, and a read
/// that stopped early says so in the note (what was read is still imported).
pub(crate) fn likes_list(r: &Value) -> anyhow::Result<Value> {
    let n = r["likes"].as_array().map_or(0, Vec::len);
    let skipped = r["skipped"].as_array().cloned().unwrap_or_default();
    if n == 0 {
        return Err(match r["error"].as_str() {
            Some(e) => anyhow!("Couldn't read your Liked songs on Spotify: {e}"),
            None if !skipped.is_empty() => anyhow!("None of your Liked songs on Spotify can be imported (podcast episodes only)."),
            None => anyhow!("Your Liked songs on Spotify look empty."),
        });
    }
    let total = r["total"].as_u64().map_or(n + skipped.len(), |t| t as usize);
    let read = n + skipped.len();
    let note = match r["error"].as_str() {
        Some(e) => format!("Spotify stopped answering after {read} of {total} Liked songs ({e}). Import again later to get the rest."),
        None if read < total => format!("Spotify returned {read} of {total} Liked songs."),
        None => String::new(),
    };
    Ok(serde_json::json!({
        "name": "Liked songs (Spotify)", "cover": "", "source": "spotify", "total": total,
        "partial": !note.is_empty(), "note": note,
        "tracks": r["likes"], "skipped": skipped,
    }))
}

pub async fn fetch(c: Arc<Core>, job: String, link: ImportLink) -> anyhow::Result<ImportPreview> {
    let v = match link {
        ImportLink::Url(url) => c.imports().fetch_job(&url, &job).await?,
        ImportLink::SpotifyLikes => likes_list(&c.imports().spotify_web_likes().await?)?,
    };
    let p = preview_of(&v);
    if p.tracks.is_empty() {
        return Err(anyhow!("No songs in that list can be imported."));
    }
    ITEMS.lock().unwrap().insert(job, v["tracks"].clone());
    Ok(p)
}

pub async fn run(c: Arc<Core>, job: String, name: String, target: Option<String>, prefer: String) -> anyhow::Result<ImportResult> {
    let items = ITEMS.lock().unwrap().remove(&job).ok_or_else(|| anyhow!("Read the list first"))?;
    let out = c.imports().run(&job, &name, items, target.as_deref(), &prefer).await?;
    Ok(result_of(&out))
}

pub(crate) fn result_of(out: &Value) -> ImportResult {
    let list = |k: &str| out[k].as_array().cloned().unwrap_or_default();
    ImportResult {
        playlist_id: text(out, "playlistId"),
        name: text(out, "name"),
        matched: out["matched"].as_u64().unwrap_or(0) as usize,
        added: out["added"].as_u64().unwrap_or(0) as usize,
        errors: out["errors"].as_u64().unwrap_or(0) as usize,
        common_error: text(out, "commonError"),
        duplicates: out["duplicates"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as usize)).collect()).unwrap_or_default(),
        cancelled: out["cancelled"].as_bool().unwrap_or(false),
        found: list("found")
            .iter()
            .filter_map(|x| {
                let i = x["index"].as_u64()? as usize;
                Some((i, status_of(ImportOutcome::Found { title: text(x, "title"), artist: text(x, "artist"), source: text(x, "source") })))
            })
            .collect(),
        missed: list("unmatched")
            .iter()
            .filter_map(|x| {
                let i = x["index"].as_u64()? as usize;
                let reason = text(x, "reason");
                Some((i, if x["failed"].as_bool() == Some(true) { RowStatus::Failed(reason) } else { RowStatus::Missed(reason) }))
            })
            .collect(),
    }
}

pub(crate) fn status_of(o: ImportOutcome) -> RowStatus {
    match o {
        ImportOutcome::Found { title, artist, source } => RowStatus::Found {
            title,
            artist,
            source: match source.as_str() {
                "youtube" => Source::YouTube,
                "ytmusic" => Source::YouTubeMusic,
                _ => Source::SoundCloud,
            },
        },
        ImportOutcome::NotFound => RowStatus::NotFound,
        ImportOutcome::Failed { error } => RowStatus::Failed(error),
        ImportOutcome::Skipped => RowStatus::Skipped("Not searched".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spotify_likes_list_keeps_skipped_and_partial_reads() {
        let r = json!({ "likes": [{ "title": "A", "artist": "X", "duration": 200 }], "total": 3,
            "skipped": [{ "title": "Pod 1", "artist": "", "reason": "Podcast episode" }], "error": "HTTP 502" });
        let p = preview_of(&likes_list(&r).unwrap());
        assert_eq!((p.tracks.len(), p.skipped.len(), p.total, p.partial), (1, 1, 3, true));
        assert_eq!(p.skipped[0].1, "Podcast episode");
        assert!(p.note.contains("2 of 3") && p.note.contains("HTTP 502"), "{}", p.note);
        let whole = json!({ "likes": [{ "title": "A", "artist": "X", "duration": 200 }], "total": 1, "skipped": [], "error": null });
        assert!(!preview_of(&likes_list(&whole).unwrap()).partial);
        assert!(likes_list(&json!({ "likes": [], "total": 0, "error": "HTTP 500" })).unwrap_err().to_string().contains("HTTP 500"));
    }

    #[test]
    fn preview_and_result_from_core_json() {
        let v = json!({ "name": "Road trip", "cover": "", "source": "spotify", "total": 3, "partial": false, "note": "",
            "tracks": [{ "title": "A", "artist": "X", "duration": 200 }, { "title": "B", "artist": "Y", "duration": 0 }],
            "skipped": [{ "title": "Home demo", "artist": "", "reason": "Local file on someone's computer" }] });
        let p = preview_of(&v);
        assert_eq!((p.name.as_str(), p.source.as_str(), p.tracks.len(), p.cover), ("Road trip", "Spotify", 2, None));
        assert_eq!(p.skipped[0].1, "Local file on someone's computer");
        let r = result_of(&json!({ "playlistId": "p1", "name": "Road trip", "matched": 2, "added": 2, "duplicates": [1], "errors": 0 }));
        assert_eq!((r.playlist_id.as_str(), r.matched, r.duplicates.clone(), r.cancelled), ("p1", 2, vec![1], false));
        // Every row is settled by the result, with the reason, even if no progress event came.
        let r = result_of(&json!({ "playlistId": "p1", "matched": 1, "duplicates": [],
            "found": [{ "index": 0, "title": "A", "artist": "X", "source": "ytmusic" }],
            "unmatched": [
                { "index": 1, "title": "B", "artist": "Y", "duration": 0, "reason": "Closest was “B” by Y, 40 s longer (another version?)", "failed": false },
                { "index": 2, "title": "C", "artist": "Z", "duration": 0, "reason": "Search failed: HTTP 429", "failed": true }] }));
        assert!(matches!(&r.found[0], (0, RowStatus::Found { source: Source::YouTubeMusic, .. })));
        assert_eq!(r.missed[0], (1, RowStatus::Missed("Closest was “B” by Y, 40 s longer (another version?)".into())));
        assert_eq!(r.missed[1], (2, RowStatus::Failed("Search failed: HTTP 429".into())));
        assert!(matches!(
            status_of(ImportOutcome::Found { title: "a".into(), artist: "b".into(), source: "ytmusic".into() }),
            RowStatus::Found { source: Source::YouTubeMusic, .. }
        ));
    }
}
