//! Settings and saved state, shared with the Tauri app's files.
//!
//! The GPUI [`Prefs`] are a view of three files in the data folder:
//! * `prefs.json` (noxx-core [`cp::Prefs`], the old webview localStorage): almost everything,
//!   plus volume, shuffle, repeat, recent searches and the play session;
//! * `settings.json` (noxx-core [`Settings`]): tray on close, media keys, multiple instances;
//! * `gpui-prefs.json`: the few GPUI-only fields ([`GpuiOnly`]).
//!
//! Some settings live in their feature's own file and are read / changed through the core
//! (download folder, local folders, song cache size, Discord on/off).
//!
//! [`load`] builds the GPUI prefs, [`Saver::save`] writes them back and applies what changed
//! (engine output device and crossfade, Discord, folders, cache size...). [`wire`] keeps the
//! player state (volume, shuffle, repeat, queue and position) and the Discord presence in
//! step with the app.

use crate::app_state::{AppState, Fut};
use crate::model::*;
use noxx_core::prefs as cp;
use noxx_core::settings::SettingKey;
use noxx_core::{Core, Settings, Track};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const GPUI_FILE: &str = "gpui-prefs.json";
const GB: f64 = 1024.0 * 1024.0 * 1024.0;
/// The position is saved this often while playing (app.js saves `sessionAt` every 5 s).
const POSITION_EVERY: Duration = Duration::from_secs(5);

/// Settings only the GPUI app has.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GpuiOnly {
    /// Output device name (`Engine::output_devices()`), None = system default.
    pub output_device: Option<String>,
    /// Animation frame rate.
    pub frame_rate: FrameRate,
    /// The last background picture (Settings › Theme › Background).
    pub bg_media_last: Option<String>,
    /// Shaped covers keep one shape instead of morphing (Prefs `cover_morph` off).
    pub cover_keep: bool,
    /// The shape kept, None = the one showing.
    pub cover_shape: Option<u8>,
    /// Animation speed (0 in old files: normal).
    pub motion_speed: f32,
    /// Shape badges hold still.
    pub shapes_still: bool,
    /// Start when you sign in to Windows.
    pub start_with_windows: bool,
    /// That start opens the window (Prefs `start_in_tray` off).
    pub start_shown: bool,
}

impl GpuiOnly {
    fn of(p: &Prefs) -> GpuiOnly {
        GpuiOnly {
            output_device: p.output_device.clone(),
            frame_rate: p.frame_rate,
            bg_media_last: p.bg_media_last.clone(),
            cover_keep: !p.cover_morph,
            cover_shape: p.cover_shape,
            motion_speed: p.motion_speed,
            shapes_still: !p.shapes_move,
            start_with_windows: p.start_with_windows,
            start_shown: !p.start_in_tray,
        }
    }
}

pub fn read_gpui_only(dir: &Path) -> GpuiOnly {
    let path = dir.join(GPUI_FILE);
    let Some(v) = noxx_core::store::load_json::<Value>(&path) else { return GpuiOnly::default() };
    // The first GPUI builds kept every setting here; those now live in prefs.json.
    if v.get("ui_scale").is_some() {
        let _ = std::fs::copy(&path, dir.join("gpui-prefs.old.json"));
    }
    serde_json::from_value(v).unwrap_or_default()
}

fn write_gpui_only(dir: &Path, g: &GpuiOnly) {
    noxx_core::store::save_json(&dir.join(GPUI_FILE), g);
}

// ------------------------------------------------------------------ small conversions

fn hex_of(s: &str) -> Option<u32> {
    let h = s.trim().trim_start_matches('#');
    match h.len() {
        6 => u32::from_str_radix(h, 16).ok(),
        3 => {
            let v = u32::from_str_radix(h, 16).ok()?;
            let (r, g, b) = ((v >> 8) & 0xF, (v >> 4) & 0xF, v & 0xF);
            Some((r * 17) << 16 | (g * 17) << 8 | (b * 17))
        }
        _ => None,
    }
}

fn hex(v: u32) -> String {
    format!("#{:06X}", v & 0xFF_FFFF)
}

fn opt(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn n(v: f32) -> u32 {
    v.max(0.0).round() as u32
}

/// themes.js `sanitize` for `meshCfg` (:88, :100-103): points 0–100, speed 0–100, blur 0–60.
fn mesh_cfg_clamped(m: cp::MeshCfg) -> cp::MeshCfg {
    let f = |v: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(0.0, hi) } else { d };
    let d = cp::MeshCfg::default();
    let pt = |p: cp::MeshPoint, d: cp::MeshPoint| cp::MeshPoint { x: f(p.x, 100.0, d.x), y: f(p.y, 100.0, d.y) };
    cp::MeshCfg { p1: pt(m.p1, d.p1), p2: pt(m.p2, d.p2), speed: f(m.speed, 100.0, 0.0), blur: f(m.blur, 60.0, 0.0) }
}

/// `sc:123` <-> `123` (the core id of SoundCloud tracks has no prefix).
fn key_of_id(id: &str) -> String {
    if id.contains(':') { id.to_string() } else { format!("sc:{id}") }
}

fn id_of_key(key: &str) -> String {
    key.strip_prefix("sc:").unwrap_or(key).to_string()
}

/// app.js `nameKey`: lower case, runs of anything but letters and digits -> one space.
fn name_key(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for ch in s.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(ch);
        } else {
            gap = true;
        }
    }
    out
}

/// app.js `songKey`: "artist|title", "Artist - Title" titles split, "(…)" / "[…]" tails dropped.
fn song_key(title: &str, artist: &str) -> String {
    let (mut a, mut t) = (artist.to_string(), title.to_string());
    for sep in [" - ", " – "] {
        if let Some((x, y)) = title.split_once(sep) {
            a = x.trim().to_string();
            t = y.trim().to_string();
            break;
        }
    }
    let t = &t[..t.find(['(', '[']).unwrap_or(t.len())];
    format!("{}|{}", name_key(&a), name_key(t))
}

fn preset_key(active: &str) -> String {
    match active {
        "p_default" | "" => "default",
        "p_speedup" => "speedup",
        "p_speedup_pitch" => "speedup_tape",
        "p_slowed" => "slowed",
        "p_nightcore" => "nightcore",
        "p_distortion" => "distortion",
        other => other,
    }
    .to_string()
}

/// A preset's `fx.audio` values as GPUI sound values (the rest default).
fn sound_of_audio(a: &cp::FxAudio) -> SoundPrefs {
    SoundPrefs {
        speed: a.speed,
        speed_pitch: a.speed_pitch,
        pitch: a.pitch,
        gain: a.volume.clamp(0.0, 2.0),
        reverb: a.reverb,
        distortion: a.distortion,
        echo: a.echo,
        tone: [a.eq.low, a.eq.mid, a.eq.high],
        bands: a.eq_bands,
        ..SoundPrefs::default()
    }
}

fn audio_of_sound(s: &SoundPrefs) -> cp::FxAudio {
    cp::FxAudio {
        speed: s.speed,
        speed_pitch: s.speed_pitch,
        pitch: s.pitch,
        volume: s.gain,
        reverb: s.reverb,
        distortion: s.distortion,
        echo: s.echo,
        eq: cp::FxTone { low: s.tone[0], mid: s.tone[1], high: s.tone[2] },
        eq_bands: s.bands,
    }
}

fn preset_id(key: &str) -> String {
    match key {
        "default" | "" => "p_default",
        "speedup" => "p_speedup",
        "speedup_tape" => "p_speedup_pitch",
        "slowed" => "p_slowed",
        "nightcore" => "p_nightcore",
        "distortion" => "p_distortion",
        other => other,
    }
    .to_string()
}

fn enhancer_of(s: &str) -> Enhancer {
    match s {
        "glyphs-7B" => Enhancer::Glyphs7B,
        "fyro1.1" => Enhancer::Fyro11,
        _ => Enhancer::HqMusic3,
    }
}

/// The webview's action id ("playPause") of a shortcut.
pub fn action_id(s: Shortcut) -> String {
    let d = format!("{s:?}");
    let mut c = d.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => d,
    }
}

/// "Ctrl+ArrowRight" (webview) -> "ctrl-right" (GPUI keystroke).
pub fn web_to_gpui(combo: &str) -> String {
    let parts: Vec<&str> = if let Some(rest) = combo.strip_suffix("++") {
        rest.split('+').chain(std::iter::once("+")).collect()
    } else {
        combo.split('+').collect()
    };
    let mut out = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let k = match *p {
            "Ctrl" | "Control" if !last => "ctrl".to_string(),
            "Alt" if !last => "alt".to_string(),
            "Shift" if !last => "shift".to_string(),
            "Super" | "Meta" | "Win" | "Cmd" if !last => "win".to_string(),
            "ArrowRight" => "right".into(),
            "ArrowLeft" => "left".into(),
            "ArrowUp" => "up".into(),
            "ArrowDown" => "down".into(),
            "Space" => "space".into(),
            "PageUp" => "pageup".into(),
            "PageDown" => "pagedown".into(),
            "Enter" => "enter".into(),
            "Escape" => "escape".into(),
            "+" => "+".into(),
            other => other.to_lowercase(),
        };
        out.push(k);
    }
    out.join("-")
}

