//! Offline check of the recommendations: replay a listening log, hide what came later, and see
//! how well the engine told the songs that were then finished or liked from the skipped ones.
//!
//! `replay_made_up_listener` runs with the tests on a made-up listener. The same report on a
//! real log (aggregate numbers only, nothing is written or sent):
//!   NOXX_RECS_DATA=<folder with listening.jsonl + library.json> \
//!     cargo test -p noxx-core --lib recs_report -- --ignored --nocapture

use std::collections::{HashMap, HashSet};

use super::engine::{self, DAY_MS};
use super::taste::{self, artists_of, lead_artist, versions, Heard, Knobs, Rerank, Taste, SESSION_GAP_MS};
use crate::soundcloud::Track;

pub struct World {
    pub plays: Vec<Heard>,
    pub likes: Vec<(Track, u64)>,
    pub saved: Vec<Track>,
    /// Songs the services offered that were never played.
    pub others: Vec<Track>,
}

/// The engine before the taste profile, kept to compare against.
mod old {
    use super::*;

    /// Likes + starts; how the song was received was never read.
    pub fn items(plays: &[Heard], likes: &[(Track, u64)], saved: &[Track], now: u64) -> Vec<engine::Item> {
        let mut hist: Vec<(Track, u64)> = Vec::new();
        for p in plays.iter().rev() {
            if hist.last().is_none_or(|l| l.0.id != p.track.id) && hist.len() < 1000 {
                hist.push((p.track.clone(), p.at));
            }
        }
        let likes: Vec<Track> = likes.iter().map(|l| l.0.clone()).collect();
        let mut items = build_items(&likes, &hist, now);
        engine::add_saved(&mut items, saved);
        for it in &mut items {
            it.families = fams(&it.track);
            it.genre_families = fams(&Track { title: String::new(), style: String::new(), ..it.track.clone() });
        }
        engine::assign_families(&mut items);
        items
    }

    /// like (2..3) + plays + plays of the last 30 days.
    pub fn build_items(likes: &[Track], hist: &[(Track, u64)], now: u64) -> Vec<engine::Item> {
        let mut v = engine::build_items(likes, hist, now);
        let n = likes.len().max(1) as f64;
        for it in &mut v {
            it.weight = it.liked.map_or(0.0, |i| 2.0 + (1.0 - i as f64 / n)) + it.plays as f64 + it.recent_plays as f64;
        }
        v
    }

    /// My Wave's seeds: the 40 newest likes, then the last 20 songs started, four drawn by weight.
    pub fn wave_seeds(plays: &[Heard], likes: &[(Track, u64)], seed: u64) -> Vec<(Track, f64)> {
        let mut pool: Vec<(Track, f64)> = likes.iter().take(40).enumerate().map(|(i, l)| (l.0.clone(), if i < 10 { 3.0 } else { 2.0 })).collect();
        let mut n = 0;
        let mut seen = HashSet::new();
        for p in plays.iter().rev().take(100) {
            if n >= 20 || !seen.insert(p.track.id.clone()) {
                continue;
            }
            match pool.iter_mut().find(|s| s.0.id == p.track.id) {
                Some(s) => s.1 += 1.0,
                None => pool.push((p.track.clone(), (2.0 * 0.9f64.powi(n)).max(0.6))),
            }
            n += 1;
        }
        let mut out = Vec::new();
        while out.len() < 9 && !pool.is_empty() {
            let total: f64 = pool.iter().map(|p| p.1).sum();
            let mut r = taste::noise(&out.len().to_string(), seed) * total;
            let mut ix = pool.len() - 1;
            for (i, p) in pool.iter().enumerate() {
                r -= p.1;
                if r <= 0.0 {
                    ix = i;
                    break;
                }
            }
            out.push(pool.swap_remove(ix));
        }
        out
    }

