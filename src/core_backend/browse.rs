//! The pages: noxx-core answers (often JSON) mapped to the view models, following what
//! the Tauri app shows (ui/features/home.js, discover.js, youtube.js, library.js).

use super::{Conv, SC_PLAYLIST, core_id, local_card, opt, s, year};
use crate::model::*;
use anyhow::anyhow;
use noxx_core::{Core, Track, YtSource};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

/// Route id prefix for an artist known only by name (YouTube channels, mix artists
/// without a SoundCloud id): the page is the SoundCloud profile of that name.
pub const BY_NAME: &str = "name:";

const LIKED_TITLE: &str = "Liked Songs";

// ------------------------------------------------------------------ cards

fn arr(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn is_num(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

fn is_sc(t: &Track) -> bool {
    t.source.is_empty() && is_num(&t.id)
}

fn is_yt(t: &Track) -> bool {
    t.id.starts_with("yt:")
}

/// Search rows, "Fans also like" (`{id, name, avatar, followers}`) and the mixes'
/// "Your artists" (`{name, artistId, avatar, artwork, source}`).
pub(super) fn artist_card(v: &Value) -> Option<ArtistCard> {
    let name = s(v, "name");
    let sc_id = Some(s(v, "id")).filter(|i| is_num(i)).or_else(|| Some(s(v, "artistId")).filter(|i| is_num(i)));
    let youtube = matches!(s(v, "source").as_str(), "youtube" | "ytm");
    let id = match sc_id {
        Some(id) if !youtube => id,
        _ if !name.trim().is_empty() => format!("{BY_NAME}{name}"),
        _ => return None,
    };
    Some(ArtistCard {
        id,
        name,
        avatar: opt(&s(v, "avatar")).or_else(|| opt(&s(v, "artwork"))),
        followers: v["followers"].as_u64().filter(|f| *f > 0),
        source: if youtube { Source::YouTube } else { Source::SoundCloud },
    })
}

pub(super) fn album_card(v: &Value) -> Option<AlbumCard> {
    let id = s(v, "id");
    let source = if id.starts_with("MPREb") { Source::YouTubeMusic } else { Source::SoundCloud };
    (!id.is_empty()).then(|| AlbumCard {
        id,
        title: s(v, "title"),
        artist: s(v, "artist"),
        year: year(v),
        artwork: opt(&s(v, "artwork")),
        source,
    })
}

fn mix_kind(k: &str) -> MixKind {
    match k {
        "daily" => MixKind::Daily,
        "genre" => MixKind::Genre,
        "era" => MixKind::Era,
        "artist" => MixKind::Artist,
        "repeat" | "rewind" => MixKind::Repeat,
        _ => MixKind::Station,
    }
}

/// home.js `hue()`: a stable hue per tag / title for the band.
fn hue_of(text: &str) -> f32 {
    let mut h: u32 = 0;
    for ch in text.chars() {
        h = (h.wrapping_mul(31).wrapping_add(ch as u32)) % 360;
    }
    h as f32
}

/// A noxx mix summary (`mixes.list`).
pub(super) fn mix_card(v: &Value) -> Option<MixCard> {
    let id = s(v, "id");
    if id.is_empty() {
        return None;
    }
    let mut covers: Vec<String> = arr(&v["covers"]).filter_map(|c| c.as_str()).filter(|c| !c.is_empty()).map(String::from).collect();
    if covers.len() < 4 {
        covers = opt(&s(v, "cover")).into_iter().collect();
    }
    let title = s(v, "title");
    let kind = s(v, "kind");
    let hue = match kind.as_str() {
        "repeat" => 330.0,
        "rewind" => 200.0,
        _ => hue_of(&opt(&s(v, "tag")).unwrap_or_else(|| title.clone())),
    };
    let subtitle = opt(&s(v, "subtitle"))
        .unwrap_or_else(|| plural(v["trackCount"].as_u64().unwrap_or(0) as usize, "track", "tracks"));
    Some(MixCard { hue, id, title, subtitle, covers, kind: mix_kind(&kind) })
}

/// A SoundCloud system playlist (`discover.for_you`).
fn sc_mix_card(v: &Value) -> Option<PlaylistCard> {
    let urn = s(v, "urn");
    (!urn.is_empty()).then(|| {
        let n = v["trackCount"].as_u64().unwrap_or(0) as usize;
        PlaylistCard {
            id: urn,
            title: s(v, "title"),
            subtitle: opt(&s(v, "description")).unwrap_or_else(|| plural(n, "track", "tracks")),
            artwork: opt(&s(v, "artwork")),
            track_count: n,
            kind: PlaylistKind::Mix,
            source: Source::SoundCloud,
        }
    })
}

fn sc_station_card(v: &Value) -> Option<MixCard> {
    let p = sc_mix_card(v)?;
    Some(MixCard {
        hue: 0.0,
        id: p.id,
        title: p.title,
        subtitle: p.subtitle,
        covers: p.artwork.into_iter().collect(),
        kind: MixKind::Station,
    })
}

fn sc_playlist_card(p: &noxx_core::PlaylistSummary) -> PlaylistCard {
    PlaylistCard {
        id: format!("{SC_PLAYLIST}{}", p.id),
        title: p.title.clone(),
        subtitle: plural(p.track_count as usize, "track", "tracks"),
        artwork: opt(&p.artwork),
        track_count: p.track_count as usize,
        kind: PlaylistKind::Remote,
        source: Source::SoundCloud,
    }
}

fn liked_card(n: usize, artwork: Option<String>) -> PlaylistCard {
    PlaylistCard {
        id: "likes".into(),
        title: LIKED_TITLE.into(),
        subtitle: plural(n, "song", "songs"),
        artwork,
        track_count: n,
        kind: PlaylistKind::Liked,
        source: Source::SoundCloud,
    }
}

fn dedupe(rows: Vec<TrackRow>, max: usize) -> Vec<TrackRow> {
    let mut seen = HashSet::new();
    rows.into_iter().filter(|r| seen.insert(r.key.clone())).take(max).collect()
}

fn tracks_of(v: &Value) -> Vec<Track> {
    arr(v).filter_map(|x| serde_json::from_value(x.clone()).ok()).collect()
}

fn use_sc(m: MusicSources) -> bool {
    m != MusicSources::YouTube
}

fn use_yt(m: MusicSources) -> bool {
    m != MusicSources::SoundCloud
}

// ------------------------------------------------------------------ home

/// SoundCloud's mixes for the signed-in account; a failure leaves the rows out, but says why
/// in the log instead of vanishing without a trace.
async fn for_you_logged(c: &Arc<Core>) -> Option<Value> {
    match c.discover().for_you(false).await {
        Ok(v) => Some(v),
        Err(e) => {
            log::warn!("soundcloud mixes: {e:#}");
            None
        }
    }
}

pub async fn home(c: &Arc<Core>, conv: &Conv, sources: MusicSources) -> anyhow::Result<HomeFeed> {
    let sc = c.soundcloud();
    let logged_in = sc.is_logged_in();
    let (trending, mixes, history, for_you, playlists) = tokio::join!(
        async { c.soundcloud().trending().await },
        async { c.mixes().list().await },
        async { c.history().list(Some(60)).await },
        async { if logged_in { for_you_logged(c).await } else { None } },
        async { if logged_in { c.soundcloud().playlists().await.ok() } else { None } },
    );
    let mixes = mixes.unwrap_or_else(|e| {
        log::warn!("mixes: {e:#}");
        json!({ "mixes": [], "artists": [], "builtAt": 0 })
    });
    let all_mixes: Vec<&Value> = arr(&mixes["mixes"]).collect();
    let recent: Vec<Track> = history.map(|h| h.into_iter().map(|e| e.track).collect()).unwrap_or_default();
    let data = c.library().get();
    let mut feed = HomeFeed::default();

    // Quick picks (home.js quickTiles, filter "all"): up to 8.
    let mut quick: Vec<PlaylistCard> = Vec::new();
    let mut push = |p: PlaylistCard| {
        if quick.len() < 8 && !quick.iter().any(|q| q.id == p.id) {
            quick.push(p);
        }
    };
    let mix_tile = |m: &Value| PlaylistCard {
        id: s(m, "id"),
        title: s(m, "title"),
        subtitle: s(m, "subtitle"),
        artwork: opt(&s(m, "cover")),
        track_count: m["trackCount"].as_u64().unwrap_or(0) as usize,
        kind: PlaylistKind::Mix,
        source: Source::SoundCloud,
    };
    push(liked_card(data.favorites.len(), data.favorites.iter().find_map(|t| opt(&t.artwork))));
    for kind in ["repeat", "daily"] {
        if let Some(m) = all_mixes.iter().find(|m| s(m, "kind") == kind) {
            push(mix_tile(m));
        }
    }
    for p in playlists.iter().flatten().take(3) {
        push(sc_playlist_card(p));
    }
    for p in data.playlists.iter().filter(|p| !p.tracks.is_empty()).take(2) {
        push(local_card(p));
    }
    if let Some(last) = recent.first() {
        push(PlaylistCard {
            id: "history".into(),
            title: "Recently played".into(),
            subtitle: format!("{} · {}", last.title, last.artist),
            artwork: opt(&last.artwork),
            track_count: 0,
            kind: PlaylistKind::Remote,
            source: Source::SoundCloud,
        });
    }
    for m in all_mixes.iter().filter(|m| s(m, "kind") != "era") {
        push(mix_tile(m));
    }
    feed.quick_picks = quick;

    // Mixes (the view groups them by kind) and the first-run card.
    feed.made_for_you = all_mixes.iter().filter_map(|m| mix_card(m)).collect();
    feed.mixes_pending = feed.made_for_you.is_empty();
    feed.mixes_building = mixes["building"].as_bool().unwrap_or(false) || mixes["builtAt"].as_u64().unwrap_or(0) == 0;
    feed.artists = arr(&mixes["artists"]).filter_map(artist_card).collect();
    if let Some(list) = &for_you {
        feed.sc_mixes = arr(list).filter(|p| s(p, "group") != "station").filter_map(sc_mix_card).collect();
        feed.sc_stations = arr(list).filter(|p| s(p, "group") == "station").filter_map(sc_mix_card).collect();
    }

    // Trending in your genres (SoundCloud + YouTube, new uploads), else the global chart.
    let genres: Vec<String> = all_mixes
        .iter()
        .filter(|m| s(m, "kind") == "genre")
        .filter_map(|m| {
            let t = s(m, "title");
            opt(t.trim_end_matches(" Mix").trim_end_matches(" mix"))
        })
        .take(3)
        .collect();
    if !genres.is_empty() {
        let (a, b) = tokio::join!(
            async { if use_sc(sources) { c.discover().trending_for(&genres, 18).await.ok() } else { None } },
            async { if use_yt(sources) { c.youtube().trending_for(&genres, 12).await.ok() } else { None } },
        );
        let liked: HashSet<&str> = data.favorites.iter().map(|t| t.id.as_str()).collect();
        let row = |v: &Option<Value>, g: &str| -> Vec<Track> {
            v.as_ref().and_then(|v| arr(v).find(|r| s(r, "genre") == g)).map(|r| tracks_of(&r["tracks"])).unwrap_or_default()
        };
        let mut all: Vec<Track> = Vec::new();
        for g in &genres {
            let (x, y) = (row(&a, g), row(&b, g));
            let mut seen = HashSet::new();
            let mut n = 0;
            for i in 0..x.len().max(y.len()) {
                for t in [x.get(i), y.get(i)].into_iter().flatten() {
                    if n >= 24 || liked.contains(t.id.as_str()) {
                        continue;
                    }
                    if seen.insert(format!("{}|{}", t.artist.to_lowercase(), t.title.to_lowercase())) {
                        all.push(t.clone());
                        n += 1;
                    }
                }
            }
        }
        if !all.is_empty() {
            feed.trending = dedupe(conv.rows(&all), usize::MAX);
            feed.trending_title = "Trending in your genres".into();
        }
    }
    if feed.trending.is_empty() {
        match trending {
            Ok(t) => feed.trending = conv.rows(&t.into_iter().take(24).collect::<Vec<_>>()),
            Err(e) => log::warn!("trending: {e:#}"),
        }
        feed.trending_title = "Trending now".into();
    }
    feed.jump_back = dedupe(conv.rows(&recent), 12);

    if feed.trending.is_empty() && feed.made_for_you.is_empty() && feed.jump_back.is_empty() && data.favorites.is_empty() {
        return Err(anyhow!("Couldn't reach SoundCloud. Check your connection."));
    }
    Ok(feed)
}

// ------------------------------------------------------------------ discover

pub async fn discover(c: &Arc<Core>, conv: &Conv, sources: MusicSources) -> anyhow::Result<DiscoverFeed> {
    let logged_in = c.soundcloud().is_logged_in();
    let (wave, for_you, mixes) = tokio::join!(
        wave(c, false, sources, &[]),
        async { if logged_in { for_you_logged(c).await } else { None } },
        async { c.mixes().list().await.ok() }
    );
    let mut feed = DiscoverFeed::default();
    match wave {
        Ok((tracks, basis)) => {
            feed.wave = conv.rows(&tracks);
            feed.wave_basis = basis;
        }
        Err(e) => feed.wave_basis = format!("{e:#}"),
    }
    if let Some(list) = for_you {
        // discover.js renderForYou: featured + mixes, then the artist stations.
        feed.for_you = arr(&list).filter(|p| s(p, "group") != "station").filter_map(sc_mix_card).collect();
        feed.stations = arr(&list).filter(|p| s(p, "group") == "station").filter_map(sc_station_card).collect();
    }
    if let Some(m) = mixes {
        feed.artists = arr(&m["artists"]).filter_map(artist_card).collect();
    }
    Ok(feed)
}

/// discover.js waveBasis().
fn wave_basis(n: usize) -> String {
    if n >= 5 {
        "Songs picked from your likes and what you play".into()
    } else {
        "Picked from what's trending. Like a few songs to make it yours".into()
    }
}

/// My Wave (discover.js loadWave): SoundCloud picks from your likes and recent plays,
/// YouTube Music radio from your YouTube songs, interleaved; 30 songs.
pub async fn wave(c: &Arc<Core>, refresh: bool, sources: MusicSources, avoid: &[String]) -> anyhow::Result<(Vec<Track>, String)> {
    let favs = c.library().favorites();
    let recent: Vec<Track> = c.history().list(Some(100)).await.map(|h| h.into_iter().map(|e| e.track).collect()).unwrap_or_default();
    let sc_favs: Vec<&Track> = favs.iter().filter(|t| is_sc(t)).collect();
    let mut seen_recent = HashSet::new();
    let sc_recent: Vec<&Track> = recent.iter().filter(|t| is_sc(t) && seen_recent.insert(t.id.clone())).take(20).collect();

    let mut seeds: Vec<(String, f64)> = Vec::new();
    for (i, t) in sc_favs.iter().take(40).enumerate() {
        seeds.push((t.id.clone(), if i < 10 { 3.0 } else { 2.0 }));
    }
    for (i, t) in sc_recent.iter().enumerate() {
        match seeds.iter_mut().find(|s| s.0 == t.id) {
            Some(s) => s.1 += 1.0,
            None => seeds.push((t.id.clone(), (2.0 * 0.9f64.powi(i as i32)).max(0.6))),
        }
    }
    let basis = wave_basis(sc_favs.len() + sc_recent.len());
    if seeds.len() < 5 && use_sc(sources) {
        if let Ok(tr) = c.soundcloud().trending().await {
            for t in tr.iter().filter(|t| is_sc(t)).take(12) {
                if !seeds.iter().any(|s| s.0 == t.id) {
                    seeds.push((t.id.clone(), 0.5));
                }
            }
        }
    }
    let mut heard: Vec<String> = favs.iter().take(400).map(|t| t.id.clone()).collect();
    heard.extend(recent.iter().take(60).map(|t| t.id.clone()));
    let mut skip: HashSet<String> = heard.iter().cloned().collect();
    skip.extend(avoid.iter().cloned());

    let yt_seeds: Vec<Track> = {
        let mut seen = HashSet::new();
        recent.iter().filter(|t| is_yt(t)).take(3).chain(favs.iter().filter(|t| is_yt(t))).filter(|t| seen.insert(t.id.clone())).take(5).cloned().collect()
    };
    if (seeds.is_empty() || !use_sc(sources)) && (yt_seeds.is_empty() || !use_yt(sources)) {
        return Err(anyhow!("Save at least 5 tracks to tune My Wave"));
    }
    let want_sc = use_sc(sources) && !seeds.is_empty();
    let want_yt = use_yt(sources) && !yt_seeds.is_empty();
    let yt_limit = if want_sc { 15 } else { 30 };
    let (sc_list, yt_lists) = tokio::join!(
        async {
            if !want_sc {
                return Vec::new();
            }
            let seeds: Vec<Value> = seeds.iter().map(|(id, w)| json!({ "id": id, "weight": w })).collect();
            match c.discover().wave(json!({ "seeds": seeds, "heard": heard, "avoid": avoid, "refresh": refresh, "limit": 30 })).await {
                Ok(v) => tracks_of(&v),
                Err(e) => {
                    log::warn!("wave: {e:#}");
                    Vec::new()
                }
            }
        },
        async {
            if !want_yt {
                return Vec::new();
            }
            futures::future::join_all(
                yt_seeds.iter().map(|t| async move { c.youtube().related(t.id.trim_start_matches("yt:"), 15).await.unwrap_or_default() }),
            )
            .await
        }
    );
    // Round-robin over the YouTube radios, without songs you know.
    let mut yt: Vec<Track> = Vec::new();
    let mut seen = HashSet::new();
    let longest = yt_lists.iter().map(Vec::len).max().unwrap_or(0);
    'outer: for i in 0..longest {
        for l in &yt_lists {
            if let Some(t) = l.get(i)
                && !skip.contains(&t.id)
                && seen.insert(t.id.clone())
            {
                yt.push(t.clone());
                if yt.len() >= yt_limit {
                    break 'outer;
                }
            }
        }
    }
    let sc_list: Vec<Track> = sc_list.into_iter().filter(|t| !avoid.contains(&t.id)).collect();
    let mut out = Vec::new();
    for i in 0..sc_list.len().max(yt.len()) {
        for t in [sc_list.get(i), yt.get(i)].into_iter().flatten() {
            if out.len() < 30 {
                out.push(t.clone());
            }
        }
    }
    if out.is_empty() {
        return Err(anyhow!("Nothing for My Wave right now. Try again in a moment."));
    }
    Ok((out, basis))
}

// ------------------------------------------------------------------ radio

/// Song radio (discover.js startRadio): SoundCloud related tracks in the seed's genre,
/// YouTube Music radio for YouTube songs; anything else (local files) is first matched
/// to the same song on SoundCloud or YouTube Music by artist, title and length.
pub async fn radio(c: &Arc<Core>, seed: Track, avoid: Vec<String>) -> anyhow::Result<Vec<Track>> {
    let seed = if is_sc(&seed) || is_yt(&seed) { seed } else { match_seed(c, &seed).await.ok_or_else(|| anyhow!("Couldn't find “{}” online to start a radio", seed.title))? };
    let mut list = if let Some(vid) = seed.id.strip_prefix("yt:") {
        c.youtube().related(vid, 25).await?
    } else {
        tracks_of(&c.discover().radio(json!({ "seed": seed, "avoid": avoid, "limit": 20 })).await?)
    };
    list.retain(|t| t.id != seed.id && !avoid.contains(&t.id));
    if list.is_empty() && !is_yt(&seed) {
        // A SoundCloud upload with no usable related tracks: YouTube Music's radio for
        // the same song.
        let q = format!("{} {}", seed.artist, seed.title);
        let twin = c.youtube().search(YtSource::Music, &q, 0).await.ok().and_then(|l| {
            l.into_iter().find(|x| seed.duration == 0 || x.duration.abs_diff(seed.duration) <= 8)
        });
        if let Some(t) = twin {
            list = c.youtube().related(t.id.trim_start_matches("yt:"), 25).await.unwrap_or_default();
            list.retain(|x| x.id != t.id && !avoid.contains(&x.id));
        }
    }
    Ok(list)
}

async fn match_seed(c: &Arc<Core>, t: &Track) -> Option<Track> {
    let artist = if t.artist.to_lowercase().starts_with("unknown") { "" } else { t.artist.as_str() };
    let q = format!("{artist} {}", t.title).trim().to_string();
    if q.is_empty() {
        return None;
    }
    let close = |x: &Track| t.duration == 0 || x.duration == 0 || x.duration.abs_diff(t.duration) <= 8;
    if let Ok(list) = c.soundcloud().search(&q, 0).await
        && let Some(hit) = list.into_iter().find(|x| close(x))
    {
        return Some(hit);
    }
    c.youtube().search(YtSource::Music, &q, 0).await.ok()?.into_iter().find(|x| close(x))
}

// ------------------------------------------------------------------ search

/// The real offset of the next page per (source, query, rows shown so far): the views
/// ask for "more after N rows", but SoundCloud pages are 50 results before filtering and
/// YouTube pages are continuation tokens keyed by multiples of 20.
static PAGES: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);

