//! A believable fake backend: generated covers, made-up artists and songs,
//! a simulated player clock. No network. Every screen is navigable with it.

use crate::app_state::{Backend, BackendEvent, Fut};
use crate::model::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ARTISTS: [&str; 24] = [
    "Nova Reyes",
    "Kairo",
    "Lumen Park",
    "The Velvet Static",
    "Mira Sol",
    "Odessa Lane",
    "Hollow Pines",
    "Echo Atlas",
    "Juno Vale",
    "Static Bloom",
    "Neon Harbor",
    "Saint Ivory",
    "Polar Youth",
    "Ash & Ember",
    "Cassia",
    "Fable Nine",
    "Rook",
    "Sable Coast",
    "Wren Hollis",
    "Midnight Arcade",
    "Tidal Hymn",
    "Glass Animals Club",
    "Orchid Run",
    "Velour",
];

const WORDS_A: [&str; 24] = [
    "Midnight", "Golden", "Neon", "Paper", "Silver", "Electric", "Slow", "Velvet", "Broken",
    "Summer", "Hollow", "Wild", "Quiet", "Burning", "Lonely", "Crystal", "Faded", "Endless",
    "Secret", "Lost", "Northern", "Sweet", "Heavy", "Little",
];
const WORDS_B: [&str; 24] = [
    "Hearts", "Lights", "Dreams", "City", "Ocean", "Signals", "Rain", "Fever", "Waves",
    "Highway", "Garden", "Satellite", "Echoes", "Mirrors", "Skies", "Static", "Afterglow",
    "Machines", "Letters", "Horizon", "Ghosts", "Motion", "Stars", "Bloom",
];
const SUFFIX: [&str; 8] = [
    "",
    "",
    "",
    " (Remix)",
    " (feat. Cassia)",
    " [Extended Mix]",
    " (Live)",
    " - Radio Edit",
];
const GENRES: [&str; 8] = [
    "House", "Indie", "Hip-hop", "Electronic", "Pop", "Techno", "R&B", "Ambient",
];

const LYRIC_BANK: [&str; 24] = [
    "I've been driving through the city lights",
    "Every signal turning green tonight",
    "You were waiting where the river bends",
    "Tell me this is how the story ends",
    "Hold on, hold on, we're almost there",
    "Static in the summer air",
    "I can hear you calling out my name",
    "Nothing in this town will stay the same",
    "We were young and we were made of gold",
    "Dancing till the morning gets too cold",
    "Paper hearts are burning in the rain",
    "Running back to you again",
    "Oh, oh, oh",
    "Turn it up, turn it up",
    "Satellites are falling from the sky",
    "Don't you ever wonder why",
    "Every echo leads me back to you",
    "Neon dreams are all we ever knew",
    "Let the night go on and on",
    "Singing every word of our song",
    "Waves are crashing on the highway",
    "Maybe we could run away",
    "Close your eyes and count to ten",
    "We'll be dancing here again",
];

/// Tiny deterministic generator.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

const ART_COUNT: usize = 40;

/// Generate the demo covers once (gradient, a disc and stripes per seed).
fn make_art() -> Vec<String> {
    let dir = std::env::temp_dir().join("noxx-demo-art").join("v2");
    let _ = std::fs::create_dir_all(&dir);
    (0..ART_COUNT)
        .map(|i| {
            let path: PathBuf = dir.join(format!("cover-{i:02}.png"));
            if !path.is_file() {
                let _ = render_cover(i as u64).save(&path);
            }
            path.to_string_lossy().into_owned()
        })
        .collect()
}

fn hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).min(1.0).max(-1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

fn render_cover(seed: u64) -> image::RgbImage {
    const N: u32 = 240;
    let mut r = Rng::new(seed + 7);
    let h1 = r.f() * 360.0;
    let h2 = (h1 + 40.0 + r.f() * 140.0) % 360.0;
    let c1 = hsl(h1, 0.55 + r.f() * 0.35, 0.25 + r.f() * 0.35);
    let c2 = hsl(h2, 0.5 + r.f() * 0.4, 0.12 + r.f() * 0.3);
    let disc = hsl((h1 + 180.0) % 360.0, 0.7, 0.55 + r.f() * 0.2);
    let (cx, cy, rad) = (
        0.25 + r.f() * 0.5,
        0.25 + r.f() * 0.5,
        0.15 + r.f() * 0.22,
    );
    let stripes = r.below(3) == 0;
    let mono = r.below(6) == 0;
    image::RgbImage::from_fn(N, N, |x, y| {
        let (u, v) = (x as f32 / N as f32, y as f32 / N as f32);
        let t = ((u + v) / 2.0).clamp(0.0, 1.0);
        let mut px = [
            c1[0] + (c2[0] - c1[0]) * t,
            c1[1] + (c2[1] - c1[1]) * t,
            c1[2] + (c2[2] - c1[2]) * t,
        ];
        let d = ((u - cx).powi(2) + (v - cy).powi(2)).sqrt();
        if d < rad {
            let k = (1.0 - d / rad).powf(0.6);
            for i in 0..3 {
                px[i] = px[i] * (1.0 - k) + disc[i] * k;
            }
        } else if d < rad + 0.02 {
            for p in &mut px {
                *p *= 0.6;
            }
        }
        if stripes && ((v * 18.0) as u32) % 2 == 0 && u > 0.6 {
            for p in &mut px {
                *p = (*p * 1.25).min(1.0);
            }
        }
        if mono {
            let g = px[0] * 0.3 + px[1] * 0.59 + px[2] * 0.11;
            px = [g, g, g];
        }
        // Grain.
        let n = ((x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663)) % 17) as f32 / 17.0 - 0.5;
        image::Rgb([
            ((px[0] + n * 0.03) * 255.0).clamp(0.0, 255.0) as u8,
            ((px[1] + n * 0.03) * 255.0).clamp(0.0, 255.0) as u8,
            ((px[2] + n * 0.03) * 255.0).clamp(0.0, 255.0) as u8,
        ])
    })
}