    /// Lists merged by seed weight and place; only liked songs and the last 60 plays left out.
    pub fn wave(plays: &[Heard], likes: &[(Track, u64)], lists: &[(f64, Vec<Track>)], seed: u64) -> Vec<Track> {
        let mut skip: HashSet<String> = likes.iter().take(400).map(|l| l.0.id.clone()).collect();
        skip.extend(plays.iter().rev().take(60).map(|p| p.track.id.clone()));
        let n = std::cell::Cell::new(0u64);
        crate::features::discover::rank_wave(lists, &skip, 30, || {
            n.set(n.get() + 1);
            taste::noise(&n.get().to_string(), seed)
        })
    }
}

fn fams(t: &Track) -> Vec<String> {
    let text = if t.style.trim().is_empty() { format!("{} {}", t.title, t.genre) } else { t.style.clone() };
    let mut v: Vec<String> = crate::features::discover::detect_families(&text).into_keys().collect();
    v.sort_by_key(|f| engine::family_rank(f));
    v
}

/// Chance that a finished song is ranked above a skipped one (0.5 = a coin), over many windows.
#[derive(Default, Clone, Copy)]
pub struct Auc {
    wins: f64,
    pairs: f64,
    /// Finished and skipped songs behind it.
    songs: (usize, usize),
}

impl Auc {
    /// One session. Its pairs share a weight that grows with the smaller side, so one long
    /// evening of skipping doesn't decide the number.
    fn add(&mut self, rows: &[(f64, bool)]) {
        let (good, bad): (Vec<&(f64, bool)>, Vec<&(f64, bool)>) = rows.iter().partition(|r| r.1);
        if good.is_empty() || bad.is_empty() {
            return;
        }
        let mut wins = 0.0;
        for a in &good {
            for b in &bad {
                wins += if a.0 > b.0 { 1.0 } else if a.0 == b.0 { 0.5 } else { 0.0 };
            }
        }
        let (g, b) = (good.len() as f64, bad.len() as f64);
        let w = g * b / (g + b);
        self.wins += w * wins / (g * b);
        self.pairs += w;
        self.songs.0 += good.len();
        self.songs.1 += bad.len();
    }
    pub fn value(&self) -> f64 {
        if self.pairs > 0.0 { self.wins / self.pairs } else { 0.5 }
    }
}

#[derive(Default, Clone)]
pub struct Report {
    /// Ranking of songs never heard before / of songs heard before, old and new.
    pub fresh: [Auc; 2],
    pub known: [Auc; 2],
    /// The same, song by song: each one ranked with everything heard up to it.
    pub live: [Auc; 2],
    /// Seeds that were finished / skipped the next time they were played.
    pub seeds: [(f64, f64); 2],
    /// Seeds whose last play before was a skip.
    pub bad_seeds: [(f64, f64); 2],
    /// Lists of 30: totals to divide by `lists`.
    pub lists: f64,
    pub size: [f64; 2],
    pub artists: [f64; 2],
    pub repeats: [f64; 2],
    pub stale: [f64; 2],
    pub skipped: [f64; 2],
    pub doubles: [f64; 2],
    pub new_artist: [f64; 2],
    pub styles: [f64; 2],
    /// Songs of the lists that were later played for the first time: finished, skipped.
    pub later: [(f64, f64); 2],
    /// Per-day values of the live ranking, for the error bar.
    pub days: Vec<[Auc; 2]>,
}