/// "ctrl-right" (GPUI keystroke) -> "Ctrl+ArrowRight" (webview).
pub fn gpui_to_web(combo: &str) -> String {
    let parts: Vec<&str> = if let Some(rest) = combo.strip_suffix("--") {
        rest.split('-').chain(std::iter::once("-")).collect()
    } else if combo == "-" {
        vec!["-"]
    } else {
        combo.split('-').collect()
    };
    let mut out = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let k = match *p {
            "ctrl" if !last => "Ctrl".to_string(),
            "alt" if !last => "Alt".to_string(),
            "shift" if !last => "Shift".to_string(),
            "cmd" | "super" | "win" if !last => "Super".to_string(),
            "right" => "ArrowRight".into(),
            "left" => "ArrowLeft".into(),
            "up" => "ArrowUp".into(),
            "down" => "ArrowDown".into(),
            "space" => "Space".into(),
            "pageup" => "PageUp".into(),
            "pagedown" => "PageDown".into(),
            "enter" => "Enter".into(),
            "escape" => "Escape".into(),
            "home" => "Home".into(),
            "end" => "End".into(),
            "delete" => "Delete".into(),
            "backspace" => "Backspace".into(),
            "tab" => "Tab".into(),
            other if other.len() == 1 => other.to_uppercase(),
            other if other.starts_with('f') && other[1..].parse::<u8>().is_ok() => other.to_uppercase(),
            other => other.to_string(),
        };
        out.push(k);
    }
    out.join("+")
}

fn blocked_from(list: &[Value]) -> Vec<Blocked> {
    // prefs.json keeps the newest first; the GPUI list appends.
    list.iter()
        .rev()
        .filter_map(|b| {
            let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            match b.get("kind").and_then(Value::as_str) {
                Some("artist") => {
                    let name = opt(&s("name")).unwrap_or_else(|| s("key"));
                    (!name.is_empty()).then_some(Blocked::Artist { name })
                }
                _ => {
                    let id = s("id");
                    let key = if id.is_empty() { format!("songkey:{}", s("key")) } else { key_of_id(&id) };
                    Some(Blocked::Song { key, title: s("title"), artist: s("artist") })
                }
            }
        })
        .collect()
}

fn blocked_matches(b: &Blocked, v: &Value) -> bool {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match (b, v.get("kind").and_then(Value::as_str)) {
        (Blocked::Artist { name }, Some("artist")) => {
            s("name").eq_ignore_ascii_case(name) || s("key") == name_key(name)
        }
        (Blocked::Song { key, .. }, kind) if kind != Some("artist") => {
            let id = s("id");
            if id.is_empty() { *key == format!("songkey:{}", s("key")) } else { key_of_id(&id) == *key }
        }
        _ => false,
    }
}

fn blocked_to(list: &[Blocked], old: &[Value]) -> Vec<Value> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    list.iter()
        .rev()
        .map(|b| {
            if let Some(v) = old.iter().find(|v| blocked_matches(b, v)) {
                return v.clone();
            }
            match b {
                Blocked::Artist { name } => json!({ "kind": "artist", "key": name_key(name), "name": name, "at": now }),
                Blocked::Song { key, title, artist } => json!({
                    "kind": "song", "id": id_of_key(key), "key": song_key(title, artist),
                    "title": title, "artist": artist, "at": now,
                }),
            }
        })
        .collect()
}

// ------------------------------------------------------------------ prefs.json <-> Prefs

/// Where Home, Discover and My Wave get their music.
pub fn sources_of(c: &cp::Prefs) -> MusicSources {
    match c.music_sources.as_str() {
        "sc" => MusicSources::SoundCloud,
        "yt" => MusicSources::YouTube,
        _ => MusicSources::Both,
    }
}