fn page_key(source: Source, q: &str, shown: usize) -> String {
    format!("{source:?}\u{1}{}\u{1}{shown}", q.to_lowercase())
}

pub async fn search(c: &Arc<Core>, conv: &Conv, source: Source, query: String, shown: usize) -> anyhow::Result<SearchPage> {
    let offset = if shown == 0 {
        0
    } else {
        match PAGES.lock().unwrap().get(&page_key(source, &query, shown)) {
            Some(o) => *o,
            None => return Ok(SearchPage { query, source, ..Default::default() }),
        }
    };
    let mut page = SearchPage { query: query.clone(), source, ..Default::default() };
    let step = match source {
        // Spotify isn't a search source (only Liked songs).
        Source::SoundCloud | Source::Local | Source::Spotify => {
            let (tracks, extras) = tokio::join!(
                async { c.soundcloud().search(&query, offset as u32).await },
                async { if shown == 0 { c.discover().search_extras(&query, true, true).await.ok() } else { None } }
            );
            page.tracks = conv.rows(&tracks?);
            if let Some(x) = extras {
                page.artists = arr(&x["artists"]).filter_map(artist_card).collect();
                page.albums = arr(&x["albums"]).filter_map(album_card).collect();
            }
            50
        }
        Source::YouTube => {
            page.tracks = conv.rows(&c.youtube().search(YtSource::YouTube, &query, offset).await?);
            20
        }
        Source::YouTubeMusic => {
            let (tracks, albums) = tokio::join!(
                async { c.youtube().search(YtSource::Music, &query, offset).await },
                async { if shown == 0 { c.youtube().albums(&query, 12).await.ok() } else { None } }
            );
            page.tracks = conv.rows(&tracks?);
            page.albums = albums.unwrap_or_default().iter().filter_map(album_card).collect();
            20
        }
    };
    page.has_more = !page.tracks.is_empty();
    if page.has_more {
        let mut p = PAGES.lock().unwrap();
        if p.len() > 500 {
            p.clear();
        }
        p.insert(page_key(source, &query, shown + page.tracks.len()), offset + step);
    }
    Ok(page)
}

