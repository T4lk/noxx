//! Stream resolution and byte sources for the audio engine.
//!
//! `Core::resolve` follows the webview player's resolver order: downloads → song cache (pref
//! `songCache`) → local file → YouTube (InnerTube, itag 140 AAC; Opus formats are skipped) →
//! SoundCloud progressive → SoundCloud HLS (encrypted, snipped and Opus transcodings are
//! skipped) → for SoundCloud tracks SoundCloud refuses, the same song on YouTube.
//!
//! `Core::open_stream` turns the result into a **blocking** `Read + Seek` for symphonia:
//! files directly, HTTP through ranged chunked requests with retries and the dead-link swap of
//! the old localhost proxy (`http.rs`), HLS by fetching segments in order (`hls.rs`). Call it
//! from the audio thread (not from inside the core's runtime).

mod hls;
mod http;

use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;

use crate::track::{Source, TrackInfo};
use crate::Core;

pub use hls::HlsReader;
pub use http::HttpReader;

pub trait ReadSeek: Read + Seek + Send + Sync {}
impl<T: Read + Seek + Send + Sync> ReadSeek for T {}

/// How to refresh an HTTP link that died mid-stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refresh {
    /// googlevideo link: swap in another for the same video (yt-dlp, same itag), like the proxy.
    YouTube { video_id: String, method: String },
    /// SoundCloud progressive link (expires after a while): resolve the track again.
    SoundCloud { track_id: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedStream {
    File(PathBuf),
    Http {
        url: String,
        headers: Vec<(String, String)>,
        ext_hint: Option<String>,
        /// Total size when known up front (YouTube `clen`).
        len: Option<u64>,
        refresh: Option<Refresh>,
    },
    Hls {
        /// Master or media playlist.
        url: String,
        /// SoundCloud preset (e.g. `aac_160k`, `mp3_0_0`).
        preset: String,
        headers: Vec<(String, String)>,
    },
}

impl ResolvedStream {
    pub fn ext_hint(&self) -> Option<String> {
        match self {
            ResolvedStream::File(p) => p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()),
            ResolvedStream::Http { ext_hint, .. } => ext_hint.clone(),
            ResolvedStream::Hls { preset, .. } => Some(if preset.contains("mp3") { "mp3".into() } else { "m4a".into() }),
        }
    }
}

pub struct CoreStream {
    pub reader: Box<dyn ReadSeek>,
    pub len: Option<u64>,
    pub ext_hint: Option<String>,
    pub seekable: bool,
    /// Where the stream starts in the song, in seconds (an HLS stream opened at a position
    /// starts with the segment holding it). Its timestamps begin at 0 there.
    pub starts_at: f64,
}

impl std::fmt::Debug for CoreStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreStream").field("len", &self.len).field("ext_hint", &self.ext_hint).field("seekable", &self.seekable).finish()
    }
}

/// Where a resolved stream came from (for toasts / diagnostics).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Downloaded,
    Cached,
    LocalFile,
    YouTube,
    SoundCloud,
    /// SoundCloud refused the track; the same song plays from YouTube ("Not playable on
    /// SoundCloud, playing it from YouTube instead").
    YouTubeFallback,
}

#[derive(Debug, Clone)]
pub struct Resolution {
    pub stream: ResolvedStream,
    pub via: Via,
    /// SoundCloud preset / YouTube itag, for diagnostics.
    pub detail: String,
    /// The YouTube stand-in when `via` is `YouTubeFallback`.
    pub alt: Option<TrackInfo>,
}

/// Errors on which the webview player retried a SoundCloud track from YouTube.
fn sc_refused(msg: &str) -> bool {
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?i)no playable stream|go\+|subscription|preview|snippet|not available|geo|blocked|region|403|404").unwrap()
    });
    RE.is_match(msg)
}

/// Formats the GPUI player can't decode (no Opus decoder yet).
fn undecodable(path: &Path) -> bool {
    matches!(path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref(), Some("webm" | "opus"))
}

fn youtube_headers() -> Vec<(String, String)> {
    vec![("User-Agent".into(), crate::features::youtube::innertube::BROWSER_UA.into()), ("Accept-Encoding".into(), "identity".into())]
}

fn soundcloud_headers() -> Vec<(String, String)> {
    vec![("User-Agent".into(), crate::soundcloud::USER_AGENT.into()), ("Referer".into(), "https://soundcloud.com/".into())]
}

