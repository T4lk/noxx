//! The combined Likes list: noxx's own likes, synced SoundCloud likes and the Spotify
//! account's Liked songs, merged and de-duplicated (the same song liked on several services
//! shows once, with a badge per service).
//!
//! The merge, de-duplication, sorting and filtering are pure functions (tested with fixtures
//! below); [`LikesState`] is what the Likes page reads, kept by [`AppState`].

use crate::app_state::{AppState, Load};
use crate::model::{LikeInfo, LikeSource, LikesFilter, TrackRow};
use gpui_kit::Context;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Opening Likes reads Spotify again when the list is older than this.
const SPOTIFY_STALE: Duration = Duration::from_secs(10 * 60);

/// Songs whose lengths differ by more than this are different songs (an edit, a remix).
const SAME_LENGTH_MS: u64 = 12_000;

/// One like as a service reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct LikeItem {
    pub row: TrackRow,
    pub source: LikeSource,
    /// Unix ms, when known.
    pub liked_at: Option<i64>,
}

/// One song of the combined list.
#[derive(Clone, Debug, PartialEq)]
pub struct Merged {
    /// What plays: a noxx / SoundCloud track when there is one, else the Spotify entry.
    pub row: TrackRow,
    /// Services it is liked on, in [`LikeSource`] order.
    pub sources: Vec<LikeSource>,
    /// The newest known like time across the services.
    pub liked_at: Option<i64>,
    /// (service, key of that service's entry, position in that service's list).
    pub members: Vec<(LikeSource, String, usize)>,
}

impl Merged {
    pub fn has(&self, s: LikeSource) -> bool {
        self.sources.contains(&s)
    }

    /// The entry's key on `s`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn key_on(&self, s: LikeSource) -> Option<&str> {
        self.members.iter().find(|(m, ..)| *m == s).map(|(_, k, _)| k.as_str())
    }
}

/// Lower case, accents and punctuation dropped, "(feat. …)", "[Official Video]", "- Remastered"
/// and the like removed, spaces squeezed.
pub fn norm_title(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for ch in s.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            _ => out.push(ch),
        }
    }
    let lower = out.to_lowercase();
    // Tails that don't change the song.
    let mut cut = lower.as_str();
    for tail in [" - remaster", " - remastered", " - radio edit", " - single version", " - mono", " - stereo", " feat.", " feat ", " ft.", " ft ", " featuring "] {
        if let Some(i) = cut.find(tail) {
            cut = &cut[..i];
        }
    }
    squeeze(cut)
}

/// The first artist, normalised ("A, B", "A & B", "A feat. B", "A x B" -> "a").
pub fn norm_artist(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut cut = lower.as_str();
    for sep in [",", " & ", " feat.", " feat ", " ft.", " ft ", " featuring ", " x ", " and ", " vs"] {
        if let Some(i) = cut.find(sep) {
            if i > 0 {
                cut = &cut[..i];
            }
        }
    }
    squeeze(cut)
}

/// A Likes search, as words to find (lower-cased, accents folded, punctuation dropped).
pub fn query_words(q: &str) -> Vec<String> {
    squeeze(&q.to_lowercase()).split(' ').filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Every word of the search is in the title or the artist (Tauri library.js
/// `filterSort`, plus words in any order across both).
pub fn matches_query(title: &str, artist: &str, words: &[String]) -> bool {
    let hay = format!("{} {}", squeeze(&title.to_lowercase()), squeeze(&artist.to_lowercase()));
    words.iter().all(|w| hay.contains(w.as_str()))
}

/// The library lists that have a search field.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ListSearch {
    Likes,
    History,
    Files,
    Downloads,
    Playlists,
}

impl ListSearch {
    pub fn key(self) -> &'static str {
        match self {
            ListSearch::Likes => "likes",
            ListSearch::History => "history",
            ListSearch::Files => "files",
            ListSearch::Downloads => "downloads",
            ListSearch::Playlists => "playlists",
        }
    }
    pub fn placeholder(self) -> &'static str {
        match self {
            ListSearch::Likes => "Search likes",
            ListSearch::History => "Search history",
            ListSearch::Files => "Search my files",
            ListSearch::Downloads => "Search downloads",
            ListSearch::Playlists => "Search playlists",
        }
    }
}