// ------------------------------------------------------------------ library

pub async fn library(c: &Arc<Core>, conv: &Conv) -> anyhow::Result<LibrarySnapshot> {
    let data = c.library().get();
    let mut lib = LibrarySnapshot {
        likes: conv.rows(&data.favorites),
        like_info: super::likes::like_info(&data, super::key_of),
        local_playlists: data.playlists.iter().map(local_card).collect(),
        ..Default::default()
    };
    let sc = c.soundcloud();
    let (remote, history, downloads, local) = tokio::join!(
        async { if sc.is_logged_in() { sc.playlists().await.ok() } else { None } },
        async { c.history().list(Some(200)).await },
        async { c.downloads().list().await },
        async { c.localfiles().tracks().await },
    );
    lib.playlists = remote.unwrap_or_default().iter().map(sc_playlist_card).collect();
    if let Ok(h) = history {
        let tracks: Vec<Track> = h.into_iter().map(|e| e.track).collect();
        lib.history = dedupe(conv.rows(&tracks), usize::MAX);
    }
    if let Ok(d) = downloads {
        let tracks: Vec<Track> = d.items.iter().filter(|i| i.exists).map(|i| i.track.clone()).collect();
        lib.downloads = conv.rows(&tracks).into_iter().map(|track| DownloadRow { track, state: DownloadState::Done }).collect();
    }
    if let Ok(l) = local {
        let tracks: Vec<Track> = l.into_iter().map(Track::from).collect();
        lib.local_files = conv.rows(&tracks);
    }
    Ok(lib)
}

