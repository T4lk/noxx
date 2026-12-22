//! UI preferences: what the webview kept in `localStorage` (the `prefs` object plus the
//! individual keys, see docs/port/ui.md §5), now in `<data>/prefs.json`. Every field has a
//! serde default (the webview's default), so an old or partial file always loads. Unknown keys
//! are kept in `extra` and written back.
//!
//! `core.prefs().update(|p| ...)` changes them and saves after a 300 ms quiet period;
//! `Core::shutdown` flushes. The backend flags (tray, media keys, ...) stay in `settings.json`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::soundcloud::Track;

pub const FILE: &str = "prefs.json";
const SAVE_DELAY: Duration = Duration::from_millis(300);
/// Session restore keeps this many tracks before / after the current one, and this many queued.
pub const SESSION_BACK: usize = 20;
pub const SESSION_AHEAD: usize = 500;
pub const SESSION_USER_QUEUE: usize = 200;

macro_rules! d {
    ($name:ident, $t:ty, $v:expr) => {
        fn $name() -> $t {
            $v
        }
    };
}

d!(t, bool, true);
d!(volume_default, u8, 80);
d!(crossfade_default, f32, 4.0);
d!(hundred, u32, 100);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

/// Queue + position to restore on launch (`session` + `sessionAt` in localStorage).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Session {
    pub v: u32,
    /// Tracks in play order: at most 20 before `pos` and 500 after it.
    pub tracks: Vec<Track>,
    /// The Tauri app saved `-1` for "nothing playing yet"; that reads as 0.
    #[serde(deserialize_with = "lenient_pos")]
    pub pos: usize,
    pub current: Option<Track>,
    /// "Play next" / "Add to queue" items (at most 200).
    pub user_queue: Vec<Track>,
    /// Seconds into `current` (saved every 5 s while playing, on pause and on exit).
    pub at: f64,
    /// Radio / My Wave state to resume (`dc.auto`), opaque to the core.
    pub auto: Option<Value>,
}

fn lenient_pos<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(v.as_f64().filter(|n| n.is_finite() && *n > 0.0).map(|n| n as usize).unwrap_or(0))
}

impl Session {
    /// Builds a session from the full play order, trimming to 20 back / 500 ahead / 200 queued.
    pub fn from_queue(order: &[Track], pos: usize, current: Option<Track>, user_queue: &[Track], at: f64) -> Session {
        let start = pos.saturating_sub(SESSION_BACK);
        let end = (pos + 1 + SESSION_AHEAD).min(order.len());
        let tracks = if start < end { order[start..end].to_vec() } else { Vec::new() };
        Session {
            v: 1,
            pos: pos - start.min(pos),
            tracks,
            current,
            user_queue: user_queue.iter().take(SESSION_USER_QUEUE).cloned().collect(),
            at,
            auto: None,
        }
    }

    /// Where to resume: `at`, or 0 when within 5 s of the end.
    pub fn resume_at(&self) -> f64 {
        let dur = self.current.as_ref().map(|t| t.duration as f64).unwrap_or(0.0);
        if dur > 0.0 && self.at > dur - 5.0 { 0.0 } else { self.at.max(0.0) }
    }
}

/// `fx.audio` (sound settings of the Audio panel).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FxAudio {
    /// 0.5–2, pitch kept.
    pub speed: f32,
    /// 0.5–2, "tape" (pitch follows).
    pub speed_pitch: f32,
    /// −12..12 semitones.
    pub pitch: f32,
    /// 0–100
    pub reverb: f32,
    /// 0–100
    pub distortion: f32,
    /// 0–2 (master gain of the effect chain).
    pub volume: f32,
    /// 0–100
    pub echo: f32,
    /// 3-band tone (200 / 1k / 4k Hz), dB −12..12.
    pub eq: FxTone,
    /// 10 peaking bands 32 Hz – 16 kHz, dB −12..12.
    pub eq_bands: [f32; 10],
}

