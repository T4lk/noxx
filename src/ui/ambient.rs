//! Music-reactive and ambient motion that is not a cover or a seek bar: the
//! now-playing glow orbs (nowplaying.js:453-536), the karaoke visualizer
//! (lyrics.js:710-790), the lyric line transitions and the My Wave blurred cards.
//!
//! Frames: every loop here asks for its next frame with `motion::request_tick_in`
//! only while it moves (playing, a fade or a line transition running), at the
//! "Animation frame rate" setting or slower (the orbs at ≤ 30 fps like Tauri's
//! `FPS_PLAYING`). Paused and idle, nothing is scheduled.

use super::NoxxApp;
use crate::motion::{self, Tween};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

// ------------------------------------------------------------------ glow orbs

/// The orb canvas is 48 px wide (nowplaying.js:142, :455).
pub const ORB_W: u32 = 48;
/// The glow is redrawn at the "Animation frame rate" setting (Tauri used a fixed
/// 30 fps, nowplaying.js:524 `R.FPS_PLAYING`; the user wants the setting to rule).
fn orb_frame() -> Duration {
    motion::frame()
}

/// Orb canvas height for a host `w`×`h`: `clamp(round(48·h/w), 24, 160)` (nowplaying.js:462).
pub fn orb_canvas(w: f32, h: f32) -> (u32, u32) {
    let hh = ((ORB_W as f32 * h / w.max(1.0)).round() as i64).clamp(24, 160) as u32;
    (ORB_W, hh)
}

/// Bass (bins 0–3) and mids (bins 5–23) of a 0..1 spectrum (nowplaying.js:485-488).
pub fn orb_bands(spec: &[f32]) -> (f32, f32) {
    if spec.is_empty() {
        return (0.0, 0.0);
    }
    let bass = (0..4).map(|i| spec.get(i).copied().unwrap_or(0.0)).sum::<f32>() / 4.0;
    let n = spec.len().min(24);
    let mid = if n > 5 { spec[5..n].iter().sum::<f32>() } else { 0.0 } / (n.saturating_sub(5)).max(1) as f32;
    (bass.clamp(0.0, 1.0), mid.clamp(0.0, 1.0))
}

/// nowplaying.js `shade` (:117-124): a readable shade of a colour, muted and fairly
/// dark on dark themes (lightness `min(.52, .36 + boost)`), pale on light ones (.76);
/// greyscale stays grey. Saturation is `min(.62, s·.9)` (no glass look in noxx).
pub fn shade(hex: u32, boost: f32, light: bool) -> u32 {
    let (h, s0, _) = crate::palette::hex_to_hsl(hex);
    let s0 = s0 / 100.0;
    let s = if s0 < 0.08 { 0.0 } else { (s0 * 0.9).min(0.62) };
    let l = if light { 0.76 } else { (0.36 + boost).min(0.52) };
    crate::palette::hsl_to_hex(h.round(), (s * 100.0).round(), (l * 100.0).round())
}

/// The orbs' clock and their eased audio levels (nowplaying.js `G`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OrbState {
    pub energy: f32,
    pub mid: f32,
    pub t: f32,
}

impl OrbState {
    /// One frame of `dt` seconds: energy eases .35 and mids .25 a 30 fps frame toward
    /// the levels (nowplaying.js:490-492), frame-rate independent.
    pub fn step(&mut self, bass: f32, mid: f32, dt: f32) {
        let dt = dt.clamp(0.0, 0.25);
        let k = |per: f32| 1.0 - (1.0 - per).powf(dt * 30.0);
        self.energy += (bass - self.energy) * k(0.35);
        self.mid += (mid - self.mid) * k(0.25);
        self.t += dt;
    }
}

/// Clear the outer ring of an orb canvas (straight alpha, so the colour stays and the
/// upscale has no dark rim): the host's edge then blends the last real texel with a
/// clear one, a soft fade instead of a hard, flickering line.
pub fn orb_pad((w, h, mut px): (u32, u32, Vec<u8>)) -> (u32, u32, Vec<u8>) {
    for y in 0..h {
        for x in 0..w {
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                px[((y * w + x) * 4 + 3) as usize] = 0;
            }
        }
    }
    (w, h, px)
}

