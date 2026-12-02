//! Shaped covers and the visualizers (app.js drawCover, nowplaying.js shaped cover,
//! playbar.js bar visualizer, lyrics.js karaoke visualizer).
//!
//! The cover is clipped to one of the Material 3 shapes in [`super::shapes`] that
//! slowly morphs (and, in the player bar, turns) while a song plays. GPUI only clips
//! to rectangles, so the picture is painted as one-device-pixel strips, each the
//! row's span inside the shape, and a soft outline hides the stair steps. Around it
//! sits a ring drawn with paths: the song's progress in the player bar, and in both
//! places a wave pushed outwards by the engine spectrum.
//!
//! Frames: everything here only asks for frames while it is on screen and moving
//! (playing, a hover easing, the spectrum dying down). One guarded timer drives them
//! at 30 fps (60 while a hover or the coverflow eases), so a paused or hidden app
//! does no work.

use super::NoxxApp;
use super::shapes::{self, Morph};
use crate::model::Prefs;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::*;
use std::f32::consts::{PI, TAU};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// Wavy seek bar: wave phase speed (rad/s), app.js `phase += dt * 3.5`.
pub const WAVY_SPEED: f32 = 3.5;

/// Spectrum bins the engine hands over.
pub const BINS: usize = 64;

pub struct CoverFx {
    pub bar: Morph,
    pub np: Morph,
    /// Player-bar cover turn (radians).
    rot: f32,
    /// Ripple phase of the audio wave.
    phase: f32,
    /// Wavy seek bar phase (rad) and whether a wavy bar asked for it last frame.
    pub wavy_phase: f32,
    wavy_run: bool,
    /// Smoothed spectrum, 0..1 (playbar.js `prev`).
    pub levels: [f32; BINS],
    playing: bool,
    /// Something on screen used the spectrum last frame.
    audio_used: bool,
    /// Something on screen wants another frame.
    want: bool,
    /// ...soon (an easing UI transition rather than the 30 fps visualizer).
    fast: bool,
    tick_pending: bool,
    /// Player-bar cover hover: target and eased 0..1.
    pub bar_hover: bool,
    bar_hover_t: f32,
    /// My Wave coverflow position (eases toward the focused card) and its clock.
    pub wave_pos: Option<f32>,
    wave_at: Instant,
    /// Hover over the focused My Wave card: target and eased 0..1.
    pub wave_hover: bool,
    wave_hover_t: f32,
    /// My Wave ambient light: blurred focused cover.
    pub ambient: Option<(String, Arc<RenderImage>)>,
    ambient_pending: Option<String>,
    pub ambient_seq: u64,
    old: Vec<Arc<RenderImage>>,
}