/// The GPUI prefs from the shared files. Values that live in feature files (folders, cache
/// size) are filled in by [`load`].
pub fn to_gpui(c: &cp::Prefs, settings: &Settings, only: &GpuiOnly) -> Prefs {
    let d = Prefs::default();
    let l = &c.look;
    let np = &c.now_playing;
    let ly = &c.lyrics;
    let fx = &c.fx;
    let mut sound = SoundPrefs {
        persist: fx.persist,
        smooth_presets: fx.smooth,
        normalize: fx.norm,
        ..SoundPrefs::default()
    };
    // fx.js: only "Save sound settings" brings the sound back after a restart.
    if fx.persist {
        let a = &fx.audio;
        sound.enhancer_on = fx.hq_on;
        sound.enhancer = enhancer_of(&fx.hq.engine);
        sound.vocal = fx.hq.vocal;
        sound.air = fx.hq.air;
        sound.bass = fx.hq.bass;
        sound.tone = [a.eq.low, a.eq.mid, a.eq.high];
        sound.bands = a.eq_bands;
        sound.distortion = a.distortion;
        sound.echo = a.echo;
        sound.reverb = a.reverb;
        sound.speed = a.speed;
        sound.speed_pitch = a.speed_pitch;
        sound.pitch = a.pitch;
        sound.gain = a.volume.clamp(0.0, 2.0);
        sound.preset = preset_key(&fx.active);
    }
    // Custom presets always persist (fx.js).
    let sound_presets = fx
        .presets
        .iter()
        .filter(|p| p.id.starts_with("custom_"))
        .map(|p| SoundPreset { id: p.id.clone(), name: p.name.chars().take(SoundPreset::MAX_NAME).collect(), sound: sound_of_audio(&p.settings) })
        .collect::<Vec<_>>();
    let mut keys = d.keys.clone();
    for sc in Shortcut::ALL {
        if let Some(list) = c.keys.get(&action_id(sc)) {
            keys.insert(sc, list.iter().map(|k| web_to_gpui(k)).filter(|k| !k.is_empty()).collect());
        }
    }
    let global_keys = Shortcut::ALL
        .iter()
        .filter_map(|sc| c.global_keys.get(&action_id(*sc)).filter(|k| !k.trim().is_empty()).map(|k| (*sc, k.clone())))
        .collect();
    Prefs {
        ui_scale: c.ui_scale as f32,
        search_pos: match c.search_pos.as_str() {
            "left" => SearchPos::Left,
            "right" => SearchPos::Right,
            _ => SearchPos::Middle,
        },
        no_hand_cursor: c.no_hand_cursor,
        autoplay: c.autoplay,
        search_history: c.search_history_on,
        resume_session: c.resume_session,
        docked_shell: c.docked_shell,
        // app.js railModeFor: < 120 icons, < 240 normal, else wide.
        rail: match c.rail_width {
            0..120 => RailMode::Icons,
            120..240 => RailMode::Normal,
            _ => RailMode::Wide,
        },
        rail_wide_width: c.rail_wide_width.clamp(280, 380) as f32,
        right_width: (c.right_width as f32).clamp(crate::theme::RIGHT_MIN_W, crate::theme::RIGHT_MAX_W),
        m3_cover: c.m3_cover,
        music_sources: sources_of(c),
        np_cover: if np.cover == "shaped" { NpCover::Shaped } else { NpCover::Large },
        np_tint: np.tint,
        np_show_next: np.show_next,
        np_show_artist: np.show_artist,
        np_show_credits: np.show_credits,
        np_glow: np.glow,
        np_glow_intensity: np.glow_intensity as f32,
        np_next_folded: np.next_folded,
        bar_wave: c.bar_wave,
        viz_opacity: c.viz_opacity as f32,
        viz_smooth: c.viz_smooth as f32,
        viz_sens: c.viz_sens as f32,
        tvk_viz: ly.tvk_viz,
        tvk_viz_lyrics: ly.tvk_viz_lyrics,
        mini_pos: match c.mini.pos.as_str() {
            "top-left" => MiniPos::TopLeft,
            "top-center" => MiniPos::TopCenter,
            _ => MiniPos::TopRight,
        },
        mini_cover: match c.mini.cover.as_str() {
            "square" => MiniCover::Square,
            "wavy" => MiniCover::Wavy,
            "shapes" => MiniCover::Shapes,
            _ => MiniCover::Record,
        },
        mini_cover_picked: c.mini.cover_picked,
        mini_viz: match c.mini.viz.as_str() {
            "wave" => MiniViz::Wave,
            "dots" => MiniViz::Dots,
            "off" => MiniViz::Off,
            _ => MiniViz::Bars,
        },
        mini_on_minimize: c.mini.on_minimize,
        perf_mode: c.perf_mode,
        theme_mode: match l.mode.as_str() {
            "light" => ThemeMode::Light,
            "auto" => ThemeMode::Auto,
            _ => ThemeMode::Dark,
        },
        palette_style: if l.style.is_empty() { d.palette_style.clone() } else { l.style.clone() },
        accent: hex_of(&l.accent).unwrap_or(d.accent),
        intensity: l.intensity as f32,
        brightness: l.brightness as f32,
        highlight: l.highlight,
        font_scale: l.font_scale as f32,
        radius: l.radius as f32,
        ui_alpha: l.ui_alpha as f32,
        text_alpha: l.text_alpha as f32,
        noxx_blur: l.noxx_blur as f32,
        noxx_glass: l.noxx_glass as f32,
        noxx_glow: l.noxx_glow as f32,
        noxx_dim: l.noxx_dim as f32,
        noxx_layout: if l.noxx_layout == "full" { NoxxLayout::Full } else { NoxxLayout::Minimal },
        mesh: l.mesh,
        mesh_follow: l.mesh_follow,
        mesh_cover: l.mesh_cover,
        mesh_brightness: l.mesh_brightness.min(100) as f32,
        mesh_cfg: mesh_cfg_clamped(l.mesh_cfg),
        banners: l.banners,
        track_banners: l.track_banners,
        banner_media: opt(&l.banner_media),
        banner_fit: match l.banner_fit.as_str() {
            "fit" => Fit::Fit,
            "stretch" => Fit::Stretch,
            _ => Fit::Zoom,
        },
        banner_blur: l.banner_blur as f32,
        banner_opacity: l.banner_opacity as f32,
        banner_fade: l.banner_fade as f32,
        bg_media: opt(&l.bg_media),
        bg_opacity: l.bg_opacity as f32,
        bg_blur: l.bg_blur as f32,
        cover_bg: l.cover_bg,
        cover_bg_brightness: l.cover_bg_brightness as f32,
        ui_alpha_auto: l.ui_alpha_auto,
        clip_fx: l.clip_fx,
        wavy_progress: c.wavy_progress,
        progress_knob: c.progress_knob,
        progress_bg: c.progress_bg,
        crossfade: c.crossfade.clamp(0.0, 12.0),
        search_artists: c.search_artists,
        show_local: c.show_local,
        pause_on_unplug: c.pause_on_unplug,
        keep_awake: c.keep_awake,
        blocked: blocked_from(&c.blocked),
        lyrics_translate: ly.tr,
        lyrics_lang: if ly.tr_lang.is_empty() { d.lyrics_lang.clone() } else { ly.tr_lang.clone() },
        lyrics_auto_translate: ly.tr_auto,
        lyrics_ease: match ly.ease.as_str() {
            "quad" => LyricsEase::Quad,
            "sine" => LyricsEase::Sine,
            "out" => LyricsEase::OutQuart,
            "outsine" => LyricsEase::OutSine,
            "expo" => LyricsEase::Expo,
            "linear" => LyricsEase::Linear,
            _ => LyricsEase::InOut,
        },
        lyrics_speed: ly.speed,
        lyrics_word_style: if ly.word_style == "words" { WordStyle::Words } else { WordStyle::Gradient },
        lyrics_tight: ly.tight,
        lyrics_online: ly.online,
        lyrics_karaoke: ly.karaoke,
        lyrics_autoscroll: ly.autoscroll,
        lyrics_sweep: ly.sweep,
        lyrics_tab_next: ly.tab == "next",
        lyrics_offset_ms: (ly.offset * 1000.0).round() as i64,
        lyrics_offsets: ly.offsets.iter().map(|(k, v)| (k.clone(), (v * 1000.0).round() as i64)).collect(),
        album_version: c.album_version,
        discord_rpc: c.discord_rpc,
        song_cache: c.song_cache,
        cache_limit_gb: d.cache_limit_gb,
        auto_likes: c.auto_likes,
        // 0 = every liked song (Tauri downloads.js AUTO_LIMITS).
        auto_likes_max: c.auto_likes_max,
        music_folder: None,
        download_folder: None,
        local_folders: Vec::new(),
        albums_in_search: c.albums,
        home_ambient: c.home_ambient,
        my_wave: c.my_wave,
        jump_back: c.jump_back,
        reduce_motion: c.reduce_motion,
        tray_on_close: settings.tray_on_close,
        media_keys: settings.media_keys,
        multi_instance: settings.multi_instance,
        start_with_windows: only.start_with_windows,
        start_in_tray: !only.start_shown,
        updates_auto: c.updates.auto,
        sound,
        sound_presets,
        sleep_minutes: None,
        keys,
        global_keys,
        output_device: only.output_device.clone(),
        frame_rate: only.frame_rate,
        settings_tab: c.settings_cat.clone(),
        bg_media_last: only.bg_media_last.clone(),
        cover_morph: !only.cover_keep,
        cover_shape: only.cover_shape,
        motion_speed: if only.motion_speed > 0.0 { only.motion_speed.clamp(0.25, 4.0) } else { 1.0 },
        shapes_move: !only.shapes_still,
        likes_src: LikesFilter::from_key(&c.likes_src),
    }
}