fn ext_of_mime(mime: &str) -> Option<String> {
    let m = mime.to_ascii_lowercase();
    Some(
        if m.contains("mp4") || m.contains("m4a") {
            "m4a"
        } else if m.contains("webm") {
            "webm"
        } else if m.contains("mpeg") {
            "mp3"
        } else {
            return None;
        }
        .into(),
    )
}

impl Core {
    /// Resolves `track` to something playable (see the module docs for the order).
    pub async fn resolve_stream(&self, track: &TrackInfo) -> Result<ResolvedStream> {
        Ok(self.resolve(track, false).await?.stream)
    }

    /// `resolve_stream` with details. `fresh` drops cached links first (after a playback error).
    pub async fn resolve(&self, track: &TrackInfo, fresh: bool) -> Result<Resolution> {
        let core = self.arc();
        let track = track.clone();
        self.run(async move { resolve_inner(&core, &track, fresh).await }).await
    }

    /// Opens a resolved stream as a blocking reader. Call from the audio thread.
    pub fn open_stream(&self, s: &ResolvedStream) -> Result<CoreStream> {
        self.open_stream_at(s, 0.0)
    }

    /// `open_stream` for playing from `start` seconds: a stream that can't seek (HLS) starts
    /// from the segment holding it (see `CoreStream::starts_at`); others start at 0.
    pub fn open_stream_at(&self, s: &ResolvedStream, start: f64) -> Result<CoreStream> {
        match s {
            ResolvedStream::File(p) => {
                let f = std::fs::File::open(p).with_context(|| format!("open {}", p.display()))?;
                let len = f.metadata().ok().map(|m| m.len());
                Ok(CoreStream { reader: Box::new(f), len, ext_hint: s.ext_hint(), seekable: true, starts_at: 0.0 })
            }
            ResolvedStream::Http { url, headers, ext_hint, len, refresh } => {
                let r = HttpReader::open(self.arc(), url.clone(), headers.clone(), *len, refresh.clone())?;
                let len = r.len();
                Ok(CoreStream { seekable: len.is_some(), len, ext_hint: ext_hint.clone(), reader: Box::new(r), starts_at: 0.0 })
            }
            ResolvedStream::Hls { url, headers, .. } => {
                let (r, starts_at) = HlsReader::open_at(self.arc(), url, headers.clone(), start)?;
                let ext = r.ext_hint().map(String::from).or_else(|| s.ext_hint());
                Ok(CoreStream { reader: Box::new(r), len: None, ext_hint: ext, seekable: false, starts_at })
            }
        }
    }
}

