//! Shaped covers and the visualizers (app.js drawCover, nowplaying.js shaped cover,
//! playbar.js bar visualizer, lyrics.js karaoke visualizer).
//!
//! The cover is clipped to one of the Material 3 shapes in [`super::shapes`] that
//! slowly morphs (and, in the player bar, turns) while a song plays. GPUI only clips
//! to rectangles, so each frame of the Tauri canvas is drawn on the CPU by
//! [`super::cover_sprite`] (anti-aliased clip, blurred shadow, dotted progress ring)
//! and shown as one image; it is only redrawn when something in it changed.
//!
//! Frames: one loop, paced like Tauri's `nextFrame` (app.js:153-163, frames land on
//! vsync on even slots): the "Animation frame rate" setting for playback motion and eases (Tauri used
//! 30 / 60 fps tiers, app.js:2618-2619; the user wants the setting to rule), never faster than the "Animation frame rate" setting, 30 in
//! performance mode, 15 while the window is in the background. A paused, hidden or
//! still app asks for no frames; the now-playing cover sleeps on a timer while it holds.

use super::NoxxApp;
use super::cover_sprite::{self as sprite, Art};
use super::shapes::{self, BarMorph, NpMorph, NpNeed};
use crate::model::Prefs;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::*;
use std::f32::consts::TAU;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// Wavy seek bar: wave phase speed (rad/s), app.js `phase += dt * 3.5`.
pub const WAVY_SPEED: f32 = 3.5;

/// Spectrum bins the engine hands over.
pub const BINS: usize = 64;


/// A shaped cover on screen: its art and the last frame drawn.
#[derive(Default)]
struct Sprite {
    /// (url, side in device px) the art was made for.
    art_for: Option<(String, u32)>,
    art: Option<Arc<Art>>,
    pending: Option<(String, u32)>,
    key: u64,
    img: Option<Arc<RenderImage>>,
}

/// A seek bar's eased state (app.js:2399-2405 `shownFrac`, `knobAnim`).
#[derive(Default, Clone, Copy)]
struct SeekAnim {
    shown: Option<f32>,
    knob: f32,
}

pub struct CoverFx {
    /// Shape history shared by every shaped cover (shapes.js:131-139, one `next`).
    picker: shapes::Picker,
    bar: BarMorph,
    np: NpMorph,
    /// The now-playing cover was drawn this render / the last one.
    np_seen: bool,
    /// Player-bar cover turn (radians).
    rot: f32,
    /// Wavy seek bar phase (rad) and whether a wavy bar asked for it last frame.
    pub wavy_phase: f32,
    wavy_run: bool,
    /// Smoothed spectrum, 0..1 (playbar.js `prev`).
    pub levels: [f32; BINS],
    playing: bool,
    /// Something on screen used the spectrum last frame.
    audio_used: bool,
    /// Frames wanted at the playback rate / the active (hover, drag) rate.
    want: bool,
    active: bool,
    /// One frame wanted at this instant (the end of the now-playing hold).
    wake: Option<Instant>,
    /// The frame already asked for.
    pending: Option<Instant>,
    /// Seconds since the last render, for exponential eases (1/30 after an idle
    /// spell, as Tauri's `animTick` starts: app.js:2609).
    dt: f32,
    /// Player-bar cover hover: target and its 160 ms ease.
    pub bar_hover: bool,
    bar_hover_t: crate::motion::Tween,
    seek: HashMap<&'static str, SeekAnim>,
    sprites: HashMap<&'static str, Sprite>,
    /// My Wave coverflow position (eases toward the focused card) and its clock.
    pub wave_pos: Option<f32>,
    wave_at: Instant,
    /// Hover over the focused My Wave card: target and eased 0..1.
    pub wave_hover: bool,
    wave_hover_t: f32,
    /// My Wave ambient light: blurred focused cover.
    pub ambient: Option<(String, Arc<RenderImage>)>,
    /// The ambient it replaced, drawn under the new one while that fades in.
    pub ambient_prev: Option<Arc<RenderImage>>,
    ambient_pending: Option<String>,
    pub ambient_seq: u64,
    /// Images replaced this render, and the ones replaced the render before
    /// (dropped once no frame on screen can use them).
    old: Vec<Arc<RenderImage>>,
    retired: Vec<Arc<RenderImage>>,
}