/// Writes the GPUI prefs into the shared `prefs.json` shape (keys the GPUI app doesn't
/// know stay as they are).
pub fn apply(p: &Prefs, c: &mut cp::Prefs) {
    c.ui_scale = n(p.ui_scale);
    c.search_pos = match p.search_pos {
        SearchPos::Left => "left",
        SearchPos::Middle => "middle",
        SearchPos::Right => "right",
    }
    .into();
    c.no_hand_cursor = p.no_hand_cursor;
    c.autoplay = p.autoplay;
    c.search_history_on = p.search_history;
    if !p.search_history {
        c.search_history.clear();
    }
    if c.resume_session && !p.resume_session {
        // app.js: turning it off forgets the saved session.
        c.session = None;
    }
    c.resume_session = p.resume_session;
    c.docked_shell = p.docked_shell;
    let rail_now = match c.rail_width {
        0..120 => RailMode::Icons,
        120..240 => RailMode::Normal,
        _ => RailMode::Wide,
    };
    c.rail_wide_width = (p.rail_wide_width.round() as u32).clamp(280, 380);
    c.right_width = p.right_width.clamp(crate::theme::RIGHT_MIN_W, crate::theme::RIGHT_MAX_W).round() as u32;
    if rail_now != p.rail || p.rail == RailMode::Wide {
        c.rail_width = match p.rail {
            RailMode::Icons => 80,
            RailMode::Normal => 184,
            RailMode::Wide => c.rail_wide_width,
        };
    }
    c.m3_cover = p.m3_cover;
    c.music_sources = match p.music_sources {
        MusicSources::Both => "both",
        MusicSources::SoundCloud => "sc",
        MusicSources::YouTube => "yt",
    }
    .into();
    let np = &mut c.now_playing;
    np.cover = if p.np_cover == NpCover::Shaped { "shaped" } else { "large" }.into();
    np.tint = p.np_tint;
    np.show_next = p.np_show_next;
    np.show_artist = p.np_show_artist;
    np.show_credits = p.np_show_credits;
    np.glow = p.np_glow;
    np.glow_intensity = n(p.np_glow_intensity);
    np.next_folded = p.np_next_folded;
    c.bar_wave = p.bar_wave;
    c.viz_opacity = n(p.viz_opacity);
    c.viz_smooth = n(p.viz_smooth);
    c.viz_sens = n(p.viz_sens);
    c.mini.pos = match p.mini_pos {
        MiniPos::TopLeft => "top-left",
        MiniPos::TopCenter => "top-center",
        MiniPos::TopRight => "top-right",
    }
    .into();
    c.mini.cover = match p.mini_cover {
        MiniCover::Square => "square",
        MiniCover::Record => "record",
        MiniCover::Wavy => "wavy",
        MiniCover::Shapes => "shapes",
    }
    .into();
    c.mini.cover_picked = p.mini_cover_picked;
    c.mini.viz = match p.mini_viz {
        MiniViz::Bars => "bars",
        MiniViz::Wave => "wave",
        MiniViz::Dots => "dots",
        MiniViz::Off => "off",
    }
    .into();
    c.mini.on_minimize = p.mini_on_minimize;
    c.perf_mode = p.perf_mode;

    let l = &mut c.look;
    l.mode = match p.theme_mode {
        ThemeMode::Dark => "dark",
        ThemeMode::Light => "light",
        ThemeMode::Auto => "auto",
    }
    .into();
    l.style = p.palette_style.clone();
    if hex_of(&l.accent) != Some(p.accent & 0xFF_FFFF) {
        l.accent = hex(p.accent);
    }
    l.intensity = n(p.intensity);
    l.brightness = n(p.brightness);
    l.highlight = p.highlight;
    l.font_scale = n(p.font_scale);
    l.radius = n(p.radius);
    l.ui_alpha = n(p.ui_alpha);
    l.text_alpha = n(p.text_alpha);
    l.noxx_blur = n(p.noxx_blur);
    l.noxx_glass = n(p.noxx_glass);
    l.noxx_glow = n(p.noxx_glow);
    l.noxx_dim = n(p.noxx_dim);
    l.noxx_layout = if p.noxx_layout == NoxxLayout::Full { "full" } else { "minimal" }.into();
    l.mesh = p.mesh;
    l.mesh_follow = p.mesh_follow;
    l.mesh_cover = p.mesh_cover;
    l.mesh_brightness = n(p.mesh_brightness).min(100);
    l.mesh_cfg = mesh_cfg_clamped(p.mesh_cfg);
    l.banners = p.banners;
    l.track_banners = p.track_banners;
    l.banner_media = p.banner_media.clone().unwrap_or_default();
    l.banner_fit = match p.banner_fit {
        Fit::Fit => "fit",
        Fit::Zoom => "zoom",
        Fit::Stretch => "stretch",
    }
    .into();
    l.banner_blur = n(p.banner_blur);
    l.banner_opacity = n(p.banner_opacity);
    l.banner_fade = n(p.banner_fade);
    l.bg_media = p.bg_media.clone().unwrap_or_default();
    l.bg_opacity = n(p.bg_opacity);
    l.bg_blur = n(p.bg_blur);
    l.cover_bg = p.cover_bg;
    l.cover_bg_brightness = n(p.cover_bg_brightness);
    l.ui_alpha_auto = p.ui_alpha_auto;
    l.clip_fx = p.clip_fx;

    c.wavy_progress = p.wavy_progress;
    c.progress_knob = p.progress_knob;
    c.progress_bg = p.progress_bg;
    c.crossfade = p.crossfade;
    c.search_artists = p.search_artists;
    c.show_local = p.show_local;
    c.likes_src = p.likes_src.key().into();
    c.pause_on_unplug = p.pause_on_unplug;
    c.keep_awake = p.keep_awake;
    if blocked_from(&c.blocked) != p.blocked {
        c.blocked = blocked_to(&p.blocked, &c.blocked);
    }

    let ly = &mut c.lyrics;
    ly.tr = p.lyrics_translate;
    ly.tr_lang = p.lyrics_lang.clone();
    ly.tr_auto = p.lyrics_auto_translate;
    ly.ease = match p.lyrics_ease {
        LyricsEase::InOut => "inout",
        LyricsEase::Quad => "quad",
        LyricsEase::Sine => "sine",
        LyricsEase::OutQuart => "out",
        LyricsEase::OutSine => "outsine",
        LyricsEase::Expo => "expo",
        LyricsEase::Linear => "linear",
    }
    .into();
    ly.speed = p.lyrics_speed;
    ly.word_style = if p.lyrics_word_style == WordStyle::Words { "words" } else { "gradient" }.into();
    ly.tight = p.lyrics_tight;
    ly.online = p.lyrics_online;
    ly.karaoke = p.lyrics_karaoke;
    ly.autoscroll = p.lyrics_autoscroll;
    ly.sweep = p.lyrics_sweep;
    ly.tab = if p.lyrics_tab_next { "next" } else { "lyrics" }.into();
    ly.tvk_viz = p.tvk_viz;
    ly.tvk_viz_lyrics = p.tvk_viz_lyrics;
    ly.offset = p.lyrics_offset_ms as f64 / 1000.0;
    ly.offsets = p.lyrics_offsets.iter().map(|(k, v)| (k.clone(), *v as f64 / 1000.0)).collect();

    c.album_version = p.album_version;
    c.discord_rpc = p.discord_rpc;
    c.song_cache = p.song_cache;
    c.auto_likes = p.auto_likes;
    c.auto_likes_max = p.auto_likes_max;
    c.settings_cat = p.settings_tab.clone();
    c.albums = p.albums_in_search;
    c.home_ambient = p.home_ambient;
    c.my_wave = p.my_wave;
    c.jump_back = p.jump_back;
    c.reduce_motion = p.reduce_motion;
    c.updates.auto = p.updates_auto;

    // Sound (fx.*). The values are always written; `persist` decides if they come back.
    let s = &p.sound;
    let fx = &mut c.fx;
    fx.persist = s.persist;
    fx.smooth = s.smooth_presets;
    fx.norm = s.normalize;
    fx.hq_on = s.enhancer_on;
    fx.hq.engine = s.enhancer.label().to_string();
    fx.hq.vocal = s.vocal;
    fx.hq.air = s.air;
    fx.hq.bass = s.bass;
    let a = &mut fx.audio;
    a.eq.low = s.tone[0];
    a.eq.mid = s.tone[1];
    a.eq.high = s.tone[2];
    a.eq_bands = s.bands;
    a.distortion = s.distortion;
    a.echo = s.echo;
    a.reverb = s.reverb;
    a.speed = s.speed;
    a.speed_pitch = s.speed_pitch;
    a.pitch = s.pitch;
    a.volume = s.gain;
    fx.active = preset_id(&s.preset);
    fx.presets = p
        .sound_presets
        .iter()
        .map(|x| cp::FxPreset { id: x.id.clone(), name: x.name.clone(), settings: audio_of_sound(&x.sound) })
        .collect();

    // Shortcuts: only the ones changed from the defaults are stored (empty = defaults).
    let known: Vec<String> = Shortcut::ALL.iter().map(|s| action_id(*s)).collect();
    c.keys.retain(|k, _| !known.contains(k));
    for sc in Shortcut::ALL {
        let Some(list) = p.keys.get(&sc) else { continue };
        let default: Vec<String> = sc.default_keys().iter().map(|k| k.to_string()).collect();
        if *list != default {
            c.keys.insert(action_id(sc), list.iter().map(|k| gpui_to_web(k)).collect());
        }
    }
    c.global_keys.retain(|k, _| !known.contains(k));
    for (sc, k) in &p.global_keys {
        if !k.trim().is_empty() {
            c.global_keys.insert(action_id(*sc), k.clone());
        }
    }
}

// ------------------------------------------------------------------ load / save

/// Runs a core call from the UI thread, waiting at most 2 s.
fn block<T>(core: &Core, f: impl Future<Output = anyhow::Result<T>>) -> Option<T> {
    match core.rt.block_on(async { tokio::time::timeout(Duration::from_secs(2), f).await }) {
        Ok(Ok(v)) => Some(v),
        Ok(Err(e)) => {
            log::warn!("prefs: {e:#}");
            None
        }
        Err(_) => {
            log::warn!("prefs: core call timed out");
            None
        }
    }
}

/// The GPUI prefs at startup.
pub fn load(core: &Arc<Core>) -> Prefs {
    let only = read_gpui_only(core.data_dir());
    let mut p = to_gpui(&core.prefs().get(), &core.settings().get(), &only);
    // Discord keeps its own on/off (discord.json); the Rust side is what runs.
    p.discord_rpc = core.discord().status().enabled;
    if let Some(list) = block(core, core.audiocache().list()) {
        p.cache_limit_gb = ((list.limit as f64 / GB) * 10.0).round() as f32 / 10.0;
    }
    if let Some(f) = block(core, core.downloads().folder(None)) {
        p.download_folder = f.custom.then_some(f.folder);
    }
    if let Some(l) = block(core, core.localfiles().list()) {
        p.music_folder = l.folders.first().cloned();
        p.local_folders = l.folders;
    }
    p
}

/// Saves prefs and applies what changed since the last save.
#[derive(Default)]
pub struct Saver {
    last: Mutex<Option<Prefs>>,
}

impl Saver {
    /// Remembers the prefs the app started with (nothing to apply yet).
    pub fn started(&self, p: &Prefs) {
        *self.last.lock().unwrap() = Some(p.clone());
    }