/// The simulated engine clock.
#[derive(Default)]
struct Sim {
    playing: bool,
    pos_ms: u64,
    dur_ms: u64,
    speed: f32,
    epoch: u64,
}

struct Store {
    likes: Vec<TrackRow>,
    local_playlists: Vec<(PlaylistCard, Vec<TrackRow>)>,
    history: Vec<TrackRow>,
    downloads: Vec<DownloadRow>,
    account: AccountInfo,
    mixes_made: bool,
    following: Vec<String>,
    prefs: Prefs,
    /// Lists read for an import, by job, and jobs asked to stop.
    imports: HashMap<String, Vec<TrackRow>>,
    import_cancel: HashSet<String>,
}

pub struct DemoBackend {
    art: Arc<Vec<String>>,
    tx: flume::Sender<BackendEvent>,
    rx: flume::Receiver<BackendEvent>,
    sim: Arc<Mutex<Sim>>,
    store: Arc<Mutex<Store>>,
}

impl DemoBackend {
    pub fn new() -> Self {
        let art = Arc::new(make_art());
        let (tx, rx) = flume::unbounded();
        let sim = Arc::new(Mutex::new(Sim {
            speed: 1.0,
            ..Default::default()
        }));
        let g = Gen { art: art.clone() };
        let likes: Vec<TrackRow> = (0..1500)
            .map(|i| {
                let mut t = g.track(1000 + i, Source::SoundCloud);
                if i % 5 == 0 {
                    t = g.track(1000 + i, Source::YouTubeMusic);
                }
                t.liked = true;
                t
            })
            .collect();
        let history = (0..60).map(|i| g.track(500 + i, Source::SoundCloud)).collect();
        let downloads = (0..6)
            .map(|i| DownloadRow {
                track: g.track(1000 + i * 7, Source::SoundCloud),
                state: match i {
                    0 => DownloadState::Running {
                        done: 3_400_000,
                        total: 8_100_000,
                    },
                    1 => DownloadState::Queued,
                    5 => DownloadState::Failed("No playable stream".into()),
                    _ => DownloadState::Done,
                },
            })
            .collect();
        let local_playlists = ["Late night drive", "Gym", "Sunday morning"]
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let tracks: Vec<TrackRow> = (0..(12 + i * 9))
                    .map(|k| g.track(2000 + i as u64 * 100 + k as u64, Source::SoundCloud))
                    .collect();
                (
                    PlaylistCard {
                        id: format!("local:{i}"),
                        title: name.to_string(),
                        subtitle: format!("Playlist · {} songs", tracks.len()),
                        artwork: tracks.first().and_then(|t| t.artwork.clone()),
                        track_count: tracks.len(),
                        kind: PlaylistKind::Local,
                        source: Source::Local,
                    },
                    tracks,
                )
            })
            .collect();
        let store = Arc::new(Mutex::new(Store {
            likes,
            local_playlists,
            history,
            downloads,
            account: AccountInfo::default(),
            mixes_made: false,
            following: Vec::new(),
            prefs: Prefs::default(),
            imports: HashMap::new(),
            import_cancel: HashSet::new(),
        }));
        spawn_clock(sim.clone(), tx.clone());
        DemoBackend {
            art,
            tx,
            rx,
            sim,
            store,
        }
    }

    fn make(&self) -> Gen {
        Gen {
            art: self.art.clone(),
        }
    }
}

impl Default for DemoBackend {
    fn default() -> Self {
        Self::new()
    }
}

fn spawn_clock(sim: Arc<Mutex<Sim>>, tx: flume::Sender<BackendEvent>) {
    std::thread::Builder::new()
        .name("demo-clock".into())
        .spawn(move || {
            const TICK: u64 = 250;
            loop {
                std::thread::sleep(Duration::from_millis(TICK));
                let ev = {
                    let mut s = sim.lock().unwrap();
                    if !s.playing {
                        continue;
                    }
                    s.pos_ms += (TICK as f32 * s.speed) as u64;
                    if s.dur_ms > 0 && s.pos_ms >= s.dur_ms {
                        s.playing = false;
                        s.pos_ms = s.dur_ms;
                        vec![BackendEvent::Ended]
                    } else {
                        vec![BackendEvent::Position {
                            ms: s.pos_ms,
                            duration_ms: s.dur_ms,
                        }]
                    }
                };
                for e in ev {
                    if tx.send(e).is_err() {
                        return;
                    }
                }
            }
        })
        .expect("demo clock thread");
}

/// Generates consistent fake things from numbers.
#[derive(Clone)]
struct Gen {
    art: Arc<Vec<String>>,
}

impl Gen {
    fn art(&self, n: u64) -> Option<String> {
        self.art.get((n % ART_COUNT as u64) as usize).cloned()
    }

    fn artist_of(&self, n: u64) -> (&'static str, String) {
        let i = (n.wrapping_mul(2654435761) >> 7) as usize % ARTISTS.len();
        (ARTISTS[i], format!("artist:{i}"))
    }