impl Default for CoverFx {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(7);
        let mut picker = shapes::Picker::new(seed);
        // nowplaying.js:265: the now-playing cover starts on a random shape.
        let first = (picker.rand() % shapes::count().max(1) as u64) as usize;
        CoverFx {
            picker,
            bar: BarMorph::new(),
            np: NpMorph::new(first),
            np_seen: false,
            rot: 0.0,
            wavy_phase: 0.0,
            wavy_run: false,
            levels: [0.0; BINS],
            playing: false,
            audio_used: false,
            want: false,
            active: false,
            wake: None,
            pending: None,
            dt: 1.0 / 30.0,
            bar_hover: false,
            bar_hover_t: crate::motion::Tween::settled(0.0),
            seek: HashMap::new(),
            sprites: HashMap::new(),
            wave_pos: None,
            wave_at: Instant::now(),
            wave_hover: false,
            wave_hover_t: 0.0,
            ambient: None,
            ambient_prev: None,
            ambient_pending: None,
            ambient_seq: 0,
            old: Vec::new(),
            retired: Vec::new(),
        }
    }
}

/// playbar.js vizSettings(): smoothing 0..0.95 and sensitivity 0.3..3.
pub fn viz_settings(p: &Prefs) -> (f32, f32) {
    ((p.viz_smooth / 100.0).clamp(0.0, 0.95), (p.viz_sens / 100.0).clamp(0.3, 3.0))
}

/// One smoothing step of the visualizer (`prev·s + min(1, v·sens)·(1−s)`), with `s`
/// adjusted so the result does not depend on the frame rate (riff ran it at 30 fps).
pub fn smooth_step(prev: f32, v: f32, smooth: f32, sens: f32, dt: f32) -> f32 {
    let s = smooth.powf((dt * 30.0).max(0.0));
    prev * s + (v * sens).min(1.0) * (1.0 - s)
}

/// Bar heights for the 12-bar player-bar visualizer (playbar.js: bin `2i`, at least
/// 2 px of a 24 px box with 4 px headroom).
pub fn bar_heights(levels: &[f32; BINS], bars: usize, h: f32) -> Vec<f32> {
    (0..bars).map(|i| (levels[(i * 2).min(BINS - 1)] * (h - 4.0)).max(2.0)).collect()
}

/// Karaoke visualizer: bar `i` averages bins `2i` and `2i+1`; height
/// `4 + norm^1.3 · 0.78 · usable` (lyrics.js).
pub fn tv_heights(levels: &[f32; BINS], bars: usize, h: f32) -> Vec<f32> {
    (0..bars)
        .map(|i| {
            let a = levels[(i * 2).min(BINS - 1)];
            let b = levels[(i * 2 + 1).min(BINS - 1)];
            let norm = ((a + b) / 2.0).clamp(0.0, 1.0);
            4.0 + norm.powf(1.3) * 0.78 * (h - 4.0)
        })
        .collect()
}

/// Card scale, opacity and sideways shift (in card widths) at continuous distance `d`
/// from the focused My Wave card (the coverflow, eased between its steps).
pub fn flow_at(d: f32) -> (f32, f32, f32) {
    let d = d.abs();
    let lerp = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
    if d <= 1.0 {
        (lerp(1.0, 0.72, d), lerp(1.0, 0.6, d), lerp(0.0, 0.78, d))
    } else if d <= 2.0 {
        (0.72, 0.6, lerp(0.78, 1.36, d - 1.0))
    } else {
        let t = (d - 2.0).min(1.0);
        (lerp(0.72, 0.5, t), lerp(0.6, 0.0, t), lerp(1.36, 1.8, t))
    }
}

impl CoverFx {
    /// Start of a frame: move the clocks, read the spectrum.
    pub fn begin(&mut self, dt: f32, playing: bool, prefs: &Prefs, spectrum: impl FnOnce() -> Vec<f32>) {
        // app.js:2609: dt capped at 0.1 s, one 30 fps frame after an idle spell.
        self.dt = if dt > 0.1 { 1.0 / 30.0 } else { dt.max(0.0) };
        let dt = self.dt;
        self.playing = playing;
        // Player-bar cover (app.js:2516-2520): the clock, turn and morph run while
        // playing, also with reduce motion or performance mode (Tauri only caps the
        // frame rate there).
        if prefs.m3_cover {
            let ms = if playing { dt * 1000.0 } else { 0.0 };
            if playing {
                self.rot = (self.rot + dt * shapes::BAR_SPIN) % TAU;
            }
            if prefs.cover_morph {
                self.bar.advance(ms, &mut self.picker);
            } else {
                // "Morph shaped cover" off: one shape, still turning with its ring.
                self.bar.pin(prefs.cover_shape.map(usize::from));
            }
        }
        // The now-playing cover left the screen: nothing runs until it is back.
        if !self.np_seen {
            self.np.hide();
        }
        self.np_seen = false;
        // Wavy seek bar (app.js:2427-2429): 3.5 rad/s while playing, not while
        // dragging, never with reduce motion or performance mode.
        let motion = !prefs.reduce_motion && !prefs.perf_mode;
        if self.wavy_run && playing && motion {
            self.wavy_phase = (self.wavy_phase + dt * WAVY_SPEED) % TAU;
        }
        self.wavy_run = false;
        if self.audio_used {
            let (smooth, sens) = viz_settings(prefs);
            if playing {
                let spec = spectrum();
                for (i, l) in self.levels.iter_mut().enumerate() {
                    *l = smooth_step(*l, spec.get(i).copied().unwrap_or(0.0), smooth, sens, dt);
                }
            } else {
                // lyrics.js: decays ×0.15 a frame toward rest once paused.
                let k = 0.15f32.powf(dt * 30.0);
                for l in self.levels.iter_mut() {
                    *l *= k;
                }
            }
        }
        self.audio_used = false;
        self.want = false;
        self.active = false;
        self.wake = None;
    }