    pub fn save(
        &self,
        core: &Arc<Core>,
        engine: Option<&noxx_audio::Engine>,
        events: &flume::Sender<crate::app_state::BackendEvent>,
        p: &Prefs,
    ) {
        let prev = self.last.lock().unwrap().replace(p.clone()).unwrap_or_else(|| p.clone());
        core.prefs().update(|c| apply(p, c));
        // settings.json (each key written only when it changed).
        let s = core.settings().get();
        for (key, now, was) in [
            (SettingKey::TrayOnClose, p.tray_on_close, s.tray_on_close),
            (SettingKey::MediaKeys, p.media_keys, s.media_keys),
            (SettingKey::MultiInstance, p.multi_instance, s.multi_instance),
        ] {
            if now != was {
                core.settings().set(key, now);
            }
        }
        if GpuiOnly::of(p) != GpuiOnly::of(&prev) {
            write_gpui_only(core.data_dir(), &GpuiOnly::of(p));
        }
        if (p.start_with_windows, p.start_in_tray) != (prev.start_with_windows, prev.start_in_tray) {
            if let Err(e) = crate::system::autostart::set(p.start_with_windows, p.start_in_tray) {
                log::warn!("autostart: {e}");
            }
        }
        if let Some(e) = engine {
            if p.output_device != prev.output_device {
                e.set_output_device(p.output_device.clone());
            }
            if p.crossfade != prev.crossfade {
                e.set_crossfade(p.crossfade);
            }
            if p.pause_on_unplug != prev.pause_on_unplug {
                e.set_pause_on_unplug(p.pause_on_unplug);
            }
        }
        let rt = &core.rt;
        if p.discord_rpc != prev.discord_rpc {
            let (c, on) = (core.clone(), p.discord_rpc);
            rt.spawn(async move {
                if let Err(e) = c.discord().set_enabled(on).await {
                    log::warn!("discord: {e:#}");
                }
            });
        }
        if p.cache_limit_gb != prev.cache_limit_gb {
            let (c, bytes) = (core.clone(), (p.cache_limit_gb as f64 * GB) as u64);
            rt.spawn(async move {
                if let Err(e) = c.audiocache().set_limit(bytes).await {
                    log::warn!("cache limit: {e:#}");
                }
            });
        }
        if p.download_folder != prev.download_folder {
            let (c, tx, folder) = (core.clone(), events.clone(), p.download_folder.clone().unwrap_or_default());
            rt.spawn(async move {
                if let Err(e) = c.downloads().folder(Some(&folder)).await {
                    let _ = tx.send(crate::app_state::BackendEvent::ToastError(format!("Download folder: {e:#}")));
                }
            });
        }
        let added: Vec<String> = p.local_folders.iter().filter(|f| !prev.local_folders.contains(f)).cloned().collect();
        let removed: Vec<String> = prev.local_folders.iter().filter(|f| !p.local_folders.contains(f)).cloned().collect();
        if !added.is_empty() || !removed.is_empty() {
            let (c, tx) = (core.clone(), events.clone());
            rt.spawn(async move {
                let mut r = Ok(());
                for f in &removed {
                    if let Err(e) = c.localfiles().remove(f).await {
                        r = Err(e);
                    }
                }
                if !added.is_empty() {
                    if let Err(e) = c.localfiles().add(&added, &[]).await {
                        r = Err(e);
                    }
                }
                if let Err(e) = r {
                    let _ = tx.send(crate::app_state::BackendEvent::ToastError(format!("My files: {e:#}")));
                }
                let _ = tx.send(crate::app_state::BackendEvent::LibraryChanged);
            });
        }
    }
}

// ------------------------------------------------------------------ player state

/// A play session to bring back at startup (the queue, paused where it was).
#[derive(Clone, Debug, Default)]
pub struct SavedSession {
    /// In play order.
    pub tracks: Vec<TrackRow>,
    pub pos: usize,
    pub current: TrackRow,
    pub user_queue: Vec<TrackRow>,
    pub at_ms: u64,
}

/// What the player had at the last exit.
#[derive(Clone, Debug, Default)]
pub struct SavedPlayer {
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub recent_searches: Vec<String>,
    pub session: Option<SavedSession>,
}

impl SavedPlayer {
    /// Puts the saved state into a fresh player; true when a session came back (its song is
    /// shown paused and loads on the first play, like app.js `restoreSession`).
    pub fn apply(&self, p: &mut PlayerState) -> bool {
        p.volume = self.volume;
        p.last_volume = if self.volume > 0.0 { self.volume } else { 80.0 };
        p.shuffle = self.shuffle;
        p.repeat = self.repeat;
        let Some(s) = &self.session else { return false };
        // The saved list is already in play order: shuffle is not applied again.
        p.queue = s.tracks.clone();
        p.order = (0..p.queue.len()).collect();
        p.queue_pos = s.pos;
        p.user_queue = s.user_queue.clone();
        p.current = Some(s.current.clone());
        p.duration_ms = s.current.duration_ms;
        p.position_ms = s.at_ms;
        p.position_at = Instant::now();
        p.playing = false;
        p.loading = false;
        true
    }
}

fn repeat_of(r: cp::Repeat) -> Repeat {
    match r {
        cp::Repeat::Off => Repeat::Off,
        cp::Repeat::All => Repeat::All,
        cp::Repeat::One => Repeat::One,
    }
}

fn repeat_to(r: Repeat) -> cp::Repeat {
    match r {
        Repeat::Off => cp::Repeat::Off,
        Repeat::All => cp::Repeat::All,
        Repeat::One => cp::Repeat::One,
    }
}

/// The saved player; `rows` turns core tracks into rows (and remembers them).
pub fn restore(c: &cp::Prefs, rows: impl Fn(&[Track]) -> Vec<TrackRow>) -> SavedPlayer {
    let session = c
        .session
        .as_ref()
        .filter(|_| c.resume_session)
        .filter(|s| s.v == 1 || s.v == 0)
        .and_then(|s| {
            let current = rows(std::slice::from_ref(s.current.as_ref()?)).pop()?;
            let tracks = rows(&s.tracks);
            // app.js: pos is clamped to the list (-1 = before the first).
            let mut pos = s.pos.min(tracks.len().saturating_sub(1));
            if tracks.get(pos).map(|t| &t.key) != Some(&current.key) {
                if let Some(i) = tracks.iter().position(|t| t.key == current.key) {
                    pos = i;
                }
            }
            Some(SavedSession {
                tracks,
                pos,
                user_queue: rows(&s.user_queue),
                at_ms: (s.resume_at() * 1000.0) as u64,
                current,
            })
        });
    SavedPlayer {
        volume: c.volume.min(100) as f32,
        shuffle: c.shuffle,
        repeat: repeat_of(c.repeat),
        recent_searches: if c.search_history_on { c.search_history.clone() } else { Vec::new() },
        session,
    }
}

/// The session the player holds now (`track` maps a row back to its core track).
pub fn session_of(p: &PlayerState, at_ms: u64, track: impl Fn(&TrackRow) -> Track) -> Option<cp::Session> {
    let current = p.current.as_ref()?;
    let order: Vec<Track> = p.order.iter().filter_map(|&i| p.queue.get(i)).map(&track).collect();
    let user: Vec<Track> = p.user_queue.iter().map(&track).collect();
    let pos = p.queue_pos.min(order.len().saturating_sub(1));
    Some(cp::Session::from_queue(&order, pos, Some(track(current)), &user, at_ms as f64 / 1000.0))
}

/// Cheap fingerprint of the queue (the session is written again when it changes).
fn queue_sig(p: &PlayerState) -> (Option<String>, usize, usize, usize, Option<usize>, Option<String>, bool) {
    (
        p.current.as_ref().map(|t| t.key.clone()),
        p.queue.len(),
        p.queue_pos,
        p.user_queue.len(),
        p.order.get(p.queue_pos + 1).copied(),
        p.user_queue.first().map(|t| t.key.clone()),
        p.shuffle,
    )
}

/// Maps rows to core tracks (the backend's remembered tracks).
pub type TrackOf = Arc<dyn Fn(&TrackRow) -> Track + Send + Sync>;

#[derive(Default)]
struct Last {
    started: bool,
    volume: f32,
    shuffle: bool,
    repeat: Repeat,
    recent: Vec<String>,
    queue: Option<(Option<String>, usize, usize, usize, Option<usize>, Option<String>, bool)>,
    playing: bool,
    pos_saved: Option<Instant>,
    /// Discord: (key, playing) last shown, and where the song should be by now.
    discord: Option<(Option<String>, bool)>,
    discord_at: Option<(Instant, u64)>,
}

fn presence(t: &TrackRow, playing: bool, pos_ms: u64, dur_ms: u64) -> noxx_core::DiscordPresence {
    noxx_core::DiscordPresence {
        title: t.title.clone(),
        artist: t.artist.clone(),
        artwork: t.artwork.clone().unwrap_or_default(),
        url: t.url.clone().unwrap_or_default(),
        source: t.source.key().to_string(),
        duration: dur_ms as f64 / 1000.0,
        position: pos_ms as f64 / 1000.0,
        paused: !playing,
    }
}