    fn track(&self, n: u64, source: Source) -> TrackRow {
        let mut r = Rng::new(n);
        let (artist, artist_id) = self.artist_of(n);
        let title = format!(
            "{} {}{}",
            WORDS_A[r.below(WORDS_A.len())],
            WORDS_B[r.below(WORDS_B.len())],
            SUFFIX[r.below(SUFFIX.len())]
        );
        let key = match source {
            Source::SoundCloud => format!("sc:{n}"),
            Source::YouTube => format!("yt:{n}"),
            Source::YouTubeMusic => format!("ytm:{n}"),
            Source::Local => format!("local:/music/{n}.mp3"),
            Source::Spotify => format!("sp:{n}"),
        };
        let url = match source {
            Source::SoundCloud => Some(format!(
                "https://soundcloud.com/{}/{}",
                artist.to_lowercase().replace(' ', "-"),
                title.to_lowercase().replace(' ', "-")
            )),
            Source::YouTube | Source::YouTubeMusic => {
                Some(format!("https://music.youtube.com/watch?v=demo{n}"))
            }
            Source::Local | Source::Spotify => None,
        };
        TrackRow {
            key,
            title,
            artist: artist.to_string(),
            artist_id: Some(artist_id),
            album: (source == Source::YouTubeMusic).then(|| format!("{} Sessions", WORDS_B[r.below(24)])),
            duration_ms: 120_000 + r.below(240) as u64 * 1000 + r.below(1000) as u64,
            artwork: self.art(n),
            source,
            liked: false,
            genre: Some(GENRES[r.below(GENRES.len())].to_string()),
            url,
        }
    }

    fn tracks(&self, base: u64, n: usize, source: Source) -> Vec<TrackRow> {
        (0..n as u64).map(|i| self.track(base + i, source)).collect()
    }

    fn artist(&self, i: usize) -> ArtistCard {
        ArtistCard {
            id: format!("artist:{i}"),
            name: ARTISTS[i % ARTISTS.len()].to_string(),
            avatar: self.art(i as u64 * 3 + 1),
            followers: Some(1200 + (hash(ARTISTS[i % ARTISTS.len()]) % 2_400_000)),
            source: Source::SoundCloud,
        }
    }

    fn album(&self, n: u64, artist: &str) -> AlbumCard {
        let mut r = Rng::new(n + 99);
        AlbumCard {
            id: format!("album:{n}"),
            title: format!("{} {}", WORDS_A[r.below(24)], WORDS_B[r.below(24)]),
            artist: artist.to_string(),
            year: Some(1995 + r.below(31) as u16),
            artwork: self.art(n * 5 + 2),
            source: Source::YouTubeMusic,
        }
    }

    fn mix(&self, i: usize, kind: MixKind) -> MixCard {
        let (title, sub) = match kind {
            MixKind::Daily => (
                format!("Daily Mix {:02}", i + 1),
                format!("{}, {} and more", ARTISTS[i * 3 % 24], ARTISTS[(i * 3 + 1) % 24]),
            ),
            MixKind::Genre => (format!("{} Mix", GENRES[i % 8]), "Genre mix".to_string()),
            MixKind::Era => (format!("{}s Mix", 1980 + (i % 5) * 10), "Era mix".to_string()),
            MixKind::Artist => (format!("{} Mix", ARTISTS[i % 24]), "Artist mix".to_string()),
            MixKind::Repeat => ("On Repeat".to_string(), "Songs you can't stop playing".to_string()),
            MixKind::Station => (format!("{} Station", GENRES[(i + 3) % 8]), "Station".to_string()),
        };
        MixCard {
            id: format!("mix:{kind:?}:{i}"),
            title,
            subtitle: sub,
            covers: (0..4).filter_map(|k| self.art(i as u64 * 7 + k * 11)).collect(),
            kind,
            hue: (hash(&format!("{kind:?}{i}")) % 360) as f32,
        }
    }

    fn lyrics(&self, t: &TrackRow) -> Lyrics {
        let h = hash(&t.key);
        if h % 7 == 0 {
            return Lyrics::default();
        }
        if h % 11 == 0 {
            return Lyrics {
                instrumental: true,
                source: Some("LRCLIB".into()),
                ..Default::default()
            };
        }
        let mut r = Rng::new(h);
        if h % 5 == 0 {
            let plain = (0..18)
                .map(|i| {
                    if i % 5 == 4 {
                        String::new()
                    } else {
                        LYRIC_BANK[r.below(LYRIC_BANK.len())].to_string()
                    }
                })
                .collect();
            return Lyrics {
                synced: false,
                plain,
                source: Some("LRCLIB".into()),
                ..Default::default()
            };
        }
        let mut lines = Vec::new();
        let mut t_ms = 8_000 + r.below(8) as u64 * 1000;
        let end = t.duration_ms.saturating_sub(6000);
        let mut i = 0;
        while t_ms < end {
            let text = if i > 0 && i % 9 == 0 {
                String::new()
            } else {
                LYRIC_BANK[r.below(LYRIC_BANK.len())].to_string()
            };
            let gap = if text.is_empty() { 8000 } else { 3200 + r.below(2600) as u64 };
            lines.push(LyricsLine { t_ms, text });
            t_ms += gap;
            i += 1;
        }
        Lyrics {
            synced: true,
            lines,
            source: Some("LRCLIB".into()),
            ..Default::default()
        }
    }
}

fn ok<T: Send + 'static>(v: T) -> Fut<T> {
    Box::pin(async move { Ok(v) })
}

impl Backend for DemoBackend {
    fn events(&self) -> flume::Receiver<BackendEvent> {
        self.rx.clone()
    }

    fn load_prefs(&self) -> Prefs {
        self.store.lock().unwrap().prefs.clone()
    }

    fn save_prefs(&self, prefs: &Prefs) {
        self.store.lock().unwrap().prefs = prefs.clone();
    }

    fn account(&self) -> Fut<AccountInfo> {
        ok(self.store.lock().unwrap().account.clone())
    }

    fn sign_in(&self, _browser: bool) -> Fut<AccountInfo> {
        let a = AccountInfo {
            signed_in: true,
            expired: false,
            name: Some("noxx listener".into()),
            avatar: self.make().art(17),
            ..Default::default()
        };
        self.store.lock().unwrap().account = a.clone();
        ok(a)
    }

    fn sign_out(&self) -> Fut<AccountInfo> {
        let a = AccountInfo::default();
        self.store.lock().unwrap().account = a.clone();
        ok(a)
    }