    fn quiet(&self) -> bool {
        self.levels.iter().all(|l| *l < 0.003)
    }

    /// A visualizer is on screen this frame: keep frames coming while it moves.
    pub fn use_audio(&mut self) {
        self.audio_used = true;
        if self.playing || !self.quiet() {
            self.want = true;
        } else {
            self.levels = [0.0; BINS];
        }
    }

    /// A wavy seek bar is on screen: its phase moves only while playing and not
    /// being dragged.
    pub fn use_wavy(&mut self, dragging: bool) {
        if self.playing && !dragging {
            self.wavy_run = true;
            self.want = true;
        }
    }

    /// An easing UI transition is running (frames at the active rate until it settles).
    pub fn use_transition(&mut self) {
        self.active = true;
    }

    /// A seek bar's shown position and knob growth this frame (app.js:2399-2405):
    /// the position follows the target at `dt·45` (`dt·32` while dragging), the
    /// knob grows at `dt·20` while hovered or held. The knob snaps the last 2 % so
    /// the hover change is over within 200 ms.
    pub fn seek_step(&mut self, key: &'static str, target: f32, dragging: bool, hot: bool) -> (f32, f32) {
        let dt = self.dt;
        let s = self.seek.entry(key).or_default();
        let shown = match s.shown {
            Some(v) => {
                let n = v + (target - v) * (dt * if dragging { 32.0 } else { 45.0 }).min(1.0);
                if (n - target).abs() < 0.001 { target } else { n }
            }
            None => target,
        };
        let kt = if hot { 1.0 } else { 0.0 };
        let mut knob = s.knob + (kt - s.knob) * (dt * 20.0).min(1.0);
        if (knob - kt).abs() < 0.02 {
            knob = kt;
        }
        *s = SeekAnim { shown: Some(shown), knob };
        if knob != kt || dragging {
            self.active = true;
        } else if shown != target || self.playing {
            // Playback moves the bar: Tauri redraws it at 30 fps while playing.
            self.want = true;
        }
        (shown, knob)
    }

    /// Move the My Wave coverflow toward `target` (the focused card) and ease the
    /// play-button hover; both settle within ~180 ms. Returns the position to draw.
    pub fn wave_step(&mut self, target: f32, reduce_motion: bool) -> f32 {
        let now = Instant::now();
        // After an idle spell the first step is one frame, so a click still slides.
        let raw = now.duration_since(self.wave_at).as_secs_f32();
        let dt = if raw > 0.05 { 1.0 / 60.0 } else { raw };
        self.wave_at = now;
        let pos = match self.wave_pos {
            Some(p) if !reduce_motion && (p - target).abs() < 4.0 => {
                let next = p + (target - p) * (dt * 25.0).min(1.0);
                if (next - target).abs() < 0.004 { target } else { next }
            }
            _ => target,
        };
        self.wave_pos = Some(pos);
        let ht = if self.wave_hover { 1.0 } else { 0.0 };
        let step = dt / 0.16;
        self.wave_hover_t = if reduce_motion {
            ht
        } else if self.wave_hover_t < ht {
            (self.wave_hover_t + step).min(ht)
        } else {
            (self.wave_hover_t - step).max(ht)
        };
        if pos != target || self.wave_hover_t != ht {
            self.use_transition();
        }
        pos
    }

    pub fn wave_hover_t(&self) -> f32 {
        crate::motion::ease(self.wave_hover_t)
    }

}