impl Report {
    pub fn print(&self, name: &str) {
        println!("== {name}");
        let row = |n: &str, a: f64, b: f64| println!("{n:<46} {a:>7.3} {b:>7.3}");
        println!("{:<46} {:>7} {:>7}", "", "before", "after");
        row("finished above skipped, new songs", self.fresh[0].value(), self.fresh[1].value());
        row("finished above skipped, known songs", self.known[0].value(), self.known[1].value());
        let r = |x: (f64, f64)| x.0 / (x.0 + x.1).max(1.0);
        row("the same, updated after every song", self.live[0].value(), self.live[1].value());
        row("seeds finished on their next play", r(self.seeds[0]), r(self.seeds[1]));
        row("seeds skipped last time", r(self.bad_seeds[0]), r(self.bad_seeds[1]));
        row("list picks later finished, not skipped", r(self.later[0]), r(self.later[1]));
        let l = |v: [f64; 2]| (v[0] / self.lists.max(1.0), v[1] / self.lists.max(1.0));
        for (n, v) in [("songs in a list of 30", self.size), ("artists in a list", self.artists), ("styles in a list", self.styles)] {
            row(n, l(v).0, l(v).1);
        }
        for (n, v) in [
            ("share repeated from the list before", self.repeats),
            ("share heard or liked before", self.stale),
            ("share skipped before", self.skipped),
            ("share that is another version in the list", self.doubles),
            ("share by artists never heard", self.new_artist),
        ] {
            row(n, v[0] / self.size[0].max(1.0), v[1] / self.size[1].max(1.0));
        }
        let (lo, hi) = self.interval();
        println!(
            "finished/skipped: new {:?}, known {:?}, picks before {:?} after {:?}; {} lists; live gain 95% [{lo:+.3}, {hi:+.3}] over {} days",
            self.fresh[0].songs, self.known[0].songs, self.later[0], self.later[1], self.lists, self.days.len()
        );
    }

    /// 95% interval of the live gain, drawing whole days again and again.
    pub fn interval(&self) -> (f64, f64) {
        let days: Vec<&[Auc; 2]> = self.days.iter().filter(|d| d[0].pairs > 0.0).collect();
        if days.is_empty() {
            return (0.0, 0.0);
        }
        let mut g: Vec<f64> = (0..2000u64)
            .map(|b| {
                let mut t = [Auc::default(); 2];
                for i in 0..days.len() {
                    let d = days[(taste::noise(&i.to_string(), b) * days.len() as f64) as usize];
                    for k in 0..2 {
                        t[k].wins += d[k].wins;
                        t[k].pairs += d[k].pairs;
                    }
                }
                t[1].value() - t[0].value()
            })
            .collect();
        g.sort_by(f64::total_cmp);
        (g[50], g[1949])
    }
}

/// Stand-in for a service's related list, the same for both engines: songs of the seed's
/// styles or artists in a fixed order, with a few off-style ones, as real lists have.
fn related(pool: &[(Track, Vec<String>, String)], seed: &Track, n: usize) -> Vec<Track> {
    let sf = fams(seed);
    let sa = lead_artist(&seed.artist);
    let mut v: Vec<(f64, &Track)> = pool
        .iter()
        .filter(|(t, ..)| t.id != seed.id)
        .map(|(t, f, a)| {
            let same = f.iter().any(|x| sf.contains(x)) as u8 as f64;
            (same + 0.4 * (*a == sa) as u8 as f64 + 0.9 * taste::noise(&format!("{}{}", seed.id, t.id), 1), t)
        })
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.into_iter().take(n).map(|x| x.1.clone()).collect()
}