/// One radial-gradient orb on the canvas: centre, radius, global alpha, colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orb {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub alpha: f32,
    pub rgb: u32,
}

/// The two orbs (nowplaying.js:493-513) for a cover centred at (`cx0`, `cy0`) whose
/// width is `base`, all in canvas px, at glow intensity `k` (0..1): orb 1 in colour A
/// on the cover, pulsing with the bass; orb 2 in colour B drifting below it with the mids.
pub fn orbs(st: &OrbState, k: f32, (cx0, cy0, base): (f32, f32, f32), a: u32, b: u32) -> [Orb; 2] {
    let base = base.max(8.0);
    let r1 = base * (0.62 + 0.3 * st.energy * (0.5 + k));
    let a1 = ((0.3 + 0.7 * st.energy) * (0.3 + k * 0.85)).min(1.0);
    let ang = st.t * 0.33;
    let x2 = cx0 + ang.cos() * base * 0.28;
    let y2 = cy0 + base * 0.55 + (ang * 1.3).sin() * base * 0.25;
    let r2 = base * (0.5 + 0.3 * st.mid * (0.5 + k));
    let a2 = ((0.2 + 0.8 * st.mid) * (0.3 + k * 0.75)).min(1.0);
    [Orb { x: cx0, y: cy0, r: r1, alpha: a1, rgb: a }, Orb { x: x2, y: y2, r: r2, alpha: a2, rgb: b }]
}

/// Paint the orbs into a `w`×`h` BGRA canvas the way a 2D canvas does with
/// `globalCompositeOperation = 'lighter'`: each orb a radial gradient from its colour
/// to transparent at its radius, scaled by its alpha, added (premultiplied, clamped).
/// The result is stored with straight alpha; fully clear pixels keep orb 1's colour
/// so the GPU's upscale does not pull in black at the rim.
pub fn orb_pixels(w: u32, h: u32, orbs: &[Orb]) -> (u32, u32, Vec<u8>) {
    let rgb = |c: u32| [((c >> 16) & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, (c & 0xFF) as f32 / 255.0];
    let cols: Vec<[f32; 3]> = orbs.iter().map(|o| rgb(o.rgb)).collect();
    let rim = cols.first().copied().unwrap_or([0.0; 3]);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let fy = y as f32 + 0.5;
        for x in 0..w {
            let fx = x as f32 + 0.5;
            let (mut pr, mut pg, mut pb, mut pa) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for (o, c) in orbs.iter().zip(&cols) {
                if o.r <= 0.0 {
                    continue;
                }
                let d = ((fx - o.x).powi(2) + (fy - o.y).powi(2)).sqrt() / o.r;
                if d >= 1.0 {
                    continue;
                }
                let a = o.alpha * (1.0 - d);
                pr += c[0] * a;
                pg += c[1] * a;
                pb += c[2] * a;
                pa += a;
            }
            let (pr, pg, pb, pa) = (pr.min(1.0), pg.min(1.0), pb.min(1.0), pa.min(1.0));
            let (r, g, b) = if pa > 1e-4 { (pr / pa, pg / pa, pb / pa) } else { (rim[0], rim[1], rim[2]) };
            let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            out.extend_from_slice(&[u(b), u(g), u(r), u(pa)]);
        }
    }
    (w, h, out)
}

/// One host's canvas (the right panel or the now-playing page).
#[derive(Default)]
struct OrbCanvas {
    img: Option<Arc<RenderImage>>,
    at: Option<Instant>,
    /// Shown (1) or hidden (0): `.np-glow` fades over 200 ms (nowplaying.css:75).
    on: Option<Tween>,
}

// ------------------------------------------------------------------ karaoke visualizer

/// lyrics.js `vizDraw` geometry (:731-735) for a `w`×`h` canvas: 28 bars,
/// `gap = clamp(round(w/115), 3, 6)`, `bw = max(4, floor((w − 27·gap)/28))`, centred.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TvkGeom {
    pub w: f32,
    pub h: f32,
    pub gap: f32,
    pub bw: f32,
    pub x0: f32,
    pub usable: f32,
}