/// Player-bar cover geometry (app.js:2471 `COVER_PX`, `COVER_CANVAS`, `RING_GAP`,
/// `RING_W`): a shape on a 120 px canvas centred on the 72 px slot (style.css:338-348).
/// Tauri's 70 px shape put the progress ring ~7 px above the 92 px bar, over the side
/// bar's bottom edge; at 62 px the ring stays inside the bar, hovered too.
pub const COVER_PX: f32 = 62.0;
pub const COVER_CANVAS: f32 = 120.0;
pub const COVER_SLOT: f32 = 72.0;
const RING_GAP: f32 = 5.0;
const RING_W: f32 = 2.4;
/// Hover: the shape grows by 8 % and lifts 2 px (Tauri: 16 % and 4 px, which left the bar).
const HOVER_GROW: f32 = 0.08;
const HOVER_LIFT: f32 = 2.0;
/// Drop shadow `#00000048`, blur 10 → 18 and offset 4 → 8 on hover (app.js:2547-2550).
const SHADOW_ALPHA: f32 = 0x48 as f32 / 255.0;
/// Right-panel shaped cover: `width: min(100%, 264px)` (nowplaying.css:38).
pub const NP_COVER_MAX: f32 = 264.0;

fn pt(x: f32, y: f32) -> Point<Pixels> {
    point(gpui_kit::px(x), gpui_kit::px(y))
}

pub(super) fn stroke_line(window: &mut Window, pts: &[(f32, f32)], width: f32, closed: bool, color: Hsla) {
    if pts.len() < 2 {
        return;
    }
    let mut p = PathBuilder::stroke(gpui_kit::px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    }));
    for (i, &(x, y)) in pts.iter().enumerate() {
        if i == 0 {
            p.move_to(pt(x, y));
        } else {
            p.line_to(pt(x, y));
        }
    }
    if closed {
        p.close();
    }
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

/// A theme colour for the sprite painter.
fn rgba(h: Hsla) -> sprite::Rgba {
    let c = Rgba::from(h);
    sprite::Rgba { r: c.r, g: c.g, b: c.b, a: c.a }
}

/// A cache key over the values a frame depends on.
fn key_of(parts: &[f32]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in parts {
        p.to_bits().hash(&mut h);
    }
    h.finish()
}

fn hsla_key(c: Hsla) -> [f32; 4] {
    [c.h, c.s, c.l, c.a]
}

/// Paints a finished sprite into the element's bounds.
fn sprite_el(img: Option<Arc<RenderImage>>, side: f32) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            if let Some(img) = img.clone() {
                let _ = window.paint_image(b, b, Corners::default(), img, 0, false);
            }
        },
    )
    .size(px(side))
    .flex_none()
}

/// The resource a cover URL / path loads from (same as `widgets::image_source`, so
/// the window's image cache shares it with plain covers).
fn resource(src: &str) -> Resource {
    if src.starts_with("http://") || src.starts_with("https://") {
        Resource::Uri(SharedUri::from(src.to_string()))
    } else {
        PathBuf::from(src).into()
    }
}

impl NoxxApp {
    /// The art of shaped cover `id`: the picture fetched for `fetch_px`, cropped and
    /// scaled to `side` device px off the main thread, once per picture and size.
    /// The previous art stays until the new one is ready (app.js:2499-2510).
    fn sprite_art(&mut self, id: &'static str, src: Option<&str>, fetch_px: f32, side: u32, window: &mut Window, cx: &mut Context<Self>) -> Option<Arc<Art>> {
        let Some(src) = src else {
            let s = self.fx.sprites.entry(id).or_default();
            s.art = None;
            s.art_for = None;
            s.pending = None;
            return None;
        };
        let want = (super::images::sized(src, fetch_px), side.max(1));
        let s = self.fx.sprites.entry(id).or_default();
        if s.art_for.as_ref() == Some(&want) || s.pending.as_ref() == Some(&want) {
            return s.art.clone();
        }
        let current = s.art.clone();
        let res = resource(&want.0);
        let img = match self.images.update(cx, |c, cx| c.load(&res, window, cx)) {
            Some(Ok(img)) => img,
            Some(Err(_)) => {
                let s = self.fx.sprites.entry(id).or_default();
                s.art = None;
                s.art_for = Some(want);
                return None;
            }
            None => return current,
        };
        let isz = img.size(0);
        let Some(bytes) = img.as_bytes(0).map(|b| b.to_vec()) else { return current };
        let (w, h) = (isz.width.0.max(0) as u32, isz.height.0.max(0) as u32);
        self.fx.sprites.entry(id).or_default().pending = Some(want.clone());
        let side = want.1;
        let task = cx.background_executor().spawn(async move { Art::from_bgra(w, h, &bytes, side) });
        cx.spawn(async move |this, cx| {
            let art = task.await;
            let _ = this.update(cx, |this, cx| {
                let s = this.fx.sprites.entry(id).or_default();
                if s.pending.as_ref() != Some(&want) {
                    return;
                }
                s.pending = None;
                s.art_for = Some(want);
                s.art = art.map(Arc::new);
                cx.notify();
            });
        })
        .detach();
        current
    }