/// Replays the sessions that start in `[from, to)`: learn from everything before, then look.
pub fn replay(w: &World, from: u64, to: u64, knobs: &Knobs) -> Report {
    let mut r = Report::default();
    let mut pool: Vec<(Track, Vec<String>, String)> = Vec::new();
    let mut ids = HashSet::new();
    for t in w.plays.iter().map(|p| &p.track).chain(&w.others) {
        if ids.insert(t.id.clone()) {
            pool.push((t.clone(), fams(t), lead_artist(&t.artist)));
        }
    }
    let liked_later: HashMap<String, u64> = w.likes.iter().flat_map(|(t, at)| versions(t).into_iter().map(move |k| (k, *at))).collect();
    // Session starts.
    let mut starts: Vec<usize> = Vec::new();
    for (i, p) in w.plays.iter().enumerate() {
        if i == 0 || p.at.saturating_sub(w.plays[i - 1].at) > SESSION_GAP_MS {
            starts.push(i);
        }
    }
    let mut live = Taste::new(knobs.clone());
    let first = w.plays.first().map_or(0, |p| p.at);
    for t in &w.saved {
        live.own(t, 0.5, first);
    }
    let mut likes_due: Vec<(&Track, u64)> = w.likes.iter().map(|(t, at)| (t, (*at).max(first))).collect();
    likes_due.sort_by_key(|l| l.1);
    let mut likes_due = likes_due.into_iter().peekable();
    // The old engine's weight, live: starts count, however they went.
    let mut starts_of: HashMap<String, f64> = HashMap::new();
    let mut prev: [HashSet<String>; 2] = Default::default();
    let mut day = (0u64, [Auc::default(); 2]);
    for (si, &i) in starts.iter().enumerate() {
        let t0 = w.plays[i].at;
        let end = starts.get(si + 1).copied().unwrap_or(w.plays.len());
        let (mut rows, mut done) = ([Vec::new(), Vec::new()], HashSet::new());
        for p in &w.plays[i..end] {
            while let Some((t, at)) = likes_due.next_if(|l| l.1 <= p.at) {
                live.own(t, 2.0, at);
                *starts_of.entry(versions(t).swap_remove(0)).or_default() += 2.5;
            }
            let key = versions(&p.track).swap_remove(0);
            let v = taste::verdict(p);
            live.at(p.at);
            if !p.guessed && (v >= 1.0 || v <= -1.0) && done.insert(key.clone()) {
                rows[0].push((starts_of.get(&key).copied().unwrap_or(0.0), v > 0.0));
                rows[1].push((live.score(&p.track).value, v > 0.0));
            }
            live.hear(p, v);
            *starts_of.entry(key).or_default() += 2.0;
        }
        if t0 < from || t0 >= to {
            continue;
        }
        for k in 0..2 {
            r.live[k].add(&rows[k]);
        }
        let past = &w.plays[..i];
        let likes: Vec<(Track, u64)> = w.likes.iter().filter(|l| l.1 < t0).cloned().collect();
        // Now = just before the session, so nothing in it counts as live.
        let taste = Taste::learn(past, &likes, &w.saved, t0, knobs.clone());
        let items = old::items(past, &likes, &w.saved, t0);
        let by_key: HashMap<String, f64> = items.iter().flat_map(|it| versions(&it.track).into_iter().map(move |k| (k, it.weight))).collect();
        let mut fam_w: HashMap<String, f64> = HashMap::new();
        let mut old_artists: HashSet<String> = HashSet::new();
        for it in &items {
            old_artists.extend(artists_of(&it.track));
            if let Some(f) = &it.family {
                *fam_w.entry(f.clone()).or_default() += it.weight;
            }
        }
        // What the old engine let into a mix: a song of one of the listener's genres, or (no
        // genre) one by an artist it knew. It had no other opinion on a new song.
        let old_new = |t: &Track| -> f64 {
            let f = fams(t);
            let ok = if f.is_empty() { artists_of(t).iter().any(|a| old_artists.contains(a)) } else { f.iter().any(|x| fam_w.contains_key(x)) };
            ok as u8 as f64
        };

        let mut done = HashSet::new();
        let (mut fresh, mut known) = ([Vec::new(), Vec::new()], [Vec::new(), Vec::new()]);
        for p in &w.plays[i..end] {
            let key = versions(&p.track).swap_remove(0);
            let liked = liked_later.get(&key).is_some_and(|at| *at >= t0);
            let v = taste::verdict(p);
            if p.guessed || (!liked && v > -1.0 && v < 1.0) || !done.insert(key) {
                continue;
            }
            let good = liked || v > 0.0;
            let s = taste.score(&p.track).value;
            let own = versions(&p.track).iter().find_map(|k| by_key.get(k)).copied();
            let (set, o) = match own {
                Some(o) => (&mut known, o),
                None => (&mut fresh, old_new(&p.track)),
            };
            set[0].push((o, good));
            set[1].push((s, good));
        }
        if t0 / DAY_MS != day.0 {
            r.days.push(day.1);
            day = (t0 / DAY_MS, Default::default());
        }
        for k in 0..2 {
            r.fresh[k].add(&fresh[k]);
            day.1[k].add(&rows[k]);
            r.known[k].add(&known[k]);
        }

        // A list of 30 from each engine, out of the same related lists.
        let seed = t0;
        let seeds = [old::wave_seeds(past, &likes, seed), taste::rotate(&taste.seeds(24, |_| true), seed, 0)];
        let next: HashMap<String, f64> = {
            let mut m = HashMap::new();
            for p in w.plays[i..].iter().filter(|p| !p.guessed) {
                m.entry(versions(&p.track).swap_remove(0)).or_insert_with(|| taste::verdict(p));
            }
            m
        };
        let last: HashMap<String, f64> = past.iter().filter(|p| !p.guessed).map(|p| (versions(&p.track).swap_remove(0), taste::verdict(p))).collect();
        r.lists += 1.0;
        for k in 0..2 {
            let mut lists: Vec<(f64, Vec<Track>)> = Vec::new();
            for (t, wt) in &seeds[k] {
                let key = versions(t).swap_remove(0);
                match next.get(&key) {
                    Some(v) if *v > 0.0 => r.seeds[k].0 += 1.0,
                    Some(v) if *v <= -1.0 => r.seeds[k].1 += 1.0,
                    _ => {}
                }
                if last.get(&key).is_some_and(|v| *v <= -1.0) { r.bad_seeds[k].0 += 1.0 } else { r.bad_seeds[k].1 += 1.0 }
                lists.push((*wt, related(&pool, t, 30)));
            }
            let list = if k == 0 {
                old::wave(past, &likes, &lists, seed)
            } else {
                let c = taste::merge(&lists).into_iter().filter(|c| !taste::is_junk(&c.track) && !taste.is_stale(&c.track, 14)).collect();
                taste::rerank(&taste, c, &Rerank { seed, ..Default::default() })
            };
            let mut here = HashSet::new();
            let (mut artists, mut styles) = (HashSet::new(), HashSet::new());
            for t in &list {
                let keys = versions(t);
                r.doubles[k] += keys.iter().any(|x| here.contains(x)) as u8 as f64;
                here.extend(keys.clone());
                artists.insert(lead_artist(&t.artist));
                styles.insert(taste.interest(t));
                r.repeats[k] += prev[k].contains(&keys[0]) as u8 as f64;
                r.stale[k] += (taste.owns(t) || last.contains_key(&keys[0])) as u8 as f64;
                r.skipped[k] += last.get(&keys[0]).is_some_and(|v| *v <= -1.0) as u8 as f64;
                r.new_artist[k] += !taste.knows_artist(t) as u8 as f64;
                if !last.contains_key(&keys[0]) {
                    match next.get(&keys[0]) {
                        Some(v) if *v > 0.0 => r.later[k].0 += 1.0,
                        Some(v) if *v <= -1.0 => r.later[k].1 += 1.0,
                        _ => {}
                    }
                }
            }
            r.size[k] += list.len() as f64;
            r.artists[k] += artists.len() as f64;
            r.styles[k] += styles.len() as f64;
            prev[k] = list.iter().map(|t| versions(t).swap_remove(0)).collect();
        }
    }
    r.days.push(day.1);
    r
}