    fn home(&self) -> Fut<HomeFeed> {
        let g = self.make();
        let st = self.store.lock().unwrap();
        ok(home_feed(&g, &st))
    }

    fn refresh_mixes(&self) -> Fut<HomeFeed> {
        let g = self.make();
        let mut st = self.store.lock().unwrap();
        st.mixes_made = true;
        ok(home_feed(&g, &st))
    }

    fn search(&self, source: Source, query: String, offset: usize) -> Fut<SearchPage> {
        let g = self.make();
        let base = hash(&format!("{query}{source:?}")) % 100_000 + 10_000 + offset as u64;
        let total = 20 + (base % 3) as usize * 20;
        let n = total.saturating_sub(offset).min(20);
        let mut tracks = g.tracks(base, n, source);
        for (i, t) in tracks.iter_mut().enumerate() {
            if i % 3 == 0 {
                t.title = format!("{} {}", capitalize(&query), t.title);
            } else if i % 4 == 1 {
                t.artist = capitalize(&query);
            }
        }
        let albums = if source == Source::YouTubeMusic && offset == 0 {
            (0..6).map(|i| g.album(base + i, &capitalize(&query))).collect()
        } else {
            Vec::new()
        };
        let artists = if offset == 0 {
            (0..5).map(|i| g.artist((base as usize + i) % 24)).collect()
        } else {
            Vec::new()
        };
        ok(SearchPage {
            query,
            source,
            tracks,
            albums,
            artists,
            has_more: offset + n < total,
        })
    }

    fn discover(&self) -> Fut<DiscoverFeed> {
        let g = self.make();
        ok(DiscoverFeed {
            wave: g.tracks(7000, 15, Source::SoundCloud),
            wave_basis: "Picked from what's trending. Like a few songs to make it yours".into(),
            for_you: (0..6)
                .map(|i| PlaylistCard {
                    id: format!("sc-sys:{i}"),
                    title: ["Daily Drops", "Weekly Wave", "Fresh Finds", "Deep Cuts", "Throwbacks", "Chill Vibes"][i]
                        .to_string(),
                    subtitle: "SoundCloud".into(),
                    artwork: g.art(i as u64 * 13 + 3),
                    track_count: 30,
                    kind: PlaylistKind::Remote,
                    source: Source::SoundCloud,
                })
                .collect(),
            stations: (0..6).map(|i| g.mix(i, MixKind::Station)).collect(),
            artists: (0..8).map(|i| g.artist(i * 2)).collect(),
        })
    }

    fn library(&self) -> Fut<LibrarySnapshot> {
        let g = self.make();
        let st = self.store.lock().unwrap();
        let playlists = (0..6)
            .map(|i| PlaylistCard {
                id: format!("sc:{i}"),
                title: ["Liked on repeat", "Warehouse", "Rainy days", "Bedroom pop", "Afterhours", "Roadtrip 2026"][i]
                    .to_string(),
                subtitle: format!("Playlist · {} songs", 18 + i * 7),
                artwork: g.art(i as u64 * 9 + 4),
                track_count: 18 + i * 7,
                kind: PlaylistKind::Remote,
                source: Source::SoundCloud,
            })
            .collect();
        ok(LibrarySnapshot {
            likes: st.likes.clone(),
            playlists,
            local_playlists: st.local_playlists.iter().map(|(c, _)| c.clone()).collect(),
            history: st.history.clone(),
            downloads: st.downloads.clone(),
            local_files: g.tracks(9000, 40, Source::Local),
            like_info: Default::default(),
        })
    }

    fn playlist(&self, id: String) -> Fut<PlaylistPage> {
        let g = self.make();
        let st = self.store.lock().unwrap();
        if id == "likes" {
            return ok(PlaylistPage {
                card: PlaylistCard {
                    id,
                    title: "Liked Songs".into(),
                    subtitle: format!("{} songs", st.likes.len()),
                    artwork: None,
                    track_count: st.likes.len(),
                    kind: PlaylistKind::Liked,
                    source: Source::SoundCloud,
                },
                kicker: "PLAYLIST".into(),
                description: None,
                tracks: st.likes.clone(),
            });
        }
        if let Some((card, tracks)) = st.local_playlists.iter().find(|(c, _)| c.id == id) {
            return ok(PlaylistPage {
                card: card.clone(),
                kicker: "PLAYLIST · SAVED IN NOXX".into(),
                description: None,
                tracks: tracks.clone(),
            });
        }
        let n = hash(&id);
        let tracks = g.tracks(n % 50_000 + 20_000, 18 + (n % 30) as usize, Source::SoundCloud);
        ok(PlaylistPage {
            card: PlaylistCard {
                id: id.clone(),
                title: format!("{} {}", WORDS_A[(n % 24) as usize], WORDS_B[(n / 24 % 24) as usize]),
                subtitle: format!("{} songs", tracks.len()),
                artwork: g.art(n),
                track_count: tracks.len(),
                kind: PlaylistKind::Remote,
                source: Source::SoundCloud,
            },
            kicker: "PLAYLIST · SOUNDCLOUD".into(),
            description: Some("A playlist from SoundCloud.".into()),
            tracks,
        })
    }

    fn album(&self, id: String) -> Fut<PlaylistPage> {
        let g = self.make();
        let n = id.trim_start_matches("album:").parse::<u64>().unwrap_or(hash(&id));
        let (artist, _) = g.artist_of(n);
        let a = g.album(n, artist);
        let mut tracks = g.tracks(n * 31, 8 + (n % 7) as usize, Source::YouTubeMusic);
        for t in &mut tracks {
            t.artist = a.artist.clone();
            t.album = Some(a.title.clone());
            t.artwork = a.artwork.clone();
        }
        ok(PlaylistPage {
            card: PlaylistCard {
                id,
                title: a.title.clone(),
                subtitle: format!("{} · {}", a.artist, a.year.unwrap_or(2020)),
                artwork: a.artwork.clone(),
                track_count: tracks.len(),
                kind: PlaylistKind::Album,
                source: Source::YouTubeMusic,
            },
            kicker: format!("ALBUM · {}", a.year.unwrap_or(2020)),
            description: None,
            tracks,
        })
    }

