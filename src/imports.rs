//! Playlist imports (imports.js): paste one or more links (or pick the signed-in Spotify
//! account's Liked songs), the backend reads each list, then matches every song to a
//! playable track and saves a local playlist. Progress comes from the core per song
//! (`BackendEvent::ImportStep`), so the dialog shows found / not found / skipped live.
//!
//! The job lives in `AppState`, so closing the dialog doesn't stop it; the dialog
//! (`ui/import_dialog.rs`) only draws it.

use crate::app_state::{AppState, BackendEvent, Load};
use crate::model::Source;
use gpui_kit::*;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Where a list comes from (the Settings › Integrations rows, and what a link looks like).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportSource {
    Spotify,
    SpotifyLikes,
    YouTube,
    YouTubeMusic,
    SoundCloud,
    Apple,
}

impl ImportSource {
    pub const LINKS: [ImportSource; 5] = [
        ImportSource::Spotify,
        ImportSource::YouTube,
        ImportSource::YouTubeMusic,
        ImportSource::SoundCloud,
        ImportSource::Apple,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ImportSource::Spotify => "Spotify",
            ImportSource::SpotifyLikes => "Spotify Liked songs",
            ImportSource::YouTube => "YouTube",
            ImportSource::YouTubeMusic => "YouTube Music",
            ImportSource::SoundCloud => "SoundCloud",
            ImportSource::Apple => "Apple Music",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            ImportSource::Spotify | ImportSource::SpotifyLikes => "Spotify playlist, album or track link",
            ImportSource::YouTube => "YouTube playlist link",
            ImportSource::YouTubeMusic => "YouTube Music playlist link",
            ImportSource::SoundCloud => "SoundCloud playlist (set) link",
            ImportSource::Apple => "Apple Music playlist or album link",
        }
    }

    /// What a pasted link is, from its host (None: not a link noxx can import).
    pub fn detect(link: &str) -> Option<ImportSource> {
        let l = link.trim().to_lowercase();
        if l.starts_with("spotify:") {
            return Some(ImportSource::Spotify);
        }
        let host = l
            .split("://")
            .nth(1)
            .unwrap_or(&l)
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .trim_start_matches("www.")
            .trim_start_matches("m.")
            .to_string();
        match host.as_str() {
            "open.spotify.com" | "play.spotify.com" | "spotify.link" => Some(ImportSource::Spotify),
            "music.youtube.com" => Some(ImportSource::YouTubeMusic),
            "youtube.com" | "youtu.be" => Some(ImportSource::YouTube),
            "soundcloud.com" | "on.soundcloud.com" | "snd.sc" => Some(ImportSource::SoundCloud),
            "music.apple.com" | "embed.music.apple.com" => Some(ImportSource::Apple),
            _ => None,
        }
    }
}

/// The links in what the user pasted (spaces, commas or new lines between them).
pub fn split_links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in text.split(|c: char| c.is_whitespace() || c == ',') {
        let l = l.trim();
        if !l.is_empty() && !out.iter().any(|o| o == l) {
            out.push(l.to_string());
        }
    }
    out
}

/// What the backend should read.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportLink {
    Url(String),
    SpotifyLikes,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportTrack {
    pub title: String,
    pub artist: String,
    /// Seconds (0 = unknown).
    pub duration: u64,
}