/// Keeps `prefs.json` in step with the player (volume, shuffle, repeat, recent searches,
/// queue and position) and shows the song on Discord. Call once the window is open.
pub fn wire(state: gpui_kit::Entity<AppState>, core: Arc<Core>, track: TrackOf, cx: &mut gpui_kit::App) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let last = Rc::new(RefCell::new(Last::default()));
    {
        let (core, track, last) = (core.clone(), track.clone(), last.clone());
        cx.observe(&state, move |state, cx| {
            let s = state.read(cx);
            sync(&core, &track, &mut last.borrow_mut(), s);
        })
        .detach();
    }
    // Initial values (the observer only runs on changes).
    sync(&core, &track, &mut last.borrow_mut(), state.read(cx));
    cx.on_app_quit(move |cx| {
        let s = state.read(cx);
        if s.prefs.resume_session {
            let at = s.player.position_now();
            if let Some(sess) = session_of(&s.player, at, |r| track(r)) {
                core.prefs().update(|c| c.session = Some(sess));
            }
        }
        core.prefs().save_now();
        async {}
    })
    .detach();
}

fn sync(core: &Arc<Core>, track: &TrackOf, last: &mut Last, s: &AppState) {
    let p = &s.player;
    let first = !last.started;
    last.started = true;
    // ---- volume, shuffle, repeat, recent searches
    let recent_changed = last.recent != s.recent_searches;
    if !first && (p.volume != last.volume || p.shuffle != last.shuffle || p.repeat != last.repeat || recent_changed) {
        let (vol, shuffle, repeat) = (p.volume.round().clamp(0.0, 100.0) as u8, p.shuffle, repeat_to(p.repeat));
        let recent = s.recent_searches.clone();
        core.prefs().update(|c| {
            c.volume = vol;
            c.shuffle = shuffle;
            c.repeat = repeat;
            if recent_changed && c.search_history_on {
                c.search_history = recent;
            }
        });
    }
    last.volume = p.volume;
    last.shuffle = p.shuffle;
    last.repeat = p.repeat;
    if recent_changed {
        last.recent = s.recent_searches.clone();
    }

    // ---- session: the queue when it changes, the position every 5 s and on pause
    if s.prefs.resume_session {
        let sig = queue_sig(p);
        let pos_due = p.current.is_some()
            && ((p.playing && last.pos_saved.is_none_or(|t| t.elapsed() >= POSITION_EVERY)) || p.playing != last.playing);
        if last.queue.as_ref() != Some(&sig) {
            last.queue = Some(sig);
            if !first {
                let sess = session_of(p, p.position_now(), |r| track(r));
                core.prefs().update(|c| c.session = sess);
            }
            last.pos_saved = Some(Instant::now());
        } else if pos_due {
            let at = p.position_now() as f64 / 1000.0;
            core.prefs().update(|c| {
                if let Some(sess) = &mut c.session {
                    sess.at = at;
                }
            });
            last.pos_saved = Some(Instant::now());
        }
    }

    // ---- Discord: on song change, play / pause, and seeks
    let key = p.current.as_ref().map(|t| t.key.clone());
    let showing_ok = last.discord.as_ref() == Some(&(key.clone(), p.playing));
    let now_ms = p.position_now();
    let jumped = p.playing
        && last
            .discord_at
            .is_some_and(|(at, ms)| (ms + at.elapsed().as_millis() as u64).abs_diff(now_ms) > 3_000);
    // Paused-but-restored songs aren't shown until they play.
    let show = s.prefs.discord_rpc && (!showing_ok || jumped) && !(first && !p.playing);
    if show {
        last.discord = Some((key, p.playing));
        last.discord_at = Some((Instant::now(), now_ms));
        let c = core.clone();
        match &p.current {
            Some(t) => {
                let pr = presence(t, p.playing, now_ms, p.duration_ms.max(t.duration_ms));
                core.rt.spawn(async move {
                    let _ = c.discord().update(&pr).await;
                });
            }
            None => {
                core.rt.spawn(async move {
                    let _ = c.discord().clear().await;
                });
            }
        }
    } else if !p.playing {
        last.discord_at = None;
    }
    last.playing = p.playing;
}

// ------------------------------------------------------------------ storage / tools / updates

/// Song cache and other cached data.
#[derive(Clone, Debug, Default)]
pub struct CacheInfo {
    pub songs: usize,
    pub song_bytes: u64,
    pub limit_bytes: u64,
    /// Lyrics cache and partial downloads.
    pub other_bytes: u64,
}

/// yt-dlp: installed, downloading, failed.
#[derive(Clone, Debug, Default)]
pub struct ToolsInfo {
    pub ytdlp: Option<String>,
    pub downloading: bool,
    pub percent: u32,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct UpdateCheck {
    pub available: bool,
    pub version: Option<String>,
    pub current: String,
    /// Can't update itself: point to the download page.
    pub manual: bool,
}

fn task<T: Send + 'static>(core: &Arc<Core>, f: impl Future<Output = anyhow::Result<T>> + Send + 'static) -> Fut<T> {
    let h = core.rt.spawn(f);
    Box::pin(async move { h.await.map_err(|e| anyhow::anyhow!("task failed: {e}"))? })
}

pub fn cache_info(core: &Arc<Core>, clear: bool) -> Fut<CacheInfo> {
    let c = core.clone();
    task(core, async move {
        let (list, other) = if clear {
            (c.audiocache().clear().await?, c.settings().clear_cache().await)
        } else {
            (c.audiocache().list().await?, c.settings().cache_size().await)
        };
        Ok(CacheInfo { songs: list.count, song_bytes: list.bytes, limit_bytes: list.limit, other_bytes: other.audio })
    })
}

fn tools_of(v: &Value) -> ToolsInfo {
    ToolsInfo {
        ytdlp: v["ytdlp"].as_str().and_then(opt),
        downloading: v["status"] == "downloading",
        percent: v["percent"].as_u64().unwrap_or(0) as u32,
        error: v["error"].as_str().and_then(opt),
    }
}

pub fn ytdlp(core: &Arc<Core>, install: bool) -> Fut<ToolsInfo> {
    let c = core.clone();
    task(core, async move {
        let v = if install { c.youtube().install_ytdlp().await? } else { c.youtube().tools().await? };
        Ok(tools_of(&v))
    })
}

pub fn rescan_local(core: &Arc<Core>) -> Fut<()> {
    let c = core.clone();
    task(core, async move { c.localfiles().rescan().await.map(|_| ()) })
}

pub fn check_update(core: &Arc<Core>) -> Fut<UpdateCheck> {
    let c = core.clone();
    task(core, async move {
        let u = c.updater().check().await?;
        let _ = c.prefs().update(|p| {
            p.updates.last_check = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        });
        Ok(UpdateCheck { available: u.available, version: u.version, current: u.current, manual: u.manual })
    })
}

pub fn download_update(core: &Arc<Core>) -> Fut<std::path::PathBuf> {
    let c = core.clone();
    task(core, async move { Ok(c.updater().download().await?.0) })
}

/// Hands over to a downloaded update: Windows runs the installer the way Tauri's updater
/// did (`/P /UPDATE /R`: passive, keep shortcuts, start noxx again); an AppImage is
/// replaced in place and started. The caller quits right after.
pub fn launch_update(path: &std::path::Path) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new(path).args(["/P", "/UPDATE", "/R"]).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let target = std::env::var_os("APPIMAGE").ok_or_else(|| anyhow::anyhow!("not running from an AppImage"))?;
        let target = std::path::PathBuf::from(target);
        let tmp = target.with_extension("new");
        std::fs::copy(path, &tmp)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&tmp, &target)?;
        std::process::Command::new(&target).spawn()?;
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = path;
        Err(anyhow::anyhow!("updates install from the download page here"))
    }
}

/// What Settings shows about storage, tools, updates and devices (filled on demand).
#[derive(Clone, Debug, Default)]
pub struct SysInfo {
    /// Read once since Settings opened.
    pub loaded: bool,
    pub cache: Option<CacheInfo>,
    pub tools: Option<ToolsInfo>,
    pub update: Option<UpdateCheck>,
    pub checking_update: bool,
    /// Downloading the update ("Update now").
    pub installing_update: bool,
    pub devices: Vec<String>,
}

