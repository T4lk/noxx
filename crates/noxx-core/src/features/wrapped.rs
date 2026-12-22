//! noxx Wrapped: a week, month, year or all of your listening, told in numbers.
//!
//! Every play and the time actually listened go to `listening.jsonl` in the app data
//! folder, one JSON object per line, appended (never rewritten), so a year of plays costs
//! one short line each and nothing is lost to the 1000-entry cap of `history.json`:
//!   {"t":{track}}                      a song's details, the first time it shows up
//!   {"p":"<id>","at":ms}               a play started
//!   {"l":"<id>","at":ms,"ms":n}        n ms of it heard, ending at `at`
//!   {"l":…,"est":1}                    a guess (whole song) for a play from before the log
//! The first load without a log seeds it from `history.json`.
//!
//! Commands (`core.call("wrapped.<cmd>", args)`):
//!   start   { track }          -> {}       a play started
//!   listen  { id, ms }         -> {}       ms heard of the song playing (sent in chunks)
//!   summary { period, back? }  -> Wrapped  period "week" | "month" | "year" | "all"; `back`
//!                                          steps to earlier ones (1 = last week …)
//!   clear                      -> {}

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::soundcloud::Track;
use crate::AppHandle;

const FILE: &str = "listening.jsonl";
/// A play counts once this much of it was heard (or half of a shorter song), like a stream.
const COUNTS_MS: u64 = 30_000;
/// A guessed listen never exceeds this (hour-long mixes from the old history).
const EST_CAP_MS: u64 = 10 * 60_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Ev {
    Play { id: String, at: u64 },
    Listen { id: String, at: u64, ms: u64, est: bool },
}

#[derive(Debug, Default)]
pub struct Log {
    pub tracks: HashMap<String, Track>,
    pub events: Vec<Ev>,
}

impl Log {
    /// Parses the file; broken lines (a crash mid-write) are skipped.
    pub fn parse(text: &str) -> Log {
        let mut log = Log::default();
        for line in text.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            if let Some(t) = v.get("t") {
                if let Ok(t) = serde_json::from_value::<Track>(t.clone()) {
                    log.tracks.insert(t.id.clone(), t);
                }
            } else if let Some(id) = v.get("p").and_then(Value::as_str) {
                let at = v["at"].as_u64().unwrap_or(0);
                log.events.push(Ev::Play { id: id.to_string(), at });
            } else if let Some(id) = v.get("l").and_then(Value::as_str) {
                log.events.push(Ev::Listen {
                    id: id.to_string(),
                    at: v["at"].as_u64().unwrap_or(0),
                    ms: v["ms"].as_u64().unwrap_or(0),
                    est: v.get("est").is_some(),
                });
            }
        }
        log
    }

    /// The lines that seed a new log from `history.json` (newest first there): each play
    /// heard in full, capped at ten minutes.
    pub fn seed_lines(history: &[super::history::Entry]) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for e in history.iter().rev() {
            let t = &e.track;
            if t.id.is_empty() || e.played_at == 0 {
                continue;
            }
            if seen.insert(t.id.clone()) {
                out.push(json!({ "t": t }).to_string());
            }
            let ms = (t.duration * 1000).min(EST_CAP_MS);
            out.push(json!({ "p": t.id, "at": e.played_at }).to_string());
            out.push(json!({ "l": t.id, "at": e.played_at + ms, "ms": ms, "est": 1 }).to_string());
        }
        out
    }
}

pub(crate) struct Store {
    path: PathBuf,
    log: Mutex<Log>,
}

impl Store {
    fn open(path: PathBuf, seed: impl FnOnce() -> Vec<String>) -> Store {
        match std::fs::read(&path) {
            Ok(bytes) => {
                // A damaged stretch costs its own lines, not the whole log.
                let store = Store { log: Mutex::new(Log::parse(&String::from_utf8_lossy(&bytes))), path };
                if bytes.last().is_some_and(|b| *b != b'\n') {
                    // A line cut off by a crash: the next one starts on its own.
                    store.append(&[]);
                }
                store
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let lines = seed();
                let store = Store { log: Mutex::new(Log::parse(&lines.join("\n"))), path };
                // Created even when empty: the seed runs once.
                store.append(&lines);
                store
            }
            Err(e) => {
                log::warn!("wrapped: read {}: {e}", path.display());
                Store { log: Mutex::default(), path }
            }
        }
    }