    fn mix(&self, id: String) -> Fut<PlaylistPage> {
        let g = self.make();
        let n = hash(&id);
        let tracks = g.tracks(n % 40_000 + 60_000, 40, Source::SoundCloud);
        let kind = if id.contains("Daily") {
            MixKind::Daily
        } else if id.contains("Station") {
            MixKind::Station
        } else {
            MixKind::Genre
        };
        let ix: usize = id.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let m = g.mix(ix, kind);
        ok(PlaylistPage {
            card: PlaylistCard {
                id,
                title: m.title,
                subtitle: format!("{} · {} songs", m.subtitle, tracks.len()),
                artwork: m.covers.first().cloned(),
                track_count: tracks.len(),
                kind: PlaylistKind::Mix,
                source: Source::SoundCloud,
            },
            kicker: "MIX · MADE FOR YOU".into(),
            description: None,
            tracks,
        })
    }

    fn artist(&self, id: String) -> Fut<ArtistPage> {
        let g = self.make();
        let i: usize = id.trim_start_matches("artist:").parse().unwrap_or(0);
        let a = g.artist(i);
        let mut popular = g.tracks(i as u64 * 1000 + 40_000, 10, Source::SoundCloud);
        let mut tracks = g.tracks(i as u64 * 1000 + 41_000, 40, Source::SoundCloud);
        for t in popular.iter_mut().chain(tracks.iter_mut()) {
            t.artist = a.name.clone();
            t.artist_id = Some(a.id.clone());
        }
        let following = self.store.lock().unwrap().following.contains(&id);
        ok(ArtistPage {
            banner: g.art(i as u64 * 3 + 2),
            verified: i % 3 == 0,
            albums: (0..6).map(|k| g.album(i as u64 * 10 + k, &a.name)).collect(),
            singles: (0..4).map(|k| g.album(i as u64 * 10 + 50 + k, &a.name)).collect(),
            related: (1..7).map(|k| g.artist((i + k * 5) % 24)).collect(),
            bio: Some(format!(
                "{} makes music somewhere between late-night radio and a crowded dance floor. \
                 Self-taught, independent, and never far from a synth.",
                a.name
            )),
            following,
            popular,
            playlists: (0..4).map(|k| g.album(i as u64 * 10 + 70 + k, &a.name)).collect(),
            tracks: tracks.clone(),
            tracks_next: Some("2".into()),
            track_count: 90,
            tracks_loading: false,
            tracks_failed: false,
            artist: a,
        })
    }

    fn artist_tracks(&self, id: String, next: String) -> Fut<ArtistTracks> {
        let g = self.make();
        let i: usize = id.trim_start_matches("artist:").parse().unwrap_or(0);
        let page: u64 = next.parse().unwrap_or(2);
        let mut tracks = g.tracks(i as u64 * 1000 + 41_000 + page * 40, 40, Source::SoundCloud);
        let name = g.artist(i).name;
        for t in &mut tracks {
            t.artist = name.clone();
            t.artist_id = Some(id.clone());
        }
        ok(ArtistTracks { tracks, next: (page < 3).then(|| (page + 1).to_string()) })
    }

    fn lyrics(&self, track: TrackRow) -> Fut<Lyrics> {
        ok(self.make().lyrics(&track))
    }

    fn radio(&self, seed: TrackRow, avoid: Vec<String>) -> Fut<Vec<TrackRow>> {
        let g = self.make();
        let base = hash(&seed.key) % 80_000 + 100_000 + avoid.len() as u64 * 37;
        let list = g
            .tracks(base, 20, seed.source)
            .into_iter()
            .filter(|t| !avoid.contains(&t.key))
            .collect();
        ok(list)
    }