// ------------------------------------------------------------------ pages

/// "ALBUM · 2013", "SINGLE · 2021", "EP", "PLAYLIST".
fn release_kicker(kind: &str, year: Option<u16>) -> String {
    let k = match kind {
        "single" => "SINGLE",
        "ep" => "EP",
        "compilation" => "COMPILATION",
        "playlist" => return "PLAYLIST".into(),
        _ => "ALBUM",
    };
    match year {
        Some(y) if y > 0 => format!("{k} · {y}"),
        _ => k.into(),
    }
}

pub async fn playlist(c: &Arc<Core>, conv: &Conv, id: String) -> anyhow::Result<PlaylistPage> {
    if let Some(sc_id) = id.strip_prefix(SC_PLAYLIST) {
        // discover.set has the title, owner, cover and description; private sets fall
        // back to the account's own playlist list.
        if let Ok(v) = c.discover().set(sc_id).await {
            let tracks = conv.rows_of(&v["tracks"]);
            return Ok(PlaylistPage {
                card: PlaylistCard {
                    id: id.clone(),
                    title: s(&v, "title"),
                    subtitle: s(&v, "artist"),
                    artwork: opt(&s(&v, "artwork")).or_else(|| tracks.iter().find_map(|t| t.artwork.clone())),
                    track_count: tracks.len(),
                    kind: PlaylistKind::Remote,
                    source: Source::SoundCloud,
                },
                kicker: "PLAYLIST".into(),
                description: opt(&s(&v, "description")),
                tracks,
            });
        }
        let tracks = conv.rows(&c.soundcloud().playlist_tracks(sc_id).await?);
        let summary = c.soundcloud().playlists().await.ok().and_then(|l| l.into_iter().find(|p| p.id == sc_id));
        return Ok(PlaylistPage {
            card: PlaylistCard {
                id: id.clone(),
                title: summary.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| "Playlist".into()),
                subtitle: String::new(),
                artwork: summary.as_ref().and_then(|p| opt(&p.artwork)).or_else(|| tracks.iter().find_map(|t| t.artwork.clone())),
                track_count: tracks.len(),
                kind: PlaylistKind::Remote,
                source: Source::SoundCloud,
            },
            kicker: "PLAYLIST".into(),
            description: None,
            tracks,
        });
    }
    if id.starts_with("soundcloud:system-playlists:") {
        return mix(c, conv, &id).await;
    }
    let data = c.library().get();
    let p = data.playlists.iter().find(|p| p.id == id).ok_or_else(|| anyhow!("This playlist is gone"))?;
    let mut card = local_card(p);
    card.subtitle = String::new();
    Ok(PlaylistPage { card, kicker: "PLAYLIST".into(), description: None, tracks: conv.rows(&p.tracks) })
}

