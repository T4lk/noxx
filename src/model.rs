//! Plain view-model types the views render. No I/O, no GPUI: the backend
//! (demo now, `noxx-core` later) fills these and the views only read them.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Where a track (or a search) comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Source {
    #[default]
    SoundCloud,
    YouTube,
    YouTubeMusic,
    Local,
    /// A Spotify Liked song: title / artist only, played through a YouTube Music match.
    Spotify,
}

impl Source {
    pub const SEARCHABLE: [Source; 3] = [Source::SoundCloud, Source::YouTube, Source::YouTubeMusic];

    pub fn label(self) -> &'static str {
        match self {
            Source::SoundCloud => "SoundCloud",
            Source::YouTube => "YouTube",
            Source::YouTubeMusic => "YouTube Music",
            Source::Local => "My files",
            Source::Spotify => "Spotify",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Source::SoundCloud => "soundcloud",
            Source::YouTube => "youtube",
            Source::YouTubeMusic => "ytmusic",
            Source::Local => "local",
            Source::Spotify => "spotify",
        }
    }
}

/// One song as every list shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct TrackRow {
    /// Unique across sources (`sc:123`, `yt:abc`, `local:/path`).
    pub key: String,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub album: Option<String>,
    pub duration_ms: u64,
    /// URL or local path of the cover.
    pub artwork: Option<String>,
    pub source: Source,
    pub liked: bool,
    pub genre: Option<String>,
    /// Share link ("Copy link").
    pub url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlaylistKind {
    /// The Likes collection.
    Liked,
    /// A SoundCloud (or other service) playlist.
    Remote,
    /// A playlist saved in noxx.
    Local,
    Album,
    Mix,
}