pub const TVK_BARS: usize = 28;
pub const TVK_MIN_H: f32 = 4.0;

/// The canvas is `clamp(0.64·vw, 360, 760)` × `clamp(0.085·vh, 52, 84)` (lyrics.js:722-723).
pub fn tvk_geom(vw: f32, vh: f32) -> TvkGeom {
    let w = (vw * 0.64).round().clamp(360.0, 760.0);
    let h = (vh * 0.085).round().clamp(52.0, 84.0);
    let gap = (w / 115.0).round().clamp(3.0, 6.0);
    let bars = TVK_BARS as f32;
    let bw = ((w - gap * (bars - 1.0)) / bars).floor().max(4.0);
    let x0 = ((w - (bars * bw + gap * (bars - 1.0))) / 2.0).max(0.0);
    TvkGeom { w, h, gap, bw, x0, usable: (h - TVK_MIN_H - 2.0).max(10.0) }
}

/// Bar `i`'s height while playing: `4 + norm^1.3 · 0.78 · usable`, norm the mean of
/// smoothed bins 2i and 2i+1 (lyrics.js:747-751).
pub fn tvk_height(levels: &[f32], i: usize, usable: f32) -> f32 {
    let at = |b: usize| levels.get(b).copied().unwrap_or(0.0);
    let norm = ((at(i * 2) + at(i * 2 + 1)) * 0.5).clamp(0.0, 1.0);
    TVK_MIN_H + norm.powf(1.3) * 0.78 * usable
}

/// Paused: every bar moves 15 % of the way to the floor per 30 fps frame (lyrics.js:755).
/// Returns whether any bar is still above the floor by more than half a pixel.
pub fn tvk_settle(heights: &mut [f32], dt: f32) -> bool {
    let k = 1.0 - 0.85f32.powf(dt.clamp(0.0, 0.25) * 30.0);
    let mut moving = false;
    for h in heights.iter_mut() {
        *h += (TVK_MIN_H - *h) * k;
        if *h > TVK_MIN_H + 0.5 {
            moving = true;
        }
    }
    moving
}

// ------------------------------------------------------------------ lyric lines

/// A lyrics view's motion state (one per size: the panel, the page and TV can show
/// at once).
#[derive(Clone, Debug)]
pub struct LyricMotion {
    /// The song the lines belong to.
    pub track: Option<String>,
    /// The active line and the one before the last change.
    pub active: Option<usize>,
    pub prev: Option<usize>,
    /// When the active line last changed.
    pub since: Instant,
    /// A running timed autoscroll: (from, to, start, ms).
    pub scroll: Option<(f32, f32, Instant, u64)>,
    /// Words style: the lit word (line, word) and when it lit, plus the one before.
    pub word: Option<(usize, usize, Instant)>,
    pub prev_word: Option<(usize, usize)>,
}

impl Default for LyricMotion {
    fn default() -> Self {
        LyricMotion {
            track: None,
            active: None,
            prev: None,
            since: Instant::now() - Duration::from_secs(5),
            scroll: None,
            word: None,
            prev_word: None,
        }
    }
}

// ------------------------------------------------------------------ the state

/// Everything above, owned by the view.
pub struct Ambient {
    pub orb: OrbState,
    orb_step: Option<Instant>,
    canvases: HashMap<&'static str, OrbCanvas>,
    /// Karaoke visualizer bar heights and their clock.
    pub tvk: [f32; TVK_BARS],
    tvk_at: Option<Instant>,
    /// Lyric transitions by `LyricsSize` (panel, page, TV).
    pub lyrics: [LyricMotion; 3],
    /// My Wave near cards' blurred copies by URL, and the ones in flight.
    wave_blur: HashMap<String, Arc<RenderImage>>,
    wave_pending: Option<String>,
    wave_used: Vec<String>,
    old: Vec<Arc<RenderImage>>,
}