fn load(dir: &std::path::Path) -> World {
    let log = crate::features::wrapped::Log::parse(&std::fs::read_to_string(dir.join("listening.jsonl")).expect("listening.jsonl"));
    let lib: crate::library::LibraryData = serde_json::from_slice(&std::fs::read(dir.join("library.json")).expect("library.json")).expect("library");
    let plays = taste::plays_of(&log);
    let at = |t: &Track| lib.liked_at.get(&t.id).map_or(0, |a| (*a).max(0) as u64);
    let others = std::fs::read(dir.join("mixes.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<super::Cache>(&b).ok())
        .map(|c| c.mixes.into_iter().flat_map(|m| m.tracks).collect())
        .unwrap_or_default();
    World {
        plays,
        likes: lib.favorites.iter().map(|t| (t.clone(), at(t))).collect(),
        saved: lib.playlists.iter().flat_map(|p| p.tracks.clone()).collect(),
        others,
    }
}

/// First real listen (guessed ones are from before the log) and the middle of the days since.
fn halves(w: &World) -> (u64, u64, u64) {
    let real: Vec<u64> = w.plays.iter().filter(|p| !p.guessed).map(|p| p.at).collect();
    let (a, b) = (real[0], real[real.len() - 1] + 1);
    (a, a + (b - a) / 2, b)
}

#[test]
#[ignore]
fn recs_report() {
    let Ok(dir) = std::env::var("NOXX_RECS_DATA") else { return println!("NOXX_RECS_DATA is not set") };
    let w = load(std::path::Path::new(&dir));
    let (a, mid, b) = halves(&w);
    replay(&w, a, mid, &Knobs::default()).print("tuned on (first half)");
    // Only for the final numbers: looking at it while changing things would tune on it.
    if std::env::var_os("NOXX_RECS_FINAL").is_some() {
        replay(&w, mid, b, &Knobs::default()).print("held out (second half)");
    }
}

/// How the radio's genre check changed on a real log: song pairs only, nothing is sent.
/// Prints counts; `NOXX_RECS_SAMPLE` also prints some pairs, for reading on this computer.
#[test]
#[ignore]
fn radio_fit_report() {
    let Ok(dir) = std::env::var("NOXX_RECS_DATA") else { return println!("NOXX_RECS_DATA is not set") };
    let w = load(std::path::Path::new(&dir));
    let mut seen = HashSet::new();
    let all: Vec<&Track> = w.plays.iter().map(|p| &p.track).chain(w.likes.iter().map(|l| &l.0)).chain(&w.saved).chain(&w.others).filter(|t| seen.insert(t.id.clone())).collect();
    let mut seeds: Vec<&Track> = all.iter().copied().filter(|t| !t.genre.trim().is_empty()).collect();
    seeds.sort_by(|a, b| taste::noise(&a.id, 1).total_cmp(&taste::noise(&b.id, 1)));
    seeds.truncate(150);
    let names = ["same kind", "family", "neighbour / no genre", "hardly", "unrelated"];
    // Rows: the old verdict; columns: the new step.
    let mut n = [[0usize; 5]; 4];
    let mut samples: HashMap<(usize, usize), Vec<String>> = HashMap::new();
    for s in &seeds {
        for t in all.iter().filter(|t| t.id != s.id) {
            let (old, new) = crate::features::discover::fits(s, t);
            let o = match old {
                None => 1,
                Some(f) if f >= 0.5 => 0,
                Some(f) if f > 0.0 => 2,
                Some(_) => 3,
            };
            n[o][new as usize] += 1;
            let v = samples.entry((o, new as usize)).or_default();
            v.push(format!("{} [{}] {} -> {} [{}] {}", s.title, s.genre, s.style, t.title, t.genre, t.style));
        }
    }
    println!("{} seeds, {} songs; columns: {names:?}", seeds.len(), all.len());
    for (o, row) in ["was a full match", "had no genre", "was a neighbour", "was rejected"].iter().zip(&n) {
        println!("{o:18} {row:?}");
    }
    if std::env::var_os("NOXX_RECS_SAMPLE").is_some() {
        let mut keys: Vec<_> = samples.keys().copied().collect();
        keys.sort();
        for k in keys {
            let mut v = samples.remove(&k).unwrap();
            v.sort_by(|a, b| taste::noise(a, 3).total_cmp(&taste::noise(b, 3)));
            println!("== {k:?}");
            v.iter().take(12).for_each(|l| println!("  {}", l.chars().take(330).collect::<String>()));
        }
    }
}

/// A made-up listener with three interests of different size: some artists of each they love,
/// some they skip; now and then they flick through a run of songs without listening.
fn made_up(seed: u64) -> World {
    let mut n = 0u64;
    let mut roll = move || {
        n += 1;
        taste::noise(&n.to_string(), seed)
    };
    let genres = [("Hardtekk", 0.55), ("Deep House", 0.3), ("Boom Bap", 0.15)];
    let song = |g: usize, a: usize, s: usize| Track {
        id: format!("{}", 1_000_000 + g * 100_000 + a * 100 + s),
        title: format!("Tune {g}{a}{s}"),
        artist: format!("Artist {g}{a}"),
        duration: 200,
        artwork: String::new(),
        url: String::new(),
        artist_id: format!("{g}{a}"),
        artist_url: String::new(),
        genre: genres[g].0.into(),
        style: genres[g].0.into(),
        source: String::new(),
        path: String::new(),
    };
    // Two artists in five are loved, one in five is not wanted.
    let love = |a: usize| [0.95, 0.9, 0.6, 0.55, 0.1][a % 5];
    let mut w = World { plays: Vec::new(), likes: Vec::new(), saved: Vec::new(), others: Vec::new() };
    let mut at = 20_000 * DAY_MS;
    for day in 0..24u64 {
        at = at.max((20_000 + day) * DAY_MS);
        let flick = roll() < 0.4;
        for i in 0..40 {
            let x = roll();
            let g = if x < genres[0].1 { 0 } else if x < genres[0].1 + genres[1].1 { 1 } else { 2 };
            let (a, s) = ((roll() * 15.0) as usize, (roll().powi(2) * 20.0) as usize);
            let t = song(g, a, s);
            let ms = if flick && (10..20).contains(&i) {
                2_000
            } else if roll() < love(a) {
                200_000
            } else {
                12_000
            };
            if ms > 100_000 && love(a) > 0.8 && roll() < 0.15 {
                w.likes.insert(0, (t.clone(), at + ms));
            }
            w.plays.push(Heard { track: t, at, ms, guessed: false });
            at += ms + 1_000;
        }
    }
    let mut ids = HashSet::new();
    w.likes.retain(|l| ids.insert(l.0.id.clone()));
    for g in 0..3 {
        for a in 0..25 {
            w.others.extend((20..24).map(|s| song(g, a, s)));
            // Another upload of a song they may know.
            let mut again = song(g, a, 0);
            again.id = format!("9{}", again.id);
            again.title = format!("{} - {} (Official Video)", again.artist, again.title);
            again.artist = "Reuploads".into();
            w.others.push(again);
        }
    }
    w
}

#[test]
fn replay_made_up_listener() {
    let mut gain = 0.0;
    for seed in 1..=3 {
        let w = made_up(seed);
        let (_, mid, end) = halves(&w);
        let r = replay(&w, mid, end, &Knobs::default());
        r.print(&format!("made-up listener {seed}"));
        gain += (r.fresh[1].value() - r.fresh[0].value()) / 3.0;
        assert!(r.known[1].value() > r.known[0].value(), "songs they know");
        assert!(r.live[1].value() > r.live[0].value(), "song by song");
        assert_eq!(r.skipped[1], 0.0, "nothing they just skipped");
        assert_eq!(r.doubles[1], 0.0, "one upload per song");
        assert_eq!(r.bad_seeds[1].0, 0.0, "no search starts from a skipped song");
        assert!(r.styles[1] / r.lists > 2.5, "nearly always all three interests");
        assert!(r.new_artist[1] / r.size[1] > 0.1, "some artists they don't know");
    }
    assert!(gain > 0.1, "new songs by loved artists above those by skipped ones: {gain:.3}");
}