    fn wave(&self, refresh: bool) -> Fut<Vec<TrackRow>> {
        let base = if refresh {
            7000 + (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() % 1000)
                .unwrap_or(0))
                * 20
        } else {
            7000
        };
        ok(self.make().tracks(base, 15, Source::SoundCloud))
    }

    fn set_liked(&self, track: TrackRow, liked: bool) -> Fut<bool> {
        let mut st = self.store.lock().unwrap();
        st.likes.retain(|t| t.key != track.key);
        if liked {
            let mut t = track;
            t.liked = true;
            st.likes.insert(0, t);
        }
        ok(liked)
    }

    fn create_playlist(&self, name: String) -> Fut<PlaylistCard> {
        let mut st = self.store.lock().unwrap();
        let card = PlaylistCard {
            id: format!("local:{}", st.local_playlists.len() + 100),
            title: name,
            subtitle: "Playlist · 0 songs".into(),
            artwork: None,
            track_count: 0,
            kind: PlaylistKind::Local,
            source: Source::Local,
        };
        st.local_playlists.insert(0, (card.clone(), Vec::new()));
        ok(card)
    }

    fn add_to_playlist(&self, playlist_id: String, track: TrackRow) -> Fut<bool> {
        let mut st = self.store.lock().unwrap();
        let Some((card, tracks)) = st.local_playlists.iter_mut().find(|(c, _)| c.id == playlist_id) else {
            return Box::pin(async { Err(anyhow::anyhow!("That playlist is gone")) });
        };
        if tracks.iter().any(|t| t.key == track.key) {
            return ok(false);
        }
        if card.artwork.is_none() {
            card.artwork = track.artwork.clone();
        }
        tracks.push(track);
        card.track_count = tracks.len();
        card.subtitle = format!("Playlist · {} songs", tracks.len());
        ok(true)
    }

    fn remove_from_playlist(&self, playlist_id: String, track_key: String) -> Fut<()> {
        let mut st = self.store.lock().unwrap();
        if let Some((card, tracks)) = st.local_playlists.iter_mut().find(|(c, _)| c.id == playlist_id) {
            tracks.retain(|t| t.key != track_key);
            card.track_count = tracks.len();
            card.subtitle = format!("Playlist · {} songs", tracks.len());
        }
        ok(())
    }

    fn rename_playlist(&self, playlist_id: String, name: String) -> Fut<()> {
        let mut st = self.store.lock().unwrap();
        if let Some((card, _)) = st.local_playlists.iter_mut().find(|(c, _)| c.id == playlist_id) {
            card.title = name;
        }
        ok(())
    }

    fn delete_playlist(&self, playlist_id: String) -> Fut<()> {
        self.store
            .lock()
            .unwrap()
            .local_playlists
            .retain(|(c, _)| c.id != playlist_id);
        ok(())
    }

    fn import_fetch(&self, job: String, link: crate::imports::ImportLink) -> Fut<crate::imports::ImportPreview> {
        use crate::imports::{ImportLink, ImportPreview, ImportSource, ImportTrack};
        let (url, name) = match &link {
            ImportLink::Url(u) => (u.clone(), None),
            ImportLink::SpotifyLikes => ("spotify:likes".to_string(), Some("Liked songs (Spotify)".to_string())),
        };
        if name.is_none() && ImportSource::detect(&url).is_none() {
            return Box::pin(async { Err(anyhow::anyhow!("Paste a Spotify, Apple Music, SoundCloud or YouTube link.")) });
        }
        let g = self.make();
        let n = hash(&url);
        let count = 40 + (n % 160) as usize;
        let rows = g.tracks(n % 30_000 + 200_000, count, Source::SoundCloud);
        let tx = self.tx.clone();
        let total = rows.len() + 2;
        let preview = ImportPreview {
            name: name.unwrap_or_else(|| format!("Imported {}", WORDS_B[(n % 24) as usize])),
            cover: rows[0].artwork.clone(),
            source: ImportSource::detect(&url).map_or("Spotify", |s| s.label()).to_string(),
            total: rows.len(),
            partial: false,
            note: String::new(),
            tracks: rows.iter().map(|t| ImportTrack { title: t.title.clone(), artist: t.artist.clone(), duration: t.duration_ms / 1000 }).collect(),
            skipped: vec![
                (ImportTrack { title: "Voice memo".into(), artist: String::new(), duration: 0 }, "Local file on someone's computer".into()),
                (ImportTrack { title: "Removed song".into(), artist: "Unknown".into(), duration: 0 }, "No longer on Spotify".into()),
            ],
        };
        self.store.lock().unwrap().imports.insert(job.clone(), rows);
        // Read in pages, like a long Spotify list (on a thread: the UI awaits the answer).
        let (done_tx, done_rx) = flume::bounded(1);
        std::thread::spawn(move || {
            for read in (0..total).step_by(100).skip(1).chain(std::iter::once(total)) {
                std::thread::sleep(Duration::from_millis(120));
                let _ = tx.send(BackendEvent::ImportReading { job: job.clone(), read, total });
            }
            let _ = done_tx.send(preview);
        });
        Box::pin(async move { done_rx.recv_async().await.map_err(|e| anyhow::anyhow!("{e}")) })
    }

    fn import_run(&self, job: String, name: String, target: Option<String>, _prefer: String) -> Fut<crate::imports::ImportResult> {
        use crate::imports::{ImportResult, RowStatus};
        let rows = self.store.lock().unwrap().imports.remove(&job).unwrap_or_default();
        let store = self.store.clone();
        let tx = self.tx.clone();
        let (done_tx, done_rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let r = (|| {
            let total = rows.len();
            let mut found = Vec::new();
            for (i, t) in rows.iter().enumerate() {
                std::thread::sleep(Duration::from_millis(25));
                if store.lock().unwrap().import_cancel.remove(&job) {
                    return ImportResult { cancelled: true, ..Default::default() };
                }
                let status = if hash(&t.key) % 9 == 0 {
                    RowStatus::NotFound
                } else {
                    found.push(t.clone());
                    RowStatus::Found { title: t.title.clone(), artist: t.artist.clone(), source: t.source }
                };
                let _ = tx.send(BackendEvent::ImportStep { job: job.clone(), done: i + 1, total, matched: found.len(), index: i, status });
            }
            let matched = found.len();
            let mut st = store.lock().unwrap();
            let id = match target {
                Some(id) => id,
                None => {
                    let id = format!("local:imp{}", hash(&job) % 100_000);
                    let card = PlaylistCard {
                        id: id.clone(),
                        title: name.clone(),
                        subtitle: format!("Playlist · {matched} songs"),
                        artwork: found.first().and_then(|t| t.artwork.clone()),
                        track_count: matched,
                        kind: PlaylistKind::Local,
                        source: Source::Local,
                    };
                    st.local_playlists.insert(0, (card, found));
                    id
                }
            };
            ImportResult { playlist_id: id, name, matched, added: matched, ..Default::default() }
            })();
            let _ = done_tx.send(r);
        });
        Box::pin(async move { done_rx.recv_async().await.map_err(|e| anyhow::anyhow!("{e}")) })
    }

    fn import_cancel(&self, job: String) {
        self.store.lock().unwrap().import_cancel.insert(job);
    }

    fn download(&self, tracks: Vec<TrackRow>) -> Fut<DownloadStart> {
        let tx = self.tx.clone();
        let store = self.store.clone();
        let queued = tracks.len();
        std::thread::spawn(move || {
            for t in tracks {
                let total = 6_000_000u64;
                for k in 0..=5u64 {
                    let state = if k == 5 {
                        DownloadState::Done
                    } else {
                        DownloadState::Running {
                            done: total * k / 5,
                            total,
                        }
                    };
                    let row = DownloadRow {
                        track: t.clone(),
                        state,
                    };
                    {
                        let mut st = store.lock().unwrap();
                        st.downloads.retain(|d| d.track.key != t.key);
                        st.downloads.insert(0, row.clone());
                    }
                    if tx.send(BackendEvent::Download(row)).is_err() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(400));
                }
            }
        });
        ok(DownloadStart { queued, ..Default::default() })
    }

    fn follow(&self, artist_id: String, on: bool) -> Fut<bool> {
        let mut st = self.store.lock().unwrap();
        st.following.retain(|a| *a != artist_id);
        if on {
            st.following.push(artist_id);
        }
        ok(on)
    }

    fn clear_history(&self) -> Fut<()> {
        self.store.lock().unwrap().history.clear();
        ok(())
    }

    fn wrapped(&self, period: WrapPeriod, back: u32) -> Fut<Wrapped> {
        ok(demo_wrapped(&Gen { art: self.art.clone() }, period, back))
    }

    fn play(&self, track: &TrackRow, start_ms: u64) {
        {
            let mut s = self.sim.lock().unwrap();
            s.epoch += 1;
            s.playing = true;
            s.pos_ms = start_ms;
            s.dur_ms = track.duration_ms;
        }
        {
            let mut st = self.store.lock().unwrap();
            st.history.retain(|t| t.key != track.key);
            st.history.insert(0, track.clone());
        }
        let _ = self.tx.send(BackendEvent::State {
            playing: true,
            loading: true,
        });
        // "Resolve" the stream for a moment.
        let tx = self.tx.clone();
        let sim = self.sim.clone();
        let epoch = self.sim.lock().unwrap().epoch;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(180));
            let s = sim.lock().unwrap();
            if s.epoch == epoch {
                let _ = tx.send(BackendEvent::State {
                    playing: s.playing,
                    loading: false,
                });
            }
        });
    }

    fn pause(&self) {
        self.sim.lock().unwrap().playing = false;
    }

    fn resume(&self) {
        let mut s = self.sim.lock().unwrap();
        if s.dur_ms > 0 {
            s.playing = true;
        }
    }

    fn seek(&self, ms: u64) {
        self.sim.lock().unwrap().pos_ms = ms;
    }

    fn stop(&self) {
        let mut s = self.sim.lock().unwrap();
        s.playing = false;
        s.pos_ms = 0;
    }

    fn set_volume(&self, _volume: f32) {}

    fn set_sound(&self, sound: &SoundPrefs) {
        let speed = if sound.speed_pitch != 1.0 || sound.pitch != 0.0 {
            sound.speed_pitch * 2f32.powf(sound.pitch / 12.0)
        } else {
            sound.speed
        };
        self.sim.lock().unwrap().speed = speed.clamp(0.25, 4.0);
    }

    fn preload(&self, _next: Option<&TrackRow>, _crossfade_secs: f32) {}

    /// A made-up spectrum that moves while the simulated song plays: a pulsing bass,
    /// drifting mids and a falling top end.
    fn spectrum(&self) -> Vec<f32> {
        if !self.sim.lock().unwrap().playing {
            return vec![0.0; 64];
        }
        demo_spectrum(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f32())
    }

    fn levels(&self) -> Vec<f32> {
        self.spectrum().into_iter().take(48).collect()
    }
}