    /// Frame `key` of sprite `id`: the last image when nothing changed (a hold, a
    /// pause), otherwise drawn now.
    fn sprite_image(&mut self, id: &'static str, key: u64, scene: &sprite::Scene) -> Option<Arc<RenderImage>> {
        let s = self.fx.sprites.entry(id).or_default();
        let art = s.art.clone();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        art.as_ref().map(|a| Arc::as_ptr(a) as usize).hash(&mut h);
        let key = h.finish();
        if s.key == key && s.img.is_some() {
            return s.img.clone();
        }
        let img = sprite::render(scene, art.as_deref()).and_then(super::glow::render_image)?;
        s.key = key;
        let old = s.img.replace(img.clone());
        self.fx.old.extend(old);
        Some(img)
    }

    /// The player-bar cover slot with "Shaped cover in the bottom bar" on: the turning,
    /// morphing shape with its shadow and progress ring (app.js:2513-2591), drawn on a
    /// 120 px canvas that spills over the 72 px slot.
    pub fn bar_cover(&mut self, src: Option<&str>, progress: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.shaped_bar_cover("bar", src, Some(progress), COVER_PX, window, cx)
    }

    /// The phone's mini player cover with the same pref: the bar's turning, morphing
    /// shape `side` px across, filling its slot, without the ring and shadow (the mini
    /// player shows the progress itself and clips to its card).
    pub fn mini_cover(&mut self, src: Option<&str>, side: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.shaped_bar_cover("mini", src, None, side, window, cx)
    }