pub async fn album(c: &Arc<Core>, conv: &Conv, id: String) -> anyhow::Result<PlaylistPage> {
    let ytm = id.starts_with("MPREb");
    let v = if ytm { c.youtube().album(&id).await? } else { c.discover().set(&id).await? };
    let tracks = conv.rows_of(&v["tracks"]);
    Ok(PlaylistPage {
        card: PlaylistCard {
            id: id.clone(),
            title: s(&v, "title"),
            subtitle: s(&v, "artist"),
            artwork: opt(&s(&v, "artwork")).or_else(|| tracks.iter().find_map(|t| t.artwork.clone())),
            track_count: tracks.len(),
            kind: PlaylistKind::Album,
            source: if ytm { Source::YouTubeMusic } else { Source::SoundCloud },
        },
        kicker: release_kicker(&s(&v, "kind"), year(&v)),
        description: opt(&s(&v, "description")),
        tracks,
    })
}

/// A noxx mix (`mixes.get`) or a SoundCloud system playlist.
pub async fn mix(c: &Arc<Core>, conv: &Conv, id: &str) -> anyhow::Result<PlaylistPage> {
    let system = id.starts_with("soundcloud:system-playlists:");
    let v = if system { c.discover().system_playlist(id).await? } else { c.mixes().get(id).await? };
    let tracks = conv.rows_of(&v["tracks"]);
    let kicker = if system {
        "SOUNDCLOUD MIX"
    } else {
        match s(&v, "kind").as_str() {
            "daily" => "MADE FOR YOU",
            "genre" => "GENRE MIX",
            "era" => "ERA MIX",
            "artist" => "ARTIST MIX",
            "repeat" => "ON REPEAT",
            "rewind" => "REPEAT REWIND",
            _ => "MIX",
        }
    };
    Ok(PlaylistPage {
        card: PlaylistCard {
            id: id.to_string(),
            title: s(&v, "title"),
            // The view adds the song count and length; this is the "who's in it" line.
            subtitle: if system { String::new() } else { s(&v, "subtitle") },
            artwork: opt(&s(&v, "cover"))
                .or_else(|| opt(&s(&v, "artwork")))
                .or_else(|| tracks.iter().find_map(|t| t.artwork.clone())),
            track_count: tracks.len(),
            kind: PlaylistKind::Mix,
            source: Source::SoundCloud,
        },
        kicker: kicker.into(),
        description: opt(&s(&v, "description")),
        tracks,
    })
}

