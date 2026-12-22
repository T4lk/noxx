//! What the listener likes, learned from what they did (no I/O, so it can be replayed and
//! tested offline): how much of each song they heard, repeats, likes, saved songs and skips.
//!
//!   Taste::learn(plays, likes, saved, blocked, now)   -> evidence per song, artist and style
//!   taste.score(track)                                 -> how likely it is to be finished, and why
//!   taste.seeds(n)                                     -> songs to look for similar ones, spread over interests
//!   rerank(taste, candidates, ..)                      -> one ordered list from every source
//!
//! Evidence is a pair of counts (heard, skipped) that fade with time, and each new play of the
//! same song, artist or style also fades what came before it. So the latest plays weigh most, a
//! skip counts from the next song on, and an evening with one album stays a small part of the
//! whole. A score is the sum of a few log-odds against the listener's own finish rate, so it
//! can be read back term by term.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use super::engine::{is_yt, song_key, style_key, track_subs, DAY_MS};
use crate::features::discover::{detect_families, is_edit, is_not_a_song, Reading};
use crate::features::wrapped::{Ev, Log};
use crate::soundcloud::Track;

/// A gap this long between plays starts a new session.
pub const SESSION_GAP_MS: u64 = 30 * 60_000;
/// A long set counts as heard after this much of it.
const LONG_MS: u64 = 5 * 60_000;

/// One play from the listening log.
#[derive(Clone, Debug)]
pub struct Heard {
    pub track: Track,
    pub at: u64,
    pub ms: u64,
    /// Only the start is known (from before the listening log): weak evidence.
    pub guessed: bool,
}

/// The listening log as plays, oldest first: each listen belongs to the latest start of its song.
pub fn plays_of(log: &Log) -> Vec<Heard> {
    let mut out: Vec<Heard> = Vec::new();
    let mut latest: HashMap<&str, usize> = HashMap::new();
    for ev in &log.events {
        match ev {
            Ev::Play { id, at } => {
                if let Some(track) = log.tracks.get(id) {
                    latest.insert(id, out.len());
                    out.push(Heard { track: track.clone(), at: *at, ms: 0, guessed: false });
                }
            }
            Ev::Listen { id, ms, est, .. } => {
                if let Some(&i) = latest.get(id.as_str()) {
                    out[i].ms += ms;
                    out[i].guessed |= est;
                }
            }
        }
    }
    out.sort_by_key(|h| h.at);
    out
}

/// Skipped sooner than this is flicking through the queue: those skips come in long runs and
/// say less about each song.
const FLICK_MS: u64 = 5_000;

/// What a play says: 1 = heard, -1 = tried and skipped, -0.5 = flicked past, 0 = nothing.
pub fn verdict(h: &Heard) -> f64 {
    if h.guessed {
        return 0.3;
    }
    if h.ms == 0 {
        return 0.0; // never made a sound: a failed load, or flicking through the queue
    }
    let full = if h.track.duration == 0 { 180_000 } else { (h.track.duration * 1000).min(LONG_MS) };
    let f = h.ms as f64 / full as f64;
    if f >= 0.8 {
        1.0
    } else if f >= 0.5 {
        0.5
    } else if f >= 0.3 {
        0.0
    } else if h.ms < FLICK_MS {
        -0.5
    } else {
        -1.0
    }
}

/// How the parts of a score are weighed. Picked with a small prototype on the first half of one
/// real log: `keep` helped there, the others barely mattered. `eval` compares the result.
#[derive(Clone, Debug)]
pub struct Knobs {
    pub half_life_days: f64,
    /// How much older evidence is worth after each new play of the same song or artist.
    pub keep: f64,
    pub song: f64,
    pub artist: f64,
    pub sub: f64,
    pub family: f64,
    /// Pseudo-counts that pull thin evidence towards the average.
    pub m_song: f64,
    pub m_artist: f64,
    pub m_style: f64,
}