    fn append(&self, lines: &[String]) {
        let res = std::fs::OpenOptions::new().create(true).append(true).open(&self.path).and_then(|mut f| {
            let mut buf = lines.join("\n");
            buf.push('\n');
            f.write_all(buf.as_bytes())
        });
        if let Err(e) = res {
            log::warn!("wrapped: write {}: {e}", self.path.display());
        }
    }
}

pub(crate) fn store(app: &AppHandle) -> &Store {
    app.slots.wrapped.get_or_init(|| Store::open(app.data_dir.join(FILE), || Log::seed_lines(&super::history::entries(app))))
}

pub fn setup(app: &AppHandle) {
    let app = app.clone();
    tokio::task::spawn_blocking(move || {
        store(&app);
    });
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub async fn handle(app: &AppHandle, cmd: &str, args: Value) -> super::Out {
    let app = app.clone();
    let cmd = cmd.to_string();
    // File work and the year's sums stay off the async workers.
    tokio::task::spawn_blocking(move || handle_blocking(&app, &cmd, args))
        .await
        .map_err(|e| e.to_string())?
}

fn handle_blocking(app: &AppHandle, cmd: &str, args: Value) -> super::Out {
    let s = store(app);
    match cmd {
        "start" => {
            let track: Track = serde_json::from_value(args.get("track").cloned().unwrap_or(Value::Null))
                .map_err(|e| format!("wrapped.start: bad track: {e}"))?;
            if track.id.is_empty() {
                return Ok(json!({}));
            }
            let at = now_ms();
            let mut lines = Vec::new();
            {
                let mut log = s.log.lock().map_err(|e| e.to_string())?;
                if !log.tracks.contains_key(&track.id) {
                    lines.push(json!({ "t": track }).to_string());
                }
                lines.push(json!({ "p": track.id, "at": at }).to_string());
                log.tracks.insert(track.id.clone(), track.clone());
                log.events.push(Ev::Play { id: track.id, at });
                s.append(&lines);
            }
            Ok(json!({}))
        }
        "listen" => {
            let id = args.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            let ms = args.get("ms").and_then(Value::as_u64).unwrap_or(0);
            if id.is_empty() || ms == 0 {
                return Ok(json!({}));
            }
            let at = now_ms();
            let mut log = s.log.lock().map_err(|e| e.to_string())?;
            s.append(&[json!({ "l": id, "at": at, "ms": ms }).to_string()]);
            log.events.push(Ev::Listen { id, at, ms, est: false });
            Ok(json!({}))
        }
        "summary" => {
            let period = Period::from_str(args.get("period").and_then(Value::as_str).unwrap_or("year"));
            let back = args.get("back").and_then(Value::as_u64).unwrap_or(0) as u32;
            let range = Range::of(period, back, Local::now().naive_local());
            let log = s.log.lock().map_err(|e| e.to_string())?;
            let w = summarize(&log, &range, &local_time);
            serde_json::to_value(w).map_err(|e| e.to_string())
        }
        "clear" => {
            let mut log = s.log.lock().map_err(|e| e.to_string())?;
            *log = Log::default();
            // Emptied, not removed: a missing file would seed again from history.
            std::fs::write(&s.path, b"").map_err(|e| e.to_string())?;
            Ok(json!({}))
        }
        _ => Err(format!("unknown command: wrapped.{cmd}")),
    }
}

/// Unix ms to the local wall clock.
pub fn local_time(ms: u64) -> NaiveDateTime {
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|t| t.naive_local())
        .unwrap_or_default()
}

// ====================================================================== periods

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    Week,
    Month,
    #[default]
    Year,
    All,
}

impl Period {
    pub fn from_str(s: &str) -> Period {
        match s {
            "week" => Period::Week,
            "month" => Period::Month,
            "all" => Period::All,
            _ => Period::Year,
        }
    }
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// A stretch of local time: `[start, end)`, or everything for all time.
#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    pub period: Period,
    pub start: Option<NaiveDateTime>,
    pub end: Option<NaiveDateTime>,
    /// "This week", "Last month", "March 2026", "2025", "All time".
    pub title: String,
}