/// `discover.artist` arguments for a route id: a SoundCloud user id or `name:<artist>`.
fn artist_args(id: &str) -> anyhow::Result<Value> {
    if let Some(name) = id.strip_prefix(BY_NAME) {
        return Ok(json!({ "name": name }));
    }
    let id = core_id(id);
    if is_num(&id) {
        Ok(json!({ "id": id }))
    } else {
        Err(anyhow!("No artist page for this artist"))
    }
}

pub async fn artist(c: &Arc<Core>, conv: &Conv, id: String) -> anyhow::Result<ArtistPage> {
    let v = c.discover().artist(artist_args(&id)?).await?;
    let mut albums = Vec::new();
    let mut singles = Vec::new();
    for x in arr(&v["albums"]) {
        if let Some(a) = album_card(x) {
            if matches!(s(x, "kind").as_str(), "single" | "ep") { singles.push(a) } else { albums.push(a) }
        }
    }
    let uploads = conv.rows_of(&v["tracks"]);
    let mut popular = conv.rows_of(&v["top"]);
    if popular.is_empty() {
        popular = uploads.clone();
    }
    if let Some(name) = id.strip_prefix(BY_NAME)
        && popular.len() < 5
    {
        // A YouTube artist whose SoundCloud namesake has (almost) nothing: their songs
        // from YouTube Music.
        let low = name.to_lowercase();
        let songs: Vec<Track> = c.youtube().search(YtSource::Music, name, 0).await.unwrap_or_default()
            .into_iter()
            .filter(|t| t.artist.to_lowercase().contains(&low))
            .take(10)
            .collect();
        popular.extend(conv.rows(&songs));
    }
    Ok(ArtistPage {
        artist: ArtistCard {
            id: s(&v, "id"),
            name: s(&v, "name"),
            avatar: opt(&s(&v, "avatar")),
            followers: v["followers"].as_u64(),
            source: Source::SoundCloud,
        },
        banner: opt(&s(&v, "banner")),
        verified: v["verified"].as_bool().unwrap_or(false),
        popular,
        albums,
        singles,
        related: arr(&v["related"]).filter_map(artist_card).collect(),
        bio: opt(&s(&v, "description")),
        following: v["following"].as_bool().unwrap_or(false),
        playlists: arr(&v["playlists"]).filter_map(album_card).collect(),
        track_count: v["trackCount"].as_u64().unwrap_or(0).max(uploads.len() as u64),
        tracks: uploads,
        tracks_next: next_cursor(&v["tracksNext"]),
        tracks_loading: false,
        tracks_failed: false,
    })
}

/// A paging cursor from core JSON: empty or missing means no more pages.
fn next_cursor(v: &Value) -> Option<String> {
    v.as_str().filter(|n| !n.is_empty()).map(str::to_string)
}

/// One more page of an artist's uploads (`id` is the SoundCloud user id).
pub async fn artist_tracks(c: &Arc<Core>, conv: &Conv, id: String, next: String) -> anyhow::Result<ArtistTracks> {
    let uid = core_id(&id);
    if !is_num(&uid) {
        return Err(anyhow!("No more tracks for this artist"));
    }
    let v = c.discover().artist_tracks(&uid, Some(next.as_str()).filter(|n| !n.is_empty())).await?;
    Ok(ArtistTracks { tracks: conv.rows_of(&v["tracks"]), next: next_cursor(&v["next"]) })
}