/// A list the backend has read, ready to match.
#[derive(Clone, Debug, Default)]
// Some fields only travel with the job (logs, tests, the backend's answer).
#[allow(dead_code)]
pub struct ImportPreview {
    pub name: String,
    pub cover: Option<String>,
    /// "Spotify", "YouTube", ...
    pub source: String,
    /// How many songs the service says the list has (importable ones).
    pub total: usize,
    pub partial: bool,
    pub note: String,
    pub tracks: Vec<ImportTrack>,
    /// Entries that can't be imported (local files, removed songs) and why.
    pub skipped: Vec<(ImportTrack, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RowStatus {
    /// Not looked up yet.
    Pending,
    Found { title: String, artist: String, source: Source },
    NotFound,
    /// Searched, nothing was the same song: why (the closest result that was refused).
    Missed(String),
    /// A search failed (network, rate limit) and nothing was found, even on a retry.
    Failed(String),
    /// Not searched: can't be imported, or the import stopped first.
    Skipped(String),
    /// Matched a song that is already in the list.
    Duplicate,
}

impl RowStatus {
    pub fn is_found(&self) -> bool {
        matches!(self, RowStatus::Found { .. })
    }
    pub fn is_missing(&self) -> bool {
        matches!(self, RowStatus::NotFound | RowStatus::Missed(_) | RowStatus::Failed(_))
    }
    pub fn is_skipped(&self) -> bool {
        matches!(self, RowStatus::Skipped(_) | RowStatus::Duplicate)
    }
}

#[derive(Clone, Debug)]
pub struct ImportRow {
    pub track: ImportTrack,
    pub status: RowStatus,
}

/// The backend's answer when a list is done.
#[derive(Clone, Debug, Default)]
// Some fields only travel with the job (logs, tests, the backend's answer).
#[allow(dead_code)]
pub struct ImportResult {
    /// The saved playlist ("" when nothing matched).
    pub playlist_id: String,
    pub name: String,
    pub matched: usize,
    pub added: usize,
    pub errors: usize,
    pub common_error: String,
    pub duplicates: Vec<usize>,
    pub cancelled: bool,
    /// Rows matched, by index (settles rows whose progress event never came).
    pub found: Vec<(usize, RowStatus)>,
    /// Rows not imported, by index, with the reason (`Missed` / `Failed`).
    pub missed: Vec<(usize, RowStatus)>,
}

#[derive(Clone, Debug)]
pub enum ImportPhase {
    /// Reading the remote list (`read` of `total`, 0 = unknown).
    Reading { read: usize, total: usize },
    Matching,
    /// Every list is done.
    Done,
    Failed(String),
    Cancelled,
}

/// One finished list of a job.
#[derive(Clone, Debug)]
// Some fields only travel with the job (logs, tests, the backend's answer).
#[allow(dead_code)]
pub struct ImportDone {
    pub name: String,
    pub cover: Option<String>,
    pub result: ImportResult,
    pub total: usize,
    pub not_found: usize,
    pub skipped: usize,
}

/// An import in progress (or just finished): one or more lists, one at a time.
#[derive(Clone)]
// Some fields only travel with the job (logs, tests, the backend's answer).
#[allow(dead_code)]
pub struct ImportJob {
    pub job: String,
    seq: u64,
    pub source: Option<ImportSource>,
    /// Lists still to read after the current one.
    pub queue: VecDeque<ImportLink>,
    /// Lists in this job (for "2 of 3").
    pub lists: usize,
    /// Existing playlist to add to (None = a new one per list).
    pub target: Option<(String, String)>,
    pub prefer: &'static str,
    pub phase: ImportPhase,
    pub preview: Option<ImportPreview>,
    pub rows: Vec<ImportRow>,
    pub done: usize,
    pub matched: usize,
    /// The lists finished so far.
    pub finished: Vec<ImportDone>,
    /// Errors of lists that couldn't be read (the job goes on with the next).
    pub errors: Vec<String>,
    pub started: Instant,
}

impl ImportJob {
    /// Songs searched in the current list (not the skipped ones).
    pub fn searchable(&self) -> usize {
        self.preview.as_ref().map_or(0, |p| p.tracks.len())
    }
    pub fn running(&self) -> bool {
        matches!(self.phase, ImportPhase::Reading { .. } | ImportPhase::Matching)
    }
    /// 0..1 over the whole job (reading counts as the start of its list).
    pub fn fraction(&self) -> f32 {
        let per = 1.0 / self.lists.max(1) as f32;
        let base = self.finished.len() as f32 * per;
        let cur = match self.phase {
            ImportPhase::Matching => self.done as f32 / self.searchable().max(1) as f32,
            ImportPhase::Done => return 1.0,
            _ => 0.0,
        };
        (base + cur * per).min(1.0)
    }
    pub fn count(&self, f: impl Fn(&RowStatus) -> bool) -> usize {
        self.rows.iter().filter(|r| f(&r.status)).count()
    }
    /// The playlist to open from the summary: the first one saved.
    pub fn first_playlist(&self) -> Option<String> {
        self.finished.iter().find(|d| !d.result.playlist_id.is_empty()).map(|d| d.result.playlist_id.clone())
    }
    /// "Imported 812 of 830 songs. 15 not found, 3 skipped."
    pub fn summary(&self) -> String {
        let matched: usize = self.finished.iter().map(|d| d.result.matched).sum();
        let total: usize = self.finished.iter().map(|d| d.total).sum();
        let missing: usize = self.finished.iter().map(|d| d.not_found).sum();
        let skipped: usize = self.finished.iter().map(|d| d.skipped).sum();
        let mut s = if missing == 0 && matched > 0 {
            format!("Imported all {matched} songs")
        } else {
            format!("Imported {matched} of {total} songs")
        };
        let mut tail = Vec::new();
        if missing > 0 {
            tail.push(format!("{missing} not found"));
        }
        if skipped > 0 {
            tail.push(format!("{skipped} skipped"));
        }
        if !tail.is_empty() {
            s.push_str(". ");
            s.push_str(&tail.join(", "));
        }
        let lists = self.finished.iter().filter(|d| !d.result.playlist_id.is_empty()).count();
        if self.finished.len() > 1 {
            s.push_str(&format!(". {lists} playlists saved"));
        }
        s.push('.');
        s
    }
}

impl AppState {
    /// Starts importing `links` (one playlist each). A running job is replaced only once it
    /// is done; while it runs this does nothing and says so.
    pub fn start_import(
        &mut self,
        source: Option<ImportSource>,
        links: Vec<ImportLink>,
        target: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.import.as_ref().is_some_and(|j| j.running()) {
            self.toast("An import is still running", cx);
            return;
        }
        let mut queue: VecDeque<ImportLink> = links.into();
        let Some(first) = queue.pop_front() else { return };
        self.import_seq += 1;
        let seq = self.import_seq;
        let prefer = match self.search_source {
            Source::YouTube => "youtube",
            Source::YouTubeMusic => "ytmusic",
            _ => "soundcloud",
        };
        let lists = queue.len() + 1;
        self.import = Some(ImportJob {
            job: format!("imp-{seq}-{}", now_ms()),
            seq,
            source,
            queue,
            lists,
            target,
            prefer,
            phase: ImportPhase::Reading { read: 0, total: 0 },
            preview: None,
            rows: Vec::new(),
            done: 0,
            matched: 0,
            finished: Vec::new(),
            errors: Vec::new(),
            started: Instant::now(),
        });
        self.read_list(first, cx);
        cx.notify();
    }

    fn read_list(&mut self, link: ImportLink, cx: &mut Context<Self>) {
        let Some(j) = self.import.as_mut() else { return };
        j.phase = ImportPhase::Reading { read: 0, total: 0 };
        j.preview = None;
        j.rows.clear();
        j.done = 0;
        j.matched = 0;
        let (job, seq) = (j.job.clone(), j.seq);
        let f = self.backend().import_fetch(job, link);
        cx.spawn(async move |this, cx| {
            let r = f.await;
            let _ = this.update(cx, |s, cx| s.list_read(seq, r, cx));
        })
        .detach();
    }

    fn list_read(&mut self, seq: u64, r: anyhow::Result<ImportPreview>, cx: &mut Context<Self>) {
        let Some(j) = self.import.as_mut().filter(|j| j.seq == seq) else { return };
        if matches!(j.phase, ImportPhase::Cancelled) {
            return;
        }
        let p = match r {
            Ok(p) => p,
            Err(e) => {
                let msg = format!("{e:#}");
                j.errors.push(msg.clone());
                if j.finished.is_empty() && j.queue.is_empty() {
                    j.phase = ImportPhase::Failed(msg);
                    cx.notify();
                } else {
                    self.next_list(cx);
                }
                return;
            }
        };
        j.rows = p
            .tracks
            .iter()
            .map(|t| ImportRow { track: t.clone(), status: RowStatus::Pending })
            .chain(p.skipped.iter().map(|(t, why)| ImportRow { track: t.clone(), status: RowStatus::Skipped(why.clone()) }))
            .collect();
        let name = p.name.clone();
        let target = j.target.as_ref().map(|t| t.0.clone());
        let (job, prefer) = (j.job.clone(), j.prefer);
        j.preview = Some(p);
        j.phase = ImportPhase::Matching;
        let f = self.backend().import_run(job, name, target, prefer.to_string());
        cx.spawn(async move |this, cx| {
            let r = f.await;
            let _ = this.update(cx, |s, cx| s.list_matched(seq, r, cx));
        })
        .detach();
        cx.notify();
    }

    fn list_matched(&mut self, seq: u64, r: anyhow::Result<ImportResult>, cx: &mut Context<Self>) {
        let Some(j) = self.import.as_mut().filter(|j| j.seq == seq) else { return };
        let res = match r {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("{e:#}");
                // Nothing of this list was saved: no row may look found or still pending.
                for r in &mut j.rows {
                    if matches!(r.status, RowStatus::Pending | RowStatus::Found { .. }) {
                        r.status = RowStatus::Failed(msg.clone());
                    }
                }
                j.errors.push(msg.clone());
                if j.finished.is_empty() && j.queue.is_empty() {
                    j.phase = ImportPhase::Failed(msg);
                    cx.notify();
                } else {
                    self.next_list(cx);
                }
                return;
            }
        };
        if res.cancelled {
            j.phase = ImportPhase::Cancelled;
            for r in &mut j.rows {
                if r.status == RowStatus::Pending {
                    r.status = RowStatus::Skipped("Import stopped".into());
                }
            }
            cx.notify();
            return;
        }
        settle_rows(&mut j.rows, &res);
        let p = j.preview.clone().unwrap_or_default();
        j.finished.push(ImportDone {
            name: if res.name.is_empty() { p.name.clone() } else { res.name.clone() },
            cover: p.cover.clone(),
            total: p.tracks.len() + p.skipped.len(),
            not_found: j.rows.iter().filter(|r| r.status.is_missing()).count(),
            skipped: j.rows.iter().filter(|r| r.status.is_skipped()).count(),
            result: res,
        });
        self.next_list(cx);
        self.reload_library(cx);
    }

    fn next_list(&mut self, cx: &mut Context<Self>) {
        let Some(j) = self.import.as_mut() else { return };
        match j.queue.pop_front() {
            Some(link) => self.read_list(link, cx),
            None => {
                j.phase = if j.finished.is_empty() {
                    ImportPhase::Failed(j.errors.first().cloned().unwrap_or_else(|| "Nothing was imported".into()))
                } else {
                    ImportPhase::Done
                };
                if !self.import_visible {
                    let msg = match &self.import.as_ref().expect("job").phase {
                        ImportPhase::Failed(e) => e.clone(),
                        _ => self.import.as_ref().expect("job").summary(),
                    };
                    self.toast(msg, cx);
                }
                cx.notify();
            }
        }
    }

    /// Stops the running import (nothing of the current list is saved, like Tauri).
    pub fn cancel_import(&mut self, cx: &mut Context<Self>) {
        let Some(j) = self.import.as_mut() else { return };
        if !j.running() {
            return;
        }
        let reading = matches!(j.phase, ImportPhase::Reading { .. });
        j.queue.clear();
        j.phase = ImportPhase::Cancelled;
        let job = j.job.clone();
        if reading {
            // The read can't be stopped half way; its answer is ignored.
            for r in &mut j.rows {
                r.status = RowStatus::Skipped("Import stopped".into());
            }
        } else {
            self.backend().import_cancel(job);
        }
        cx.notify();
    }

    /// Forgets a finished job (the dialog starts empty again).
    pub fn clear_import(&mut self, cx: &mut Context<Self>) {
        if self.import.as_ref().is_some_and(|j| !j.running()) {
            self.import = None;
            cx.notify();
        }
    }

    /// Progress from the backend. Repaints at most every 80 ms (plus one at the end), so a
    /// fast run over thousands of songs doesn't redraw for each.
    pub(crate) fn on_import_event(&mut self, ev: BackendEvent, cx: &mut Context<Self>) {
        let Some(j) = self.import.as_mut() else { return };
        match ev {
            BackendEvent::ImportReading { job, read, total } if job == j.job => {
                if let ImportPhase::Reading { .. } = j.phase {
                    j.phase = ImportPhase::Reading { read, total };
                }
            }
            BackendEvent::ImportStep { job, done, matched, index, status, .. } if job == j.job => {
                if !matches!(j.phase, ImportPhase::Matching) {
                    return;
                }
                j.done = j.done.max(done);
                j.matched = j.matched.max(matched);
                if let Some(r) = j.rows.get_mut(index) {
                    r.status = status;
                }
            }
            _ => return,
        }
        self.import_repaint(cx);
    }

    fn import_repaint(&mut self, cx: &mut Context<Self>) {
        const EVERY: Duration = Duration::from_millis(80);
        if self.import_painted.elapsed() >= EVERY {
            self.import_painted = Instant::now();
            cx.notify();
        } else if !self.import_paint_due {
            self.import_paint_due = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(EVERY).await;
                let _ = this.update(cx, |s, cx| {
                    s.import_paint_due = false;
                    s.import_painted = Instant::now();
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Existing local playlists ("Import into").
    pub fn import_targets(&self) -> Vec<(String, String)> {
        match &self.library {
            Load::Ready(l) => l.local_playlists.iter().map(|p| (p.id.clone(), p.title.clone())).collect(),
            _ => Vec::new(),
        }
    }
}

/// Sets every searched row from the backend's final answer: found, duplicate, or not imported
/// with its reason. Progress events can be dropped or arrive late; the result can't, so no
/// song is left looking imported (or pending) when it wasn't.
fn settle_rows(rows: &mut [ImportRow], res: &ImportResult) {
    for (i, st) in res.found.iter().chain(&res.missed) {
        if let Some(r) = rows.get_mut(*i) {
            r.status = st.clone();
        }
    }
    for &i in &res.duplicates {
        if let Some(r) = rows.get_mut(i) {
            r.status = RowStatus::Duplicate;
        }
    }
    for r in rows.iter_mut() {
        if r.status == RowStatus::Pending {
            r.status = RowStatus::NotFound;
        }
    }
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` also exports GPUI's `test` macro, which expands to `#[test]` and so
    // would expand itself forever; name the built-in one explicitly.
    use core::prelude::v1::test;

    #[test]
    fn detects_sources() {
        assert_eq!(ImportSource::detect("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=1"), Some(ImportSource::Spotify));
        assert_eq!(ImportSource::detect("spotify:album:4m2880jivSbbyEGAKfITCa"), Some(ImportSource::Spotify));
        assert_eq!(ImportSource::detect("https://music.youtube.com/playlist?list=PL1"), Some(ImportSource::YouTubeMusic));
        assert_eq!(ImportSource::detect("https://www.youtube.com/playlist?list=PL1"), Some(ImportSource::YouTube));
        assert_eq!(ImportSource::detect("youtu.be/abc"), Some(ImportSource::YouTube));
        assert_eq!(ImportSource::detect("https://soundcloud.com/a/sets/b"), Some(ImportSource::SoundCloud));
        assert_eq!(ImportSource::detect("https://music.apple.com/us/playlist/x/pl.u-1"), Some(ImportSource::Apple));
        assert_eq!(ImportSource::detect("https://example.com/x"), None);
    }

    #[test]
    fn splits_pasted_links() {
        let l = split_links(" https://a.com/1\nhttps://b.com/2, https://a.com/1  ");
        assert_eq!(l, vec!["https://a.com/1", "https://b.com/2"]);
    }

    fn job(rows: Vec<RowStatus>) -> ImportJob {
        ImportJob {
            job: "j".into(),
            seq: 1,
            source: None,
            queue: VecDeque::new(),
            lists: 1,
            target: None,
            prefer: "soundcloud",
            phase: ImportPhase::Matching,
            preview: Some(ImportPreview { tracks: vec![ImportTrack::default(); 4], ..Default::default() }),
            rows: rows.into_iter().map(|status| ImportRow { track: ImportTrack::default(), status }).collect(),
            done: 2,
            matched: 1,
            finished: Vec::new(),
            errors: Vec::new(),
            started: Instant::now(),
        }
    }

    #[test]
    fn counts_and_summary() {
        let found = RowStatus::Found { title: "a".into(), artist: "b".into(), source: Source::SoundCloud };
        let mut j = job(vec![found.clone(), RowStatus::NotFound, RowStatus::Pending, RowStatus::Skipped("Local file".into())]);
        assert_eq!((j.count(RowStatus::is_found), j.count(RowStatus::is_missing), j.count(RowStatus::is_skipped)), (1, 1, 1));
        assert!((j.fraction() - 0.5).abs() < 1e-6);
        j.finished.push(ImportDone {
            name: "x".into(),
            cover: None,
            result: ImportResult { playlist_id: "p1".into(), matched: 2, ..Default::default() },
            total: 4,
            not_found: 1,
            skipped: 1,
        });
        j.phase = ImportPhase::Done;
        assert_eq!(j.summary(), "Imported 2 of 4 songs. 1 not found, 1 skipped.");
        assert_eq!(j.first_playlist().as_deref(), Some("p1"));
    }

    #[test]
    fn the_result_settles_every_row_with_its_reason() {
        let row = |st: RowStatus| ImportRow { track: ImportTrack::default(), status: st };
        // Row 1's "found" event was dropped; row 2 got a stale "not found"; row 4 is a skipped entry.
        let mut rows = vec![
            row(RowStatus::Found { title: "a".into(), artist: "x".into(), source: Source::YouTubeMusic }),
            row(RowStatus::Pending),
            row(RowStatus::NotFound),
            row(RowStatus::Pending),
            row(RowStatus::Skipped("Podcast episode".into())),
        ];
        let found = RowStatus::Found { title: "b".into(), artist: "y".into(), source: Source::SoundCloud };
        let res = ImportResult {
            found: vec![(0, rows[0].status.clone()), (1, found.clone())],
            missed: vec![(2, RowStatus::Missed("Only found other versions (live)".into())), (3, RowStatus::Failed("Search failed: HTTP 429".into()))],
            ..Default::default()
        };
        settle_rows(&mut rows, &res);
        assert_eq!(rows[1].status, found);
        assert_eq!(rows[2].status, RowStatus::Missed("Only found other versions (live)".into()));
        assert!(rows[3].status.is_missing());
        assert_eq!(rows[4].status, RowStatus::Skipped("Podcast episode".into()));
        assert!(rows.iter().all(|r| r.status != RowStatus::Pending));
    }
}