    /// [`Self::bar_cover`] / [`Self::mini_cover`]: `ring` carries the progress when the
    /// ring and the shadow are drawn (on a canvas spilling over the slot, scaled with
    /// `cover_px`), else the shape fills a `cover_px` slot.
    fn shaped_bar_cover(&mut self, id: &'static str, src: Option<&str>, ring: Option<f32>, cover_px: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let k = scale();
        let dev = k * window.scale_factor();
        let decor = ring.is_some();
        let (hover, easing) = if decor { self.fx.bar_hover_t.at(Instant::now()) } else { (0.0, false) };
        if easing {
            self.fx.active = true;
        }
        if self.fx.playing {
            self.fx.want = true;
        }
        let f = cover_px / COVER_PX;
        let (canvas_px, slot) = if decor { (COVER_CANVAS * f, COVER_SLOT * f) } else { (cover_px, cover_px) };
        let size = cover_px * (1.0 + hover * HOVER_GROW);
        // app.js:2502: art(url, COVER_PX * 1.25); drawn at most 70·1.16·1.06 across.
        let art_side = (cover_px * (1.0 + HOVER_GROW) * 1.06 * dev).ceil() as u32;
        self.sprite_art(id, src, cover_px * 1.25, art_side, window, cx);
        let (a, b) = self.fx.bar.profiles();
        let e = self.fx.bar.e();
        let progress = ring.unwrap_or(0.0).clamp(0.0, 1.0);
        let fill = c(HOVER); // --container-high (#222224 in the noxx theme, ui.md:269)
        let accent = c(ACCENT); // --primary
        let half = canvas_px / 2.0;
        let scene = sprite::Scene {
            side: (canvas_px * dev).round().max(1.0) as u32,
            scale: dev,
            a,
            b,
            e,
            rot: self.fx.rot,
            cx: half,
            cy: half - hover * HOVER_LIFT * f,
            radius: size / 2.0 * 1.02,
            points: shapes::K,
            fill: rgba(fill),
            shadow: decor.then(|| sprite::Shadow {
                color: sprite::Rgba { r: 0.0, g: 0.0, b: 0.0, a: SHADOW_ALPHA },
                blur: (10.0 + hover * 8.0) * f,
                dy: (4.0 + hover * 4.0) * f,
            }),
            art_d: (size * 1.06).ceil(),
            ring: decor.then(|| sprite::Ring { progress, color: rgba(accent), gap: RING_GAP * f, width: RING_W * f }),
        };
        let [fh, fs, fl, fa] = hsla_key(fill);
        let [ah, as_, al, aa] = hsla_key(accent);
        let key = key_of(&[
            self.fx.bar.from as f32,
            self.fx.bar.to as f32,
            e,
            self.fx.rot,
            hover,
            (progress * sprite::RING_STEPS as f32).round(),
            dev,
            cover_px,
            fh,
            fs,
            fl,
            fa,
            ah,
            as_,
            al,
            aa,
        ]);
        let img = self.sprite_image(id, key, &scene);
        let off = -(canvas_px - slot) / 2.0;
        let el = div()
            .id(if decor { "pb-shape" } else { "mb-shape" })
            .relative()
            .size(px(slot))
            .flex_none()
            .child(div().absolute().top(px(off)).left(px(off)).child(sprite_el(img, canvas_px)));
        if !decor {
            return el.into_any_element();
        }
        el.on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.fx.bar_hover = *h;
            let to = if *h { 1.0 } else { 0.0 };
            this.fx.bar_hover_t.retarget(to, crate::motion::ui_ms(crate::motion::FADE_MS), Instant::now());
            cx.notify();
        }))
        .into_any_element()
    }

    /// The now-playing shaped cover ("Now playing cover: Shaped"), `side` px across:
    /// the art clipped to the morphing shape, no turn, ring or shadow
    /// (nowplaying.js:229-269, nowplaying.css:37-39). `id` tells apart the places it
    /// is shown, which share one timeline.
    pub fn np_cover(&mut self, id: &'static str, src: Option<&str>, side: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let k = scale();
        let dev = k * window.scale_factor();
        let (motion_off, morph, keep) = {
            let p = &self.state.read(cx).prefs;
            (p.reduce_motion || p.perf_mode, p.cover_morph, p.cover_shape.map(usize::from))
        };
        self.fx.np_seen = true;
        if morph {
            let wanted = self.fx.playing && !motion_off;
            match self.fx.np.step(Instant::now(), wanted, &mut self.fx.picker) {
                NpNeed::Frames => self.fx.want = true,
                NpNeed::At(t) => self.fx.wake = Some(self.fx.wake.map_or(t, |w| w.min(t))),
                NpNeed::Nothing => {}
            }
        } else {
            self.fx.np.pin(keep);
        }
        // The art at the sprite's own size, so a frame copies it pixel for pixel.
        let art_side = (side * dev).round().max(1.0) as u32;
        self.sprite_art(id, src, side, art_side, window, cx);
        let (a, b) = self.fx.np.profiles();
        let e = self.fx.np.e();
        // .rp-art background: --container (style.css:219). It only shows while there
        // is no art: under a picture it would fringe the anti-aliased edge.
        let has_art = self.fx.sprites.get(id).is_some_and(|s| s.art.is_some());
        let fill = if has_art { c(RAISED).opacity(0.0) } else { c(RAISED) };
        let scene = sprite::Scene {
            side: (side * dev).round().max(1.0) as u32,
            scale: dev,
            a,
            b,
            e,
            rot: 0.0,
            cx: side / 2.0,
            cy: side / 2.0,
            // nowplaying.js:239: r = profile / 160 · 0.5 of the box.
            radius: side / 2.0,
            points: shapes::K / 3,
            fill: rgba(fill),
            shadow: None,
            art_d: side,
            ring: None,
        };
        let [fh, fs, fl, fa] = hsla_key(fill);
        let key = key_of(&[self.fx.np.from as f32, self.fx.np.to as f32, e, side, dev, fh, fs, fl, fa]);
        let img = self.sprite_image(id, key, &scene);
        sprite_el(img, side).into_any_element()
    }

    /// playbar.js wave visualizer: 12 bars in 60×24 (Settings › Show wave visualizer).
    pub fn bar_viz(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = &self.state.read(cx).prefs;
        if !p.bar_wave || p.perf_mode {
            return None;
        }
        self.fx.use_audio();
        let heights = bar_heights(&self.fx.levels, 12, 24.0);
        let show = self.fx.playing || !self.fx.quiet();
        let color = c(TEXT);
        Some(
            canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    if !show {
                        return;
                    }
                    let k = scale();
                    let (x0, y1) = (f32::from(b.origin.x), f32::from(b.origin.y) + f32::from(b.size.height));
                    let start = (60.0 - 12.0 * 5.0) / 2.0 + 1.0;
                    for (i, h) in heights.iter().enumerate() {
                        let x = x0 + (start + i as f32 * 5.0) * k;
                        window.paint_quad(
                            fill(Bounds::new(pt(x, y1 - h * k), size(gpui_kit::px(3.0 * k), gpui_kit::px(h * k))), color)
                                .corner_radii(gpui_kit::px((2.0 * k).min(h * k / 2.0))),
                        );
                    }
                },
            )
            .w(px(60.0))
            .h(px(24.0))
            .flex_none()
            .into_any_element(),
        )
    }

    /// The karaoke visualizer: 28 white bars along the bottom (lyrics.js), shown
    /// without lyrics when "Visualizer in full karaoke mode" is on, and with them when
    /// "Visualizer with lyrics" is.
    pub fn tv_viz(&mut self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let st = self.state.read(cx);
        let p = &st.prefs;
        let has_lyrics = st
            .player
            .current
            .as_ref()
            .and_then(|t| st.lyrics.get(&t.key))
            .and_then(|l| l.ready())
            .is_some_and(|l| l.found() && !l.instrumental);
        if !(if has_lyrics { p.tvk_viz_lyrics } else { p.tvk_viz }) || p.perf_mode {
            return None;
        }
        let opacity = (p.viz_opacity / 100.0).clamp(0.1, 1.0);
        self.fx.use_audio();
        let w = (vw * 0.64).clamp(360.0, 760.0);
        let h = (vh * 0.085).clamp(52.0, 84.0);
        let gap = (vw / 115.0).clamp(3.0, 6.0);
        let heights = tv_heights(&self.fx.levels, 28, h);
        let color = c(0xFFFFFF).opacity(opacity);
        Some(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, window, _| {
                            let k = scale();
                            let (x0, y1) = (f32::from(b.origin.x), f32::from(b.origin.y) + f32::from(b.size.height));
                            let bw = (w - gap * 27.0) / 28.0;
                            for (i, bh) in heights.iter().enumerate() {
                                let x = x0 + (i as f32 * (bw + gap)) * k;
                                window.paint_quad(
                                    fill(Bounds::new(pt(x, y1 - bh * k), size(gpui_kit::px(bw * k), gpui_kit::px(bh * k))), color)
                                        .corner_radii(gpui_kit::px((bw * k / 2.0).min(bh * k / 2.0))),
                                );
                            }
                        },
                    )
                    .w(px(w))
                    .h(px(h)),
                )
                .into_any_element(),
        )
    }

    /// End of a frame: if anything asked for another, schedule exactly one on the
    /// next frame slot (app.js:2600-2622): at the active rate while a hover or drag
    /// eases, at the playback rate while things play, or once when a hold ends.
    pub(super) fn schedule_fx(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for old in self.fx.retired.drain(..) {
            let _ = window.drop_image(old);
        }
        self.fx.retired = std::mem::take(&mut self.fx.old);
        let now = Instant::now();
        // The user's "Animation frame rate" drives playback motion and eases alike
        // (Tauri's fixed 30 fps playback tier looked laggy); `loop_interval` still
        // caps it in performance mode and in the background.
        let at = match self.fx.active || self.fx.want {
            true => {
                let interval = crate::motion::loop_interval(window);
                Some(crate::motion::next_slot(now, interval))
            }
            false => self.fx.wake,
        };
        let Some(at) = at else { return };
        if self.fx.pending.is_some_and(|p| p <= at) {
            return;
        }
        self.fx.pending = Some(at);
        let this = cx.entity().downgrade();
        crate::motion::at_frame(window, cx, at, move |_, cx| {
            let _ = this.update(cx, |this, cx| {
                if this.fx.pending == Some(at) {
                    this.fx.pending = None;
                }
                cx.notify();
            });
        });
    }

    /// My Wave's ambient light: the focused cover, shrunk, blurred and darkened once
    /// on a worker (discover.css `.dc-wave-ambient`: blur 60, saturate 1.3, brightness .6).
    pub fn wave_ambient(&mut self, src: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        let Some(src) = src else {
            self.fx.ambient_pending = None;
            return None;
        };
        let url = super::images::sized(src, 250.0);
        if self.fx.ambient.as_ref().is_some_and(|a| a.0 == url) {
            return self.fx.ambient.as_ref().map(|a| a.1.clone());
        }
        let current = self.fx.ambient.as_ref().map(|a| a.1.clone());
        if self.fx.ambient_pending.as_deref() == Some(url.as_str()) {
            return current;
        }
        let res = resource(&url);
        let Some(Ok(img)) = self.images.update(cx, |c, cx| c.load(&res, window, cx)) else {
            return current;
        };
        let isz = img.size(0);
        let Some(bytes) = img.as_bytes(0).map(|b| b.to_vec()) else { return current };
        let (w, h) = (isz.width.0.max(0) as u32, isz.height.0.max(0) as u32);
        self.fx.ambient_pending = Some(url.clone());
        let task = cx.background_executor().spawn(async move { blur_ambient(w, h, bytes) });
        cx.spawn(async move |this, cx| {
            let baked = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.fx.ambient_pending.as_deref() != Some(url.as_str()) {
                    return;
                }
                this.fx.ambient_pending = None;
                if let Some(img) = baked.and_then(super::glow::render_image) {
                    if let Some((_, old)) = this.fx.ambient.replace((url, img)) {
                        this.fx.old.extend(this.fx.ambient_prev.replace(old));
                    }
                    this.fx.ambient_seq += 1;
                }
                cx.notify();
            });
        })
        .detach();
        current
    }
}