impl Default for Knobs {
    fn default() -> Self {
        Knobs { half_life_days: 30.0, keep: 0.7, song: 1.0, artist: 1.0, sub: 0.5, family: 0.5, m_song: 1.0, m_artist: 2.0, m_style: 6.0 }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Evidence {
    pub yes: f64,
    pub no: f64,
    /// When the counts were last brought up to date (ms).
    at: u64,
    /// Last time it was heard (ms), 0 = only liked or saved.
    pub last: u64,
    /// Last time it was skipped, with no full listen since.
    pub skipped: u64,
}

impl Evidence {
    /// The counts as they are worth at `now`.
    fn faded(&self, now: u64, half_life_days: f64) -> Evidence {
        let f = 0.5f64.powf(now.saturating_sub(self.at) as f64 / DAY_MS as f64 / half_life_days);
        Evidence { yes: self.yes * f, no: self.no * f, at: now.max(self.at), ..*self }
    }

    fn add(&mut self, w: f64, at: u64, half_life_days: f64, keep: f64) {
        *self = self.faded(at, half_life_days);
        self.yes *= keep;
        self.no *= keep;
        if w >= 0.0 {
            self.yes += w;
        } else {
            self.no -= w;
        }
    }

    /// Log-odds of finishing against the average `p0`, pulled to 0 while there is little evidence.
    fn odds(&self, p0: f64, m: f64) -> f64 {
        ((self.yes + m * p0) / (self.no + m * (1.0 - p0))).ln() - (p0 / (1.0 - p0)).ln()
    }
}

/// The part of a score that moved it most.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Song,
    Artist(String),
    Style(String),
    /// Nothing known about it.
    New,
}

#[derive(Clone, Debug)]
pub struct Score {
    pub value: f64,
    pub why: Why,
}

pub struct Taste {
    pub now: u64,
    knobs: Knobs,
    /// Plays heard and skipped, for the average.
    total: (f64, f64),
    seen: HashSet<String>,
    songs: HashMap<String, Evidence>,
    artists: HashMap<String, Evidence>,
    styles: HashMap<String, Evidence>,
    /// Liked or saved songs, by song key.
    owned: HashSet<String>,
    blocked_ids: HashSet<String>,
    blocked_songs: HashSet<String>,
    blocked_artists: HashSet<String>,
    /// The session going on now: each song and how it went (`verdict`), oldest first.
    pub session: Vec<(Track, f64)>,
    last_end: u64,
    /// Evidence for edits (sped up, slowed ...) and for everything.
    edits: (f64, f64),
    /// One track per song that can seed a search for similar ones: (track, song key).
    known: Vec<(Track, String)>,
    /// Style words are the slow part: each track is read once.
    styles_of: Mutex<HashMap<String, Vec<String>>>,
}

/// "A, B & C feat. D" -> "a": the name one song's uploads on different services share.
pub fn lead_artist(name: &str) -> String {
    let n = name.trim().to_lowercase();
    let n = n.strip_suffix(" - topic").unwrap_or(&n);
    let mut end = n.len();
    for sep in [", ", " & ", " x ", " feat", " ft.", " ft ", " vs", " / "] {
        if let Some(i) = n.find(sep).filter(|i| *i > 0) {
            end = end.min(i);
        }
    }
    n[..end].split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && *w != "official" && *w != "vevo").collect::<Vec<_>>().join(" ")
}

/// Everyone a track may belong to: the uploader, and the artist in an "Artist - Title" title.
pub fn artists_of(t: &Track) -> Vec<String> {
    let mut v = Vec::new();
    let up = lead_artist(&t.artist);
    if !up.is_empty() && up != "unknown artist" {
        v.push(up);
    }
    if let Some((a, _)) = t.title.split_once(" - ") {
        let a = lead_artist(a);
        if !a.is_empty() && !v.contains(&a) {
            v.push(a);
        }
    }
    v
}

/// Words that mark another version of a song ("Song sped up", "Song slowed + reverb").
const VERSION_WORDS: &[&str] =
    &["sped up", "speed up", "slowed", "reverb", "nightcore", "daycore", "bass boosted", "8d audio", "remastered", "remaster", "official", "video", "audio", "lyrics", "lyric", "visualizer", "extended mix", "radio edit", "original mix", "hq", "hd"];