impl Range {
    /// The `back`-th period before the one holding `now` (weeks start on Monday).
    pub fn of(period: Period, back: u32, now: NaiveDateTime) -> Range {
        let today = now.date();
        let midnight = |d: NaiveDate| d.and_hms_opt(0, 0, 0).unwrap_or_default();
        let month_start = |y: i32, m0: i32| {
            let y = y + m0.div_euclid(12);
            NaiveDate::from_ymd_opt(y, m0.rem_euclid(12) as u32 + 1, 1).unwrap_or(today)
        };
        let (start, end, title) = match period {
            Period::All => return Range { period, start: None, end: None, title: "All time".into() },
            Period::Week => {
                let monday = today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64)
                    - chrono::Duration::weeks(back as i64);
                let sunday = monday + chrono::Duration::days(6);
                let title = match back {
                    0 => "This week".to_string(),
                    1 => "Last week".to_string(),
                    _ if monday.month() == sunday.month() => {
                        format!("{} {}–{}", &MONTHS[monday.month0() as usize][..3], monday.day(), sunday.day())
                    }
                    _ => format!(
                        "{} {} – {} {}",
                        &MONTHS[monday.month0() as usize][..3],
                        monday.day(),
                        &MONTHS[sunday.month0() as usize][..3],
                        sunday.day()
                    ),
                };
                (monday, monday + chrono::Duration::days(7), title)
            }
            Period::Month => {
                let m0 = today.month0() as i32 - back as i32;
                let first = month_start(today.year(), m0);
                let title = match back {
                    0 => "This month".to_string(),
                    1 => "Last month".to_string(),
                    _ => format!("{} {}", MONTHS[first.month0() as usize], first.year()),
                };
                (first, month_start(today.year(), m0 + 1), title)
            }
            Period::Year => {
                let y = today.year() - back as i32;
                let first = NaiveDate::from_ymd_opt(y, 1, 1).unwrap_or(today);
                (first, NaiveDate::from_ymd_opt(y + 1, 1, 1).unwrap_or(today), y.to_string())
            }
        };
        Range { period, start: Some(midnight(start)), end: Some(midnight(end)), title }
    }

    pub fn contains(&self, t: NaiveDateTime) -> bool {
        self.start.is_none_or(|s| t >= s) && self.end.is_none_or(|e| t < e)
    }
}