/// Shrink, blur and darken BGRA pixels for the ambient light (channel order kept).
pub fn blur_ambient(w: u32, h: u32, bgra: Vec<u8>) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::RgbaImage::from_raw(w, h, bgra)?;
    let small = image::imageops::thumbnail(&img, 48, 48);
    let blurred = image::imageops::blur(&small, 5.0);
    // The blur fades toward the image's edges (it treats outside as transparent); stretched
    // over the whole My Wave card that edge became a dark band along its sides. Keep the
    // even middle, like the Wrapped and detail backdrops do.
    let (sw, sh) = blurred.dimensions();
    let m = (sw.min(sh) / 5).min(10);
    let blurred = image::imageops::crop_imm(&blurred, m, m, sw - 2 * m, sh - 2 * m).to_image();
    let (bw, bh) = blurred.dimensions();
    let mut out = blurred.into_raw();
    for p in out.chunks_exact_mut(4) {
        // BGRA: 0 = b, 2 = r.
        let (b, g, r) = (p[0] as f32, p[1] as f32, p[2] as f32);
        let l = 0.299 * r + 0.587 * g + 0.114 * b;
        let f = |v: f32| ((l + (v - l) * 1.3) * 0.6).clamp(0.0, 255.0) as u8;
        p[0] = f(b);
        p[1] = f(g);
        p[2] = f(r);
    }
    Some((bw, bh, out))
}