pub async fn follow(c: &Arc<Core>, id: String, on: bool) -> anyhow::Result<bool> {
    let uid = if id.starts_with(BY_NAME) { s(&c.discover().artist(artist_args(&id)?).await?, "id") } else { core_id(&id) };
    if !is_num(&uid) {
        return Err(anyhow!("Can't follow this artist"));
    }
    let v = c.discover().follow(&uid, on).await?;
    Ok(v["following"].as_bool().unwrap_or(on))
}

// ------------------------------------------------------------------ lyrics

pub async fn lyrics(c: &Arc<Core>, track: TrackRow, online: bool) -> anyhow::Result<Lyrics> {
    let q = noxx_core::LyricsQuery { title: track.title, artist: track.artist, duration: track.duration_ms as f64 / 1000.0 };
    let l = c.lyrics().get(&q, online).await?;
    let out = Lyrics {
        synced: l.synced && !l.lines.is_empty(),
        lines: l.lines.iter().map(|x| LyricsLine { t_ms: (x.t * 1000.0).max(0.0) as u64, text: x.text.clone() }).collect(),
        plain: if l.plain.is_empty() && !l.synced { l.lines.iter().map(|x| x.text.clone()).collect() } else { l.plain },
        instrumental: l.instrumental,
        custom: l.custom,
        source: opt(&l.source),
    };
    if !out.found() {
        return Err(anyhow!("No lyrics for this song"));
    }
    Ok(out)
}