/// What the search fields of the lists other than Likes hold (Likes keeps its own in
/// [`LikesState::query`], since it rebuilds a cached view).
#[derive(Default, Clone, Debug)]
pub struct LibQuery {
    pub history: String,
    pub files: String,
    pub downloads: String,
    pub playlists: String,
}

impl LibQuery {
    #[cfg(test)]
    pub fn get(&self, k: ListSearch) -> &str {
        match k {
            ListSearch::Likes => "",
            ListSearch::History => &self.history,
            ListSearch::Files => &self.files,
            ListSearch::Downloads => &self.downloads,
            ListSearch::Playlists => &self.playlists,
        }
    }
    fn slot(&mut self, k: ListSearch) -> Option<&mut String> {
        match k {
            ListSearch::Likes => None,
            ListSearch::History => Some(&mut self.history),
            ListSearch::Files => Some(&mut self.files),
            ListSearch::Downloads => Some(&mut self.downloads),
            ListSearch::Playlists => Some(&mut self.playlists),
        }
    }
}

/// The rows matching the search `q`: all of them (borrowed) when it is blank.
pub fn filter_rows<'a>(rows: &'a [TrackRow], q: &str) -> std::borrow::Cow<'a, [TrackRow]> {
    let words = query_words(q);
    if words.is_empty() {
        return std::borrow::Cow::Borrowed(rows);
    }
    std::borrow::Cow::Owned(rows.iter().filter(|r| matches_query(&r.title, &r.artist, &words)).cloned().collect())
}

/// Letters and digits only (any script), ASCII-folded where it is easy, single spaces.
fn squeeze(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for ch in s.chars() {
        // Apostrophes and loose accents join what they stand in: "don't" is "dont".
        if matches!(ch, '\'' | '’' | '‘' | '`' | '´' | '\u{300}'..='\u{36f}') {
            continue;
        }
        let ch = fold(ch);
        if ch.is_alphanumeric() {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(ch);
        } else {
            space = true;
        }
    }
    out
}

fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ą' | 'ā' | 'ă' => 'a',
        'ç' | 'č' | 'ć' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ę' | 'ė' | 'ē' | 'ě' => 'e',
        'ğ' | 'ģ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'į' | 'ī' | 'ı' => 'i',
        'ķ' => 'k',
        'ł' | 'ļ' => 'l',
        'ñ' | 'ń' | 'ň' | 'ņ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ő' | 'ō' => 'o',
        'ř' => 'r',
        'š' | 'ś' | 'ş' | 'ș' => 's',
        'ť' | 'ţ' | 'ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ų' | 'ū' | 'ů' | 'ű' => 'u',
        'ž' | 'ź' | 'ż' => 'z',
        'ý' | 'ÿ' => 'y',
        'ё' => 'е',
        _ => c,
    }
}

/// Keys a song can be matched by: "artist|title", and for uploads titled "Artist - Title"
/// (common on SoundCloud and YouTube, where the artist field is the uploader) also the
/// halves of the title.
pub fn match_keys(t: &TrackRow) -> Vec<String> {
    let mut keys = Vec::new();
    let title = norm_title(&t.title);
    let artist = norm_artist(&t.artist);
    if !title.is_empty() {
        keys.push(format!("{artist}|{title}"));
    }
    for sep in [" - ", " – ", " — "] {
        if let Some((a, b)) = t.title.split_once(sep) {
            let (a, b) = (norm_artist(a), norm_title(b));
            if !a.is_empty() && !b.is_empty() {
                keys.push(format!("{a}|{b}"));
            }
            break;
        }
    }
    keys.dedup();
    keys
}