/// A playlist as a card or library row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaylistCard {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub artwork: Option<String>,
    pub track_count: usize,
    pub kind: PlaylistKind,
    pub source: Source,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlbumCard {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub year: Option<u16>,
    pub artwork: Option<String>,
    pub source: Source,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArtistCard {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub followers: Option<u64>,
    pub source: Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MixKind {
    Daily,
    Genre,
    Era,
    Artist,
    Repeat,
    Station,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MixCard {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    /// Up to four covers (a 2x2 collage when there are four).
    pub covers: Vec<String>,
    pub kind: MixKind,
    /// Band colour hue (0..360) for genre/era/artist mixes.
    pub hue: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LyricsLine {
    pub t_ms: u64,
    /// Empty = instrumental gap ("• • •").
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Lyrics {
    pub synced: bool,
    pub lines: Vec<LyricsLine>,
    /// Unsynced text, one entry per line ('' = blank line).
    pub plain: Vec<String>,
    pub instrumental: bool,
    pub custom: bool,
    pub source: Option<String>,
}

impl Lyrics {
    pub fn found(&self) -> bool {
        !self.lines.is_empty() || !self.plain.is_empty() || self.instrumental
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn cycle(self) -> Repeat {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

/// The player: what plays, where, and the queue (app.js `player`).
#[derive(Clone, Debug)]
pub struct PlayerState {
    pub current: Option<TrackRow>,
    pub playing: bool,
    /// Resolving / buffering.
    pub loading: bool,
    pub position_ms: u64,
    /// When `position_ms` was last reported (positions are interpolated
    /// between the backend's reports while playing).
    pub position_at: std::time::Instant,
    pub duration_ms: u64,
    /// 0..=100 (gain = (v/100)^3 in the engine).
    pub volume: f32,
    /// Volume to come back to when unmuting.
    pub last_volume: f32,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// The play context (the list a song was started from).
    pub queue: Vec<TrackRow>,
    /// Play order: indices into `queue`.
    pub order: Vec<usize>,
    /// Position in `order`.
    pub queue_pos: usize,
    /// "Play next" / "Add to queue" songs, played before the context goes on.
    pub user_queue: Vec<TrackRow>,
    /// Radio / My Wave seed label when the queue refills itself.
    pub radio: Option<String>,
    /// Shuffle state for the order (xorshift; deterministic in tests).
    pub rng: u64,
}

impl Default for PlayerState {
    fn default() -> Self {
        PlayerState {
            current: None,
            playing: false,
            loading: false,
            position_ms: 0,
            position_at: std::time::Instant::now(),
            duration_ms: 0,
            volume: 80.0,
            last_volume: 80.0,
            shuffle: false,
            repeat: Repeat::Off,
            queue: Vec::new(),
            order: Vec::new(),
            queue_pos: 0,
            user_queue: Vec::new(),
            radio: None,
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

impl PlayerState {
    /// The position now, interpolated while playing.
    pub fn position_now(&self) -> u64 {
        if self.playing && !self.loading {
            let p = self.position_ms + self.position_at.elapsed().as_millis() as u64;
            if self.duration_ms > 0 {
                p.min(self.duration_ms)
            } else {
                p
            }
        } else {
            self.position_ms
        }
    }
}

/// Home feed (home.js sections).
#[derive(Clone, Debug, Default)]
pub struct HomeFeed {
    pub quick_picks: Vec<PlaylistCard>,
    pub made_for_you: Vec<MixCard>,
    pub trending: Vec<TrackRow>,
    pub artists: Vec<ArtistCard>,
    pub jump_back: Vec<TrackRow>,
    /// No mixes made yet: the first-run card shows.
    pub mixes_pending: bool,
    /// The first mixes are being made right now (the card shows progress, no button).
    pub mixes_building: bool,
    /// SoundCloud's own mixes for the signed-in account: Daily Drops, Weekly Wave and
    /// Your Mix 1-10, shown in "Made for you" next to noxx's daily mixes.
    pub sc_mixes: Vec<PlaylistCard>,
    /// SoundCloud's artist stations ("SoundCloud stations").
    pub sc_stations: Vec<PlaylistCard>,
    /// "Trending in your genres" / "Trending now".
    pub trending_title: String,
}

#[derive(Clone, Debug, Default)]
pub struct SearchPage {
    pub query: String,
    pub source: Source,
    pub tracks: Vec<TrackRow>,
    /// YouTube Music albums row.
    pub albums: Vec<AlbumCard>,
    pub artists: Vec<ArtistCard>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DiscoverFeed {
    pub wave: Vec<TrackRow>,
    /// "Picked from what's trending…" line.
    pub wave_basis: String,
    pub for_you: Vec<PlaylistCard>,
    pub stations: Vec<MixCard>,
    pub artists: Vec<ArtistCard>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DownloadState {
    Queued,
    Running { done: u64, total: u64 },
    Done,
    Failed(String),
}

/// What came of asking for downloads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DownloadStart {
    pub queued: usize,
    /// Downloaded before, or on its way.
    pub already: usize,
    /// Not SoundCloud songs: noxx can't save those.
    pub skipped: usize,
}

impl DownloadStart {
    /// What to tell the user, and whether it is bad news.
    pub fn text(&self) -> (String, bool) {
        let songs = |n: usize| plural(n, "song", "songs");
        match (self.queued, self.already, self.skipped) {
            (0, 0, 0) => ("Nothing to download".into(), false),
            (0, 0, _) => ("Only SoundCloud songs can be downloaded".into(), true),
            (0, 1, 0) => ("Already downloaded".into(), false),
            (0, n, 0) => (format!("All {} are already downloaded", songs(n)), false),
            (0, _, n) => (format!("Already downloaded. Skipped {}: only SoundCloud songs can be downloaded", songs(n)), false),
            (1, _, 0) => ("Downloading".into(), false),
            (q, _, 0) => (format!("Downloading {}", songs(q)), false),
            (q, _, n) => (format!("Downloading {}. Skipped {}: only SoundCloud songs can be downloaded", songs(q), songs(n)), false),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DownloadRow {
    pub track: TrackRow,
    pub state: DownloadState,
}

#[derive(Clone, Debug, Default)]
pub struct LibrarySnapshot {
    pub likes: Vec<TrackRow>,
    /// From SoundCloud.
    pub playlists: Vec<PlaylistCard>,
    /// Saved in noxx.
    pub local_playlists: Vec<PlaylistCard>,
    pub history: Vec<TrackRow>,
    pub downloads: Vec<DownloadRow>,
    pub local_files: Vec<TrackRow>,
    /// Where each of `likes` comes from and when it was liked (by key; missing = noxx, undated).
    pub like_info: HashMap<String, LikeInfo>,
}

impl LibrarySnapshot {
    /// The snapshot only knows finished downloads: keep the ones still on their way.
    pub fn keep_running_downloads(&mut self, shown: &[DownloadRow]) {
        let running = |d: &&DownloadRow| matches!(d.state, DownloadState::Queued | DownloadState::Running { .. });
        let add: Vec<DownloadRow> =
            shown.iter().filter(running).filter(|d| self.downloads.iter().all(|x| x.track.key != d.track.key)).cloned().collect();
        self.downloads.splice(0..0, add);
    }
}

/// A service a like lives on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub enum LikeSource {
    /// Hearted in noxx only (YouTube, files, or anything while signed out of SoundCloud).
    #[default]
    Noxx,
    /// A synced SoundCloud like.
    SoundCloud,
    /// The signed-in Spotify account's Liked songs.
    Spotify,
}

impl LikeSource {
    pub const ALL: [LikeSource; 3] = [LikeSource::Noxx, LikeSource::SoundCloud, LikeSource::Spotify];

    pub fn label(self) -> &'static str {
        match self {
            LikeSource::Noxx => "noxx",
            LikeSource::SoundCloud => "SoundCloud",
            LikeSource::Spotify => "Spotify",
        }
    }
}

/// One favorite's like details.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LikeInfo {
    pub source: LikeSource,
    /// Unix ms, when known.
    pub liked_at: Option<i64>,
}

/// The Likes page's source chips (`likes.src` in prefs.json).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LikesFilter {
    #[default]
    All,
    Only(LikeSource),
}

impl LikesFilter {
    /// The Tauri app's `likes.src` values (`all`, `sc`, `local`), plus `spotify`.
    pub fn key(self) -> &'static str {
        match self {
            LikesFilter::All => "all",
            LikesFilter::Only(LikeSource::Noxx) => "local",
            LikesFilter::Only(LikeSource::SoundCloud) => "sc",
            LikesFilter::Only(LikeSource::Spotify) => "spotify",
        }
    }

    pub fn from_key(k: &str) -> LikesFilter {
        match k {
            "local" => LikesFilter::Only(LikeSource::Noxx),
            "sc" => LikesFilter::Only(LikeSource::SoundCloud),
            "spotify" => LikesFilter::Only(LikeSource::Spotify),
            _ => LikesFilter::All,
        }
    }
}

/// A playlist, album or mix page.
#[derive(Clone, Debug)]
pub struct PlaylistPage {
    pub card: PlaylistCard,
    /// Small uppercase line above the title ("PLAYLIST", "ALBUM · 2013").
    pub kicker: String,
    pub description: Option<String>,
    pub tracks: Vec<TrackRow>,
}

#[derive(Clone, Debug)]
pub struct ArtistPage {
    pub artist: ArtistCard,
    pub banner: Option<String>,
    pub verified: bool,
    pub popular: Vec<TrackRow>,
    pub albums: Vec<AlbumCard>,
    pub singles: Vec<AlbumCard>,
    pub related: Vec<ArtistCard>,
    pub bio: Option<String>,
    pub following: bool,
    /// The artist's own playlists / sets (not albums).
    pub playlists: Vec<AlbumCard>,
    /// Every upload, newest first, as far as it has loaded (the "All tracks" list).
    pub tracks: Vec<TrackRow>,
    /// Cursor for the next page of uploads; `None` once they are all in.
    pub tracks_next: Option<String>,
    /// How many uploads the profile says there are.
    pub track_count: u64,
    /// A page of uploads is being fetched.
    pub tracks_loading: bool,
    /// The last page failed: scrolling doesn't retry by itself, "Load more" does.
    pub tracks_failed: bool,
}

impl ArtistPage {
    /// Adds a page of uploads, skipping songs already listed.
    pub fn merge_tracks(&mut self, more: Vec<TrackRow>, next: Option<String>) {
        let mut have: std::collections::HashSet<String> = self.tracks.iter().map(|t| t.key.clone()).collect();
        self.tracks.extend(more.into_iter().filter(|t| have.insert(t.key.clone())));
        self.tracks_next = next.filter(|n| !n.is_empty());
        self.tracks_loading = false;
        self.tracks_failed = false;
    }

    /// What Play and Shuffle use: the popular songs first, then every other upload.
    pub fn play_queue(&self) -> Vec<TrackRow> {
        let mut seen: std::collections::HashSet<&str> = self.popular.iter().map(|t| t.key.as_str()).collect();
        let mut q = self.popular.clone();
        q.extend(self.tracks.iter().filter(|t| seen.insert(t.key.as_str())).cloned());
        q
    }
}

/// One page of an artist's uploads.
#[derive(Clone, Debug, Default)]
pub struct ArtistTracks {
    pub tracks: Vec<TrackRow>,
    pub next: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct AccountInfo {
    pub signed_in: bool,
    pub expired: bool,
    pub name: Option<String>,
    pub avatar: Option<String>,
    /// When this sign-in ends (unix seconds): it came without what noxx needs to renew it.
    pub ends_at: Option<u64>,
    /// Hearts that haven't reached SoundCloud yet.
    pub likes_waiting: usize,
    /// SoundCloud refuses noxx's likes for now.
    pub likes_blocked: bool,
}

// ---------------------------------------------------------------- prefs

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchPos {
    Left,
    Middle,
    Right,
}

/// How often animations draw (Settings > Interface "Animation frame rate").
/// GPUI-only; `Display` follows the monitor's refresh rate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FrameRate {
    Fps30,
    Fps60,
    Fps120,
    #[default]
    Display,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RailMode {
    Icons,
    Normal,
    Wide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MusicSources {
    Both,
    SoundCloud,
    YouTube,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Dark,
    Light,
    /// Colours from the playing cover.
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoxxLayout {
    Minimal,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fit {
    Fit,
    Zoom,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NpCover {
    Large,
    Shaped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WordStyle {
    Gradient,
    Words,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsEase {
    InOut,
    Quad,
    Sine,
    OutQuart,
    OutSine,
    Expo,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MiniPos {
    TopLeft,
    TopCenter,
    TopRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MiniCover {
    /// A still cover with rounded corners.
    Square,
    /// A record that turns while music plays.
    Record,
    /// The slowly turning scalloped cover.
    Wavy,
    /// The app's shapes, morphing and moving with the music.
    Shapes,
}

impl MiniCover {
    pub const ALL: [(MiniCover, &'static str); 4] = [(MiniCover::Square, "Square"), (MiniCover::Record, "Record"), (MiniCover::Wavy, "Wavy"), (MiniCover::Shapes, "Visualizer")];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MiniViz {
    Bars,
    Wave,
    Dots,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Enhancer {
    HqMusic3,
    Glyphs7B,
    Fyro11,
}

impl Enhancer {
    pub fn label(self) -> &'static str {
        match self {
            Enhancer::HqMusic3 => "hqmusic-3",
            Enhancer::Glyphs7B => "glyphs-7B",
            Enhancer::Fyro11 => "fyro1.1",
        }
    }
}

/// The Audio panel (fx.js): enhancer, EQ, effects, tempo and pitch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundPrefs {
    pub enhancer_on: bool,
    pub enhancer: Enhancer,
    /// −50..50 each.
    pub vocal: f32,
    pub air: f32,
    pub bass: f32,
    /// 3-band tone (200 Hz low shelf / 1 kHz peak / 4 kHz high shelf), dB ±12.
    pub tone: [f32; 3],
    /// 10 peaking bands (32 Hz … 16 kHz), dB ±12.
    pub bands: [f32; 10],
    /// 0..100 each.
    pub distortion: f32,
    pub echo: f32,
    pub reverb: f32,
    /// 0.5..2 (keeps pitch).
    pub speed: f32,
    /// 0.5..2 (tape: speed and pitch together).
    pub speed_pitch: f32,
    /// Semitones −12..12.
    pub pitch: f32,
    /// Volume gain of the effect chain, 0..2 (fx.js "Volume gain" 0–200 %).
    #[serde(default = "one")]
    pub gain: f32,
    pub normalize: bool,
    /// Last applied preset key.
    pub preset: String,
    pub smooth_presets: bool,
    pub persist: bool,
}

impl Default for SoundPrefs {
    fn default() -> Self {
        SoundPrefs {
            enhancer_on: false,
            enhancer: Enhancer::HqMusic3,
            vocal: 0.0,
            air: 0.0,
            bass: 0.0,
            tone: [0.0; 3],
            bands: [0.0; 10],
            distortion: 0.0,
            echo: 0.0,
            reverb: 0.0,
            speed: 1.0,
            speed_pitch: 1.0,
            pitch: 0.0,
            gain: 1.0,
            normalize: false,
            preset: "default".into(),
            smooth_presets: true,
            persist: false,
        }
    }
}

impl SoundPrefs {
    pub const BANDS_HZ: [u32; 10] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

    /// Everything that changes the sound, for the footer ("Default sound"
    /// or "High Quality · Normalize · …").
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.enhancer_on {
            parts.push("High Quality");
        }
        if self.normalize {
            parts.push("Normalize");
        }
        if self.speed != 1.0 || self.speed_pitch != 1.0 || self.pitch != 0.0 {
            parts.push("Speed / pitch");
        }
        if self.distortion > 0.0 || self.echo > 0.0 || self.reverb > 0.0 || self.gain != 1.0 {
            parts.push("Effects");
        }
        if self.tone.iter().chain(self.bands.iter()).any(|v| *v != 0.0) {
            parts.push("EQ");
        }
        if parts.is_empty() {
            "Default sound".into()
        } else {
            parts.join(" · ")
        }
    }

    pub fn is_default(&self) -> bool {
        let d = SoundPrefs::default();
        self.enhancer_on == d.enhancer_on
            && self.tone == d.tone
            && self.bands == d.bands
            && self.distortion == 0.0
            && self.echo == 0.0
            && self.reverb == 0.0
            && self.speed == 1.0
            && self.speed_pitch == 1.0
            && self.pitch == 0.0
            && self.gain == 1.0
            && !self.normalize
    }

    /// Built-in presets (fx.js:29-36): (key, label).
    pub const PRESETS: [(&'static str, &'static str); 6] = [
        ("default", "Default"),
        ("speedup", "Speed up (original pitch)"),
        ("speedup_tape", "Speed up (tape pitch)"),
        ("slowed", "Slowed + reverb"),
        ("nightcore", "Nightcore"),
        ("distortion", "Distortion hard"),
    ];

    /// The sound `e` (0..1) of the way from `a` to `b`: numbers blend, switches
    /// take `b`'s (fx.js setAudioSettings).
    pub fn mix(a: &SoundPrefs, b: &SoundPrefs, e: f32) -> SoundPrefs {
        let m = |x: f32, y: f32| x + (y - x) * e;
        let mut n = b.clone();
        n.vocal = m(a.vocal, b.vocal);
        n.air = m(a.air, b.air);
        n.bass = m(a.bass, b.bass);
        for i in 0..3 {
            n.tone[i] = m(a.tone[i], b.tone[i]);
        }
        for i in 0..10 {
            n.bands[i] = m(a.bands[i], b.bands[i]);
        }
        n.distortion = m(a.distortion, b.distortion);
        n.echo = m(a.echo, b.echo);
        n.reverb = m(a.reverb, b.reverb);
        n.speed = m(a.speed, b.speed);
        n.speed_pitch = m(a.speed_pitch, b.speed_pitch);
        n.pitch = m(a.pitch, b.pitch);
        n.gain = m(a.gain, b.gain);
        n
    }

    /// A built-in preset (fx.js applyPreset): it sets the Audio values only; the enhancer
    /// and Normalize stay as they are.
    pub fn apply_preset(&mut self, key: &str) {
        let mut n = SoundPrefs {
            preset: key.to_string(),
            ..SoundPrefs::default()
        };
        match key {
            "speedup" => n.speed = 1.35,
            "speedup_tape" => n.speed_pitch = 1.30,
            "slowed" => {
                n.speed_pitch = 0.82;
                n.reverb = 65.0;
                n.echo = 15.0;
            }
            "nightcore" => {
                n.speed_pitch = 1.25;
                n.reverb = 20.0;
            }
            "distortion" => {
                n.distortion = 75.0;
                n.gain = 1.25;
            }
            _ => {}
        }
        self.set_audio(&n);
        self.preset = key.to_string();
    }

    /// "Reset audio settings" (fx.js resetAll): the Audio values and the enhancer back to
    /// the defaults. Normalize, smoothing and "Save sound settings" stay.
    pub fn reset_all(&mut self) {
        let keep = (self.normalize, self.smooth_presets, self.persist);
        *self = SoundPrefs::default();
        (self.normalize, self.smooth_presets, self.persist) = keep;
    }

    /// Copies the Audio values (what a preset holds: tempo, pitch, gain, effects, EQ).
    pub fn set_audio(&mut self, a: &SoundPrefs) {
        self.speed = a.speed;
        self.speed_pitch = a.speed_pitch;
        self.pitch = a.pitch;
        self.gain = a.gain;
        self.reverb = a.reverb;
        self.distortion = a.distortion;
        self.echo = a.echo;
        self.tone = a.tone;
        self.bands = a.bands;
    }

    /// A custom preset (`custom_*`): its Audio values.
    pub fn apply_custom(&mut self, p: &SoundPreset) {
        self.set_audio(&p.sound);
        self.preset = p.id.clone();
    }
}

fn one() -> f32 {
    1.0
}

/// A saved sound (fx.js custom presets, `fx.presets`): only the Audio values count.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundPreset {
    /// `custom_<base36>`
    pub id: String,
    /// ≤ 28 characters.
    pub name: String,
    pub sound: SoundPrefs,
}

impl SoundPreset {
    pub const MAX_NAME: usize = 28;

    /// A new preset of `sound`'s Audio values, named `name` (trimmed, ≤ 28 chars). None
    /// for an empty name.
    pub fn new(name: &str, sound: &SoundPrefs, now_ms: u128) -> Option<SoundPreset> {
        let name: String = name.trim().chars().take(Self::MAX_NAME).collect();
        if name.is_empty() {
            return None;
        }
        let mut s = SoundPrefs::default();
        s.set_audio(sound);
        Some(SoundPreset { id: format!("custom_{}", base36(now_ms)), name, sound: s })
    }
}

fn base36(mut n: u128) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(D[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// One rebindable action (ui.md §6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Shortcut {
    PlayPause,
    Next,
    Prev,
    SeekFwd,
    SeekBack,
    VolUp,
    VolDown,
    Mute,
    Like,
    Shuffle,
    Repeat,
    Search,
    Back,
    Forward,
    ShowWindow,
    MiniPlayer,
}

impl Shortcut {
    pub const ALL: [Shortcut; 16] = [
        Shortcut::PlayPause,
        Shortcut::Next,
        Shortcut::Prev,
        Shortcut::SeekFwd,
        Shortcut::SeekBack,
        Shortcut::VolUp,
        Shortcut::VolDown,
        Shortcut::Mute,
        Shortcut::Like,
        Shortcut::Shuffle,
        Shortcut::Repeat,
        Shortcut::Search,
        Shortcut::Back,
        Shortcut::Forward,
        Shortcut::ShowWindow,
        Shortcut::MiniPlayer,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Shortcut::PlayPause => "Play / Pause",
            Shortcut::Next => "Next track",
            Shortcut::Prev => "Previous track",
            Shortcut::SeekFwd => "Seek forward 5 s",
            Shortcut::SeekBack => "Seek back 5 s",
            Shortcut::VolUp => "Volume up",
            Shortcut::VolDown => "Volume down",
            Shortcut::Mute => "Mute / Unmute",
            Shortcut::Like => "Like current song",
            Shortcut::Shuffle => "Shuffle",
            Shortcut::Repeat => "Repeat",
            Shortcut::Search => "Search",
            Shortcut::Back => "Go back",
            Shortcut::Forward => "Go forward",
            Shortcut::ShowWindow => "Show noxx",
            Shortcut::MiniPlayer => "Mini player",
        }
    }

    /// Default in-app binding, in GPUI keystroke syntax ("" = none).
    pub fn default_keys(self) -> &'static [&'static str] {
        match self {
            Shortcut::PlayPause => &["space"],
            Shortcut::Next => &["ctrl-right"],
            Shortcut::Prev => &["ctrl-left"],
            Shortcut::SeekFwd => &["right"],
            Shortcut::SeekBack => &["left"],
            Shortcut::VolUp => &["ctrl-up"],
            Shortcut::VolDown => &["ctrl-down"],
            Shortcut::Mute => &["m"],
            Shortcut::Like => &["l"],
            Shortcut::Shuffle => &["h"],
            Shortcut::Repeat => &["r"],
            Shortcut::Search => &["/", "ctrl-f"],
            Shortcut::Back => &["alt-left"],
            Shortcut::Forward => &["alt-right"],
            Shortcut::ShowWindow | Shortcut::MiniPlayer => &[],
        }
    }

    /// Works while typing in a field.
    pub fn while_typing(self) -> bool {
        matches!(self, Shortcut::Back | Shortcut::Forward | Shortcut::Search)
    }
}

/// A "Don't play this" entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Blocked {
    Song { key: String, title: String, artist: String },
    Artist { name: String },
}

fn default_rail_wide_width() -> f32 {
    320.0
}

fn default_right_width() -> f32 {
    crate::theme::RIGHT_W
}

/// Every setting from docs/port/ui.md §5, with the Tauri app's names and
/// defaults (the backend persists this; the views edit it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prefs {
    // Interface
    pub ui_scale: f32,
    pub search_pos: SearchPos,
    pub no_hand_cursor: bool,
    pub autoplay: bool,
    pub search_history: bool,
    pub resume_session: bool,
    pub docked_shell: bool,
    pub rail: RailMode,
    /// Side bar width in the wide ("Your Library") mode, set by dragging its edge (Tauri
    /// `railWideWidth`, 280..=380). Missing in older prefs files.
    #[serde(default = "default_rail_wide_width")]
    pub rail_wide_width: f32,
    /// Right panel width, set by dragging its left edge (RIGHT_MIN_W..=RIGHT_MAX_W).
    /// Missing in older prefs files.
    #[serde(default = "default_right_width")]
    pub right_width: f32,
    pub m3_cover: bool,
    pub music_sources: MusicSources,
    pub np_cover: NpCover,
    pub np_tint: bool,
    pub np_show_next: bool,
    pub np_show_artist: bool,
    pub np_show_credits: bool,
    pub np_glow: bool,
    pub np_glow_intensity: f32,
    /// "Up next" folded in the right panel (nowplaying.js `npNextFolded`).
    #[serde(default)]
    pub np_next_folded: bool,
    pub bar_wave: bool,
    pub viz_opacity: f32,
    pub viz_smooth: f32,
    pub viz_sens: f32,
    pub tvk_viz: bool,
    pub tvk_viz_lyrics: bool,
    pub mini_pos: MiniPos,
    pub mini_cover: MiniCover,
    /// `mini_cover` was picked for every size. Until then the smallest layout keeps its
    /// rounded square.
    pub mini_cover_picked: bool,
    pub mini_viz: MiniViz,
    pub mini_on_minimize: bool,
    pub perf_mode: bool,
    // Theme
    pub theme_mode: ThemeMode,
    pub palette_style: String,
    pub accent: u32,
    /// 0 = black and white.
    pub intensity: f32,
    pub brightness: f32,
    pub highlight: bool,
    pub font_scale: f32,
    pub radius: f32,
    pub ui_alpha: f32,
    pub text_alpha: f32,
    /// look-noxx "Background and glass".
    pub noxx_blur: f32,
    pub noxx_glass: f32,
    pub noxx_glow: f32,
    pub noxx_dim: f32,
    pub noxx_layout: NoxxLayout,
    pub mesh: bool,
    pub mesh_follow: bool,
    pub mesh_cover: bool,
    /// Theme › Mesh gradient brightness, 0–100 (themes.js `meshBrightness`).
    pub mesh_brightness: f32,
    /// Mesh › Configure: the two centres, float speed and blur (themes.js `meshCfg`).
    pub mesh_cfg: noxx_core::prefs::MeshCfg,
    // Banners
    pub banners: bool,
    pub track_banners: bool,
    pub banner_media: Option<String>,
    pub banner_fit: Fit,
    pub banner_blur: f32,
    pub banner_opacity: f32,
    pub banner_fade: f32,
    pub bg_media: Option<String>,
    pub bg_opacity: f32,
    pub bg_blur: f32,
    pub cover_bg: bool,
    pub cover_bg_brightness: f32,
    pub ui_alpha_auto: bool,
    pub clip_fx: bool,
    // Tracks
    pub wavy_progress: bool,
    pub progress_knob: bool,
    pub progress_bg: bool,
    /// Seconds, 0..12.
    pub crossfade: f32,
    pub search_artists: bool,
    pub show_local: bool,
    pub pause_on_unplug: bool,
    pub keep_awake: bool,
    pub blocked: Vec<Blocked>,
    // Lyrics
    pub lyrics_translate: bool,
    pub lyrics_lang: String,
    pub lyrics_auto_translate: bool,
    pub lyrics_ease: LyricsEase,
    pub lyrics_speed: f32,
    pub lyrics_word_style: WordStyle,
    pub lyrics_tight: f32,
    pub lyrics_online: bool,
    pub lyrics_karaoke: bool,
    pub lyrics_autoscroll: bool,
    pub lyrics_sweep: bool,
    /// Now playing shows "Up next" instead of the lyrics (lyrics.js `tab`).
    #[serde(default)]
    pub lyrics_tab_next: bool,
    /// Global offset, ms ("+" shows lines sooner).
    pub lyrics_offset_ms: i64,
    /// Per-song offsets by track key.
    pub lyrics_offsets: HashMap<String, i64>,
    // Integrations
    pub album_version: bool,
    pub discord_rpc: bool,
    // Storage
    pub song_cache: bool,
    pub cache_limit_gb: f32,
    pub auto_likes: bool,
    pub auto_likes_max: u32,
    pub music_folder: Option<String>,
    pub download_folder: Option<String>,
    /// "My files" folders (noxx-core `localfiles`).
    #[serde(default)]
    pub local_folders: Vec<String>,
    // Advanced
    pub albums_in_search: bool,
    pub home_ambient: bool,
    pub my_wave: bool,
    pub jump_back: bool,
    pub reduce_motion: bool,
    pub tray_on_close: bool,
    pub media_keys: bool,
    pub multi_instance: bool,
    /// Start when you sign in to Windows (GPUI-only, gpui-prefs.json).
    #[serde(default)]
    pub start_with_windows: bool,
    /// That start opens no window: noxx waits in the tray.
    #[serde(default = "yes")]
    pub start_in_tray: bool,
    pub updates_auto: bool,
    // Sound
    pub sound: SoundPrefs,
    /// Custom sound presets (fx.js `fx.presets`), in the order they were saved.
    #[serde(default)]
    pub sound_presets: Vec<SoundPreset>,
    pub sleep_minutes: Option<u32>,
    // Keys: action → in-app combos (GPUI keystroke syntax) and system-wide.
    pub keys: HashMap<Shortcut, Vec<String>>,
    pub global_keys: HashMap<Shortcut, String>,
    /// Output device name, None = the system default.
    #[serde(default)]
    pub output_device: Option<String>,
    /// Animation frame rate (GPUI-only, gpui-prefs.json).
    #[serde(default)]
    pub frame_rate: FrameRate,
    /// The settings tab open last (Tauri `settingsCat`: "interface", "theme" …).
    #[serde(default)]
    pub settings_tab: String,
    /// The last background picture, kept while another background source is
    /// picked so choosing Picture again brings it back (GPUI-only).
    #[serde(default)]
    pub bg_media_last: Option<String>,
    /// Shaped covers morph between shapes (Tauri always does; GPUI-only switch).
    #[serde(default = "yes")]
    pub cover_morph: bool,
    /// Animation speed: 1 = normal, 2 = twice as fast (GPUI-only).
    #[serde(default = "one")]
    pub motion_speed: f32,
    /// Shape badges slowly turn and morph (GPUI-only).
    #[serde(default = "yes")]
    pub shapes_move: bool,
    /// With morphing off: the shape kept (index into the shape list), or None to
    /// stay on whichever shape is showing (GPUI-only).
    #[serde(default)]
    pub cover_shape: Option<u8>,
    /// The Likes page's source filter.
    #[serde(default)]
    pub likes_src: LikesFilter,
}

fn yes() -> bool {
    true
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            ui_scale: 100.0,
            search_pos: SearchPos::Middle,
            no_hand_cursor: true,
            autoplay: true,
            search_history: true,
            resume_session: true,
            docked_shell: true,
            rail: RailMode::Normal,
            rail_wide_width: default_rail_wide_width(),
            right_width: default_right_width(),
            m3_cover: false,
            music_sources: MusicSources::Both,
            np_cover: NpCover::Large,
            np_tint: true,
            np_show_next: true,
            np_show_artist: true,
            np_show_credits: true,
            np_glow: !cfg!(target_os = "linux"),
            np_glow_intensity: 60.0,
            np_next_folded: false,
            bar_wave: false,
            viz_opacity: 85.0,
            viz_smooth: 70.0,
            viz_sens: 100.0,
            tvk_viz: true,
            tvk_viz_lyrics: false,
            mini_pos: MiniPos::TopRight,
            mini_cover: MiniCover::Record,
            mini_cover_picked: false,
            mini_viz: MiniViz::Bars,
            mini_on_minimize: false,
            perf_mode: false,
            theme_mode: ThemeMode::Dark,
            palette_style: "classic".into(),
            accent: 0xB69DF8,
            intensity: 0.0,
            brightness: 50.0,
            highlight: true,
            font_scale: 100.0,
            radius: 16.0,
            ui_alpha: 100.0,
            text_alpha: 100.0,
            noxx_blur: 24.0,
            noxx_glass: 84.0,
            noxx_glow: 60.0,
            noxx_dim: 0.0,
            noxx_layout: NoxxLayout::Minimal,
            mesh: false,
            mesh_follow: true,
            mesh_cover: false,
            mesh_brightness: 100.0,
            mesh_cfg: noxx_core::prefs::MeshCfg::default(),
            banners: true,
            track_banners: true,
            banner_media: None,
            banner_fit: Fit::Zoom,
            banner_blur: 3.0,
            banner_opacity: 100.0,
            banner_fade: 38.0,
            bg_media: None,
            bg_opacity: 100.0,
            bg_blur: 0.0,
            cover_bg: true,
            cover_bg_brightness: 30.0,
            ui_alpha_auto: true,
            clip_fx: true,
            wavy_progress: false,
            progress_knob: true,
            progress_bg: true,
            crossfade: 4.0,
            search_artists: true,
            show_local: true,
            pause_on_unplug: true,
            keep_awake: false,
            blocked: Vec::new(),
            lyrics_translate: false,
            lyrics_lang: "en".into(),
            lyrics_auto_translate: false,
            lyrics_ease: LyricsEase::InOut,
            lyrics_speed: 1.0,
            lyrics_word_style: WordStyle::Gradient,
            lyrics_tight: 2.0,
            lyrics_online: true,
            lyrics_karaoke: true,
            lyrics_autoscroll: true,
            lyrics_sweep: true,
            lyrics_tab_next: false,
            lyrics_offset_ms: 0,
            lyrics_offsets: HashMap::new(),
            album_version: true,
            discord_rpc: true,
            song_cache: true,
            cache_limit_gb: 3.0,
            auto_likes: false,
            auto_likes_max: 250,
            music_folder: None,
            download_folder: None,
            local_folders: Vec::new(),
            albums_in_search: true,
            home_ambient: true,
            my_wave: true,
            jump_back: true,
            reduce_motion: false,
            tray_on_close: true,
            media_keys: true,
            multi_instance: false,
            start_with_windows: false,
            start_in_tray: true,
            updates_auto: true,
            sound: SoundPrefs::default(),
            sound_presets: Vec::new(),
            sleep_minutes: None,
            keys: Shortcut::ALL
                .iter()
                .map(|s| (*s, s.default_keys().iter().map(|k| k.to_string()).collect()))
                .collect(),
            global_keys: HashMap::new(),
            output_device: None,
            frame_rate: FrameRate::Display,
            settings_tab: String::new(),
            bg_media_last: None,
            cover_morph: true,
            motion_speed: 1.0,
            shapes_move: true,
            cover_shape: None,
            likes_src: LikesFilter::All,
        }
    }
}

impl Prefs {
    /// Lyrics offset for a song: global + per-song, ms.
    pub fn lyrics_offset(&self, key: &str) -> i64 {
        self.lyrics_offset_ms + self.lyrics_offsets.get(key).copied().unwrap_or(0)
    }

    /// Nudge an offset by `delta_ms` (±250), clamped ±30 s; zero entries go.
    pub fn nudge_lyrics_offset(&mut self, key: Option<&str>, delta_ms: i64) {
        match key {
            Some(k) => {
                let v = (self.lyrics_offsets.get(k).copied().unwrap_or(0) + delta_ms)
                    .clamp(-30_000, 30_000);
                if v == 0 {
                    self.lyrics_offsets.remove(k);
                } else {
                    if self.lyrics_offsets.len() >= 500 && !self.lyrics_offsets.contains_key(k) {
                        if let Some(first) = self.lyrics_offsets.keys().next().cloned() {
                            self.lyrics_offsets.remove(&first);
                        }
                    }
                    self.lyrics_offsets.insert(k.to_string(), v);
                }
            }
            None => {
                self.lyrics_offset_ms = (self.lyrics_offset_ms + delta_ms).clamp(-30_000, 30_000)
            }
        }
    }
}

// ---------------------------------------------------------------- formatting

/// "3:48" / "1:02:05".
pub fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "2 h 14 min" / "38 min".
pub fn fmt_total(ms: u64) -> String {
    let min = ms / 60_000;
    if min >= 60 {
        format!("{} h {} min", min / 60, min % 60)
    } else {
        format!("{min} min")
    }
}

/// "1.2M" / "34K" / "812".
pub fn fmt_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 10_000 {
        format!("{}K", n / 1000)
    } else if n >= 1000 {
        format!("{:.1}K", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

/// "1 track" / "20 tracks".
pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

// ------------------------------------------------------------ Wrapped

/// The stretch of listening Wrapped sums up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum WrapPeriod {
    Week,
    Month,
    #[default]
    Year,
    All,
}

/// One Wrapped: a week, month, year or all time of listening.
#[derive(Clone, Debug, Default)]
pub struct Wrapped {
    pub period: WrapPeriod,
    /// "This week", "March 2026", "2025", "All time".
    pub title: String,
    /// First and last day ("YYYY-MM-DD").
    pub from: String,
    pub to: String,
    pub minutes: u64,
    pub plays: u32,
    pub skips: u32,
    pub songs: u32,
    pub artists: u32,
    /// Most played first.
    pub top_songs: Vec<TrackRow>,
    /// Plays and minutes of each of `top_songs`.
    pub top_counts: Vec<(u32, u64)>,
    pub top_artists: Vec<WrapArtist>,
    /// Name and percent of the minutes.
    pub genres: Vec<(String, u32)>,
    pub sources: Vec<(String, u32)>,
    /// Minutes per day (week, month), month (year) or year (all time).
    pub timeline: Vec<(String, u64)>,
    /// Minutes per local hour.
    pub hours: Vec<u64>,
    /// Minutes per weekday, Monday first.
    pub weekdays: Vec<u64>,
    /// The biggest day ("YYYY-MM-DD") and its minutes.
    pub top_day: Option<(String, u64)>,
    pub streak: u32,
    pub first_song: Option<TrackRow>,
    /// The song played most in one day: plays, date.
    pub on_repeat: Option<(TrackRow, u32, String)>,
    /// Key, name and blurb.
    pub personality: (String, String, String),
    pub estimated: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WrapArtist {
    pub name: String,
    pub artist_id: Option<String>,
    pub artwork: Option<String>,
    pub minutes: u64,
    pub plays: u32,
    pub top_song: String,
}

/// "2026-03-14" as "March 14" ("March 14, 2025" with `year`).
pub fn fmt_date(iso: &str, year: bool) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let mut it = iso.split('-').map(|p| p.parse::<u32>().unwrap_or(0));
    let (y, m, d) = (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0));
    let Some(name) = MONTHS.get((m as usize).wrapping_sub(1)) else { return iso.to_string() };
    if year { format!("{name} {d}, {y}") } else { format!("{name} {d}") }
}

/// The hour as people say it: "midnight", "9 am", "noon", "11 pm".
pub fn fmt_hour(h: usize) -> String {
    match h {
        0 => "midnight".into(),
        12 => "noon".into(),
        1..12 => format!("{h} am"),
        _ => format!("{} pm", h - 12),
    }
}

/// "12,345".
pub fn fmt_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// The home greeting by hour (night < 5, morning < 12, afternoon < 18, evening).
pub fn greeting(hour: u32) -> &'static str {
    match hour {
        0..5 => "Good night",
        5..12 => "Good morning",
        12..18 => "Good afternoon",
        _ => "Good evening",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str) -> TrackRow {
        TrackRow {
            key: key.into(),
            title: key.into(),
            artist: "a".into(),
            artist_id: None,
            album: None,
            duration_ms: 1000,
            artwork: None,
            source: Source::SoundCloud,
            liked: false,
            genre: None,
            url: None,
        }
    }

    fn page(popular: &[&str]) -> ArtistPage {
        ArtistPage {
            artist: ArtistCard { id: "1".into(), name: "A".into(), avatar: None, followers: None, source: Source::SoundCloud },
            banner: None,
            verified: false,
            popular: popular.iter().map(|k| row(k)).collect(),
            albums: vec![],
            singles: vec![],
            related: vec![],
            bio: None,
            following: false,
            playlists: vec![],
            tracks: vec![],
            tracks_next: Some("c1".into()),
            track_count: 0,
            tracks_loading: true,
            tracks_failed: true,
        }
    }

    #[test]
    fn artist_pages_merge_without_duplicates() {
        let mut p = page(&[]);
        p.merge_tracks(vec![row("a"), row("b")], Some("c2".into()));
        p.merge_tracks(vec![row("b"), row("c")], Some(String::new()));
        let keys: Vec<&str> = p.tracks.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, ["a", "b", "c"]);
        assert_eq!(p.tracks_next, None);
        assert!(!p.tracks_loading && !p.tracks_failed);
    }

    #[test]
    fn artist_play_queue_is_popular_then_the_rest() {
        let mut p = page(&["b", "x"]);
        p.merge_tracks(vec![row("a"), row("b"), row("c")], None);
        let keys: Vec<String> = p.play_queue().into_iter().map(|t| t.key).collect();
        assert_eq!(keys, ["b", "x", "a", "c"]);
    }

    #[test]
    fn times_format() {
        assert_eq!(fmt_time(0), "0:00");
        assert_eq!(fmt_time(228_000), "3:48");
        assert_eq!(fmt_time(3_725_000), "1:02:05");
        assert_eq!(fmt_total(8_040_000), "2 h 14 min");
        assert_eq!(fmt_total(600_000), "10 min");
        assert_eq!(fmt_count(1_234_567), "1.2M");
        assert_eq!(fmt_count(34_500), "34K");
        assert_eq!(fmt_count(812), "812");
    }

    #[test]
    fn wrapped_formats() {
        assert_eq!(fmt_date("2026-03-04", false), "March 4");
        assert_eq!(fmt_date("2025-12-31", true), "December 31, 2025");
        assert_eq!(fmt_date("bad", false), "bad");
        assert_eq!((fmt_hour(0), fmt_hour(9), fmt_hour(12), fmt_hour(23)), ("midnight".into(), "9 am".into(), "noon".into(), "11 pm".into()));
        assert_eq!((fmt_thousands(7), fmt_thousands(1234), fmt_thousands(1234567)), ("7".into(), "1,234".into(), "1,234,567".into()));
    }

    #[test]
    fn greetings_by_hour() {
        assert_eq!(greeting(2), "Good night");
        assert_eq!(greeting(9), "Good morning");
        assert_eq!(greeting(14), "Good afternoon");
        assert_eq!(greeting(21), "Good evening");
    }

    #[test]
    fn offsets_nudge_and_clear() {
        let mut p = Prefs::default();
        p.nudge_lyrics_offset(Some("sc:1"), 250);
        p.nudge_lyrics_offset(None, -500);
        assert_eq!(p.lyrics_offset("sc:1"), -250);
        p.nudge_lyrics_offset(Some("sc:1"), -250);
        assert!(p.lyrics_offsets.is_empty());
        p.nudge_lyrics_offset(None, -40_000);
        assert_eq!(p.lyrics_offset_ms, -30_000);
    }

    #[test]
    fn presets_and_summary() {
        let mut s = SoundPrefs::default();
        assert_eq!(s.summary(), "Default sound");
        assert!(s.is_default());
        s.apply_preset("slowed");
        assert_eq!(s.speed_pitch, 0.82);
        assert_eq!(s.summary(), "Speed / pitch · Effects");
        s.bands[3] = 2.0;
        assert!(s.summary().ends_with("EQ"));
        s.apply_preset("default");
        assert!(s.is_default());
    }

    #[test]
    fn prefs_serde_round_trip() {
        let p = Prefs::default();
        let s = serde_json::to_string(&p).unwrap();
        let back: Prefs = serde_json::from_str(&s).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn every_shortcut_has_a_name() {
        assert_eq!(Shortcut::ALL.len(), 16);
        let bound = Shortcut::ALL.iter().filter(|s| !s.default_keys().is_empty()).count();
        assert_eq!(bound, 14);
    }

    #[test]
    fn downloads_say_what_really_happens() {
        let say = |queued, already, skipped| DownloadStart { queued, already, skipped }.text();
        assert_eq!(say(0, 0, 1), ("Only SoundCloud songs can be downloaded".into(), true));
        assert_eq!(say(0, 1, 0).0, "Already downloaded");
        assert_eq!(say(1, 0, 0).0, "Downloading");
        assert_eq!(say(3, 0, 1).0, "Downloading 3 songs. Skipped 1 song: only SoundCloud songs can be downloaded");
    }

    #[test]
    fn a_reload_keeps_downloads_on_their_way() {
        let d = |key: &str, state| DownloadRow { track: row(key), state };
        let mut new = LibrarySnapshot { downloads: vec![d("a", DownloadState::Done)], ..Default::default() };
        new.keep_running_downloads(&[
            d("a", DownloadState::Running { done: 1, total: 2 }),
            d("b", DownloadState::Running { done: 1, total: 2 }),
            d("c", DownloadState::Queued),
            d("gone", DownloadState::Done),
        ]);
        let keys: Vec<&str> = new.downloads.iter().map(|d| d.track.key.as_str()).collect();
        assert_eq!(keys, ["b", "c", "a"]);
        assert!(matches!(new.downloads[2].state, DownloadState::Done));
    }
}