/// The demo spectrum at time `t` (seconds): 64 bins in 0..1.
pub fn demo_spectrum(t: f32) -> Vec<f32> {
    let beat = (t * std::f32::consts::TAU * 2.0).sin().max(0.0).powi(3);
    (0..64)
        .map(|i| {
            let x = i as f32 / 63.0;
            let base = (1.0 - x).powf(1.6) * 0.75;
            let wob = 0.18 * (t * 3.1 + i as f32 * 0.45).sin() + 0.1 * (t * 5.3 - i as f32 * 0.21).sin();
            let kick = if i < 6 { beat * 0.35 } else { 0.0 };
            (base + wob * (1.0 - x * 0.6) + kick).clamp(0.0, 1.0)
        })
        .collect()
}

fn home_feed(g: &Gen, st: &Store) -> HomeFeed {
    let mut quick = vec![PlaylistCard {
        id: "likes".into(),
        title: "Liked Songs".into(),
        subtitle: format!("{} songs", st.likes.len()),
        artwork: None,
        track_count: st.likes.len(),
        kind: PlaylistKind::Liked,
        source: Source::SoundCloud,
    }];
    if st.mixes_made {
        quick.extend(st.local_playlists.iter().take(2).map(|(c, _)| c.clone()));
        quick.push(PlaylistCard {
            id: "mix:Daily:0".into(),
            title: "Daily Mix 01".into(),
            subtitle: "Mix".into(),
            artwork: g.art(0),
            track_count: 40,
            kind: PlaylistKind::Mix,
            source: Source::SoundCloud,
        });
    }
    HomeFeed {
        quick_picks: quick,
        made_for_you: if st.mixes_made {
            let mut m: Vec<MixCard> = (0..4).map(|i| g.mix(i, MixKind::Daily)).collect();
            m.push(g.mix(0, MixKind::Repeat));
            m.extend((0..3).map(|i| g.mix(i, MixKind::Genre)));
            m
        } else {
            Vec::new()
        },
        trending: g.tracks(300, 20, Source::SoundCloud),
        artists: (0..8).map(|i| g.artist(i * 3)).collect(),
        jump_back: st.history.iter().take(12).cloned().collect(),
        mixes_pending: !st.mixes_made,
        ..Default::default()
    }
}

fn capitalize(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}