fn same_length(a: u64, b: u64) -> bool {
    a == 0 || b == 0 || a.abs_diff(b) <= SAME_LENGTH_MS
}

/// Merges the services' lists. `lists` come in service order (noxx and SoundCloud from the
/// favorites, which are newest first, then Spotify, newest first). Result: newest like first
/// where the time is known; undated songs follow in the order they came.
pub fn merge(items: &[LikeItem]) -> Vec<Merged> {
    let mut out: Vec<Merged> = Vec::new();
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_track: HashMap<String, usize> = HashMap::new();
    let mut pos: HashMap<LikeSource, usize> = HashMap::new();
    for it in items {
        let p = {
            let n = pos.entry(it.source).or_insert(0);
            *n += 1;
            *n - 1
        };
        // The very same track twice (a favorite and its synced like): one entry.
        if let Some(&g) = by_track.get(&it.row.key) {
            add(&mut out[g], it, p);
            continue;
        }
        let keys = match_keys(&it.row);
        let found = keys.iter().find_map(|k| {
            by_key.get(k)?.iter().copied().find(|&g| {
                let m = &out[g];
                // Two different songs on one service are never merged (two uploads of a song
                // both liked on SoundCloud stay two rows).
                !m.has(it.source) && same_length(m.row.duration_ms, it.row.duration_ms)
            })
        });
        let g = match found {
            Some(g) => {
                add(&mut out[g], it, p);
                g
            }
            None => {
                out.push(Merged {
                    row: it.row.clone(),
                    sources: vec![it.source],
                    liked_at: it.liked_at,
                    members: vec![(it.source, it.row.key.clone(), p)],
                });
                out.len() - 1
            }
        };
        by_track.insert(it.row.key.clone(), g);
        for k in keys {
            let v = by_key.entry(k).or_default();
            if !v.contains(&g) {
                v.push(g);
            }
        }
    }
    // Stable: undated ones keep their order after the dated ones.
    out.sort_by_key(|m| std::cmp::Reverse(m.liked_at.unwrap_or(i64::MIN)));
    out
}

fn add(m: &mut Merged, it: &LikeItem, p: usize) {
    if !m.has(it.source) {
        m.sources.push(it.source);
        m.sources.sort();
    }
    if !m.members.iter().any(|(s, k, _)| *s == it.source && *k == it.row.key) {
        m.members.push((it.source, it.row.key.clone(), p));
    }
    m.liked_at = match (m.liked_at, it.liked_at) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    // Play the real track rather than a Spotify title / artist entry; keep a cover.
    if m.row.source == crate::model::Source::Spotify && it.source != LikeSource::Spotify {
        let art = m.row.artwork.take();
        m.row = it.row.clone();
        if m.row.artwork.is_none() {
            m.row.artwork = art;
        }
    }
}

/// The favorites (noxx + SoundCloud) and the Spotify list as [`LikeItem`]s, in service order.
pub fn items(favorites: &[TrackRow], info: &HashMap<String, LikeInfo>, spotify: &[TrackRow]) -> Vec<LikeItem> {
    let mut v: Vec<LikeItem> = favorites
        .iter()
        .map(|t| {
            let i = info.get(&t.key).copied().unwrap_or_default();
            LikeItem { row: t.clone(), source: i.source, liked_at: i.liked_at }
        })
        .collect();
    v.extend(spotify.iter().map(|t| LikeItem { row: t.clone(), source: LikeSource::Spotify, liked_at: None }));
    v
}

/// The rows a filter shows: "All" in merged order; one service in that service's own order.
pub fn filtered(all: &[Merged], f: LikesFilter) -> Vec<usize> {
    match f {
        LikesFilter::All => (0..all.len()).collect(),
        LikesFilter::Only(s) => {
            let mut v: Vec<(usize, usize)> = all
                .iter()
                .enumerate()
                .filter_map(|(i, m)| m.members.iter().filter(|(ms, ..)| *ms == s).map(|(_, _, p)| *p).min().map(|p| (p, i)))
                .collect();
            v.sort();
            v.into_iter().map(|(_, i)| i).collect()
        }
    }
}