pub async fn translate(c: &Arc<Core>, lines: Vec<String>, to: String) -> anyhow::Result<Vec<String>> {
    c.lyrics().translate(&lines, &to).await
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::{artist_args, artist_card, mix_card, next_cursor, release_kicker};
    use crate::model::{MixKind, Source};
    use serde_json::json;

    #[test]
    fn empty_cursor_ends_paging() {
        assert_eq!(next_cursor(&json!("")), None);
        assert_eq!(next_cursor(&json!(null)), None);
        assert_eq!(next_cursor(&json!("https://api-v2.soundcloud.com/users/1/tracks?offset=x")).as_deref(), Some("https://api-v2.soundcloud.com/users/1/tracks?offset=x"));
    }

    #[test]
    fn mix_artists_get_a_page_id() {
        let sc = artist_card(&json!({ "name": "molly", "artistId": "230769058", "avatar": "", "artwork": "https://a/x.jpg", "source": "sc" })).unwrap();
        assert_eq!(sc.id, "230769058");
        assert_eq!(sc.avatar.as_deref(), Some("https://a/x.jpg"));
        let yt = artist_card(&json!({ "name": "Queen", "artistId": "UCEPMVbUzImPl4p8k4LkGevA", "source": "youtube" })).unwrap();
        assert_eq!(yt.id, "name:Queen");
        assert_eq!(yt.source, Source::YouTube);
        let search = artist_card(&json!({ "id": "5", "name": "Fan", "followers": 12 })).unwrap();
        assert_eq!((search.id.as_str(), search.followers), ("5", Some(12)));
        assert_eq!(artist_args("name:Queen").unwrap()["name"], "Queen");
        assert_eq!(artist_args("sc:42").unwrap()["id"], "42");
        assert!(artist_args("UCEPMVbUzImPl4p8k4LkGevA").is_err());
    }

    #[test]
    fn mixes_map_kinds_covers_and_bands() {
        let m = mix_card(&json!({ "id": "rw", "kind": "rewind", "title": "Repeat Rewind", "subtitle": "", "covers": ["a", "b"], "cover": "c", "trackCount": 30 })).unwrap();
        assert_eq!(m.kind, MixKind::Repeat);
        assert_eq!(m.hue, 200.0);
        assert_eq!(m.covers, vec!["c".to_string()]);
        assert_eq!(m.subtitle, "30 tracks");
        let g = mix_card(&json!({ "id": "g", "kind": "genre", "title": "Hardtekk Mix", "tag": "Hardtekk", "subtitle": "A, B and more", "covers": ["1", "2", "3", "4"] })).unwrap();
        assert_eq!(g.covers.len(), 4);
        assert_eq!(g.subtitle, "A, B and more");
    }

    #[test]
    fn kickers() {
        assert_eq!(release_kicker("single", Some(2021)), "SINGLE · 2021");
        assert_eq!(release_kicker("album", None), "ALBUM");
        assert_eq!(release_kicker("playlist", Some(2020)), "PLAYLIST");
    }

    /// Live: every page from real answers, in an isolated data folder seeded with copies
    /// of the local library / history / mixes (never the real folder, no account), no
    /// window, nothing played.
    /// `cargo test --release live_pages -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_pages() {
        use super::*;
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("noxx-pages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(real) = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("dev.noxx.player")) {
            for f in ["library.json", "history.json", "mixes.json", "youtube-years.json", "soundcloud-client.json"] {
                let _ = std::fs::copy(real.join(f), dir.join(f));
            }
        }
        // SAFETY: set before any other thread reads the environment in this test.
        unsafe { std::env::set_var("NOXX_DATA_DIR", &dir) };
        let core = Core::start(noxx_core::Paths::detect().unwrap()).unwrap();
        let conv = Conv { tracks: Arc::default(), core: core.clone() };
        let rt = core.rt.clone();
        let c = &core;
        let art_ok = |a: &Option<String>| a.as_deref().is_none_or(|u| u.starts_with("https://") || std::path::Path::new(u).exists());

        let home = rt.block_on(home(c, &conv, MusicSources::Both)).expect("home");
        println!("home: {} quick [{}], {} mixes, building {}, {} artists [{}], {} sc mixes, {} \"{}\", {} jump back",
            home.quick_picks.len(), home.quick_picks.iter().map(|q| q.title.as_str()).collect::<Vec<_>>().join(" | "),
            home.made_for_you.len(), home.mixes_building, home.artists.len(),
            home.artists.iter().take(4).map(|a| format!("{}={}", a.name, a.id)).collect::<Vec<_>>().join(", "),
            home.sc_mixes.len(), home.trending.len(), home.trending_title, home.jump_back.len());
        assert!(!home.trending.is_empty());
        assert!(home.artists.iter().all(|a| !a.id.is_empty()));
        assert!(home.quick_picks.iter().all(|q| art_ok(&q.artwork)));
        assert!(home.made_for_you.iter().all(|m| !m.covers.is_empty() && m.covers.iter().all(|u| u.starts_with("https://"))));

        if let Some(m) = home.made_for_you.first() {
            let p = rt.block_on(mix(c, &conv, &m.id)).expect("mix");
            println!("mix: {} [{}] \"{}\" {} tracks", p.card.title, p.kicker, p.card.subtitle, p.tracks.len());
            assert!(!p.card.subtitle.contains(" songs"));
            assert!(!p.tracks.is_empty());
        }
        if let Some(a) = home.artists.iter().find(|a| a.id.starts_with(BY_NAME)).or(home.artists.first()) {
            let p = rt.block_on(artist(c, &conv, a.id.clone())).expect("artist by mix card");
            println!("artist {}: {} ({}), {} popular, {} albums, {} singles, {} related, banner {}", a.id, p.artist.name, p.artist.id,
                p.popular.len(), p.albums.len(), p.singles.len(), p.related.len(), p.banner.is_some());
        }

        let d = rt.block_on(discover(c, &conv, MusicSources::Both)).expect("discover");
        println!("discover: wave {} ({} YouTube) \"{}\", {} for you, {} stations, {} artists", d.wave.len(),
            d.wave.iter().filter(|t| t.key.starts_with("yt:")).count(), d.wave_basis, d.for_you.len(), d.stations.len(), d.artists.len());

        for src in [Source::SoundCloud, Source::YouTube, Source::YouTubeMusic] {
            let p1 = rt.block_on(search(c, &conv, src, "daft punk".into(), 0)).expect("search");
            let p2 = rt.block_on(search(c, &conv, src, "daft punk".into(), p1.tracks.len())).expect("search more");
            let fresh = p2.tracks.iter().filter(|t| !p1.tracks.iter().any(|x| x.key == t.key)).count();
            println!("search {src:?}: {} + {} more ({fresh} new), {} artists, {} albums", p1.tracks.len(), p2.tracks.len(), p1.artists.len(), p1.albums.len());
            assert!(!p1.tracks.is_empty() && fresh > 0, "{src:?} paging");
            assert!(p1.tracks.iter().all(|t| art_ok(&t.artwork)));
            if let Some(al) = p1.albums.first() {
                let p = rt.block_on(album(c, &conv, al.id.clone())).expect("album");
                println!("  album {}: {} [{}] by {}, {} tracks", al.id, p.card.title, p.kicker, p.card.subtitle, p.tracks.len());
                assert!(!p.tracks.is_empty());
            }
            if src == Source::SoundCloud {
                let a = p1.artists.first().expect("sc artists row");
                let p = rt.block_on(artist(c, &conv, a.id.clone())).expect("artist");
                println!("  artist {}: {} popular, {} albums, {} singles, {} related, verified {}", p.artist.name, p.popular.len(), p.albums.len(), p.singles.len(), p.related.len(), p.verified);
                let seed = conv.track(&p1.tracks[0]);
                let r = rt.block_on(radio(c, seed, vec![])).expect("sc radio");
                println!("  radio from {}: {}", p1.tracks[0].title, r.len());
                assert!(!r.is_empty());
            } else {
                let seed = conv.track(&p1.tracks[0]);
                let r = rt.block_on(radio(c, seed, vec![])).expect("yt radio");
                println!("  radio from {}: {}", p1.tracks[0].title, r.len());
                assert!(!r.is_empty());
            }
        }
        let local = noxx_core::Track { id: "local:x".into(), title: "Get Lucky".into(), artist: "Daft Punk".into(), duration: 369, source: "local".into(), ..serde_json::from_value(json!({"id":"","title":"","artist":"","duration":0,"artwork":"","url":""})).unwrap() };
        let r = rt.block_on(radio(c, local, vec![])).expect("local radio");
        println!("radio from a local file: {}", r.len());

        let row = TrackRow { key: "sc:0".into(), title: "Bohemian Rhapsody".into(), artist: "Queen".into(), duration_ms: 354_000, ..Default::default() };
        let l = rt.block_on(lyrics(c, row, true)).expect("lyrics");
        println!("lyrics: synced {} {} lines, {} plain, source {:?}", l.synced, l.lines.len(), l.plain.len(), l.source);
        let tr = rt.block_on(translate(c, vec!["Hello my friend".into(), String::new()], "es".into())).expect("translate");
        println!("translate: {tr:?}");
        assert_eq!(tr.len(), 2);

        let lib = rt.block_on(library(c, &conv)).expect("library");
        println!("library: {} likes, {} history, {} downloads, {} files, {} local playlists", lib.likes.len(), lib.history.len(), lib.downloads.len(), lib.local_files.len(), lib.local_playlists.len());
        if let Some(p) = lib.local_playlists.first() {
            let pg = rt.block_on(playlist(c, &conv, p.id.clone())).expect("local playlist");
            println!("playlist {}: {} tracks, sub \"{}\"", pg.card.title, pg.tracks.len(), pg.card.subtitle);
        }
        core.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