/// A made-up Wrapped (the screenshots): bigger the longer the period.
fn demo_wrapped(g: &Gen, period: WrapPeriod, back: u32) -> Wrapped {
    let mut r = Rng::new(7 + back as u64 * 31 + period as u64 * 977);
    let (title, from, to, scale, timeline): (String, &str, &str, u64, Vec<(String, u64)>) = match period {
        WrapPeriod::Week => (
            ["This week", "Last week"].get(back as usize).map(|s| s.to_string()).unwrap_or_else(|| "Nov 16–22".into()),
            "2026-11-30",
            "2026-12-06",
            1,
            ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].iter().map(|d| (d.to_string(), 20 + r.below(140) as u64)).collect(),
        ),
        WrapPeriod::Month => (
            ["This month", "Last month"].get(back as usize).map(|s| s.to_string()).unwrap_or_else(|| "October 2026".into()),
            "2026-12-01",
            "2026-12-31",
            4,
            (1..=31).map(|d| (d.to_string(), 10 + r.below(160) as u64)).collect(),
        ),
        WrapPeriod::Year => (
            (2026 - back as i32).to_string(),
            "2026-01-01",
            "2026-12-31",
            52,
            ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
                .iter()
                .map(|m| (m.to_string(), 900 + r.below(2600) as u64))
                .collect(),
        ),
        WrapPeriod::All => (
            "All time".into(),
            "2024-03-02",
            "2026-12-04",
            120,
            [("2024", 9_800u64), ("2025", 21_400), ("2026", 26_120)].iter().map(|(y, m)| (y.to_string(), *m)).collect(),
        ),
    };
    let minutes: u64 = timeline.iter().map(|b| b.1).sum();
    let top_songs: Vec<TrackRow> = (0..5u64).map(|i| g.track(500 + i * 3, Source::SoundCloud)).collect();
    let top_counts: Vec<(u32, u64)> = (0..5u32)
        .map(|i| {
            let plays = (scale as u32 * (9 - i)).max(3);
            (plays, plays as u64 * 3)
        })
        .collect();
    let top_artists = (0..5u64)
        .map(|i| {
            let t = g.track(700 + i * 11, Source::SoundCloud);
            WrapArtist {
                name: ARTISTS[(i as usize * 3) % ARTISTS.len()].to_string(),
                artist_id: t.artist_id.clone(),
                artwork: t.artwork.clone(),
                minutes: minutes * (22 - i * 4) / 100,
                plays: scale as u32 * (14 - i as u32 * 2),
                top_song: t.title,
            }
        })
        .collect();
    let mut hours = vec![0u64; 24];
    for (h, m) in hours.iter_mut().enumerate() {
        // Afternoon hum, a late-night peak.
        let base = match h {
            0..=2 => 60,
            3..=7 => 4,
            8..=12 => 20,
            13..=19 => 35,
            _ => 70,
        };
        *m = base * scale + r.below(10) as u64 * scale;
    }
    let weekdays = (0..7).map(|d| (40 + d * 9 + r.below(30) as u64) * scale).collect();
    let plays = (minutes / 3) as u32;
    Wrapped {
        period,
        title,
        from: from.into(),
        to: to.into(),
        minutes,
        plays,
        skips: plays / 4,
        songs: plays * 2 / 5,
        artists: plays / 7,
        top_songs: top_songs.clone(),
        top_counts,
        top_artists,
        genres: vec![("Electronic".into(), 34), ("Drum & Bass".into(), 21), ("Lo-fi".into(), 14), ("Hip Hop".into(), 9), ("Ambient".into(), 6)],
        sources: vec![("SoundCloud".into(), 61), ("YouTube Music".into(), 27), ("Your files".into(), 12)],
        timeline,
        hours,
        weekdays,
        top_day: Some(("2026-11-14".into(), 312.min(minutes))),
        streak: (scale as u32 * 3).min(212).max(5),
        first_song: Some(g.track(612, Source::YouTubeMusic)),
        on_repeat: Some((top_songs[0].clone(), 11, "2026-11-14".into())),
        personality: (
            "owl".into(),
            "The Night Owl".into(),
            "41% of your listening happened after 10 pm. The best songs come out at night.".into(),
        ),
        estimated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block<T>(f: Fut<T>) -> T {
        // The demo futures are ready at once.
        use std::task::{Context, Poll, Waker};
        let mut f = f;
        let mut cx = Context::from_waker(Waker::noop());
        match f.as_mut().poll(&mut cx) {
            Poll::Ready(v) => v.unwrap(),
            Poll::Pending => panic!("demo future pending"),
        }
    }

    #[test]
    fn demo_data_is_consistent() {
        let b = DemoBackend::new();
        let lib = block(b.library());
        assert_eq!(lib.likes.len(), 1500);
        assert!(lib.likes.iter().all(|t| t.liked && t.artwork.is_some()));
        let s = block(b.search(Source::YouTubeMusic, "daft punk".into(), 0));
        assert_eq!(s.albums.len(), 6);
        assert!(!s.tracks.is_empty());
        let s2 = block(b.search(Source::SoundCloud, "daft punk".into(), 0));
        assert!(s2.albums.is_empty());
        let a = block(b.artist("artist:3".into()));
        assert_eq!(a.popular.len(), 10);
        // Covers exist on disk.
        assert!(std::path::Path::new(lib.likes[0].artwork.as_ref().unwrap()).is_file());
    }

    #[test]
    fn synced_lyrics_are_sorted() {
        let b = DemoBackend::new();
        let g = b.make();
        for n in 0..40 {
            let t = g.track(n, Source::SoundCloud);
            let l = block(b.lyrics(t));
            assert!(l.lines.windows(2).all(|w| w[0].t_ms < w[1].t_ms));
        }
    }

    #[test]
    fn playlists_take_songs_once() {
        let b = DemoBackend::new();
        let card = block(b.create_playlist("Test".into()));
        let t = b.make().track(1, Source::SoundCloud);
        assert!(block(b.add_to_playlist(card.id.clone(), t.clone())));
        assert!(!block(b.add_to_playlist(card.id.clone(), t)));
        let p = block(b.playlist(card.id));
        assert_eq!(p.tracks.len(), 1);
    }
}