/// How many songs each service has in the merged list.
pub fn counts(all: &[Merged]) -> HashMap<LikeSource, usize> {
    let mut c = HashMap::new();
    for m in all {
        for s in &m.sources {
            *c.entry(*s).or_insert(0) += 1;
        }
    }
    c
}

/// "synced with SoundCloud and Spotify" / "saved in noxx".
pub fn synced_text(sc: bool, spotify: bool) -> String {
    match (sc, spotify) {
        (true, true) => "synced with SoundCloud and Spotify".into(),
        (true, false) => "synced with SoundCloud".into(),
        (false, true) => "synced with Spotify".into(),
        (false, false) => "saved in noxx".into(),
    }
}

/// A stable key for a Spotify Liked song (Spotify gives title / artist / length only).
pub fn spotify_key(title: &str, artist: &str) -> String {
    // FNV-1a over the normalised names: the same song keeps its key across refreshes.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in format!("{}|{}", norm_artist(artist), norm_title(title)).bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("sp:{h:016x}")
}

/// The Likes page's data.
#[derive(Default)]
pub struct LikesState {
    /// Every liked song, merged.
    pub all: Vec<Merged>,
    /// The rows the current filter shows (what Play / Shuffle and the list use).
    pub view: Vec<TrackRow>,
    /// Services of each shown row, by key (the badges).
    pub badges: HashMap<String, Vec<LikeSource>>,
    pub counts: HashMap<LikeSource, usize>,
    /// The filter in effect (the saved one, or All when that service has nothing).
    pub filter: LikesFilter,
    /// The search box above the list (Tauri "Search favorites..."): narrows `view`, so
    /// Play and Shuffle play what you found.
    pub query: String,
    /// The Spotify account's Liked songs (cached).
    pub spotify: Vec<TrackRow>,
    pub spotify_connected: bool,
    pub spotify_loading: bool,
    spotify_read_at: Option<Instant>,
}

impl LikesState {
    /// Services that get a chip: ones with likes, and connected accounts.
    pub fn sources(&self, sc_signed_in: bool) -> Vec<LikeSource> {
        let n = |s| self.counts.get(&s).copied().unwrap_or(0);
        LikeSource::ALL
            .into_iter()
            .filter(|&s| {
                n(s) > 0
                    || match s {
                        LikeSource::Noxx => false,
                        LikeSource::SoundCloud => sc_signed_in,
                        LikeSource::Spotify => self.spotify_connected,
                    }
            })
            .collect()
    }

    pub fn count(&self, s: LikeSource) -> usize {
        self.counts.get(&s).copied().unwrap_or(0)
    }

    /// Picks what shows from the merged list: the filter's songs that match the search.
    fn narrow(&mut self) {
        let mut ix = filtered(&self.all, self.filter);
        let words = query_words(&self.query);
        if !words.is_empty() {
            ix.retain(|&i| matches_query(&self.all[i].row.title, &self.all[i].row.artist, &words));
        }
        self.view = ix
            .iter()
            .map(|&i| {
                let mut r = self.all[i].row.clone();
                r.liked = true;
                r
            })
            .collect();
        self.badges = ix.iter().map(|&i| (self.all[i].row.key.clone(), self.all[i].sources.clone())).collect();
    }
}