impl Default for FxAudio {
    fn default() -> Self {
        FxAudio { speed: 1.0, speed_pitch: 1.0, pitch: 0.0, reverb: 0.0, distortion: 0.0, volume: 1.0, echo: 0.0, eq: FxTone::default(), eq_bands: [0.0; 10] }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FxTone {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

/// `fx.hq` (Enhancer).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FxHq {
    /// "hqmusic-3" | "glyphs-7B" | "fyro1.1"
    pub engine: String,
    pub preset: String,
    /// −50..50
    pub vocal: f32,
    pub air: f32,
    pub bass: f32,
}

impl Default for FxHq {
    fn default() -> Self {
        FxHq { engine: "hqmusic-3".into(), preset: "studio".into(), vocal: 0.0, air: 0.0, bass: 0.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FxPreset {
    /// `custom_<base36>`
    pub id: String,
    /// ≤ 28 chars
    pub name: String,
    pub settings: FxAudio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FxPrefs {
    /// "Save sound settings": only then are `audio`, `hq`, `hq_on`, `active` restored at startup.
    pub persist: bool,
    /// "Smooth preset transitions"
    pub smooth: bool,
    /// "Normalize volume"
    pub norm: bool,
    pub audio: FxAudio,
    pub hq: FxHq,
    pub hq_on: bool,
    /// Active preset id ("p_default", a built-in or `custom_*`).
    pub active: String,
    /// Custom presets.
    pub presets: Vec<FxPreset>,
}

impl Default for FxPrefs {
    fn default() -> Self {
        FxPrefs { persist: false, smooth: true, norm: false, audio: FxAudio::default(), hq: FxHq::default(), hq_on: false, active: "p_default".into(), presets: Vec::new() }
    }
}

/// `lyrics.*`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LyricsPrefs {
    /// "lyrics" | "next"
    pub tab: String,
    pub online: bool,
    pub autoscroll: bool,
    /// Word (true) / Line mode.
    pub sweep: bool,
    pub karaoke: bool,
    /// Translation on.
    pub tr: bool,
    pub tr_lang: String,
    pub tr_auto: bool,
    /// Animation easing ("inout", "expo", ...).
    pub ease: String,
    /// 0.5–2.5
    pub speed: f32,
    /// "gradient" | "words"
    pub word_style: String,
    /// Gradient tightness, 2–24 %.
    pub tight: f32,
    pub tvk_viz: bool,
    pub tvk_viz_lyrics: bool,
    /// Per-track timing nudges in seconds (`lyricsOffsets`).
    pub offsets: HashMap<String, f64>,
    /// Global offset (pref `lyricsOffset`), seconds.
    pub offset: f64,
}

impl Default for LyricsPrefs {
    fn default() -> Self {
        LyricsPrefs {
            tab: "lyrics".into(),
            online: true,
            autoscroll: true,
            sweep: true,
            karaoke: true,
            tr: false,
            tr_lang: "en".into(),
            tr_auto: false,
            ease: "inout".into(),
            speed: 1.0,
            word_style: "gradient".into(),
            tight: 2.0,
            tvk_viz: true,
            tvk_viz_lyrics: false,
            offsets: HashMap::new(),
            offset: 0.0,
        }
    }
}

/// Theme config (`riff_theme`, ui.md §8.1) plus the noxx look knobs (§2.9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LookPrefs {
    /// "light" | "dark" | "auto"
    pub mode: String,
    /// "classic" | "tonal-spot" | "expressive" | "vibrant" | "neutral"
    pub style: String,
    pub accent: String,
    /// 0 = black and white.
    pub intensity: u32,
    pub brightness: u32,
    pub mesh: bool,
    pub mesh_brightness: u32,
    pub mesh_follow: bool,
    pub mesh_cover: bool,
    /// Mesh gradient "Configure" (themes.js:25, :100-103).
    pub mesh_cfg: MeshCfg,
    pub highlight: bool,
    /// 80–130
    pub font_scale: u32,
    /// "google" | "sf" | "system"
    pub font: String,
    /// 0–32
    pub radius: u32,
    pub ui_alpha: u32,
    pub text_alpha: u32,
    pub banners: bool,
    pub track_banners: bool,
    pub banner_blur: u32,
    pub banner_opacity: u32,
    pub banner_fade: u32,
    pub cover_bg: bool,
    pub cover_bg_brightness: u32,
    /// "fit" | "zoom" | "stretch"
    pub banner_fit: String,
    pub banner_media: String,
    pub bg_media: String,
    pub bg_opacity: u32,
    pub bg_blur: u32,
    pub ui_alpha_auto: bool,
    pub clip_fx: bool,
    /// Background and glass (noxx look).
    pub noxx_blur: u32,
    pub noxx_glass: u32,
    /// Album glow.
    pub noxx_glow: u32,
    pub noxx_dim: u32,
    /// "minimal" | "full"
    pub noxx_layout: String,
    /// Colour-token overrides of enabled custom themes (CSS themes are not portable).
    pub custom_tokens: HashMap<String, String>,
}

impl Default for LookPrefs {
    fn default() -> Self {
        LookPrefs {
            mode: "dark".into(),
            style: "classic".into(),
            accent: "#6750A4".into(),
            intensity: 0,
            brightness: 50,
            mesh: false,
            mesh_brightness: 100,
            mesh_follow: true,
            mesh_cover: false,
            mesh_cfg: MeshCfg::default(),
            highlight: true,
            font_scale: 100,
            font: "google".into(),
            radius: 16,
            ui_alpha: 100,
            text_alpha: 100,
            banners: true,
            track_banners: true,
            banner_blur: 3,
            banner_opacity: 100,
            banner_fade: 38,
            cover_bg: true,
            cover_bg_brightness: 30,
            banner_fit: "zoom".into(),
            banner_media: String::new(),
            bg_media: String::new(),
            bg_opacity: 100,
            bg_blur: 0,
            ui_alpha_auto: true,
            clip_fx: true,
            noxx_blur: 24,
            noxx_glass: 84,
            noxx_glow: 60,
            noxx_dim: 0,
            noxx_layout: "minimal".into(),
            custom_tokens: HashMap::new(),
        }
    }
}

/// A mesh gradient centre in percent of the window (themes.js `meshCfg.p1` / `p2`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshPoint {
    pub x: f32,
    pub y: f32,
}

impl Default for MeshPoint {
    fn default() -> Self {
        MeshPoint { x: 20.0, y: 0.0 }
    }
}

/// themes.js `meshCfg`: the two draggable centres, the float speed (0 = static … 100)
/// and the blur (0–60 px). Defaults `{ p1: {20, 0}, p2: {85, 5}, speed: 0, blur: 0 }`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshCfg {
    pub p1: MeshPoint,
    pub p2: MeshPoint,
    pub speed: f32,
    pub blur: f32,
}

impl Default for MeshCfg {
    fn default() -> Self {
        MeshCfg { p1: MeshPoint { x: 20.0, y: 0.0 }, p2: MeshPoint { x: 85.0, y: 5.0 }, speed: 0.0, blur: 0.0 }
    }
}

/// Now playing panel (`np*` prefs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NowPlayingPrefs {
    /// "large" | "shaped"
    pub cover: String,
    pub align: String,
    pub glow: bool,
    pub glow_intensity: u32,
    pub tint: bool,
    pub show_next: bool,
    /// "full" | "cover"
    pub panel: String,
    pub show_artist: bool,
    pub show_credits: bool,
    pub show_queue: bool,
    pub next_folded: bool,
}

impl Default for NowPlayingPrefs {
    fn default() -> Self {
        NowPlayingPrefs {
            cover: "large".into(),
            align: "left".into(),
            glow: !cfg!(target_os = "linux"),
            glow_intensity: 60,
            tint: true,
            show_next: true,
            panel: "full".into(),
            show_artist: true,
            show_credits: true,
            show_queue: true,
            next_folded: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MiniPrefs {
    /// "top-right" | "top-left" | "top-center"
    pub pos: String,
    /// "square" | "record" | "wavy" | "shapes"
    pub cover: String,
    /// The cover was picked for every size, the smallest included.
    pub cover_picked: bool,
    /// "bars" | "wave" | "dots" | "off"
    pub viz: String,
    pub on_minimize: bool,
}

impl Default for MiniPrefs {
    fn default() -> Self {
        MiniPrefs { pos: "top-right".into(), cover: "record".into(), cover_picked: false, viz: "bars".into(), on_minimize: false }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdatePrefs {
    /// Check automatically (8 s after start, at most once a day).
    pub auto: bool,
    /// Version the user chose to skip.
    pub skip: String,
    /// Unix ms of the last check.
    pub last_check: u64,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        UpdatePrefs { auto: true, skip: String::new(), last_check: 0 }
    }
}

/// Every UI preference. Field names follow the webview keys (camelCase in the file).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    // ---- player
    /// 0–100, gain = (v/100)³.
    #[serde(default = "volume_default")]
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Crossfade seconds, 0–12.
    #[serde(default = "crossfade_default")]
    pub crossfade: f32,
    pub session: Option<Session>,
    /// "Resume where you left off"
    #[serde(default = "t")]
    pub resume_session: bool,
    #[serde(default = "t")]
    pub autoplay: bool,
    pub fx: FxPrefs,

    // ---- interface
    #[serde(default = "hundred")]
    pub ui_scale: u32,
    /// "left" | "middle" | "right"
    pub search_pos: String,
    pub compact_engine: bool,
    pub hide_engine: bool,
    /// Search engine: "soundcloud" | "youtube" | "ytmusic" (`platform`).
    pub platform: String,
    #[serde(default = "t")]
    pub no_hand_cursor: bool,
    /// Remember recent searches.
    #[serde(default = "t")]
    pub search_history_on: bool,
    pub search_history: Vec<String>,
    #[serde(default = "t")]
    pub docked_shell: bool,
    pub rail_width: u32,
    pub rail_wide_width: u32,
    /// Right panel width (now playing / queue / lyrics), set by dragging its edge.
    pub right_width: u32,
    pub rail_pins: Vec<String>,
    pub rail_sort: String,
    pub rail_recents: Vec<Value>,
    /// Shaped cover in the bottom bar.
    pub m3_cover: bool,
    /// Where new songs come from: "both" | "sc" | "yt".
    pub music_sources: String,
    pub perf_mode: bool,
    pub reduce_motion: bool,
    pub now_playing: NowPlayingPrefs,
    pub mini: MiniPrefs,
    /// Wave visualizer in the bottom bar.
    pub bar_wave: bool,
    pub viz_opacity: u32,
    pub viz_smooth: u32,
    #[serde(default = "hundred")]
    pub viz_sens: u32,
    pub wavy_progress: bool,
    #[serde(default = "t")]
    pub progress_knob: bool,
    #[serde(default = "t")]
    pub progress_bg: bool,
    pub look: LookPrefs,

    // ---- tracks / library / discover
    #[serde(default = "t")]
    pub search_artists: bool,
    #[serde(default = "t")]
    pub show_local: bool,
    /// Albums in search.
    #[serde(default = "t")]
    pub albums: bool,
    #[serde(default = "t")]
    pub home_ambient: bool,
    #[serde(default = "t")]
    pub my_wave: bool,
    #[serde(default = "t")]
    pub jump_back: bool,
    /// Album version of music videos.
    #[serde(default = "t")]
    pub album_version: bool,
    /// Songs you don't want to hear.
    pub blocked: Vec<Value>,
    /// Likes view source filter (`likes.src`).
    pub likes_src: String,
    /// Unseen new likes badge (`newLikes`).
    pub new_likes: u32,
    /// `riff_lib_sort`
    pub lib_sort: Value,
    /// `discover.recent`
    pub discover_recent: Vec<Value>,
    /// Home: filter chip, section order, hidden sections.
    pub home_filter: String,
    pub home_order: Vec<String>,
    pub home_hidden: Vec<String>,
    pub lyrics: LyricsPrefs,

    // ---- devices / storage / integrations
    #[serde(default = "t")]
    pub pause_on_unplug: bool,
    pub keep_awake: bool,
    #[serde(default = "t")]
    pub song_cache: bool,
    /// Download liked songs automatically.
    pub auto_likes: bool,
    pub auto_likes_max: u32,
    /// Discord Rich Presence on (`discord_rpc`).
    #[serde(default = "t")]
    pub discord_rpc: bool,
    pub updates: UpdatePrefs,
    /// Last settings tab.
    pub settings_cat: String,

    // ---- keys
    /// In-app shortcuts {actionId: [combo]}; empty = defaults.
    pub keys: HashMap<String, Vec<String>>,
    /// System-wide shortcuts {actionId: combo}.
    pub global_keys: HashMap<String, String>,

    // ---- window
    pub window: Option<WindowState>,

    /// Anything else the UI stores (kept verbatim).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// Main window geometry (was tauri-plugin-window-state).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            volume: 80,
            shuffle: false,
            repeat: Repeat::Off,
            crossfade: 4.0,
            session: None,
            resume_session: true,
            autoplay: true,
            fx: FxPrefs::default(),
            ui_scale: 100,
            search_pos: "middle".into(),
            compact_engine: false,
            hide_engine: false,
            platform: "soundcloud".into(),
            no_hand_cursor: true,
            search_history_on: true,
            search_history: Vec::new(),
            docked_shell: true,
            rail_width: 184,
            rail_wide_width: 320,
            right_width: 306,
            rail_pins: Vec::new(),
            rail_sort: "recent".into(),
            rail_recents: Vec::new(),
            m3_cover: false,
            music_sources: "both".into(),
            perf_mode: false,
            reduce_motion: false,
            now_playing: NowPlayingPrefs::default(),
            mini: MiniPrefs::default(),
            bar_wave: false,
            viz_opacity: 85,
            viz_smooth: 70,
            viz_sens: 100,
            wavy_progress: false,
            progress_knob: true,
            progress_bg: true,
            look: LookPrefs::default(),
            search_artists: true,
            show_local: true,
            albums: true,
            home_ambient: true,
            my_wave: true,
            jump_back: true,
            album_version: true,
            blocked: Vec::new(),
            likes_src: String::new(),
            new_likes: 0,
            lib_sort: Value::Null,
            discover_recent: Vec::new(),
            home_filter: "all".into(),
            home_order: Vec::new(),
            home_hidden: Vec::new(),
            lyrics: LyricsPrefs::default(),
            pause_on_unplug: true,
            keep_awake: false,
            song_cache: true,
            auto_likes: false,
            auto_likes_max: 250,
            discord_rpc: true,
            updates: UpdatePrefs::default(),
            settings_cat: String::new(),
            keys: HashMap::new(),
            global_keys: HashMap::new(),
            window: None,
            extra: serde_json::Map::new(),
        }
    }
}

impl Prefs {
    /// Adds a search to the recent list (newest first, unique, at most 12).
    pub fn push_search(&mut self, q: &str) {
        let q = q.trim();
        if q.is_empty() || !self.search_history_on {
            return;
        }
        self.search_history.retain(|s| !s.eq_ignore_ascii_case(q));
        self.search_history.insert(0, q.to_string());
        self.search_history.truncate(12);
    }
}

pub(crate) struct PrefsState {
    path: PathBuf,
    cur: RwLock<Prefs>,
    generation: AtomicU64,
    dirty: AtomicBool,
    write: Mutex<()>,
}

pub fn read(dir: &Path) -> Prefs {
    crate::store::load_json(&dir.join(FILE)).unwrap_or_default()
}

impl PrefsState {
    pub(crate) fn load(dir: &Path) -> Self {
        PrefsState { path: dir.join(FILE), cur: RwLock::new(read(dir)), generation: AtomicU64::new(0), dirty: AtomicBool::new(false), write: Mutex::new(()) }
    }

