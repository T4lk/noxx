//! A typed view of a track for the UI and the stream resolver. The backend (and every JSON
//! file) keeps the Tauri app's `Track` (string `source`, seconds); `TrackInfo` converts both
//! ways without losing anything.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::soundcloud::Track;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// `source` "" or "soundcloud", numeric id.
    SoundCloud,
    /// `source` "youtube" (YouTube and YouTube Music), id `yt:<videoId>`.
    YouTube,
    /// `source` "local" / "file": a file on disk (`path`).
    Local,
    /// Anything else ("download", "spotify", "apple" import items...), kept verbatim.
    Other(String),
}

impl Source {
    pub fn parse(s: &str) -> Source {
        match s {
            "" | "soundcloud" => Source::SoundCloud,
            "youtube" | "ytm" | "ytmusic" => Source::YouTube,
            "local" | "file" => Source::Local,
            o => Source::Other(o.to_string()),
        }
    }

    /// The `source` string of `Track`.
    pub fn as_str(&self) -> &str {
        match self {
            Source::SoundCloud => "",
            Source::YouTube => "youtube",
            Source::Local => "local",
            Source::Other(s) => s,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackInfo {
    /// SoundCloud: numeric id; YouTube: `yt:<videoId>`; local: `local:<hash>`.
    pub id: String,
    pub source: Source,
    /// The exact `source` string of the original `Track` (round-trips "ytm", "file"...).
    #[serde(default)]
    pub source_raw: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub artwork_url: Option<String>,
    /// Web page of the track (SoundCloud permalink, youtube.com watch URL).
    pub permalink: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub artist_id: Option<String>,
    pub artist_url: Option<String>,
    /// File path for local / downloaded tracks.
    pub path: Option<PathBuf>,
    /// Genre / tags / title words (song radio keeps to this style).
    #[serde(default)]
    pub style: String,
}

fn opt(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

impl TrackInfo {
    /// YouTube video id (without the `yt:` prefix), when this is a YouTube track.
    pub fn youtube_id(&self) -> Option<&str> {
        if let Some(v) = self.id.strip_prefix("yt:") {
            return Some(v);
        }
        (self.source == Source::YouTube).then_some(self.id.as_str())
    }

    /// True for a SoundCloud track id (all digits).
    pub fn is_soundcloud(&self) -> bool {
        self.source == Source::SoundCloud && !self.id.is_empty() && self.id.bytes().all(|b| b.is_ascii_digit())
    }

    pub fn duration_secs(&self) -> u64 {
        (self.duration_ms + 500) / 1000
    }

    pub fn to_track(&self) -> Track {
        Track::from(self.clone())
    }
}

impl From<Track> for TrackInfo {
    fn from(t: Track) -> Self {
        TrackInfo {
            source: Source::parse(&t.source),
            source_raw: t.source.clone(),
            duration_ms: t.duration * 1000,
            artwork_url: opt(&t.artwork),
            permalink: opt(&t.url),
            album: None,
            genre: opt(&t.genre),
            artist_id: opt(&t.artist_id),
            artist_url: opt(&t.artist_url),
            path: opt(&t.path).map(PathBuf::from),
            style: t.style,
            id: t.id,
            title: t.title,
            artist: t.artist,
        }
    }
}

impl From<&Track> for TrackInfo {
    fn from(t: &Track) -> Self {
        TrackInfo::from(t.clone())
    }
}

impl From<TrackInfo> for Track {
    fn from(t: TrackInfo) -> Self {
        let source = if t.source_raw.is_empty() || Source::parse(&t.source_raw) != t.source { t.source.as_str().to_string() } else { t.source_raw };
        Track {
            id: t.id,
            title: t.title,
            artist: t.artist,
            duration: (t.duration_ms + 500) / 1000,
            artwork: t.artwork_url.unwrap_or_default(),
            url: t.permalink.unwrap_or_default(),
            artist_id: t.artist_id.unwrap_or_default(),
            artist_url: t.artist_url.unwrap_or_default(),
            genre: t.genre.unwrap_or_default(),
            style: t.style,
            source,
            path: t.path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }
}

impl From<crate::features::localfiles::LocalTrack> for TrackInfo {
    fn from(l: crate::features::localfiles::LocalTrack) -> Self {
        TrackInfo {
            id: l.id,
            source: Source::Local,
            source_raw: "local".into(),
            title: l.title,
            artist: l.artist,
            duration_ms: l.duration * 1000,
            artwork_url: opt(&l.cover),
            permalink: None,
            album: opt(&l.album),
            genre: opt(&l.genre),
            artist_id: None,
            artist_url: None,
            path: opt(&l.path).map(PathBuf::from),
            style: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_info_round_trips() {
        let t: Track = serde_json::from_value(serde_json::json!({
            "id": "yt:dQw4w9WgXcQ", "title": "T", "artist": "A", "duration": 213, "artwork": "https://i/x.jpg",
            "url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "source": "youtube"
        }))
        .unwrap();
        let i = TrackInfo::from(&t);
        assert_eq!(i.source, Source::YouTube);
        assert_eq!(i.youtube_id(), Some("dQw4w9WgXcQ"));
        assert_eq!(i.duration_ms, 213_000);
        assert_eq!(Track::from(i), t);
        let sc: Track = serde_json::from_value(serde_json::json!({ "id": "123", "title": "x", "artist": "y", "duration": 1, "artwork": "", "url": "" })).unwrap();
        let i = TrackInfo::from(&sc);
        assert!(i.is_soundcloud() && i.artwork_url.is_none());
        assert_eq!(Track::from(i), sc);
        assert_eq!(Source::parse("file"), Source::Local);
        assert_eq!(Source::parse("spotify"), Source::Other("spotify".into()));
    }
}