impl Default for CoverFx {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(7);
        CoverFx {
            bar: Morph::new(shapes::BAR_HOLD_MS, shapes::BAR_MORPH_MS, seed),
            np: Morph::new(shapes::NP_HOLD_MS, shapes::NP_MORPH_MS, seed.rotate_left(17)),
            rot: 0.0,
            phase: 0.0,
            wavy_phase: 0.0,
            wavy_run: false,
            levels: [0.0; BINS],
            playing: false,
            audio_used: false,
            want: false,
            fast: false,
            tick_pending: false,
            bar_hover: false,
            bar_hover_t: 0.0,
            wave_pos: None,
            wave_at: Instant::now(),
            wave_hover: false,
            wave_hover_t: 0.0,
            ambient: None,
            ambient_pending: None,
            ambient_seq: 0,
            old: Vec::new(),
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

/// Level (0..1) around a ring at screen angle `phi`: bass at the bottom, highs at the
/// top, mirrored left/right so the ring closes without a seam.
pub fn ring_level(levels: &[f32; BINS], phi: f32) -> f32 {
    let u = ((phi + PI / 2.0) / TAU).rem_euclid(1.0);
    let p = 1.0 - (2.0 * u - 1.0).abs(); // 0 at the top, 1 at the bottom
    let f = (1.0 - p) * 39.0;
    let i = f.floor() as usize;
    let w = f - i as f32;
    let a = levels[i.min(BINS - 1)];
    let b = levels[(i + 1).min(BINS - 1)];
    a + (b - a) * w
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
    /// Start of a frame: move the clocks, ease the hover, read the spectrum.
    pub fn begin(&mut self, dt: f32, playing: bool, prefs: &Prefs, spectrum: impl FnOnce() -> Vec<f32>) {
        let dt = dt.clamp(0.0, 0.1);
        self.playing = playing;
        let motion = !prefs.reduce_motion && !prefs.perf_mode;
        if playing && motion {
            if prefs.m3_cover {
                self.bar.advance(dt * 1000.0);
                self.rot = (self.rot + dt * shapes::BAR_SPIN) % TAU;
            }
            if prefs.np_cover == crate::model::NpCover::Shaped {
                self.np.advance(dt * 1000.0);
            }
        }
        if playing {
            self.phase = (self.phase + dt * 7.5) % (TAU * 8.0);
        }
        // Wavy seek bar (app.js drawWave): 3.5 rad/s while playing, not while dragging.
        if self.wavy_run && playing && motion {
            self.wavy_phase = (self.wavy_phase + dt * WAVY_SPEED) % TAU;
        }
        self.wavy_run = false;
        // Hover: 160 ms, linear in, eased when drawn.
        let target = if self.bar_hover { 1.0 } else { 0.0 };
        let step = if dt > 0.05 { 1.0 / 60.0 } else { dt } / 0.16;
        self.bar_hover_t = if self.bar_hover_t < target {
            (self.bar_hover_t + step).min(target)
        } else {
            (self.bar_hover_t - step).max(target)
        };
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
        self.fast = false;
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

    /// A shaped cover is on screen: it moves while playing; a hover eases at 60 fps.
    pub fn use_shape(&mut self, hover: bool) {
        if self.playing {
            self.want = true;
        }
        if hover {
            let target = if self.bar_hover { 1.0 } else { 0.0 };
            if (self.bar_hover_t - target).abs() > 1e-3 {
                self.want = true;
                self.fast = true;
            }
        }
    }

    /// A wavy seek bar is on screen: its phase moves, and frames keep coming, only
    /// while playing and not being dragged.
    pub fn use_wavy(&mut self, dragging: bool) {
        if self.playing && !dragging {
            self.wavy_run = true;
            self.want = true;
        }
    }

    /// An easing UI transition is running (needs ~60 fps until it settles).
    pub fn use_transition(&mut self) {
        self.want = true;
        self.fast = true;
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

    pub fn hover_t(&self) -> f32 {
        crate::motion::ease(self.bar_hover_t)
    }
}

/// What a shaped cover draws around itself.
#[derive(Clone, Copy)]
pub enum Ring {
    /// Player bar: dotted rest, solid played arc (0..1), pushed out by the audio.
    Progress(f32),
    /// Now playing: a full audio wave line.
    Wave,
}

/// Everything the paint closure of a shaped cover needs.
struct ShapePaint {
    a: &'static [f32],
    b: &'static [f32],
    e: f32,
    rot: f32,
    /// Shape diameter in window pixels (before hover growth).
    size: f32,
    hover: f32,
    lift: f32,
    ring: Option<Ring>,
    /// Audio push of the ring, window pixels.
    amp: f32,
    levels: [f32; BINS],
    phase: f32,
    fill: Hsla,
    accent: Hsla,
    rest: Hsla,
}

fn pt(x: f32, y: f32) -> Point<Pixels> {
    point(gpui_kit::px(x), gpui_kit::px(y))
}

fn fill_poly(window: &mut Window, poly: &[(f32, f32)], dx: f32, dy: f32, color: Hsla) {
    let mut p = PathBuilder::fill();
    for (i, &(x, y)) in poly.iter().enumerate() {
        if i == 0 {
            p.move_to(pt(x + dx, y + dy));
        } else {
            p.line_to(pt(x + dx, y + dy));
        }
    }
    p.close();
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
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

fn dot(window: &mut Window, x: f32, y: f32, r: f32, color: Hsla) {
    window.paint_quad(
        fill(Bounds::new(pt(x - r, y - r), size(gpui_kit::px(2.0 * r), gpui_kit::px(2.0 * r))), color)
            .corner_radii(gpui_kit::px(r)),
    );
}

/// Paint `img` cut to `poly`: one strip per device-pixel row (GPUI clips to rectangles only).
fn paint_clipped(window: &mut Window, poly: &[(f32, f32)], img: Arc<RenderImage>, image_bounds: Bounds<Pixels>) {
    let sf = window.scale_factor().max(0.5);
    let (mut y0, mut y1) = (f32::MAX, f32::MIN);
    for &(_, y) in poly {
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    let (r0, r1) = ((y0 * sf).floor() as i64, (y1 * sf).ceil() as i64);
    let h = 1.0 / sf;
    for row in r0..r1 {
        let y = row as f32 / sf;
        for (a, b) in shapes::spans(poly, y + h / 2.0) {
            let bounds = Bounds::new(pt(a, y), size(gpui_kit::px(b - a), gpui_kit::px(h)));
            let _ = window.paint_image(bounds, image_bounds, Corners::default(), img.clone(), 0, false);
        }
    }
}

impl ShapePaint {
    fn paint(&self, b: Bounds<Pixels>, img: Option<Arc<RenderImage>>, window: &mut Window) {
        let k = scale();
        let cx = f32::from(b.origin.x) + f32::from(b.size.width) / 2.0;
        let cy = f32::from(b.origin.y) + f32::from(b.size.height) / 2.0 - self.lift;
        let grown = self.size * (1.0 + self.hover * 0.16);
        let r = grown / 2.0 * 1.02;
        let n = if grown > 160.0 { 360 } else { 240 };
        let poly = shapes::outline(self.a, self.b, self.e, cx, cy, r, self.rot, n);

        // Soft drop shadow (riff: #00000048, blur 10, y 4; bigger on hover).
        let sh = (4.0 + 4.0 * self.hover) * k * (self.size / 70.0).clamp(0.6, 2.5);
        let wide = shapes::outline(self.a, self.b, self.e, cx, cy, r + sh * 0.6, self.rot, n);
        fill_poly(window, &wide, 0.0, sh * 1.2, ca(0x00000014));
        fill_poly(window, &poly, 0.0, sh, ca(0x00000030));
        fill_poly(window, &poly, 0.0, 0.0, self.fill);

        if let Some(img) = img {
            let isz = img.size(0);
            let (iw, ih) = (isz.width.0.max(1) as f32, isz.height.0.max(1) as f32);
            // Cover-fit a square a touch bigger than the shape (riff draws it at 1.06).
            let d = grown * 1.06;
            let (w, h) = if iw >= ih { (d * iw / ih, d) } else { (d, d * ih / iw) };
            let ib = Bounds::new(pt(cx - w / 2.0, cy - h / 2.0), size(gpui_kit::px(w), gpui_kit::px(h)));
            paint_clipped(window, &poly, img, ib);
        }
        // Antialiased edge over the strips' steps.
        stroke_line(window, &poly, 1.0, true, ca(0x0000002E));

        let Some(ring) = self.ring else { return };
        let gap = 5.0 * k;
        let rw = 2.4 * k;
        const STEPS: usize = 240;
        let ring_pt = |s: usize| {
            let phi = -PI / 2.0 + TAU * s as f32 / STEPS as f32;
            let lvl = ring_level(&self.levels, phi);
            let wv = self.amp * lvl * (0.65 + 0.35 * (10.0 * phi - self.phase).sin());
            let rr = shapes::radius_at(self.a, self.b, self.e, phi - self.rot) * r + gap + rw / 2.0 + wv;
            (cx + phi.cos() * rr, cy + phi.sin() * rr)
        };
        match ring {
            Ring::Progress(p) => {
                let p = p.clamp(0.0, 1.0);
                let played = (p * STEPS as f32).round() as usize;
                // Dotted rest: a dot every 5.5 px of arc (riff: dash 0.1 / 5.5, round caps).
                let step = 5.5 * k;
                let mut acc = 0.0;
                let mut last = ring_pt(played);
                for s in played + 1..=STEPS {
                    let q = ring_pt(s);
                    acc += ((q.0 - last.0).powi(2) + (q.1 - last.1).powi(2)).sqrt();
                    last = q;
                    if acc >= step {
                        acc = 0.0;
                        dot(window, q.0, q.1, rw / 2.0, self.rest);
                    }
                }
                if p > 0.0 {
                    let pts: Vec<(f32, f32)> = (0..=played.max(2)).map(ring_pt).collect();
                    stroke_line(window, &pts, rw, false, self.accent);
                }
            }
            Ring::Wave => {
                let pts: Vec<(f32, f32)> = (0..STEPS).map(ring_pt).collect();
                stroke_line(window, &pts, rw, true, self.accent);
            }
        }
    }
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

#[derive(Clone, Copy, PartialEq)]
pub enum Which {
    Bar,
    Np,
}

impl NoxxApp {
    /// A cover clipped to the morphing shape, `shape` px across, centred in a
    /// `box_size` square (the ring and its wave live in the margin).
    pub fn shaped_cover(&mut self, which: Which, src: Option<&str>, shape: f32, box_size: f32, ring: Option<Ring>) -> AnyElement {
        let k = scale();
        let hover = if which == Which::Bar { self.fx.hover_t() } else { 0.0 };
        self.fx.use_shape(which == Which::Bar);
        if ring.is_some() {
            self.fx.use_audio();
        }
        let m = if which == Which::Bar { &self.fx.bar } else { &self.fx.np };
        let (a, b) = m.profiles();
        let paint = ShapePaint {
            a,
            b,
            e: m.e(),
            rot: if which == Which::Bar { self.fx.rot } else { 0.0 },
            size: shape * k,
            hover,
            lift: hover * 4.0 * k,
            ring,
            amp: if which == Which::Bar { 4.0 * k } else { (shape * 0.05).clamp(5.0, 18.0) * k },
            levels: self.fx.levels,
            phase: self.fx.phase,
            fill: c(HOVER),
            accent: c(ACCENT),
            rest: c(TEXT).opacity(0.4),
        };
        let src = src.map(|s| super::images::sized(s, shape * 1.06));
        let images = self.images.clone();
        canvas(
            move |_, window, cx| {
                let res = resource(src.as_deref()?);
                images.update(cx, |c, cx| c.load(&res, window, cx)).and_then(|r| r.ok())
            },
            move |b, img, window, _| paint.paint(b, img, window),
        )
        .size(px(box_size))
        .flex_none()
        .into_any_element()
    }

    /// The player-bar cover slot: the shaped cover with its progress ring when
    /// "Shaped cover in the bottom bar" is on.
    pub fn bar_cover(&mut self, src: Option<&str>, progress: f32, cx: &mut Context<Self>) -> AnyElement {
        let el = self.shaped_cover(Which::Bar, src, 54.0, 78.0, Some(Ring::Progress(progress)));
        // A 62 px slot; the ring's 78 px canvas spills over its margins.
        div()
            .id("pb-shape")
            .relative()
            .size(px(62.0))
            .flex_none()
            .child(div().absolute().top(px(-8.0)).left(px(-8.0)).child(el))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.fx.bar_hover = *h;
                cx.notify();
            }))
            .into_any_element()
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

    /// End of a frame: if anything asked for another, schedule exactly one.
    pub(super) fn schedule_fx(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for old in self.fx.old.drain(..) {
            let _ = window.drop_image(old);
        }
        if !self.fx.want || self.fx.tick_pending {
            return;
        }
        self.fx.tick_pending = true;
        // Every loop runs at the "Animation frame rate" setting.
        let dt = crate::motion::frame();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(dt).await;
            let _ = this.update(cx, |this, cx| {
                this.fx.tick_pending = false;
                cx.notify();
            });
        })
        .detach();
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
                        this.fx.old.push(old);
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
    use super::{BINS, bar_heights, blur_ambient, flow_at, ring_level, smooth_step, tv_heights};
    use std::f32::consts::PI;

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
    fn ring_is_mirrored_with_bass_at_the_bottom() {
        let mut l = [0.0; BINS];
        l[0] = 1.0;
        assert!((ring_level(&l, PI / 2.0) - 1.0).abs() < 1e-4, "bottom = bin 0");
        assert!(ring_level(&l, -PI / 2.0) < 1e-4, "top = high bins");
        for (i, v) in l.iter_mut().enumerate() {
            *v = i as f32 / 63.0;
        }
        for phi in [0.3f32, 1.0, 2.0] {
            // Left and right halves mirror each other.
            let right = ring_level(&l, -PI / 2.0 + phi);
            let left = ring_level(&l, -PI / 2.0 - phi);
            assert!((right - left).abs() < 1e-4);
        }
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