fn plain_title(t: &Track, title: &str) -> String {
    let k = song_key(&Track { title: title.to_string(), artist: String::new(), ..t.clone() });
    let mut s = format!(" {} ", k.trim_start_matches("::"));
    for w in VERSION_WORDS {
        s = s.replace(&format!(" {w} "), " ");
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Keys that two uploads of one song share: edits, re-uploads, "Artist - Title" titles and the
/// other services included. The first one names the song.
pub fn versions(t: &Track) -> Vec<String> {
    let mut v = Vec::new();
    let mut push = |a: &str, title: String| {
        let k = format!("{a}::{title}");
        if !title.is_empty() && !v.contains(&k) {
            v.push(k);
        }
    };
    let up = lead_artist(&t.artist);
    if let Some((a, rest)) = t.title.split_once(" - ") {
        push(&lead_artist(a), plain_title(t, rest));
        push(&up, plain_title(t, rest));
    }
    push(&up, plain_title(t, &t.title));
    if v.is_empty() {
        v.push(format!("id::{}", t.id));
    }
    v
}

/// Edits, sample packs, previews and hour-long sets nobody asked for.
pub fn is_junk(t: &Track) -> bool {
    let text = format!("{} {}", t.title, t.style);
    is_edit(&text) || is_not_a_song(&text) || is_type_beat(&t.title) || (t.duration > 0 && !(45..=900).contains(&t.duration))
}

fn is_type_beat(title: &str) -> bool {
    let t = title.to_lowercase();
    t.contains("type beat") || t.contains("typebeat") || t.contains("(preview)") || t.contains("[preview]")
}

impl Taste {
    pub fn new(knobs: Knobs) -> Taste {
        Taste {
            now: 0,
            total: (7.0, 3.0),
            seen: HashSet::new(),
            songs: HashMap::new(),
            artists: HashMap::new(),
            styles: HashMap::new(),
            owned: HashSet::new(),
            blocked_ids: HashSet::new(),
            blocked_songs: HashSet::new(),
            blocked_artists: HashSet::new(),
            session: Vec::new(),
            last_end: 0,
            edits: (0.0, 0.0),
            known: Vec::new(),
            styles_of: Mutex::default(),
            knobs,
        }
    }

    /// Everything up to `now`: `plays` oldest first, `likes` with the time of the like (0 = unknown).
    pub fn learn(plays: &[Heard], likes: &[(Track, u64)], saved: &[Track], now: u64, knobs: Knobs) -> Taste {
        let mut t = Taste::new(knobs);
        let first = plays.first().map_or(now, |p| p.at).min(now);
        for s in saved {
            t.own(s, 0.5, first);
        }
        // In the order things happened: a skip after the like counts for more than one before it.
        let mut likes: Vec<(&Track, u64)> = likes.iter().map(|(t, at)| (t, if *at == 0 { first } else { *at })).collect();
        likes.sort_by_key(|l| l.1);
        let mut next = likes.into_iter().peekable();
        for (i, p) in plays.iter().enumerate() {
            while let Some((l, at)) = next.next_if(|l| l.1 <= p.at) {
                t.own(l, 2.0, at);
            }
            // The song playing right now isn't skipped yet.
            let playing = i + 1 == plays.len() && now.saturating_sub(p.at) < (p.track.duration + 60) * 1000;
            t.hear(p, if playing { verdict(p).max(0.0) } else { verdict(p) });
        }
        for (l, at) in next {
            t.own(l, 2.0, at);
        }
        t.at(now);
        t
    }

    /// Moves the clock: evidence fades, and a long pause ends the session.
    pub fn at(&mut self, now: u64) {
        self.now = now;
        if now.saturating_sub(self.last_end) > SESSION_GAP_MS {
            self.session.clear();
        }
    }

    /// One play and what it said (`verdict`).
    pub fn hear(&mut self, p: &Heard, v: f64) {
        self.at(p.at);
        self.last_end = p.at + p.track.duration.min(1200) * 1000;
        if p.track.duration > 0 && p.track.duration < 30 {
            return;
        }
        if !p.guessed {
            self.session.push((p.track.clone(), v));
            if v > 0.0 { self.total.0 += v } else { self.total.1 -= v }
        }
        self.edits.0 += if is_edit(&p.track.title) { v.max(0.0) } else { 0.0 };
        self.edits.1 += v.max(0.0);
        let key = self.remember(&p.track);
        let (hl, keep) = (self.knobs.half_life_days, self.knobs.keep);
        let e = self.songs.entry(key).or_default();
        e.add(v, p.at, hl, keep);
        e.last = p.at;
        if v <= -1.0 {
            e.skipped = p.at;
        } else if v > 0.0 && !p.guessed {
            e.skipped = 0;
        }
        for a in artists_of(&p.track) {
            self.artists.entry(a).or_default().add(v, p.at, hl, keep);
        }
        for s in self.track_styles(&p.track) {
            self.styles.entry(s).or_default().add(v, p.at, hl, keep.sqrt());
        }
    }

    /// Liked or saved at `at`.
    pub fn own(&mut self, t: &Track, w: f64, at: u64) {
        if t.duration > 0 && t.duration < 30 {
            return;
        }
        let hl = self.knobs.half_life_days;
        let key = self.remember(t);
        self.owned.extend(versions(t));
        self.songs.entry(key).or_default().add(w, at, hl, 1.0);
        for a in artists_of(t) {
            self.artists.entry(a).or_default().add(w / 2.0, at, hl, 1.0);
        }
        for s in self.track_styles(t) {
            self.styles.entry(s).or_default().add(w / 2.0, at, hl, 1.0);
        }
    }

    /// Songs and artists the listener never wants: `prefs.blocked` entries.
    pub fn block(&mut self, list: &[serde_json::Value]) {
        for b in list {
            let s = |k: &str| b[k].as_str().unwrap_or("").to_string();
            if b["kind"].as_str() == Some("artist") {
                for n in [s("name"), s("key")] {
                    let n = lead_artist(&n);
                    if !n.is_empty() {
                        self.blocked_artists.insert(n);
                    }
                }
                continue;
            }
            let id = s("id");
            if !id.is_empty() {
                self.blocked_ids.insert(id.strip_prefix("sc:").unwrap_or(&id).to_string());
            }
            if !s("title").is_empty() {
                let t = Track { id, title: s("title"), artist: s("artist"), ..blank() };
                self.blocked_songs.extend(versions(&t));
            }
        }
    }

    pub fn is_blocked(&self, t: &Track) -> bool {
        self.blocked_ids.contains(&t.id)
            || versions(t).iter().any(|k| self.blocked_songs.contains(k))
            || artists_of(t).iter().any(|a| self.blocked_artists.contains(a))
    }

    fn remember(&mut self, t: &Track) -> String {
        let k = versions(t).swap_remove(0);
        if self.seen.insert(k.clone()) {
            self.known.push((t.clone(), k.clone()));
        }
        k
    }

    fn odds(&self, e: &Evidence, m: f64) -> f64 {
        e.faded(self.now, self.knobs.half_life_days).odds(self.total.0 / (self.total.0 + self.total.1), m)
    }

    fn track_styles(&self, t: &Track) -> Vec<String> {
        let mut m = self.styles_of.lock().unwrap_or_else(|e| e.into_inner());
        m.entry(t.id.clone()).or_insert_with(|| styles(t)).clone()
    }

    /// What is known about this song, in any upload of it, as of now.
    pub fn song(&self, t: &Track) -> Option<Evidence> {
        versions(t).iter().find_map(|k| self.songs.get(k)).map(|e| e.faded(self.now, self.knobs.half_life_days))
    }

    /// Liked or saved, in any upload of it.
    pub fn owns(&self, t: &Track) -> bool {
        versions(t).iter().any(|k| self.owned.contains(k))
    }

    /// Whether offering it as something new would be wrong: owned, heard in the last
    /// `days` days, or skipped in the last sixty.
    pub fn is_stale(&self, t: &Track, days: u64) -> bool {
        self.owns(t) || self.heard_within(t, days * DAY_MS) || self.skipped_lately(t)
    }

    pub fn heard_within(&self, t: &Track, ms: u64) -> bool {
        self.song(t).is_some_and(|e| e.last > 0 && self.now.saturating_sub(e.last) < ms)
    }

    /// Skipped the last time it played, in the last sixty days.
    pub fn skipped_lately(&self, t: &Track) -> bool {
        self.song(t).is_some_and(|e| e.skipped > 0 && self.now.saturating_sub(e.skipped) < 60 * DAY_MS)
    }

    /// Sped up and slowed versions are a real part of what gets heard.
    pub fn likes_edits(&self) -> bool {
        self.edits.1 >= 10.0 && self.edits.0 / self.edits.1 > 0.15
    }

    pub fn knows_artist(&self, t: &Track) -> bool {
        artists_of(t).iter().any(|a| self.artists.contains_key(a))
    }

    pub fn score(&self, t: &Track) -> Score {
        let k = &self.knobs;
        let mut parts: Vec<(f64, Why)> = Vec::new();
        if let Some(e) = self.song(t) {
            parts.push((k.song * self.odds(&e, k.m_song), Why::Song));
        }
        // The name with the most behind it: an uploader or the artist in the title.
        let best = artists_of(t).into_iter().filter_map(|a| self.artists.get(&a).map(|e| (a, *e))).max_by(|x, y| (x.1.yes + x.1.no).total_cmp(&(y.1.yes + y.1.no)));
        if let Some((a, e)) = best {
            parts.push((k.artist * self.odds(&e, k.m_artist), Why::Artist(a)));
        }
        let mut one = |prefix: bool, w: f64| {
            let best = self
                .track_styles(t)
                .into_iter()
                .filter(|s| s.contains('/') == prefix)
                .filter_map(|s| self.styles.get(&s).map(|e| (w * self.odds(e, k.m_style), s)))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((v, s)) = best {
                parts.push((v, Why::Style(s)));
            }
        };
        one(true, k.sub);
        one(false, k.family);
        let value = parts.iter().map(|p| p.0).sum();
        let why = parts.into_iter().max_by(|a, b| a.0.abs().total_cmp(&b.0.abs())).map_or(Why::New, |p| p.1);
        Score { value, why }
    }

    /// The songs that best stand for what the listener likes now, with weights: heard in full,
    /// repeated or liked, not skipped since. Interests (styles, else artists) take turns by
    /// size, so the second and third one get a say, and no artist gives more than two.
    pub fn seeds(&self, n: usize, ok: impl Fn(&Track) -> bool) -> Vec<(Track, f64)> {
        let mut groups: HashMap<String, Vec<(f64, &Track)>> = HashMap::new();
        for (t, k) in &self.known {
            let Some(e) = self.songs.get(k).map(|e| e.faded(self.now, self.knobs.half_life_days)) else { continue };
            if e.skipped > 0 || e.yes <= e.no || !ok(t) || is_junk(t) || self.is_blocked(t) {
                continue;
            }
            // Many repeats of one song count, but less and less.
            let w = (1.0 + e.yes - e.no).ln() + 0.3 * self.score(t).value.clamp(-1.0, 1.0);
            if w > 0.0 {
                groups.entry(self.interest(t)).or_default().push((w, t));
            }
        }
        let mut groups: Vec<(f64, String, Vec<(f64, &Track)>)> = groups
            .into_iter()
            .map(|(k, mut v)| {
                v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
                (v.iter().map(|x| x.0).sum::<f64>().sqrt(), k, v)
            })
            .collect();
        groups.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut out: Vec<(Track, f64)> = Vec::new();
        let mut taken = vec![0usize; groups.len()];
        let mut next = vec![0usize; groups.len()];
        let mut per_artist: HashMap<String, usize> = HashMap::new();
        while out.len() < n {
            // The interest furthest behind its share.
            let Some(g) = (0..groups.len())
                .filter(|&g| next[g] < groups[g].2.len())
                .max_by(|&a, &b| (groups[a].0 / (taken[a] + 1) as f64).total_cmp(&(groups[b].0 / (taken[b] + 1) as f64)).then(b.cmp(&a)))
            else {
                break;
            };
            let (w, t) = groups[g].2[next[g]];
            next[g] += 1;
            let a = per_artist.entry(lead_artist(&t.artist)).or_insert(0);
            if *a >= 2 {
                continue;
            }
            *a += 1;
            taken[g] += 1;
            out.push((t.clone(), w));
        }
        out
    }

    /// The interest a track belongs to: its sub-genre, else its family, else its artist's.
    pub fn interest(&self, t: &Track) -> String {
        let s = self.track_styles(t);
        // Not a style only a stray tag names.
        let sure = Reading::of(t).families();
        let real = |s: &&String| sure.contains(&s.split('/').next().unwrap_or_default());
        s.iter().find(|s| s.contains('/') && real(s)).or(s.iter().find(real)).or(s.first()).cloned().unwrap_or_else(|| format!("artist:{}", lead_artist(&t.artist)))
    }
}

fn blank() -> Track {
    Track {
        id: String::new(),
        title: String::new(),
        artist: String::new(),
        duration: 0,
        artwork: String::new(),
        url: String::new(),
        artist_id: String::new(),
        artist_url: String::new(),
        genre: String::new(),
        style: String::new(),
        source: String::new(),
        path: String::new(),
    }
}

/// "harddance", "harddance/hardtekk": what a track's genre, tags and title say.
fn styles(t: &Track) -> Vec<String> {
    let text = if t.style.trim().is_empty() { format!("{} {}", t.title, t.genre) } else { t.style.clone() };
    let mut fams: Vec<String> = detect_families(&text).into_keys().collect();
    fams.sort_by_key(|f| super::engine::family_rank(f));
    let mut v: Vec<String> = Vec::new();
    for s in track_subs(t, None).into_iter().take(2) {
        if let Some(f) = super::engine::sub_family(&s) {
            v.push(style_key(Some(f), Some(&s)));
        }
    }
    v.extend(fams);
    v
}

/// The seeds of one refresh: one of every three good ones, so the next refresh starts from
/// other songs. `round` 0..3 gives the others.
pub fn rotate(good: &[(Track, f64)], nonce: u64, round: usize) -> Vec<(Track, f64)> {
    good.chunks(3)
        .filter_map(|c| {
            let mut c: Vec<&(Track, f64)> = c.iter().collect();
            c.sort_by(|a, b| noise(&a.0.id, nonce).total_cmp(&noise(&b.0.id, nonce)));
            c.get(round).map(|x| (*x).clone())
        })
        .collect()
}

// ------------------------------------------------------------------
// one list out of many
// ------------------------------------------------------------------

/// A song some source offered: `near` is how close the source says it is (1 = first in the
/// list of a strong seed, higher when several seeds agree).
#[derive(Clone, Debug)]
pub struct Candidate {
    pub track: Track,
    pub near: f64,
    /// Songs of a lower step all come first, whatever the listener's taste (0 = no steps).
    pub step: u8,
}

/// Merges the lists of several seeds: songs near the top score more, and each further list
/// that has the same song adds to it.
pub fn merge(lists: &[(f64, Vec<Track>)]) -> Vec<Candidate> {
    let top = lists.iter().map(|l| l.0).fold(0.0, f64::max).max(1e-9);
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Candidate> = Vec::new();
    for (w, list) in lists {
        let n = list.len().max(1) as f64;
        let mut here = HashSet::new();
        for (i, t) in list.iter().enumerate() {
            let near = (0.5 + 0.5 * w / top) * (1.0 - 0.7 * i as f64 / n);
            let keys = versions(t);
            let hit = keys.iter().find_map(|k| at.get(k).copied());
            let ix = match hit {
                Some(ix) => {
                    if !here.contains(&ix) {
                        out[ix].near = out[ix].near.max(near) + 0.3;
                    }
                    ix
                }
                None => {
                    out.push(Candidate { track: t.clone(), near, step: 0 });
                    out.len() - 1
                }
            };
            here.insert(ix);
            for k in keys {
                at.entry(k).or_insert(ix);
            }
        }
    }
    out
}

pub struct Rerank {
    pub limit: usize,
    pub per_artist: usize,
    /// How much the listener's taste counts next to what the sources say.
    pub taste: f64,
    /// Every n-th place goes to an artist never heard before (0 = none kept).
    pub explore_every: usize,
    /// Share of the list that is YouTube when both platforms have songs left (None = as ranked).
    pub yt_share: Option<f64>,
    /// Small random share of a score, so a refresh differs; the same seed gives the same list.
    pub jitter: f64,
    pub seed: u64,
}

impl Default for Rerank {
    fn default() -> Self {
        Rerank { limit: 30, per_artist: 2, taste: 0.35, explore_every: 5, yt_share: None, jitter: 0.1, seed: 0 }
    }
}

/// 0..1 from a song and a seed: the same every time.
pub fn noise(id: &str, seed: u64) -> f64 {
    let mut h = seed ^ 0xcbf2_9ce4_8422_2325;
    for b in id.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Charts and other lists that keep their own order, without what the listener knows or
/// wouldn't want offered; two songs per artist, one upload each.
pub fn worth_offering(taste: &Taste, list: Vec<Track>) -> Vec<Track> {
    let mut songs = HashSet::new();
    let mut per_artist: HashMap<String, usize> = HashMap::new();
    list.into_iter()
        .filter(|t| {
            if taste.is_blocked(t) || taste.is_stale(t, 0) || is_junk(t) || versions(t).iter().any(|k| songs.contains(k)) {
                return false;
            }
            songs.extend(versions(t));
            let n = per_artist.entry(lead_artist(&t.artist)).or_insert(0);
            *n += 1;
            *n <= 2
        })
        .collect()
}

/// Orders candidates: nearness plus taste, one upload per song, a cap per artist, artists and
/// styles spread out, and a steady share of unheard artists. Blocked songs never pass.
pub fn rerank(taste: &Taste, cands: Vec<Candidate>, o: &Rerank) -> Vec<Track> {
    struct Row {
        t: Track,
        score: f64,
        artist: String,
        style: String,
        fresh: bool,
        yt: bool,
        step: u8,
    }
    let mut songs = HashSet::new();
    let mut rows: Vec<Row> = Vec::new();
    for c in cands {
        if taste.is_blocked(&c.track) {
            continue;
        }
        let s = taste.score(&c.track).value;
        rows.push(Row {
            // tanh: taste moves a song up or down, it never outweighs being near.
            score: c.near + o.taste * s.tanh() + o.jitter * noise(&c.track.id, o.seed),
            artist: lead_artist(&c.track.artist),
            style: taste.interest(&c.track),
            fresh: !taste.knows_artist(&c.track),
            yt: is_yt(&c.track),
            step: c.step,
            t: c.track,
        });
    }
    rows.sort_by(|a, b| a.step.cmp(&b.step).then(b.score.total_cmp(&a.score)).then(a.t.id.cmp(&b.t.id)));
    rows.retain(|r| {
        let keys = versions(&r.t);
        let new = !keys.iter().any(|k| songs.contains(k));
        songs.extend(keys);
        new
    });
    let mut out: Vec<Track> = Vec::new();
    let mut per_artist: HashMap<String, usize> = HashMap::new();
    let mut last: Vec<(String, String)> = Vec::new();
    let mut yt = 0usize;
    while out.len() < o.limit && !rows.is_empty() {
        let step = rows.iter().map(|r| r.step).min().unwrap_or(0);
        // The platform furthest behind its share, while it has songs left.
        let side = o.yt_share.map(|s| (yt as f64) < s * (out.len() + 1) as f64).filter(|want| rows.iter().any(|r| r.step == step && r.yt == *want));
        let on_side = |r: &Row| r.step == step && side.is_none_or(|want| r.yt == want);
        let explore = o.explore_every > 0 && (out.len() + 1) % o.explore_every == 0 && rows.iter().any(|r| r.fresh && on_side(r));
        let mut best: Option<(usize, f64)> = None;
        for (i, r) in rows.iter().enumerate() {
            if (explore && !r.fresh) || !on_side(r) {
                continue;
            }
            let mut s = r.score;
            for (d, (a, st)) in last.iter().rev().take(4).enumerate() {
                if *a == r.artist {
                    s -= 1.0 / (d + 1) as f64;
                }
                if *st == r.style {
                    s -= 0.06;
                }
            }
            if best.is_none_or(|(_, b)| s > b) {
                best = Some((i, s));
            }
        }
        let Some((i, _)) = best else { break };
        let r = rows.remove(i);
        let n = per_artist.entry(r.artist.clone()).or_insert(0);
        if o.per_artist > 0 && *n >= o.per_artist {
            continue;
        }
        *n += 1;
        yt += r.yt as usize;
        last.push((r.artist, r.style));
        out.push(r.t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 20_000 * DAY_MS;

    fn tr(id: &str, artist: &str, title: &str, genre: &str) -> Track {
        Track { id: id.into(), title: title.into(), artist: artist.into(), duration: 200, genre: genre.into(), style: genre.into(), ..blank() }
    }

    fn heard(t: &Track, days_ago: u64, ms: u64) -> Heard {
        Heard { track: t.clone(), at: NOW - days_ago * DAY_MS - 3_600_000, ms, guessed: false }
    }

    fn learn(plays: &[Heard], likes: &[(Track, u64)]) -> Taste {
        Taste::learn(plays, likes, &[], NOW, Knobs::default())
    }

    #[test]
    fn a_play_says_how_it_went() {
        let t = tr("1", "A", "One", "");
        let v = |ms| verdict(&heard(&t, 1, ms));
        assert_eq!((v(200_000), v(120_000), v(80_000), v(20_000), v(2_000), v(0)), (1.0, 0.5, 0.0, -1.0, -0.5, 0.0));
        assert_eq!(verdict(&Heard { guessed: true, ..heard(&t, 1, 200_000) }), 0.3);
        // Five minutes of an hour-long set is a listen.
        assert_eq!(verdict(&heard(&Track { duration: 3600, ..t.clone() }, 1, 300_000)), 1.0);
    }

    #[test]
    fn uploads_of_one_song_match() {
        let same = |a: &Track, b: &Track| versions(a).iter().any(|k| versions(b).contains(k));
        let song = tr("1", "Ann", "Night Drive", "");
        for (artist, title) in [
            ("Ann - Topic", "Night Drive"),
            ("Ann, Bob & Cy", "Night Drive (feat. Bob)"),
            ("AnnVEVO", "Ann - Night Drive (Official Video)"),
            ("best uploads", "Ann - Night Drive [HQ]"),
            ("Ann", "Night Drive sped up"),
            ("Ann", "Night Drive (Slowed + Reverb)"),
        ] {
            assert!(same(&song, &tr("2", artist, title, "")), "{artist} | {title}");
        }
        assert!(!same(&song, &tr("2", "Dan", "Night Drive", "")), "another artist's song");
        assert!(!same(&song, &tr("2", "Ann", "Day Drive", "")));
        assert_eq!(artists_of(&tr("1", "best uploads", "Ann - Night Drive", "")), ["best uploads", "ann"]);
        assert!(!same(&tr("1", "", "???", ""), &tr("2", "", "!!!", "")), "no letters: only the id counts");
    }

    #[test]
    fn junk_is_spotted() {
        for title in ["Song (sped up)", "Dark Type Beat 2024", "New Single [preview]", "Serum Presets Vol 2", "Song nightcore"] {
            assert!(is_junk(&tr("1", "A", title, "")), "{title}");
        }
        assert!(is_junk(&Track { duration: 3600, ..tr("1", "A", "Live Set", "") }));
        assert!(!is_junk(&tr("1", "A", "Beat It", "")));
    }

    #[test]
    fn skips_count_against_song_artist_and_style() {
        let (good, bad) = (tr("1", "Ann", "One", "Hardtekk"), tr("2", "Bob", "Two", "Deep House"));
        let mut plays: Vec<Heard> = Vec::new();
        for d in (1..8).rev() {
            plays.push(heard(&good, d, 200_000));
            plays.push(Heard { at: NOW - d * DAY_MS, ..heard(&bad, d, 10_000) });
        }
        let t = learn(&plays, &[]);
        assert!(t.score(&good).value > 0.0 && t.score(&bad).value < 0.0);
        let by_ann = t.score(&tr("8", "Ann", "New one", ""));
        assert_eq!(by_ann.why, Why::Artist("ann".into()));
        assert!(by_ann.value > t.score(&tr("9", "Bob", "New two", "")).value);
        assert!(t.score(&tr("10", "Zed", "x", "Hardtekk")).value > t.score(&tr("11", "Zed", "y", "Deep House")).value);
        assert_eq!(t.score(&tr("12", "Zed", "x", "")).why, Why::New);
        assert!(t.skipped_lately(&bad) && t.is_stale(&bad, 0));
        assert!(!t.seeds(5, |_| true).iter().any(|s| s.0.id == "2"), "no search starts from a skipped song");
    }

    #[test]
    fn a_skip_counts_at_once() {
        let ann = tr("1", "Ann", "One", "Hardtekk");
        let mut plays: Vec<Heard> = (1..6).rev().map(|d| heard(&ann, d, 200_000)).collect();
        let next = tr("5", "Ann", "Five", "Hardtekk");
        let before = learn(&plays, &[]).score(&next).value;
        let skip = |at| Heard { at, ..heard(&tr("2", "Ann", "Two", "Hardtekk"), 0, 10_000) };
        plays.push(skip(NOW - 8 * 60_000));
        plays.push(Heard { at: NOW - 7 * 60_000, ..heard(&tr("3", "Cy", "Three", "Techno"), 0, 200_000) });
        let live = learn(&plays, &[]);
        assert!(live.score(&next).value < before);
        assert_eq!(live.session.len(), 2);
        // Heard in full again afterwards: forgiven.
        plays.push(Heard { at: NOW - 3 * 60_000, ..heard(&ann, 0, 200_000) });
        assert!(learn(&plays, &[]).score(&next).value > live.score(&next).value);
    }

    #[test]
    fn the_song_playing_now_is_not_a_skip() {
        let t = tr("1", "Ann", "One", "");
        let p = Heard { at: NOW - 20_000, ..heard(&t, 0, 20_000) };
        assert!(!learn(&[p], &[]).skipped_lately(&t));
    }

    #[test]
    fn seeds_cover_every_interest() {
        let mut plays = Vec::new();
        for i in 0..30u64 {
            // One long evening of a single genre, a few songs of two others.
            let at = NOW - 2 * DAY_MS + i * 210_000;
            plays.push(Heard { at, ..heard(&tr(&format!("1{i}"), &format!("T{}", i % 10), &format!("t{i}"), "Hardtekk"), 0, 200_000) });
        }
        for i in 0..4u64 {
            let at = NOW - DAY_MS + i * 210_000;
            plays.push(Heard { at, ..heard(&tr(&format!("2{i}"), &format!("H{i}"), &format!("h{i}"), "Deep House"), 0, 200_000) });
            plays.push(Heard { at: at + 9 * 3_600_000, ..heard(&tr(&format!("3{i}"), &format!("J{i}"), &format!("j{i}"), "Jazz"), 0, 200_000) });
        }
        let t = learn(&plays, &[]);
        let seeds = t.seeds(8, |_| true);
        let of = |p: char| seeds.iter().filter(|s| s.0.id.starts_with(p)).count();
        assert_eq!(seeds.len(), 8);
        assert!(of('1') >= 3 && of('2') >= 1 && of('3') >= 1, "{} {} {}", of('1'), of('2'), of('3'));
        let mut artists: Vec<&str> = seeds.iter().map(|s| s.0.artist.as_str()).collect();
        artists.sort();
        assert!(artists.windows(3).all(|w| w[0] != w[2]), "two songs per artist at most");
    }

    #[test]
    fn blocked_songs_never_pass_in_any_upload() {
        let mut t = learn(&[], &[]);
        t.block(&[
            json!({ "kind": "song", "id": "sc:1", "title": "One", "artist": "Ann" }),
            json!({ "kind": "artist", "key": "bob", "name": "Bob" }),
        ]);
        let c = [tr("1", "Ann", "One", ""), tr("yt:aaaaaaaaaaa", "Ann - Topic", "One", ""), tr("3", "Bob", "x", ""), tr("4", "Uploads", "Bob - y", ""), tr("5", "Cy", "z", "")];
        let out = rerank(&t, merge(&[(1.0, c.to_vec())]), &Rerank::default());
        assert_eq!(out.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["5"]);
    }

    #[test]
    fn lists_merge_and_spread() {
        let a: Vec<Track> = (0..6).map(|i| tr(&format!("1{i}"), "Ann", &format!("a{i}"), "Hardtekk")).collect();
        let mut b: Vec<Track> = (0..6).map(|i| tr(&format!("2{i}"), &format!("B{i}"), &format!("b{i}"), "Techno")).collect();
        b.push(tr("30", "Uploads", "Ann - a3 (Official Audio)", ""));
        let m = merge(&[(2.0, a), (1.0, b)]);
        assert_eq!(m.len(), 12, "one entry per song");
        let near = |id: &str| m.iter().find(|c| c.track.id == id).unwrap().near;
        assert!(near("13") > near("12"), "in both lists");
        let t = learn(&[], &[]);
        let o = Rerank { seed: 7, ..Default::default() };
        let out = rerank(&t, m.clone(), &o);
        assert_eq!(out.iter().filter(|t| t.artist == "Ann").count(), 2);
        assert!(out.windows(2).all(|w| w[0].artist != w[1].artist));
        let ids = |v: Vec<Track>| v.into_iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(out), ids(rerank(&t, m, &o)), "same seed, same list");
    }

    #[test]
    fn charts_keep_their_order_without_known_and_junk() {
        let liked = tr("1", "Ann", "One", "");
        let t = learn(&[heard(&tr("2", "Bob", "Two", ""), 3, 10_000)], &[(liked.clone(), NOW)]);
        let list = vec![
            tr("9", "Cy", "nine", ""),
            Track { id: "yt:aaaaaaaaaaa".into(), ..liked },
            tr("2", "Bob", "Two", ""),
            tr("3", "Cy", "Three (sped up)", ""),
            tr("8", "Cy", "eight", ""),
            tr("7", "Cy", "seven", ""),
            tr("6", "Dee", "six", ""),
        ];
        let ids: Vec<String> = worth_offering(&t, list).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, ["9", "8", "6"]);
    }

    #[test]
    fn both_platforms_keep_their_share() {
        let sc: Vec<Track> = (0..20).map(|i| tr(&format!("1{i}"), &format!("S{i}"), &format!("s{i}"), "")).collect();
        let yt: Vec<Track> = (0..20).map(|i| Track { source: "ytm".into(), ..tr(&format!("yt:aaaaaaaaa{i:02}"), &format!("Y{i}"), &format!("y{i}"), "") }).collect();
        let t = learn(&[], &[]);
        let o = Rerank { limit: 10, yt_share: Some(0.4), ..Default::default() };
        let n = |out: Vec<Track>| out.iter().filter(|t| is_yt(t)).count();
        assert_eq!(n(rerank(&t, merge(&[(3.0, sc), (1.0, yt.clone())]), &o)), 4);
        assert_eq!(n(rerank(&t, merge(&[(1.0, yt)]), &o)), 10, "one platform failed: the other fills the list");
    }
}