#[cfg(test)]
mod tests {
    use super::{BINS, bar_heights, blur_ambient, flow_at, smooth_step, tv_heights};

    #[test]
    fn smoothing_follows_riffs_curve_at_30_fps() {
        // One 30 fps frame = riff's formula exactly.
        let v = smooth_step(0.5, 0.8, 0.7, 1.0, 1.0 / 30.0);
        assert!((v - (0.5 * 0.7 + 0.8 * 0.3)).abs() < 1e-5);
        // Sensitivity is capped at full scale.
        assert!(smooth_step(0.0, 0.9, 0.0, 3.0, 1.0 / 30.0) <= 1.0);
        // Two 60 fps frames land where one 30 fps frame does.
        let a = smooth_step(smooth_step(0.2, 0.6, 0.8, 1.0, 1.0 / 60.0), 0.6, 0.8, 1.0, 1.0 / 60.0);
        let b = smooth_step(0.2, 0.6, 0.8, 1.0, 1.0 / 30.0);
        assert!((a - b).abs() < 1e-4);
    }

    #[test]
    fn bars_have_a_floor() {
        let mut l = [0.0; BINS];
        let h = bar_heights(&l, 12, 24.0);
        assert!(h.iter().all(|v| *v == 2.0));
        l[4] = 1.0;
        assert_eq!(bar_heights(&l, 12, 24.0)[2], 20.0);
        let t = tv_heights(&l, 28, 60.0);
        assert_eq!(t[0], 4.0);
        assert!(t[2] > 4.0 && t[2] < 60.0);
    }

    #[test]
    fn coverflow_steps_match_the_discrete_look() {
        for d in 0..3usize {
            let (s, o, _) = flow_at(d as f32);
            assert_eq!((s, o), super::super::discover::flow_look(d));
        }
        assert_eq!(flow_at(1.0).2, 0.78);
        assert_eq!(flow_at(2.0).2, 1.36);
        let (s, o, x) = flow_at(0.5);
        assert!(s < 1.0 && s > 0.72 && o < 1.0 && x > 0.0 && x < 0.78);
        assert_eq!(flow_at(-1.0), flow_at(1.0));
    }

    #[test]
    fn ambient_keeps_channel_order_and_darkens() {
        let px: Vec<u8> = [10u8, 20, 200, 255].repeat(64 * 64);
        let (w, h, out) = blur_ambient(64, 64, px).unwrap();
        assert!(w <= 48 && h <= 48);
        assert!(out[2] > out[0], "red stays in slot 2");
        assert!(out[2] < 200, "darkened");
        assert_eq!(out[3], 255);
    }
}