// ====================================================================== the summary

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wrapped {
    pub period: Period,
    /// "This week", "March 2026", "2025", "All time".
    pub title: String,
    /// First and last day of the period ("YYYY-MM-DD"; all time: of the listening).
    pub from: String,
    pub to: String,
    pub minutes: u64,
    /// Plays heard for 30 s or more (or half of a shorter song).
    pub plays: u32,
    /// Plays left before that.
    pub skips: u32,
    pub songs: u32,
    pub artists: u32,
    pub top_songs: Vec<TopSong>,
    pub top_artists: Vec<TopArtist>,
    /// By minutes, most first (percent of the minutes with a genre).
    pub genres: Vec<Share>,
    /// SoundCloud / YouTube / … by minutes.
    pub sources: Vec<Share>,
    /// Minutes over the period: days of a week or month, months of a year, years of all time.
    pub timeline: Vec<Bucket>,
    /// Minutes per local hour.
    pub hours: Vec<u64>,
    /// Minutes per weekday, Monday first.
    pub weekdays: Vec<u64>,
    pub top_day: Option<Day>,
    /// Most days in a row with music.
    pub streak: u32,
    pub first_song: Option<Track>,
    pub on_repeat: Option<Repeat>,
    pub personality: Personality,
    /// Part of the period comes from the old history (whole songs assumed).
    pub estimated: bool,
    /// The first day with listening in the period, "YYYY-MM-DD".
    pub since: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Bucket {
    pub label: String,
    pub minutes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopSong {
    pub track: Track,
    pub plays: u32,
    pub minutes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopArtist {
    pub name: String,
    pub artist_id: String,
    /// The cover of their most played song.
    pub artwork: String,
    pub minutes: u64,
    pub plays: u32,
    pub top_song: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Share {
    pub name: String,
    pub pct: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Day {
    pub date: String,
    pub minutes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repeat {
    pub track: Track,
    pub plays: u32,
    pub date: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Personality {
    pub key: String,
    pub name: String,
    pub blurb: String,
}

/// "Daft Punk - Topic" and "Daft Punk" are one artist.
fn artist_key(name: &str) -> String {
    let n = name.trim();
    let n = n.strip_suffix(" - Topic").unwrap_or(n);
    n.to_lowercase()
}

fn display_artist(name: &str) -> String {
    let n = name.trim();
    n.strip_suffix(" - Topic").unwrap_or(n).to_string()
}

/// "drum & bass", "Drum and Bass" and "DnB " count as one genre, shown as first seen.
fn genre_key(g: &str) -> String {
    let g = g.trim().to_lowercase().replace(" and ", " & ").replace('-', " ");
    match g.as_str() {
        "dnb" | "d&b" | "drum&bass" => "drum & bass".into(),
        "hiphop" | "hip hop & rap" | "rap" => "hip hop".into(),
        "r&b & soul" | "rnb" => "r&b".into(),
        _ => g,
    }
}

fn source_name(t: &Track) -> &'static str {
    match t.source.as_str() {
        "youtube" => "YouTube",
        "ytm" => "YouTube Music",
        "local" | "file" => "Your files",
        "spotify" => "Spotify",
        _ if t.id.starts_with("yt:") => "YouTube",
        _ if t.id.starts_with("local:") || !t.path.is_empty() => "Your files",
        _ => "SoundCloud",
    }
}

/// Percent shares of `m`, biggest first, at most `n`; rounded so the shown ones never pass 100.
fn shares(m: HashMap<String, u64>, n: usize) -> Vec<Share> {
    let total: u64 = m.values().sum();
    if total == 0 {
        return Vec::new();
    }
    let mut v: Vec<(String, u64)> = m.into_iter().filter(|(_, ms)| *ms > 0).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(n);
    v.into_iter()
        .map(|(name, ms)| Share { name, pct: (ms * 100 / total) as u32 })
        .filter(|s| s.pct > 0)
        .collect()
}

/// One play: the song and how much of it was heard.
struct PlayAcc {
    id: String,
    at: u64,
    ms: u64,
}

pub fn summarize(log: &Log, range: &Range, local: &dyn Fn(u64) -> NaiveDateTime) -> Wrapped {
    let in_year = |at: u64| range.contains(local(at));

    // Listening chunks belong to the newest play of that song before them.
    let mut plays: Vec<PlayAcc> = Vec::new();
    let mut open: HashMap<&str, usize> = HashMap::new();
    let mut song_ms: HashMap<&str, u64> = HashMap::new();
    let mut artist_ms: HashMap<String, u64> = HashMap::new();
    let mut genre_ms: HashMap<String, u64> = HashMap::new();
    let mut genre_label: HashMap<String, String> = HashMap::new();
    let mut source_ms: HashMap<String, u64> = HashMap::new();
    let mut day_ms: BTreeMap<NaiveDate, u64> = BTreeMap::new();
    let mut hours = vec![0u64; 24];
    let mut weekdays = vec![0u64; 7];
    let mut total_ms = 0u64;
    let mut estimated = false;

    for e in &log.events {
        match e {
            Ev::Play { id, at } => {
                open.insert(id.as_str(), plays.len());
                plays.push(PlayAcc { id: id.clone(), at: *at, ms: 0 });
            }
            Ev::Listen { id, at, ms, est } => {
                if let Some(&i) = open.get(id.as_str()) {
                    plays[i].ms += ms;
                }
                if !in_year(*at) || *ms == 0 {
                    continue;
                }
                estimated |= est;
                // The chunk ends at `at`; its minutes go to when it started (close enough for
                // 30 s chunks; a guessed whole song lands where it began).
                let when = local(at.saturating_sub(*ms));
                let when = if range.contains(when) { when } else { local(*at) };
                total_ms += ms;
                *song_ms.entry(id.as_str()).or_default() += ms;
                hours[when.hour() as usize] += ms;
                weekdays[when.weekday().num_days_from_monday() as usize] += ms;
                *day_ms.entry(when.date()).or_default() += ms;
                if let Some(t) = log.tracks.get(id) {
                    if !t.artist.trim().is_empty() {
                        *artist_ms.entry(artist_key(&t.artist)).or_default() += ms;
                    }
                    if !t.genre.trim().is_empty() {
                        let k = genre_key(&t.genre);
                        genre_label.entry(k.clone()).or_insert_with(|| t.genre.trim().to_string());
                        *genre_ms.entry(k).or_default() += ms;
                    }
                    *source_ms.entry(source_name(t).to_string()).or_default() += ms;
                }
            }
        }
    }

    // Counted plays of this year.
    let counts = |p: &PlayAcc| {
        let dur = log.tracks.get(&p.id).map(|t| t.duration * 1000).unwrap_or(0);
        let need = if dur > 0 { COUNTS_MS.min(dur / 2) } else { COUNTS_MS };
        p.ms >= need
    };
    let mut play_n = 0u32;
    let mut skips = 0u32;
    let mut song_plays: HashMap<&str, u32> = HashMap::new();
    let mut artist_plays: HashMap<String, u32> = HashMap::new();
    let mut per_day: HashMap<(NaiveDate, &str), u32> = HashMap::new();
    let mut first: Option<&PlayAcc> = None;
    for p in plays.iter().filter(|p| in_year(p.at)) {
        if !counts(p) {
            skips += 1;
            continue;
        }
        play_n += 1;
        *song_plays.entry(p.id.as_str()).or_default() += 1;
        if let Some(t) = log.tracks.get(&p.id) {
            *artist_plays.entry(artist_key(&t.artist)).or_default() += 1;
        }
        *per_day.entry((local(p.at).date(), p.id.as_str())).or_default() += 1;
        if first.is_none_or(|f| p.at < f.at) {
            first = Some(p);
        }
    }

    // Top songs: plays, then minutes.
    let mut songs: Vec<(&str, u32, u64)> = song_ms
        .iter()
        .map(|(id, ms)| (*id, song_plays.get(id).copied().unwrap_or(0), *ms))
        .filter(|(id, _, _)| log.tracks.contains_key(*id))
        .collect();
    songs.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then(a.0.cmp(b.0)));
    let top_songs: Vec<TopSong> = songs
        .iter()
        .take(5)
        .map(|(id, plays, ms)| TopSong { track: log.tracks[*id].clone(), plays: *plays, minutes: ms / 60_000 })
        .collect();

    // Top artists: minutes. Name, cover and best song from their most played song.
    let mut artists: Vec<(&String, &u64)> = artist_ms.iter().collect();
    artists.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let top_artists: Vec<TopArtist> = artists
        .iter()
        .take(5)
        .map(|(key, ms)| {
            let best = songs
                .iter()
                .find(|(id, _, _)| log.tracks.get(*id).is_some_and(|t| artist_key(&t.artist) == **key))
                .map(|(id, _, _)| &log.tracks[*id]);
            TopArtist {
                name: best.map(|t| display_artist(&t.artist)).unwrap_or_else(|| key.to_string()),
                artist_id: best.map(|t| t.artist_id.clone()).unwrap_or_default(),
                artwork: best.map(|t| t.artwork.clone()).unwrap_or_default(),
                minutes: **ms / 60_000,
                plays: artist_plays.get(*key).copied().unwrap_or(0),
                top_song: best.map(|t| t.title.clone()).unwrap_or_default(),
            }
        })
        .collect();

    let mut genres = shares(genre_ms, 5);
    for g in &mut genres {
        if let Some(l) = genre_label.get(&g.name) {
            g.name = l.clone();
        }
    }
    let sources = shares(source_ms, 4);

    let top_day = day_ms
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .map(|(d, ms)| Day { date: d.to_string(), minutes: ms / 60_000 });

    // Longest run of days with at least a minute.
    let mut streak = 0u32;
    let mut run = 0u32;
    let mut prev: Option<NaiveDate> = None;
    for (d, ms) in &day_ms {
        if *ms < 60_000 {
            continue;
        }
        run = match prev {
            Some(p) if p.succ_opt() == Some(*d) => run + 1,
            _ => 1,
        };
        streak = streak.max(run);
        prev = Some(*d);
    }

    let on_repeat = per_day
        .iter()
        .filter(|(_, n)| **n >= 3)
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.0.cmp(&a.0.0)))
        .and_then(|((d, id), n)| {
            log.tracks.get(*id).map(|t| Repeat { track: t.clone(), plays: *n, date: d.to_string() })
        });

    let timeline = timeline(range, &day_ms);
    let first_day = range.start.map(|s| s.date()).or_else(|| day_ms.keys().next().copied());
    let last_day = range
        .end
        .map(|e| e.date() - chrono::Duration::days(1))
        .or_else(|| day_ms.keys().next_back().copied());
    let mut w = Wrapped {
        period: range.period,
        title: range.title.clone(),
        from: first_day.map(|d| d.to_string()).unwrap_or_default(),
        to: last_day.map(|d| d.to_string()).unwrap_or_default(),
        minutes: total_ms / 60_000,
        plays: play_n,
        skips,
        songs: song_ms.len() as u32,
        artists: artist_ms.len() as u32,
        top_songs,
        top_artists,
        genres,
        sources,
        timeline,
        hours,
        weekdays,
        top_day,
        streak,
        first_song: first.and_then(|p| log.tracks.get(&p.id).cloned()),
        on_repeat,
        personality: Personality::default(),
        estimated,
        since: day_ms.keys().next().map(|d| d.to_string()).unwrap_or_default(),
    };
    for m in w.hours.iter_mut().chain(w.weekdays.iter_mut()) {
        *m /= 60_000;
    }
    w.personality = personality(&w, total_ms);
    w
}

/// Minutes per day (week, month), month (year) or year (all time); `day_ms` is in ms.
fn timeline(range: &Range, day_ms: &BTreeMap<NaiveDate, u64>) -> Vec<Bucket> {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let sum = |from: NaiveDate, to: NaiveDate| day_ms.range(from..to).map(|(_, ms)| ms).sum::<u64>() / 60_000;
    let (Some(start), Some(end)) = (range.start.map(|s| s.date()), range.end.map(|e| e.date())) else {
        // All time: one bar per year with listening, oldest first.
        let (Some(first), Some(last)) = (day_ms.keys().next(), day_ms.keys().next_back()) else { return Vec::new() };
        return (first.year()..=last.year())
            .map(|y| {
                let a = NaiveDate::from_ymd_opt(y, 1, 1).unwrap_or(*first);
                let b = NaiveDate::from_ymd_opt(y + 1, 1, 1).unwrap_or(*last);
                Bucket { label: y.to_string(), minutes: sum(a, b) }
            })
            .collect();
    };
    match range.period {
        Period::Year => (0..12)
            .map(|m| {
                let a = NaiveDate::from_ymd_opt(start.year(), m + 1, 1).unwrap_or(start);
                let b = if m == 11 { end } else { NaiveDate::from_ymd_opt(start.year(), m + 2, 1).unwrap_or(end) };
                Bucket { label: MONTHS[m as usize][..3].to_string(), minutes: sum(a, b) }
            })
            .collect(),
        _ => start
            .iter_days()
            .take_while(|d| *d < end)
            .map(|d| Bucket {
                label: if range.period == Period::Week { DAYS[d.weekday().num_days_from_monday() as usize].to_string() } else { d.day().to_string() },
                minutes: sum(d, d + chrono::Duration::days(1)),
            })
            .collect(),
    }
}

/// The listener this period describes, from the first rule that fits.
pub fn personality(w: &Wrapped, total_ms: u64) -> Personality {
    let p = |key: &str, name: &str, blurb: String| Personality { key: key.into(), name: name.into(), blurb };
    let minutes = w.minutes.max(1);
    let night: u64 = [22, 23, 0, 1, 2, 3].iter().map(|h| w.hours[*h]).sum();
    let morning: u64 = (5..10).map(|h| w.hours[h]).sum();
    let top_artist = w.top_artists.first();
    let artist_share = top_artist.map(|a| a.minutes * 100 / minutes).unwrap_or(0);
    let top_song = w.top_songs.first();
    if total_ms < 10 * 60_000 {
        return p("fresh", "The Newcomer", "Your noxx story is just starting. Press play and come back later.".into());
    }
    if night * 100 / minutes >= 35 {
        return p(
            "owl",
            "The Night Owl",
            format!("{}% of your listening happened after 10 pm. The best songs come out at night.", night * 100 / minutes),
        );
    }
    if let Some(a) = top_artist.filter(|_| artist_share >= 25) {
        return p(
            "loyal",
            "The Loyalist",
            format!("{} got {}% of your time. Some bonds don't need explaining.", a.name, artist_share),
        );
    }
    if let Some(s) = top_song.filter(|s| s.plays >= 20 && s.plays * 100 / w.plays.max(1) >= 5) {
        return p(
            "repeat",
            "The Replayer",
            format!("You played {} {} times. When you love a song, you really love it.", s.track.title, s.plays),
        );
    }
    if morning * 100 / minutes >= 30 {
        return p("early", "The Early Riser", "Your day starts with a soundtrack. Most of your music played before 10 am.".into());
    }
    if w.artists >= 20 && w.artists * 100 / w.songs.max(1) >= 60 {
        return p(
            "explorer",
            "The Explorer",
            format!("{} artists and hardly a repeat. You're always looking for the next sound.", w.artists),
        );
    }
    if w.skips > w.plays && w.skips >= 20 {
        return p("hunter", "The Hunter", format!("You skipped {} songs to find the right one. Picky is a compliment.", w.skips));
    }
    p("mixer", "The All-Rounder", "A bit of everything, any time of day. Your taste refuses to be boxed in.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_log_keeps_its_other_lines() {
        let path = std::env::temp_dir().join(format!("noxx-wrapped-{}.jsonl", std::process::id()));
        std::fs::write(&path, b"{\"p\":\"1\",\"at\":5}\n\xff\xfe\x00\n{\"p\":\"2\",\"at\":6}\n{\"p\":\"3\",").unwrap();
        let open = || Store::open(path.clone(), || panic!("seeds only a missing file"));
        let s = open();
        assert_eq!(s.log.lock().unwrap().events.len(), 2);
        s.append(&[json!({ "p": "4", "at": 7 }).to_string()]);
        assert_eq!(open().log.lock().unwrap().events.len(), 3);
        let _ = std::fs::remove_file(&path);
    }

    fn track(id: &str, artist: &str, genre: &str, secs: u64) -> Track {
        serde_json::from_value(json!({
            "id": id, "title": format!("Song {id}"), "artist": artist, "duration": secs,
            "artwork": "", "url": "", "genre": genre
        }))
        .unwrap()
    }

    fn utc(ms: u64) -> NaiveDateTime {
        chrono::DateTime::from_timestamp_millis(ms as i64).unwrap().naive_utc()
    }

    /// 2026-03-14 12:00 UTC plus `h` hours.
    fn at(h: u64) -> u64 {
        1_773_489_600_000 + h * 3_600_000
    }

    fn play(log: &mut Log, id: &str, start: u64, ms: u64) {
        log.events.push(Ev::Play { id: id.into(), at: start });
        if ms > 0 {
            log.events.push(Ev::Listen { id: id.into(), at: start + ms, ms, est: false });
        }
    }

    fn sample() -> Log {
        let mut log = Log::default();
        for t in [track("1", "Daft Punk", "Electronic", 240), track("2", "Daft Punk - Topic", "electronic", 200), track("3", "Burial", "Dubstep", 300)] {
            log.tracks.insert(t.id.clone(), t);
        }
        play(&mut log, "1", at(0), 240_000);
        play(&mut log, "1", at(1), 240_000);
        play(&mut log, "1", at(2), 240_000);
        play(&mut log, "3", at(3), 10_000); // a skip
        play(&mut log, "2", at(24), 200_000); // the next day
        play(&mut log, "3", at(48), 300_000);
        log
    }

    fn year(y: i32) -> Range {
        Range::of(Period::Year, (2026 - y) as u32, utc(at(0)))
    }

    #[test]
    fn sums_the_year() {
        let w = summarize(&sample(), &year(2026), &utc);
        assert_eq!(w.plays, 5);
        assert_eq!(w.skips, 1);
        assert_eq!(w.minutes, (240 * 3 + 10 + 200 + 300) / 60);
        assert_eq!(w.top_songs[0].track.id, "1");
        assert_eq!(w.top_songs[0].plays, 3);
        // " - Topic" folds into the same artist.
        assert_eq!(w.artists, 2);
        assert_eq!(w.top_artists[0].name, "Daft Punk");
        assert_eq!(w.top_artists[0].plays, 4);
        assert_eq!(w.genres[0].name, "Electronic");
        assert_eq!(w.sources, vec![Share { name: "SoundCloud".into(), pct: 100 }]);
        assert_eq!(w.streak, 3);
        assert_eq!(w.timeline.len(), 12);
        assert_eq!(w.timeline[2].label, "Mar");
        assert_eq!(w.timeline.iter().map(|b| b.minutes).sum::<u64>(), 3 * 4 + 3 + 5);
        assert_eq!((w.from.as_str(), w.to.as_str(), w.title.as_str()), ("2026-01-01", "2026-12-31", "2026"));
        assert_eq!(w.on_repeat.as_ref().map(|r| r.plays), Some(3));
        assert_eq!(w.top_day.as_ref().map(|d| d.date.as_str()), Some("2026-03-14"));
        assert_eq!(w.first_song.as_ref().map(|t| t.id.as_str()), Some("1"));
        assert_eq!(w.since, "2026-03-14");
        assert!(!w.estimated);
    }

    #[test]
    fn other_years_stay_out() {
        let w = summarize(&sample(), &year(2025), &utc);
        assert_eq!((w.plays, w.minutes, w.top_songs.len()), (0, 0, 0));
        assert_eq!(w.personality.key, "fresh");
    }

    #[test]
    fn the_file_round_trips_and_seeds_from_history() {
        let h: Vec<super::super::history::Entry> = serde_json::from_value(json!([
            { "id": "2", "title": "b", "artist": "x", "duration": 7200, "artwork": "", "url": "", "playedAt": at(1) },
            { "id": "1", "title": "a", "artist": "x", "duration": 100, "artwork": "", "url": "", "playedAt": at(0) },
        ]))
        .unwrap();
        let mut text = Log::seed_lines(&h).join("\n");
        text.push_str("\n{\"l\":\"1\",\"at\":12,\"ms\":");
        let log = Log::parse(&text);
        assert_eq!(log.tracks.len(), 2);
        // Oldest first; the cut-off last line is skipped.
        assert_eq!(log.events[0], Ev::Play { id: "1".into(), at: at(0) });
        assert_eq!(log.events.len(), 4);
        // The two-hour mix counts ten minutes.
        assert!(matches!(log.events[3], Ev::Listen { ms: 600_000, est: true, .. }));
        let w = summarize(&log, &year(2026), &utc);
        assert!(w.estimated);
        assert_eq!(w.plays, 2);
    }

    #[test]
    fn personalities() {
        let mut w = summarize(&sample(), &year(2026), &utc);
        assert_eq!(w.personality.key, "loyal");
        w.hours = vec![0; 24];
        w.hours[23] = w.minutes;
        assert_eq!(personality(&w, w.minutes * 60_000).key, "owl");
    }

    #[test]
    fn weeks_months_and_all_time() {
        // Saturday 2026-03-14.
        let now = utc(at(0));
        let wk = Range::of(Period::Week, 0, now);
        assert_eq!(wk.title, "This week");
        assert_eq!(wk.start.unwrap().date().to_string(), "2026-03-09");
        assert_eq!(Range::of(Period::Week, 2, now).title, "Feb 23 – Mar 1");
        assert_eq!(Range::of(Period::Week, 3, now).title, "Feb 16–22");
        assert_eq!(Range::of(Period::Month, 3, now).title, "December 2025");
        assert_eq!(Range::of(Period::Month, 1, now).end.unwrap().date().to_string(), "2026-03-01");

        // The week holds Saturday and Sunday's plays, not Monday's (2026-03-16).
        let w = summarize(&sample(), &wk, &utc);
        assert_eq!(w.plays, 4);
        assert_eq!(w.timeline.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]);
        assert_eq!(w.timeline[5].minutes, 12);
        assert_eq!((w.from.as_str(), w.to.as_str()), ("2026-03-09", "2026-03-15"));

        let m = summarize(&sample(), &Range::of(Period::Month, 0, now), &utc);
        assert_eq!((m.plays, m.timeline.len()), (5, 31));

        let all = summarize(&sample(), &Range::of(Period::All, 0, now), &utc);
        assert_eq!(all.plays, 5);
        assert_eq!(all.timeline, vec![Bucket { label: "2026".into(), minutes: 20 }]);
        assert_eq!((all.from.as_str(), all.to.as_str()), ("2026-03-14", "2026-03-16"));
    }
}