impl AppState {
    /// Re-merges after the library, the Spotify list or the filter changed.
    pub fn rebuild_likes(&mut self) {
        let empty = HashMap::new();
        let (favs, info) = match self.library.ready() {
            Some(l) => (l.likes.as_slice(), &l.like_info),
            None => (&[][..], &empty),
        };
        let all = merge(&items(favs, info, &self.likes_page.spotify));
        let mut liked: HashSet<String> = favs.iter().map(|t| t.key.clone()).collect();
        liked.extend(self.likes_page.spotify.iter().map(|t| t.key.clone()));
        self.liked = liked;
        let p = &mut self.likes_page;
        p.counts = counts(&all);
        let want = self.prefs.likes_src;
        p.filter = match want {
            LikesFilter::Only(s) if p.count(s) == 0 => LikesFilter::All,
            f => f,
        };
        p.all = all;
        p.narrow();
    }

    /// The Likes search box changed.
    pub fn set_likes_query(&mut self, q: &str, cx: &mut Context<Self>) {
        if self.likes_page.query == q {
            return;
        }
        self.likes_page.query = q.to_string();
        // Only the search changed: no need to merge every like again on each letter.
        self.likes_page.narrow();
        cx.notify();
    }

    /// Sets the search of a library list.
    pub fn set_list_query(&mut self, k: ListSearch, q: &str, cx: &mut Context<Self>) {
        let Some(slot) = self.lib_query.slot(k) else {
            return self.set_likes_query(q, cx);
        };
        if slot != q {
            *slot = q.to_string();
            cx.notify();
        }
    }

    /// Picks a source chip (remembered in prefs).
    pub fn set_likes_filter(&mut self, f: LikesFilter, cx: &mut Context<Self>) {
        if self.prefs.likes_src != f {
            self.update_prefs(cx, |p| p.likes_src = f);
        }
        self.rebuild_likes();
        cx.notify();
    }