    pub(crate) fn get(&self) -> Prefs {
        self.cur.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn with<R>(&self, f: impl FnOnce(&Prefs) -> R) -> R {
        f(&self.cur.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Applies `f`; returns the new generation (for the debounced save).
    pub(crate) fn update<R>(&self, f: impl FnOnce(&mut Prefs) -> R) -> (R, u64) {
        let r = f(&mut self.cur.write().unwrap_or_else(|e| e.into_inner()));
        self.dirty.store(true, Ordering::SeqCst);
        (r, self.generation.fetch_add(1, Ordering::SeqCst) + 1)
    }

    pub(crate) fn current_gen(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Writes the file now if anything changed since the last write.
    pub(crate) fn flush(&self, _dir: &Path) {
        if !self.dirty.swap(false, Ordering::SeqCst) {
            return;
        }
        let _g = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot = self.get();
        crate::store::save_json(&self.path, &snapshot);
    }

    pub(crate) fn save_delay() -> Duration {
        SAVE_DELAY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tr(id: &str) -> Track {
        serde_json::from_value(serde_json::json!({ "id": id, "title": id, "artist": "", "duration": 100, "artwork": "", "url": "" })).unwrap()
    }

    #[test]
    fn prefs_defaults_and_round_trip() {
        let p: Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!(p, Prefs::default());
        assert_eq!((p.volume, p.crossfade, p.repeat), (80, 4.0, Repeat::Off));
        assert!(p.autoplay && p.resume_session && p.song_cache && p.discord_rpc);
        assert_eq!(p.look.noxx_layout, "minimal");
        let mut p: Prefs = serde_json::from_str(r#"{"volume":55,"repeat":"one","fx":{"norm":true},"someFutureKey":[1,2]}"#).unwrap();
        assert_eq!((p.volume, p.repeat, p.fx.norm, p.fx.smooth), (55, Repeat::One, true, true));
        assert_eq!(p.extra["someFutureKey"], serde_json::json!([1, 2]));
        p.push_search("daft punk");
        p.push_search("Daft Punk");
        assert_eq!(p.search_history, ["Daft Punk"]);
        let back: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn session_keeps_20_back_and_500_ahead() {
        let order: Vec<Track> = (0..1000).map(|i| tr(&i.to_string())).collect();
        let s = Session::from_queue(&order, 100, Some(order[100].clone()), &order[..300], 42.0);
        assert_eq!(s.tracks.len(), 20 + 1 + 500);
        assert_eq!(s.pos, 20);
        assert_eq!(s.tracks[s.pos].id, "100");
        assert_eq!(s.user_queue.len(), 200);
        let s = Session::from_queue(&order, 3, None, &[], 0.0);
        assert_eq!((s.pos, s.tracks.len()), (3, 504));
        let mut s = Session::from_queue(&order, 0, Some(tr("x")), &[], 97.0);
        assert_eq!(s.resume_at(), 0.0, "within 5 s of the end");
        s.at = 50.0;
        assert_eq!(s.resume_at(), 50.0);
    }

    #[test]
    fn session_pos_minus_one_loads() {
        let s: Session = serde_json::from_value(serde_json::json!({ "v": 1, "tracks": [], "pos": -1, "current": null, "user_queue": [], "at": 0.0 })).unwrap();
        assert_eq!(s.pos, 0);
    }
}