async fn resolve_inner(core: &Arc<Core>, track: &TrackInfo, fresh: bool) -> Result<Resolution> {
    let id = track.id.as_str();
    let file = |p: PathBuf, via: Via| Resolution { stream: ResolvedStream::File(p), via, detail: String::new(), alt: None };
    // 1. downloads, 2. song cache, 3. local file. `fresh`: playback just failed, and a damaged
    // file would only fail again.
    if !id.is_empty() && !fresh {
        let c = core.clone();
        let key = id.to_string();
        let song_cache = core.prefs.with(|p| p.song_cache);
        let found = tokio::task::spawn_blocking(move || {
            if let Some((p, _)) = crate::features::downloads::lookup(&c, &key).filter(|(p, _)| !undecodable(p)) {
                return Some((p, Via::Downloaded));
            }
            if song_cache {
                if let Some((p, _)) = crate::features::audiocache::lookup(&c, &key).filter(|(p, _)| !undecodable(p)) {
                    return Some((p, Via::Cached));
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        if let Some((p, via)) = found {
            return Ok(file(p, via));
        }
    }
    if track.source == Source::Local || (track.path.is_some() && !fresh) {
        if let Some(p) = track.path.as_ref().filter(|p| p.is_file()) {
            return Ok(file(p.clone(), Via::LocalFile));
        }
        if track.source == Source::Local {
            bail!("The file isn't there any more: {}", track.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
        }
    }
    // 4. YouTube
    if let Some(vid) = track.youtube_id() {
        return youtube(core, vid, fresh, Via::YouTube, None).await;
    }
    // 5./6. SoundCloud progressive, then HLS (ranked inside `sc.stream`)
    if !track.is_soundcloud() {
        bail!("Don't know how to play this track ({:?})", track.source);
    }
    if fresh {
        core.sc.forget_stream(id);
        fallbacks().lock().unwrap().remove(id);
    }
    // SoundCloud refused this one a moment ago: straight to its YouTube stand-in (skipping
    // the track lookup and the YouTube search; the stand-in's link is cached too).
    let known = fallbacks().lock().unwrap().get(id).filter(|(at, _)| at.elapsed() < FALLBACK_TTL).map(|(_, alt)| alt.clone());
    if let Some(info) = known {
        if let Some(vid) = info.youtube_id().map(str::to_string) {
            return youtube(core, &vid, fresh, Via::YouTubeFallback, Some(info)).await;
        }
    }
    match core.sc.stream(id).await {
        Ok(info) => {
            let stream = if info.protocol == "hls" {
                ResolvedStream::Hls { url: info.url, preset: info.preset.clone(), headers: soundcloud_headers() }
            } else {
                let ext = if info.preset.contains("mp3") { Some("mp3".to_string()) } else if info.preset.contains("aac") { Some("m4a".into()) } else { None };
                ResolvedStream::Http { url: info.url, headers: soundcloud_headers(), ext_hint: ext, len: None, refresh: Some(Refresh::SoundCloud { track_id: id.to_string() }) }
            };
            Ok(Resolution { stream, via: Via::SoundCloud, detail: info.preset, alt: None })
        }
        Err(e) => {
            let msg = e.to_string();
            if !sc_refused(&msg) {
                return Err(anyhow!(msg));
            }
            // SoundCloud→YouTube fallback (system.js): the same song from YouTube Music / YouTube.
            let alt = crate::features::imports::youtube_alt(&core.sc, &track.title, &track.artist, track.duration_secs())
                .await
                .map_err(|e| anyhow!("{msg} (looking for it on YouTube failed: {e})"))?;
            let Some(alt) = alt else { bail!("{msg} (no YouTube match either)") };
            let info = TrackInfo::from(&alt);
            let vid = info.youtube_id().map(str::to_string).ok_or_else(|| anyhow!("{msg}"))?;
            {
                let mut f = fallbacks().lock().unwrap();
                if f.len() > 500 {
                    f.retain(|_, (at, _)| at.elapsed() < FALLBACK_TTL);
                }
                f.insert(id.to_string(), (std::time::Instant::now(), info.clone()));
            }
            youtube(core, &vid, fresh, Via::YouTubeFallback, Some(info)).await
        }
    }
}

/// SoundCloud ids SoundCloud refused, with the YouTube track that plays instead.
type Fallbacks = std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, TrackInfo)>>;
// Short: signing in to Go+ makes the SoundCloud stream playable again.
const FALLBACK_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 60);

fn fallbacks() -> &'static Fallbacks {
    static F: std::sync::OnceLock<Fallbacks> = std::sync::OnceLock::new();
    F.get_or_init(Default::default)
}

async fn youtube(core: &Arc<Core>, vid: &str, fresh: bool, via: Via, alt: Option<TrackInfo>) -> Result<Resolution> {
    let s = core.yt.stream(vid, fresh).await.map_err(|e| anyhow!(e))?;
    if crate::features::youtube::innertube::is_opus(&s.mime) {
        bail!("Only an Opus stream is available for this video (not supported yet)");
    }
    let detail = format!("{} itag {:?}", s.method, s.itag);
    Ok(Resolution {
        stream: ResolvedStream::Http {
            ext_hint: ext_of_mime(&s.mime).or_else(|| Some("m4a".into())),
            url: s.url,
            headers: youtube_headers(),
            len: s.clen,
            refresh: Some(Refresh::YouTube { video_id: vid.to_string(), method: s.method.to_string() }),
        },
        via,
        detail,
        alt,
    })
}

/// Runs a future on the core runtime from a blocking (non-runtime) thread. From inside the
/// runtime it hops to a scoped helper thread instead of panicking.
pub(crate) fn block_on<F: std::future::Future + Send>(core: &Core, fut: F) -> F::Output
where
    F::Output: Send,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| s.spawn(|| core.rt.block_on(fut)).join().expect("stream helper thread"))
    } else {
        core.rt.block_on(fut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_fall_back_to_youtube() {
        assert!(sc_refused("This track needs a SoundCloud Go+ subscription."));
        assert!(sc_refused("No playable stream for this track."));
        assert!(sc_refused("This track is region-locked on SoundCloud."));
        assert!(sc_refused("SoundCloud answered 404"));
        assert!(!sc_refused("Could not reach soundcloud.com: timeout"));
        assert!(undecodable(Path::new("/x/a.webm")) && !undecodable(Path::new("/x/a.m4a")));
        assert_eq!(ext_of_mime("audio/mp4"), Some("m4a".into()));
        assert_eq!(ResolvedStream::Hls { url: String::new(), preset: "mp3_0_0".into(), headers: vec![] }.ext_hint(), Some("mp3".into()));
    }
}