    /// The Spotify Liked songs: the cache, or (`refresh`) read from Spotify.
    pub fn load_spotify_likes(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if refresh {
            if self.likes_page.spotify_loading {
                return;
            }
            self.likes_page.spotify_loading = true;
        }
        let f = self.backend().spotify_likes(refresh);
        cx.spawn(async move |this, cx| {
            let r = f.await;
            let _ = this.update(cx, |s, cx| {
                if refresh {
                    s.likes_page.spotify_loading = false;
                }
                match r {
                    Ok((rows, connected)) => {
                        if refresh {
                            s.likes_page.spotify_read_at = Some(Instant::now());
                        }
                        s.likes_page.spotify = rows;
                        s.likes_page.spotify_connected = connected;
                        s.rebuild_likes();
                    }
                    // Kept quiet when opening the page; the sync button says what went wrong.
                    Err(e) if refresh => log::warn!("spotify likes: {e:#}"),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The Likes page opened: read Spotify again when the list is old.
    pub fn likes_opened(&mut self, cx: &mut Context<Self>) {
        let stale = self.likes_page.spotify_read_at.is_none_or(|t| t.elapsed() > SPOTIFY_STALE);
        if stale {
            self.load_spotify_likes(true, cx);
        }
    }

    /// The Likes page's sync button: SoundCloud likes and Spotify Liked songs now.
    pub fn sync_all_likes(&mut self, cx: &mut Context<Self>) {
        if self.account.signed_in {
            self.sync_likes(cx);
        }
        if !self.likes_page.spotify_connected {
            if !self.account.signed_in {
                self.toast("Nothing to sync: connect SoundCloud or Spotify in Settings → Integrations", cx);
            }
            return;
        }
        if self.likes_page.spotify_loading {
            return;
        }
        self.likes_page.spotify_loading = true;
        cx.notify();
        let f = self.backend().spotify_likes(true);
        cx.spawn(async move |this, cx| {
            let r = f.await;
            let _ = this.update(cx, |s, cx| {
                s.likes_page.spotify_loading = false;
                match r {
                    Ok((rows, connected)) => {
                        s.likes_page.spotify_read_at = Some(Instant::now());
                        let n = rows.len();
                        s.likes_page.spotify = rows;
                        s.likes_page.spotify_connected = connected;
                        s.rebuild_likes();
                        if connected {
                            s.toast(format!("Spotify Liked songs synced · {n}"), cx);
                        }
                    }
                    Err(e) => s.toast_err(format!("Couldn't read your Spotify Liked songs: {e:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Unliking a song of the combined list removes it from every service noxx can change
    /// (noxx likes, SoundCloud likes); Spotify likes are read-only here. `false`: `t` is not
    /// in the list (the plain heart path handles it).
    pub(crate) fn unlike_merged(&mut self, t: &TrackRow, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.likes_page.all.iter().find(|m| m.members.iter().any(|(_, k, _)| *k == t.key)).cloned() else {
            return false;
        };
        let rows: Vec<TrackRow> = match &self.library {
            Load::Ready(lib) => m
                .members
                .iter()
                .filter(|(s, ..)| *s != LikeSource::Spotify)
                .filter_map(|(_, k, _)| lib.likes.iter().find(|r| r.key == *k).cloned())
                .collect(),
            _ => Vec::new(),
        };
        let on_spotify = m.has(LikeSource::Spotify);
        if rows.is_empty() && on_spotify {
            self.toast("Liked on Spotify: unlike it in Spotify, then sync (noxx can't change Spotify likes)", cx);
            return true;
        }
        for r in &rows {
            self.set_like(r, false, false, cx);
        }
        // SoundCloud answers later (and only a refusal says something), so no toast here.
        let to_sc = self.account.signed_in && rows.iter().any(crate::app_state::mirrored_to_sc);
        if on_spotify {
            self.toast("Still liked on Spotify: unlike it there to remove it from Spotify", cx);
        } else if !to_sc {
            self.toast("Removed from your likes", cx);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Source;

    fn row(key: &str, title: &str, artist: &str, secs: u64, source: Source) -> TrackRow {
        TrackRow { key: key.into(), title: title.into(), artist: artist.into(), duration_ms: secs * 1000, source, ..Default::default() }
    }

    fn it(r: TrackRow, s: LikeSource, at: Option<i64>) -> LikeItem {
        LikeItem { row: r, source: s, liked_at: at }
    }

    #[test]
    fn likes_query_matches_title_and_artist_words() {
        let w = query_words("  deadlight   NUMB ");
        assert_eq!(w, ["deadlight", "numb"]);
        assert!(matches_query("NUMB", "DEADLIGHT", &w));
        assert!(!matches_query("NUMB", "Linkin Park", &w));
        assert!(matches_query("Café del Mar", "Energy 52", &query_words("cafe")));
        for q in ["dont", "don't", "Don’t need"] {
            assert!(matches_query("YOU DON'T NEED IT", "DEADLIGHT", &query_words(q)), "{q}");
        }
        assert!(matches_query("Šiaurės žvaigždė", "Ąžuolas", &query_words("siaures zvaigzde azuolas")));
        assert!(query_words("   ").is_empty());
        let rows = [row("a", "NUMB", "DEADLIGHT", 1, Source::SoundCloud), row("b", "Snow Drive", "Namine Ritsu", 1, Source::SoundCloud)];
        assert!(matches!(filter_rows(&rows, " "), std::borrow::Cow::Borrowed(r) if r.len() == 2));
        let hits = filter_rows(&rows, "snow ritsu");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].key, "b");
        assert!(filter_rows(&rows, "nothing").is_empty());
        let mut q = LibQuery::default();
        *q.slot(ListSearch::Downloads).unwrap() = "x".into();
        assert_eq!(q.get(ListSearch::Downloads), "x");
        assert!(q.slot(ListSearch::Likes).is_none());
    }

    fn keys(v: &[Merged]) -> Vec<&str> {
        v.iter().map(|m| m.row.key.as_str()).collect()
    }

    #[test]
    fn normalising() {
        assert_eq!(norm_title("One More Time (Radio Edit) [Official Video]"), "one more time");
        assert_eq!(norm_title("Blinding Lights - Remastered 2020"), "blinding lights");
        assert_eq!(norm_title("Halo feat. Somebody"), "halo");
        assert_eq!(norm_artist("Daft Punk, Pharrell Williams"), "daft punk");
        assert_eq!(norm_artist("Simon & Garfunkel"), "simon");
        assert_eq!(norm_artist("Beyoncé"), "beyonce");
        assert_eq!(norm_title("Кино — Группа крови"), "кино группа крови");
        assert_eq!(spotify_key("One More Time", "Daft Punk"), spotify_key("One more time (Remastered)", "Daft Punk, X"));
        assert!(spotify_key("A", "B").starts_with("sp:"));
    }

    #[test]
    fn same_song_on_three_services_shows_once_with_badges() {
        let v = vec![
            it(row("sc:1", "Daft Punk - One More Time", "daftpunkofficial", 320, Source::SoundCloud), LikeSource::SoundCloud, Some(300)),
            it(row("yt:a", "One More Time (Official Video)", "Daft Punk", 322, Source::YouTube), LikeSource::Noxx, Some(500)),
            it(row("sp:1", "One More Time", "Daft Punk", 320, Source::Spotify), LikeSource::Spotify, None),
            it(row("sp:2", "Around the World", "Daft Punk", 429, Source::Spotify), LikeSource::Spotify, None),
        ];
        let m = merge(&v);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].sources, vec![LikeSource::Noxx, LikeSource::SoundCloud, LikeSource::Spotify]);
        // The first playable entry plays; the newest like time wins.
        assert_eq!(m[0].row.key, "sc:1");
        assert_eq!(m[0].liked_at, Some(500));
        assert_eq!(m[0].key_on(LikeSource::Spotify), Some("sp:1"));
        assert_eq!(m[1].row.key, "sp:2");
    }

    #[test]
    fn different_lengths_or_same_service_stay_apart() {
        let v = vec![
            it(row("sc:1", "Song", "A", 200, Source::SoundCloud), LikeSource::SoundCloud, Some(2)),
            it(row("sc:2", "Song", "A", 201, Source::SoundCloud), LikeSource::SoundCloud, Some(1)),
            it(row("sp:1", "Song", "A", 400, Source::Spotify), LikeSource::Spotify, None),
        ];
        assert_eq!(keys(&merge(&v)), vec!["sc:1", "sc:2", "sp:1"]);
    }

    #[test]
    fn spotify_first_then_playable_takes_over() {
        let mut sp = row("sp:1", "Song", "A", 200, Source::Spotify);
        sp.artwork = Some("cover".into());
        let v = vec![it(sp, LikeSource::Spotify, None), it(row("yt:x", "Song", "A", 200, Source::YouTube), LikeSource::Noxx, Some(9))];
        let m = merge(&v);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].row.key, "yt:x");
        assert_eq!(m[0].row.artwork.as_deref(), Some("cover"));
        assert_eq!(m[0].liked_at, Some(9));
    }

    #[test]
    fn sorted_by_like_date_then_source_order() {
        let v = vec![
            it(row("sc:1", "One", "A", 100, Source::SoundCloud), LikeSource::SoundCloud, Some(10)),
            it(row("yt:2", "Two", "B", 100, Source::YouTube), LikeSource::Noxx, None),
            it(row("sc:3", "Three", "C", 100, Source::SoundCloud), LikeSource::SoundCloud, Some(30)),
            it(row("sp:4", "Four", "D", 100, Source::Spotify), LikeSource::Spotify, None),
            it(row("sp:5", "Five", "E", 100, Source::Spotify), LikeSource::Spotify, None),
        ];
        assert_eq!(keys(&merge(&v)), vec!["sc:3", "sc:1", "yt:2", "sp:4", "sp:5"]);
    }

    #[test]
    fn filters_keep_each_service_order() {
        let v = vec![
            it(row("sc:1", "One", "A", 100, Source::SoundCloud), LikeSource::SoundCloud, Some(10)),
            it(row("yt:2", "Two", "B", 100, Source::YouTube), LikeSource::Noxx, Some(20)),
            it(row("sp:9", "Three", "C", 100, Source::Spotify), LikeSource::Spotify, None),
            it(row("sp:8", "One", "A", 100, Source::Spotify), LikeSource::Spotify, None),
        ];
        let m = merge(&v);
        assert_eq!(keys(&m), vec!["yt:2", "sc:1", "sp:9"]);
        let pick = |f| filtered(&m, f).into_iter().map(|i| m[i].row.key.clone()).collect::<Vec<_>>();
        assert_eq!(pick(LikesFilter::All), vec!["yt:2", "sc:1", "sp:9"]);
        assert_eq!(pick(LikesFilter::Only(LikeSource::SoundCloud)), vec!["sc:1"]);
        assert_eq!(pick(LikesFilter::Only(LikeSource::Noxx)), vec!["yt:2"]);
        // Spotify's own order: "Three" was liked after "One".
        assert_eq!(pick(LikesFilter::Only(LikeSource::Spotify)), vec!["sp:9", "sc:1"]);
        let c = counts(&m);
        assert_eq!((c[&LikeSource::Noxx], c[&LikeSource::SoundCloud], c[&LikeSource::Spotify]), (1, 1, 2));
    }

    #[test]
    fn favorites_take_source_and_date_from_info() {
        let favs = vec![row("sc:1", "A", "B", 1, Source::SoundCloud), row("yt:1", "C", "D", 1, Source::YouTube)];
        let mut info = HashMap::new();
        info.insert("sc:1".to_string(), LikeInfo { source: LikeSource::SoundCloud, liked_at: Some(5) });
        let v = items(&favs, &info, &[row("sp:1", "E", "F", 1, Source::Spotify)]);
        assert_eq!(v.iter().map(|i| i.source).collect::<Vec<_>>(), vec![LikeSource::SoundCloud, LikeSource::Noxx, LikeSource::Spotify]);
        assert_eq!(v[0].liked_at, Some(5));
    }

    #[test]
    fn filter_keys_round_trip_the_tauri_values() {
        for f in [LikesFilter::All, LikesFilter::Only(LikeSource::Noxx), LikesFilter::Only(LikeSource::SoundCloud), LikesFilter::Only(LikeSource::Spotify)] {
            assert_eq!(LikesFilter::from_key(f.key()), f);
        }
        assert_eq!(LikesFilter::from_key(""), LikesFilter::All);
        assert_eq!(synced_text(true, true), "synced with SoundCloud and Spotify");
        assert_eq!(synced_text(false, false), "saved in noxx");
    }

    #[test]
    fn searching_narrows_and_clearing_brings_everything_back() {
        let like = |key: &str, title: &str, artist: &str| Merged {
            row: TrackRow { key: key.into(), title: title.into(), artist: artist.into(), ..TrackRow::default() },
            sources: vec![LikeSource::SoundCloud],
            liked_at: None,
            members: vec![],
        };
        let mut p = LikesState { all: vec![like("1", "Call the Doctor", "Matya"), like("2", "Deja vu", "celadon")], ..LikesState::default() };
        let keys = |p: &LikesState| p.view.iter().map(|r| r.key.clone()).collect::<Vec<_>>();
        // Each letter counts, not only finished words.
        for (q, want) in [("", vec!["1", "2"]), ("c", vec!["1", "2"]), ("cel", vec!["2"]), ("doct mat", vec!["1"]), ("zzz", vec![]), ("", vec!["1", "2"])] {
            p.query = q.into();
            p.narrow();
            assert_eq!(keys(&p), want, "{q:?}");
            assert_eq!(p.badges.len(), want.len());
        }
        assert!(p.view.iter().all(|r| r.liked));
    }
}