impl Default for Ambient {
    fn default() -> Self {
        Ambient {
            orb: OrbState::default(),
            orb_step: None,
            canvases: HashMap::new(),
            tvk: [TVK_MIN_H; TVK_BARS],
            tvk_at: None,
            lyrics: Default::default(),
            wave_blur: HashMap::new(),
            wave_pending: None,
            wave_used: Vec::new(),
            old: Vec::new(),
        }
    }
}

/// A rectangle relative to a host (x, y, w, h).
pub type HostRect = (f32, f32, f32, f32);

impl NoxxApp {
    /// Start of a frame: release replaced images.
    pub(super) fn ambient_begin(&mut self, window: &mut Window) {
        for old in self.amb.old.drain(..) {
            let _ = window.drop_image(old);
        }
        // My Wave blurred cards not drawn last frame go back to the atlas.
        let used = std::mem::take(&mut self.amb.wave_used);
        let gone: Vec<String> = self.amb.wave_blur.keys().filter(|k| !used.contains(k)).cloned().collect();
        for k in gone {
            if let Some(img) = self.amb.wave_blur.remove(&k) {
                self.amb.old.push(img);
            }
        }
    }

    /// The now-playing glow (nowplaying.js:453-536) behind a host `host_w`×`host_h`
    /// whose cover sits at `cover` (host coordinates): two additive radial orbs in the
    /// cover's colours on a 48 px canvas stretched over the host (the upscale is the
    /// blur), redrawn at ≤ 30 fps while playing; it fades out over 200 ms when paused,
    /// hidden or turned off. `key` names the host ("rail", "page").
    pub(super) fn orb_layer(
        &mut self,
        key: &'static str,
        host_w: f32,
        host_h: f32,
        cover: HostRect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let st = self.state.read(cx);
        let p = &st.prefs;
        let playing = st.player.playing && !st.player.loading;
        // glowWanted (nowplaying.js:475-477): the pref, playing, not Performance mode.
        let wanted = p.np_glow && playing && !p.perf_mode;
        let k = (p.np_glow_intensity / 100.0).clamp(0.0, 1.0);
        let light = super::glow::is_light(p, self.glow.auto);
        let now = Instant::now();
        let fade_ms = motion::ui_ms(200);
        let canvas = self.amb.canvases.entry(key).or_default();
        let mut on = canvas.on.unwrap_or_else(|| Tween::settled(0.0));
        on.retarget(if wanted { 1.0 } else { 0.0 }, fade_ms, now);
        canvas.on = Some(on);
        let (vis, fading) = on.at(now);
        if !wanted && !fading {
            // stopGlow: the levels reset and the canvas is released.
            if let Some(img) = canvas.img.take() {
                self.amb.old.push(img);
            }
            canvas.at = None;
            if self.amb.canvases.values().all(|c| c.img.is_none()) {
                self.amb.orb = OrbState::default();
                self.amb.orb_step = None;
            }
            return None;
        }
        // Step the shared levels once per frame, from the engine's spectrum.
        if wanted {
            let due = self.amb.orb_step.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(4));
            if due {
                let dt = self.amb.orb_step.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(1.0 / 30.0);
                let spec = self.state.read(cx).backend().spectrum();
                let (bass, mid) = orb_bands(&spec);
                self.amb.orb.step(bass, mid, dt);
                self.amb.orb_step = Some(now);
            }
        }
        // Colours: the cover's two (shaded), else a neutral grey (nowplaying.js:499).
        // The mono look keeps them grey (the cover's colours would break it).
        let pair = if crate::theme::is_mono() { Some(crate::theme::accent_pair()) } else { self.glow.pair };
        let (a, b) = match pair {
            Some((a, b)) => (shade(a, 0.2, light), shade(b, 0.14, light)),
            None => (0xB3B3B3, 0xB3B3B3),
        };
        let (w, h) = orb_canvas(host_w, host_h);
        let (sx, sy) = (w as f32 / host_w.max(1.0), h as f32 / host_h.max(1.0));
        let centre = ((cover.0 + cover.2 / 2.0) * sx, (cover.1 + cover.3 / 2.0) * sy, cover.2 * sx);
        let st = self.amb.orb;
        let canvas = self.amb.canvases.entry(key).or_default();
        let redraw = wanted && canvas.at.is_none_or(|t| now.duration_since(t) >= orb_frame().saturating_sub(Duration::from_millis(2)));
        if redraw || canvas.img.is_none() {
            // One extra texel all round, drawn outside the host: GPUI's atlas has no
            // padding and samples linearly, so the image's outer half-texel picks up
            // whatever sits next to it in the atlas and flickers. That band now lies
            // outside the panel, where the clip hides it.
            let (cx0, cy0, base) = centre;
            let px = orb_pad(orb_pixels(w + 2, h + 2, &orbs(&st, k, (cx0 + 1.0, cy0 + 1.0, base), a, b)));
            if let Some(img) = super::glow::render_image(px) {
                if let Some(old) = canvas.img.replace(img) {
                    self.amb.old.push(old);
                }
                canvas.at = Some(now);
            }
        }
        let orb_img = self.amb.canvases.get(key).and_then(|c| c.img.clone())?;
        if wanted {
            motion::request_tick_in(orb_frame(), window, cx);
        } else if fading {
            motion::request_tick(window, cx);
        }
        // nowplaying.css:77-79: opacity .85, .7 on light themes.
        let alpha = if light { 0.7 } else { 0.85 };
        // The image reaches one texel past each edge (see orb_pad); its corners stay
        // concentric with the host's.
        let (tw, th) = (host_w / w as f32, host_h / h as f32);
        Some(
            div()
                .absolute()
                .top(px(-th))
                .left(px(-tw))
                .w(px(host_w + 2.0 * tw))
                .h(px(host_h + 2.0 * th))
                .child(img(orb_img).size_full().object_fit(ObjectFit::Fill).opacity(alpha * vis).rounded(rx(crate::theme::CARD_R + tw.min(th))))
                .into_any_element(),
        )
    }

    /// The karaoke visualizer (lyrics.js:710-790): 28 white bars along the bottom,
    /// shown without lyrics when "Visualizer in full karaoke mode" is on and with
    /// them when "Visualizer with lyrics" is. While paused the bars sink to the floor.
    pub fn karaoke_viz(&mut self, vw: f32, vh: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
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
            self.amb.tvk_at = None;
            return None;
        }
        let playing = st.player.playing && !st.player.loading;
        let opacity = (p.viz_opacity / 100.0).clamp(0.1, 1.0);
        let g = tvk_geom(vw, vh);
        let now = Instant::now();
        let dt = self.amb.tvk_at.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(1.0 / 30.0);
        self.amb.tvk_at = Some(now);
        if playing {
            // The smoothed spectrum (Settings › visualizer smoothness and sensitivity).
            self.fx.use_audio();
            for i in 0..TVK_BARS {
                self.amb.tvk[i] = tvk_height(&self.fx.levels, i, g.usable);
            }
            motion::request_tick_in(orb_frame(), window, cx);
        } else if tvk_settle(&mut self.amb.tvk, dt) {
            motion::request_tick_in(orb_frame(), window, cx);
        }
        let heights = self.amb.tvk;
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
                            let (x0, y1) = (f32::from(b.origin.x) + g.x0 * k, f32::from(b.origin.y) + f32::from(b.size.height));
                            for (i, bh) in heights.iter().enumerate() {
                                let x = x0 + i as f32 * (g.bw + g.gap) * k;
                                let bounds = Bounds::new(
                                    point(gpui_kit::px(x), gpui_kit::px(y1 - bh * k)),
                                    size(gpui_kit::px(g.bw * k), gpui_kit::px(bh * k)),
                                );
                                // roundRect radius min(bw/2, 3) (lyrics.js:760).
                                let r = (g.bw / 2.0).min(3.0).min(bh / 2.0) * k;
                                window.paint_quad(fill(bounds, color).corner_radii(gpui_kit::px(r)));
                            }
                        },
                    )
                    .w(px(g.w))
                    .h(px(g.h)),
                )
                .into_any_element(),
        )
    }

    /// A blurred copy of a My Wave cover for the near cards (discover.css:82
    /// `.near { filter: blur(4px) }`): GPUI cannot blur at draw time, so the cover
    /// already in the image cache is shrunk and blurred once on a worker, then
    /// cross-faded over the sharp one by distance. `card` is the card's full size.
    pub(super) fn wave_blur(&mut self, src: &str, card: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        let url = super::images::sized(src, card);
        self.amb.wave_used.push(url.clone());
        if let Some(img) = self.amb.wave_blur.get(&url) {
            return Some(img.clone());
        }
        if self.amb.wave_pending.is_some() {
            return None;
        }
        let res: Resource = if url.starts_with("http://") || url.starts_with("https://") {
            Resource::Uri(SharedUri::from(url.clone()))
        } else {
            std::path::PathBuf::from(url.clone()).into()
        };
        let Some(Ok(img)) = self.images.update(cx, |c, cx| c.load(&res, window, cx)) else {
            return None;
        };
        let isz = img.size(0);
        let bytes = img.as_bytes(0)?.to_vec();
        let (w, h) = (isz.width.0.max(0) as u32, isz.height.0.max(0) as u32);
        self.amb.wave_pending = Some(url.clone());
        let task = cx.background_executor().spawn(async move { blur_card(w, h, bytes, card) });
        cx.spawn(async move |this, cx| {
            let baked = task.await;
            let _ = this.update(cx, |this, cx| {
                this.amb.wave_pending = None;
                if let Some(img) = baked.and_then(super::glow::render_image) {
                    if let Some(old) = this.amb.wave_blur.insert(url, img) {
                        this.amb.old.push(old);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        None
    }
}

/// A cover (BGRA, channel order kept) shrunk to 64 px and blurred by 4 card px.
pub fn blur_card(w: u32, h: u32, bgra: Vec<u8>, card: f32) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::RgbaImage::from_raw(w, h, bgra)?;
    let small = image::imageops::thumbnail(&img, 64, 64);
    let sigma = 4.0 * small.width() as f32 / card.max(1.0);
    let out = image::imageops::blur(&small, sigma.max(0.3));
    let (bw, bh) = out.dimensions();
    Some((bw, bh, out.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::{OrbState, TVK_MIN_H, blur_card, orb_bands, orb_canvas, orb_pixels, orbs, shade, tvk_geom, tvk_height, tvk_settle};

    #[test]
    fn orb_canvas_follows_the_host_shape() {
        assert_eq!(orb_canvas(320.0, 640.0), (48, 96));
        assert_eq!(orb_canvas(1000.0, 100.0), (48, 24));
        assert_eq!(orb_canvas(100.0, 1000.0), (48, 160));
    }

    #[test]
    fn bands_average_bass_and_mids() {
        let mut spec = vec![0.0f32; 64];
        for v in spec.iter_mut().take(4) {
            *v = 1.0;
        }
        assert_eq!(orb_bands(&spec), (1.0, 0.0));
        let mut spec = vec![0.0f32; 64];
        for v in spec.iter_mut().take(24).skip(5) {
            *v = 0.5;
        }
        let (b, m) = orb_bands(&spec);
        assert_eq!(b, 0.0);
        assert!((m - 0.5).abs() < 1e-6);
        assert_eq!(orb_bands(&[]), (0.0, 0.0));
    }

    #[test]
    fn levels_ease_like_nowplaying_js_at_30_fps() {
        let mut s = OrbState::default();
        s.step(1.0, 1.0, 1.0 / 30.0);
        assert!((s.energy - 0.35).abs() < 1e-5);
        assert!((s.mid - 0.25).abs() < 1e-5);
        // Two 60 fps steps land where one 30 fps step does.
        let mut a = OrbState::default();
        a.step(1.0, 1.0, 1.0 / 60.0);
        a.step(1.0, 1.0, 1.0 / 60.0);
        assert!((a.energy - s.energy).abs() < 1e-4);
    }

    #[test]
    fn orb_sizes_follow_the_formulas() {
        let st = OrbState { energy: 1.0, mid: 0.5, t: 0.0 };
        let [o1, o2] = orbs(&st, 0.6, (24.0, 30.0, 40.0), 0x112233, 0x445566);
        assert!((o1.r - 40.0 * (0.62 + 0.3 * 1.1)).abs() < 1e-4);
        assert!((o1.alpha - (1.0f32 * (0.3 + 0.6 * 0.85)).min(1.0)).abs() < 1e-4);
        // Orb 2 starts 0.28 base right and 0.55 base below the cover centre.
        assert!((o2.x - (24.0 + 0.28 * 40.0)).abs() < 1e-4);
        assert!((o2.y - (30.0 + 0.55 * 40.0)).abs() < 1e-4);
        assert!((o2.r - 40.0 * (0.5 + 0.3 * 0.5 * 1.1)).abs() < 1e-4);
        assert_eq!((o1.rgb, o2.rgb), (0x112233, 0x445566));
    }

    #[test]
    fn orbs_add_up_and_fade_to_clear() {
        let o = super::Orb { x: 10.0, y: 10.0, r: 8.0, alpha: 0.5, rgb: 0xFF0000 };
        let (w, h, px) = orb_pixels(20, 20, &[o, o]);
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(h, 20);
        // Centre: two half-alpha orbs add up to nearly opaque red (BGRA).
        let c = at(9, 9);
        assert!(c[3] > 220, "{c:?}");
        assert_eq!((c[0], c[1], c[2]), (0, 0, 255));
        // Outside the radius: clear, but still red so the upscale has no dark rim.
        let e = at(0, 0);
        assert_eq!(e[3], 0);
        assert_eq!(e[2], 255);
    }

    #[test]
    fn shade_mutes_and_darkens() {
        let s = shade(0xFF0000, 0.2, false);
        let (h, sat, l) = crate::palette::hex_to_hsl(s);
        assert!(h < 2.0 || h > 358.0);
        assert!((sat - 62.0).abs() <= 1.0, "{sat}");
        assert!((l - 52.0).abs() <= 1.0, "{l}");
        assert_eq!(crate::palette::hex_to_hsl(shade(0x808080, 0.0, false)).1, 0.0);
        assert!((crate::palette::hex_to_hsl(shade(0x3366CC, 0.0, true)).2 - 76.0).abs() <= 1.0);
    }

    #[test]
    fn karaoke_bars_follow_lyrics_js() {
        // 1400×900 window: canvas 760 (capped) × 76.
        let g = tvk_geom(1400.0, 900.0);
        assert_eq!((g.w, g.h), (760.0, 77.0));
        assert_eq!(g.gap, 6.0);
        assert_eq!(g.bw, ((760.0 - 6.0 * 27.0) / 28.0f32).floor());
        let used = 28.0 * g.bw + 27.0 * g.gap;
        assert!((g.x0 - (760.0 - used) / 2.0).abs() < 1e-4);
        assert_eq!(g.usable, 77.0 - 6.0);
        // Small window: the minimum sizes.
        let s = tvk_geom(400.0, 300.0);
        assert_eq!((s.w, s.h, s.gap), (360.0, 52.0, 3.0));
        assert!(s.bw >= 4.0);
        let mut l = [0.0f32; 64];
        assert_eq!(tvk_height(&l, 0, 50.0), TVK_MIN_H);
        l[2] = 1.0;
        l[3] = 1.0;
        assert!((tvk_height(&l, 1, 50.0) - (4.0 + 0.78 * 50.0)).abs() < 1e-4);
    }

    #[test]
    fn karaoke_bars_sink_15_percent_a_frame_when_paused() {
        let mut h = [24.0f32; 28];
        assert!(tvk_settle(&mut h, 1.0 / 30.0));
        assert!((h[0] - (24.0 - 20.0 * 0.15)).abs() < 1e-4);
        for _ in 0..200 {
            tvk_settle(&mut h, 1.0 / 30.0);
        }
        assert!(!tvk_settle(&mut h, 1.0 / 30.0));
    }

    #[test]
    fn blurred_card_keeps_size_and_channels() {
        let px: Vec<u8> = [10u8, 20, 200, 255].repeat(128 * 128);
        let (w, h, out) = blur_card(128, 128, px, 200.0).unwrap();
        assert_eq!((w, h), (64, 64));
        assert_eq!(out[2], 200);
    }
}