impl AppState {
    fn sys_task<T: Send + 'static>(
        &self,
        fut: Fut<T>,
        cx: &mut gpui_kit::Context<Self>,
        apply: impl FnOnce(&mut Self, anyhow::Result<T>, &mut gpui_kit::Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let r = fut.await;
            let _ = this.update(cx, |s, cx| {
                apply(s, r, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads cache sizes, yt-dlp status and the output devices (Settings opened).
    pub fn refresh_sys(&mut self, cx: &mut gpui_kit::Context<Self>) {
        self.sys.loaded = true;
        let f = self.backend().output_devices();
        self.sys_task(f, cx, |s, r, _| {
            if let Ok(d) = r {
                s.sys.devices = d;
            }
        });
        self.load_cache_info(false, cx);
        let f = self.backend().ytdlp(false);
        self.sys_task(f, cx, |s, r, _| {
            if let Ok(t) = r {
                s.sys.tools = Some(t);
            }
        });
    }

    /// Cache numbers; `clear` empties the song cache and the other caches first.
    pub fn load_cache_info(&mut self, clear: bool, cx: &mut gpui_kit::Context<Self>) {
        let f = self.backend().cache_info(clear);
        self.sys_task(f, cx, move |s, r, cx| match r {
            Ok(c) => {
                s.sys.cache = Some(c);
                if clear {
                    s.toast("Cache cleared", cx);
                }
            }
            Err(e) if clear => s.toast_err(format!("Couldn't clear the cache: {e:#}"), cx),
            Err(_) => {}
        });
    }

    /// Downloads yt-dlp and follows the download until it is done.
    pub fn install_ytdlp(&mut self, cx: &mut gpui_kit::Context<Self>) {
        let f = self.backend().ytdlp(true);
        self.sys_task(f, cx, |s, r, cx| match r {
            Ok(t) => {
                let busy = t.downloading;
                s.sys.tools = Some(t);
                if busy {
                    s.poll_ytdlp(cx);
                }
            }
            Err(e) => s.toast_err(format!("Couldn't get yt-dlp: {e:#}"), cx),
        });
    }

    fn poll_ytdlp(&mut self, cx: &mut gpui_kit::Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(700)).await;
            let _ = this.update(cx, |s, cx| {
                let f = s.backend().ytdlp(false);
                s.sys_task(f, cx, |s, r, cx| {
                    if let Ok(t) = r {
                        let busy = t.downloading;
                        let done = !busy && t.ytdlp.is_some() && t.error.is_none();
                        let err = t.error.clone();
                        s.sys.tools = Some(t);
                        if busy {
                            s.poll_ytdlp(cx);
                        } else if let Some(e) = err {
                            s.toast_err(format!("yt-dlp download failed: {e}"), cx);
                        } else if done {
                            s.toast("yt-dlp is ready", cx);
                        }
                    }
                });
            });
        })
        .detach();
    }

    pub fn rescan_local(&mut self, cx: &mut gpui_kit::Context<Self>) {
        self.toast("Scanning your folders…", cx);
        let f = self.backend().rescan_local();
        self.sys_task(f, cx, |s, r, cx| match r {
            Ok(()) => {
                s.toast("My files are up to date", cx);
                s.reload_library(cx);
            }
            Err(e) => s.toast_err(format!("Couldn't scan: {e:#}"), cx),
        });
    }

    pub fn check_update(&mut self, cx: &mut gpui_kit::Context<Self>) {
        if self.sys.checking_update {
            return;
        }
        self.sys.checking_update = true;
        let f = self.backend().check_update();
        self.sys_task(f, cx, |s, r, cx| {
            s.sys.checking_update = false;
            match r {
                Ok(u) => {
                    match (&u.available, &u.version) {
                        (true, Some(v)) => s.toast(format!("noxx {v} is available"), cx),
                        _ => s.toast("You have the latest noxx", cx),
                    }
                    s.sys.update = Some(u);
                }
                Err(e) => s.toast_err(format!("Couldn't check for updates: {e:#}"), cx),
            }
        });
    }

    /// The start-up check: silent unless there is something new.
    pub fn check_update_quietly(&mut self, cx: &mut gpui_kit::Context<Self>) {
        // The updater downloads desktop installers; Android updates come as an APK.
        if cfg!(target_os = "android") || self.sys.checking_update {
            return;
        }
        self.sys.checking_update = true;
        let f = self.backend().check_update();
        self.sys_task(f, cx, |s, r, cx| {
            s.sys.checking_update = false;
            if let Ok(u) = r {
                if let (true, Some(v)) = (u.available, &u.version) {
                    s.toast(format!("noxx {v} is available. Settings › About › Update now"), cx);
                }
                s.sys.update = Some(u);
            }
        });
    }

    /// "Update now": download and verify, then start the installer and quit.
    pub fn install_update(&mut self, cx: &mut gpui_kit::Context<Self>) {
        if self.sys.installing_update {
            return;
        }
        self.sys.installing_update = true;
        self.toast("Downloading the update…", cx);
        let f = self.backend().download_update();
        self.sys_task(f, cx, |s, r, cx| {
            s.sys.installing_update = false;
            match r.and_then(|p| launch_update(&p)) {
                Ok(()) => cx.quit(),
                Err(e) => s.toast_err(format!("Couldn't update: {e:#}"), cx),
            }
        });
    }
}

/// "1.4 GB" / "320 MB".
pub fn fmt_bytes(b: u64) -> String {
    let b = b as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.0} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB", b / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tr(id: &str, dur: u64) -> Track {
        serde_json::from_value(json!({ "id": id, "title": format!("t{id}"), "artist": "a", "duration": dur, "artwork": "", "url": "" })).unwrap()
    }

    fn row_of(t: &Track) -> TrackRow {
        TrackRow { key: key_of_id(&t.id), title: t.title.clone(), artist: t.artist.clone(), duration_ms: t.duration * 1000, ..Default::default() }
    }

    #[test]
    fn defaults_match() {
        // An empty prefs.json gives the GPUI defaults (sound, keys and all).
        let p = to_gpui(&cp::Prefs::default(), &Settings::default(), &GpuiOnly::default());
        let d = Prefs::default();
        assert_eq!(p.sound, d.sound);
        assert_eq!(p.keys, d.keys);
        assert_eq!((p.autoplay, p.resume_session, p.crossfade, p.rail), (d.autoplay, d.resume_session, d.crossfade, d.rail));
        assert_eq!((p.noxx_layout, p.theme_mode, p.lyrics_ease), (d.noxx_layout, d.theme_mode, d.lyrics_ease));
    }

    #[test]
    fn mini_cover_from_any_file() {
        let read = |mini: &str| {
            let c: cp::Prefs = serde_json::from_str(&format!(r#"{{"mini":{mini}}}"#)).unwrap();
            let p = to_gpui(&c, &Settings::default(), &GpuiOnly::default());
            (p.mini_cover, p.mini_cover_picked)
        };
        // Files from before the choice, without it, and with a value this version doesn't know.
        assert_eq!(read(r#"{"cover":"record"}"#), (MiniCover::Record, false));
        assert_eq!(read(r#"{"cover":"wavy"}"#), (MiniCover::Wavy, false));
        assert_eq!(read("{}"), (MiniCover::Record, false));
        assert_eq!(read(r#"{"cover":"hologram"}"#), (MiniCover::Record, false));
        for (v, _) in MiniCover::ALL {
            let mut p = to_gpui(&cp::Prefs::default(), &Settings::default(), &GpuiOnly::default());
            (p.mini_cover, p.mini_cover_picked) = (v, true);
            let mut c = cp::Prefs::default();
            apply(&p, &mut c);
            let p = to_gpui(&c, &Settings::default(), &GpuiOnly::default());
            assert_eq!((p.mini_cover, p.mini_cover_picked), (v, true));
        }
    }

    #[test]
    fn every_setting_round_trips() {
        let mut p = to_gpui(&cp::Prefs::default(), &Settings::default(), &GpuiOnly::default());
        p.ui_scale = 115.0;
        p.search_pos = SearchPos::Left;
        p.autoplay = false;
        p.resume_session = false;
        p.rail = RailMode::Wide;
        p.rail_wide_width = 350.0;
        p.music_sources = MusicSources::YouTube;
        p.np_cover = NpCover::Shaped;
        p.mini_viz = MiniViz::Dots;
        p.theme_mode = ThemeMode::Light;
        p.accent = 0x7AA7FF;
        p.intensity = 70.0;
        p.noxx_layout = NoxxLayout::Full;
        p.banner_fit = Fit::Stretch;
        p.bg_media = Some("C:/bg.png".into());
        p.crossfade = 7.0;
        p.lyrics_ease = LyricsEase::OutQuart;
        p.lyrics_offset_ms = -750;
        p.lyrics_offsets.insert("sc:1".into(), 250);
        p.discord_rpc = false;
        p.song_cache = false;
        p.updates_auto = false;
        p.blocked = vec![
            Blocked::Song { key: "sc:5".into(), title: "Song".into(), artist: "X".into() },
            Blocked::Artist { name: "Nickelback".into() },
        ];
        p.sound.persist = true;
        p.sound.apply_preset("slowed");
        p.sound.bands[2] = 3.0;
        p.sound.enhancer_on = true;
        p.sound.enhancer = Enhancer::Fyro11;
        p.keys.insert(Shortcut::Like, vec!["ctrl-shift-l".into()]);
        p.global_keys.insert(Shortcut::PlayPause, "Ctrl+Alt+P".into());
        let mut c = cp::Prefs::default();
        apply(&p, &mut c);
        assert_eq!(c.keys["like"], ["Ctrl+Shift+L"]);
        assert!(!c.keys.contains_key("playPause"), "defaults are not stored");
        assert_eq!(c.fx.active, "p_slowed");
        assert_eq!(c.look.accent, "#7AA7FF");
        assert_eq!(c.lyrics.ease, "out");
        assert_eq!(c.blocked[0]["kind"], "artist", "newest first in prefs.json");
        assert_eq!(c.blocked[1]["id"], "5");
        // Through the file and back.
        let c: cp::Prefs = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        let back = to_gpui(&c, &Settings::default(), &GpuiOnly::default());
        let mut want = p.clone();
        want.discord_rpc = false;
        assert_eq!(back, want);
        // Without "Save sound settings" the sound starts at the defaults (norm and smooth stay).
        let mut c2 = c.clone();
        c2.fx.persist = false;
        c2.fx.norm = true;
        let s = to_gpui(&c2, &Settings::default(), &GpuiOnly::default()).sound;
        assert!(s.is_default() == false && s.normalize && s.speed_pitch == 1.0 && s.bands == [0.0; 10]);
    }

    #[test]
    fn tauri_values_load() {
        let c: cp::Prefs = serde_json::from_value(json!({
            "volume": 42, "shuffle": true, "repeat": "all", "crossfade": 6,
            "railWidth": 80, "musicSources": "sc", "searchHistory": ["a", "b"],
            "look": { "accent": "#F5B83D", "mode": "auto", "noxxLayout": "full" },
            "lyrics": { "ease": "expo", "offset": 0.5, "offsets": { "yt:x": -1.25 } },
            "fx": { "persist": true, "audio": { "speed": 1.35 }, "active": "p_speedup", "hq": { "engine": "glyphs-7B" } },
            "keys": { "next": ["Ctrl+PageDown"] },
            "blocked": [{ "kind": "artist", "key": "foo bar", "name": "Foo Bar", "at": 1 },
                        { "kind": "song", "id": "yt:abc", "key": "a|b", "title": "B", "artist": "A", "at": 0 }],
            "someFutureKey": 1,
        }))
        .unwrap();
        let p = to_gpui(&c, &Settings { tray_on_close: false, ..Settings::default() }, &GpuiOnly { output_device: Some("Speakers".into()), ..Default::default() });
        assert_eq!(p.rail, RailMode::Icons);
        assert_eq!(p.music_sources, MusicSources::SoundCloud);
        assert_eq!(p.accent, 0xF5B83D);
        assert_eq!(p.theme_mode, ThemeMode::Auto);
        assert_eq!(p.lyrics_ease, LyricsEase::Expo);
        assert_eq!(p.lyrics_offset_ms, 500);
        assert_eq!(p.lyrics_offsets["yt:x"], -1250);
        assert_eq!((p.sound.speed, p.sound.preset.as_str(), p.sound.enhancer), (1.35, "speedup", Enhancer::Glyphs7B));
        assert_eq!(p.keys[&Shortcut::Next], ["ctrl-pagedown"]);
        assert!(!p.tray_on_close);
        assert_eq!(p.output_device.as_deref(), Some("Speakers"));
        assert_eq!(p.blocked[0], Blocked::Song { key: "yt:abc".into(), title: "B".into(), artist: "A".into() });
        assert_eq!(p.blocked[1], Blocked::Artist { name: "Foo Bar".into() });
        // Writing back keeps the old entries (and their "at") and unknown keys.
        let mut c2 = c.clone();
        apply(&p, &mut c2);
        assert_eq!(c2.blocked, c.blocked);
        assert_eq!(c2.extra["someFutureKey"], 1);
        assert_eq!(c2.rail_width, 80);
        let sp = restore(&c, |l| l.iter().map(row_of).collect());
        assert_eq!((sp.volume, sp.shuffle, sp.repeat), (42.0, true, Repeat::All));
        assert_eq!(sp.recent_searches, ["a", "b"]);
    }

    #[test]
    fn keys_convert_both_ways() {
        for (web, g) in [("Space", "space"), ("Ctrl+ArrowRight", "ctrl-right"), ("Alt+ArrowLeft", "alt-left"), ("M", "m"), ("/", "/"), ("Ctrl+F", "ctrl-f"), ("Ctrl+Shift+F5", "ctrl-shift-f5")] {
            assert_eq!(web_to_gpui(web), g);
            assert_eq!(gpui_to_web(g), web);
        }
        assert_eq!(action_id(Shortcut::PlayPause), "playPause");
        assert_eq!(action_id(Shortcut::SeekFwd), "seekFwd");
        assert_eq!(song_key("Daft Punk - One More Time (Radio Edit)", "x"), "daft punk|one more time");
    }

    #[test]
    fn session_round_trip() {
        let all: Vec<Track> = (0..30).map(|i| tr(&i.to_string(), 200)).collect();
        let mut p = PlayerState { queue: all.iter().map(row_of).collect(), shuffle: true, ..Default::default() };
        p.build_order(25);
        p.queue_pos = 3;
        p.current = Some(p.queue[p.order[3]].clone());
        p.user_queue = vec![row_of(&tr("99", 100))];
        let back = |r: &TrackRow| tr(&id_of_key(&r.key), r.duration_ms / 1000);
        let sess = session_of(&p, 61_500, back).unwrap();
        assert_eq!(sess.at, 61.5);
        let c = cp::Prefs { session: Some(sess), ..Default::default() };
        let c: cp::Prefs = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        let sp = restore(&c, |l| l.iter().map(row_of).collect()).session.expect("session");
        // In play order, the current song at `pos`, paused where it was.
        let order: Vec<String> = p.order.iter().map(|&i| p.queue[i].key.clone()).collect();
        assert_eq!(sp.tracks.iter().map(|t| t.key.clone()).collect::<Vec<_>>(), order);
        assert_eq!(sp.tracks[sp.pos].key, p.current.as_ref().unwrap().key);
        assert_eq!(sp.current.key, p.current.as_ref().unwrap().key);
        assert_eq!(sp.user_queue[0].key, "sc:99");
        assert_eq!(sp.at_ms, 61_500);
        // Off: nothing comes back.
        let off = cp::Prefs { resume_session: false, ..c.clone() };
        assert!(restore(&off, |l| l.iter().map(row_of).collect()).session.is_none());
        // Turning it off forgets the session (app.js).
        let mut c3 = c.clone();
        let mut g = to_gpui(&c3, &Settings::default(), &GpuiOnly::default());
        g.resume_session = false;
        apply(&g, &mut c3);
        assert!(c3.session.is_none());
    }

    /// The real core on a temp data folder (no network, no window, no sound): settings made
    /// in the GPUI app land in prefs.json / settings.json / gpui-prefs.json and come back.
    #[test]
    fn core_files_round_trip() {
        let dir = std::env::temp_dir().join(format!("noxx-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("prefs.json"), r##"{"volume":33,"look":{"accent":"#56C5C5"},"lyricsOffset":1}"##).unwrap();
        let core = Core::start_quiet(noxx_core::Paths::at(dir.clone(), false)).expect("core");
        let mut p = load(&core);
        assert_eq!(p.accent, 0x56C5C5);
        let saver = Saver::default();
        saver.started(&p);
        let (tx, rx) = flume::unbounded();
        p.tray_on_close = !p.tray_on_close;
        p.multi_instance = true;
        p.output_device = Some("Headphones".into());
        p.frame_rate = FrameRate::Fps120;
        p.cover_morph = false;
        p.cover_shape = Some(7);
        p.reduce_motion = true;
        p.cache_limit_gb = 5.0;
        saver.save(&core, None, &tx, &p);
        core.prefs().save_now();
        // The cache limit is set on the core runtime.
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(read_gpui_only(&dir).output_device.as_deref(), Some("Headphones"));
        assert_eq!(read_gpui_only(&dir).frame_rate, FrameRate::Fps120);
        assert_eq!((read_gpui_only(&dir).cover_keep, read_gpui_only(&dir).cover_shape), (true, Some(7)));
        let s = noxx_core::settings::read_settings(&dir);
        assert_eq!((s.tray_on_close, s.multi_instance), (p.tray_on_close, true));
        let file: Value = serde_json::from_slice(&std::fs::read(dir.join("prefs.json")).unwrap()).unwrap();
        assert_eq!(file["reduceMotion"], true);
        assert_eq!(file["volume"], 33, "untouched");
        assert_eq!(file["lyricsOffset"], 1, "unknown keys kept");
        let again = load(&core);
        assert_eq!(again.cache_limit_gb, 5.0);
        assert!(again.reduce_motion && again.multi_instance);
        assert!(rx.try_recv().is_err());
        core.shutdown();
        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
