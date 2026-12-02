//! Album glow, banners, the background image, the mesh gradient and the
//! frosted glass behind the cards (Settings > Theme > Background and glass,
//! Settings > Banners > Background).
//!
//! GPUI cannot blur at draw time, so covers are fetched (remote covers over
//! http), decoded, shrunk and blurred once on a worker thread, like the
//! switcher's ambient/background images, and drawn stretched. The same pass
//! measures the cover's colour for the "Auto (album)" theme.
//!
//! Layers, bottom to top (Tauri: `.th-mesh`, `#cover-bg`, `#custom-bg`,
//! cards' `backdrop-filter`, `.nx-dim`):
//! mesh → album glow → background image → frosted copy of the image under
//! each card → darken. The cards themselves are see-through (theme
//! `see_through`, alpha = Card opacity) whenever something is behind them.

use super::{Layout, NoxxApp};
use crate::model::{Fit, NoxxLayout, Prefs, ThemeMode};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::*;
use smallvec::SmallVec;
use std::sync::Arc;
use std::time::Duration;

/// Theme colours measured from a cover (themes.js "deriveAuto").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoColor {
    pub accent: u32,
    pub light: bool,
    pub intensity: f32,
    pub brightness: f32,
}

/// What the cover images were (or are being) baked from.
#[derive(Clone, Debug, PartialEq)]
struct CoverKey {
    art: Option<String>,
    banner: Option<String>,
    banner_blur: u32,
    fade: u32,
}

/// What the background image and its frosted copy were baked from.
#[derive(Clone, Debug, PartialEq)]
struct BgKey {
    path: String,
    blur: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct FrostKey {
    path: String,
    sigma: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct MeshKey {
    c1: u32,
    c2: u32,
    light: bool,
    ground: u32,
    w: u32,
    h: u32,
}

#[derive(Default)]
pub struct Glow {
    key: Option<CoverKey>,
    pending: Option<CoverKey>,
    /// Blurred cover for the window background (and the now-playing glow).
    pub image: Option<Arc<RenderImage>>,
    /// The glow being replaced, faded out under the new one.
    prev: Option<Arc<RenderImage>>,
    /// Lightly blurred cover (or banner media) for the right panel and page banners.
    pub banner: Option<Arc<RenderImage>>,
    pub auto: Option<AutoColor>,
    /// Background image (Banners > Background media), blurred as set.
    pub bg: Option<Arc<RenderImage>>,
    bg_key: Option<BgKey>,
    /// Unblurred, half-size copy of the background image for re-baking the frost.
    bg_src: Option<(String, Arc<image::RgbaImage>)>,
    /// The background image blurred by Blur (theme), drawn under the cards only.
    frost: Option<Arc<RenderImage>>,
    frost_key: Option<FrostKey>,
    mesh: Option<Arc<RenderImage>>,
    mesh_key: Option<MeshKey>,
    pub seq: u64,
    old: Vec<Arc<RenderImage>>,
    /// The frost cut to each card (GPUI clips to rectangles only, so a rounded card
    /// gets its own rounded image): which frost/window it was cut for, and the pieces.
    frost_cut_key: Option<(usize, i32, i32)>,
    frost_cut: Vec<([i32; 4], Arc<RenderImage>)>,
}

/// Pixels baked on a worker (BGRA, ready for a RenderImage).
pub type Px = (u32, u32, Vec<u8>);

pub struct Baked {
    pub glow: Option<Px>,
    pub banner: Option<Px>,
    pub auto: Option<AutoColor>,
}

fn to_bgra(img: &image::RgbaImage, bright: f32, sat: f32) -> Px {
    let (w, h) = img.dimensions();
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for p in img.pixels() {
        let [r, g, b, a] = p.0;
        let (r, g, b) = (r as f32, g as f32, b as f32);
        let l = 0.299 * r + 0.587 * g + 0.114 * b;
        let f = |v: f32| ((l + (v - l) * sat) * bright).clamp(0.0, 255.0) as u8;
        out.extend_from_slice(&[f(b), f(g), f(r), a]);
    }
    (w, h, out)
}

/// Fade the bottom of a BGRA image to transparent from `from` (0..1 of the
/// height) down: banners then melt into whatever panel they sit on, see-through
/// or not, without a hard edge (no masks at draw time in GPUI).
pub fn fade_bottom((w, h, mut px): Px, from: f32) -> Px {
    let from = from.clamp(0.0, 0.99);
    for y in 0..h {
        let t = y as f32 / (h.max(2) - 1) as f32;
        let k = if t <= from { 1.0 } else { 1.0 - ((t - from) / (1.0 - from)).clamp(0.0, 1.0) };
        let k = k * k * (3.0 - 2.0 * k);
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            for c in &mut px[i..i + 4] {
                *c = (*c as f32 * k).round() as u8;
            }
        }
    }
    (w, h, px)
}

/// The cover's accent (heaviest of 24 hue bins, weighted by saturation).
pub fn auto_color(img: &image::RgbaImage) -> Option<AutoColor> {
    let mut bins = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 24];
    let mut lum_sum = 0.0;
    let mut sat_sum = 0.0;
    let mut n = 0.0;
    for p in img.pixels() {
        let [r, g, b, _] = p.0;
        let hex = (r as u32) << 16 | (g as u32) << 8 | b as u32;
        let (h, s, l) = crate::palette::hex_to_hsl(hex);
        let (s, l) = (s / 100.0, l / 100.0);
        lum_sum += crate::palette::rel_lum(hex);
        n += 1.0;
        if s < 0.15 || !(0.1..=0.9).contains(&l) {
            continue;
        }
        sat_sum += s;
        let bin = ((h / 15.0) as usize).min(23);
        let e = &mut bins[bin];
        e.0 += r as f32 * s;
        e.1 += g as f32 * s;
        e.2 += b as f32 * s;
        e.3 += s;
    }
    if n == 0.0 {
        return None;
    }
    let (best, w) = bins
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.3.total_cmp(&b.1.3))
        .map(|(i, e)| (i, e.3))?;
    if w <= 0.0 {
        return None;
    }
    let e = bins[best];
    let accent = ((e.0 / w) as u32) << 16 | ((e.1 / w) as u32) << 8 | (e.2 / w) as u32;
    let lum = lum_sum / n;
    let light = lum > 0.58;
    let sat = sat_sum / n;
    Some(AutoColor {
        accent,
        light,
        intensity: (sat * 90.0).round().clamp(20.0, 85.0),
        brightness: if light {
            (55.0 + (lum - 0.58) / 0.42 * 20.0).clamp(55.0, 75.0)
        } else {
            (40.0 + lum.min(0.58) / 0.58 * 20.0).round().clamp(40.0, 60.0)
        },
    })
}

/// Decode, shrink and blur a cover (and the banner media, when set). Blocking;
/// run on a worker. The glow uses app.js `paintCoverBg`'s filter
/// (`saturate(1.2) brightness(.8)`).
pub fn bake(art: Option<&[u8]>, banner: Option<&[u8]>, banner_blur: f32, fade: f32) -> Baked {
    let art = art.and_then(|b| image::load_from_memory(b).ok());
    let ban = banner.and_then(|b| image::load_from_memory(b).ok());
    let glow = art
        .as_ref()
        .map(|img| to_bgra(&img.thumbnail(96, 96).fast_blur(6.0).to_rgba8(), 0.8, 1.2));
    let banner = ban.as_ref().or(art.as_ref()).map(|img| {
        let t = img.thumbnail(160, 160);
        let t = if banner_blur > 0.0 { t.fast_blur(banner_blur) } else { t };
        fade_bottom(to_bgra(&t.to_rgba8(), 0.8, 1.1), fade)
    });
    let auto = art.as_ref().and_then(|img| auto_color(&img.thumbnail(48, 48).to_rgba8()));
    Baked { glow, banner, auto }
}

/// A background image blurred by `radius`, plus an unblurred half-size copy
/// for the frost.
pub fn bake_bg(path: &str, radius: f32) -> Option<(Px, Arc<image::RgbaImage>)> {
    let img = image::open(path).ok()?;
    let small = img.thumbnail(1280, 1280);
    let half = Arc::new(small.thumbnail(640, 640).to_rgba8());
    let out = if radius > 0.0 { small.fast_blur(radius) } else { small };
    Some((to_bgra(&out.to_rgba8(), 1.0, 1.0), half))
}

/// The part of `src` (cover-fitted to a `vw`×`vh` window) under the window rect
/// `[x, y, w, h]`, as BGRA pixels.
fn frost_piece(src: &RenderImage, vw: f32, vh: f32, [x, y, w, h]: [f32; 4]) -> Option<Px> {
    let sz = src.size(0);
    let (iw, ih) = (sz.width.0 as u32, sz.height.0 as u32);
    let bytes = src.as_bytes(0)?;
    crop_cover(bytes, iw, ih, vw, vh, [x, y, w, h])
}

/// Pure part of [`frost_piece`].
fn crop_cover(bytes: &[u8], iw: u32, ih: u32, vw: f32, vh: f32, [x, y, w, h]: [f32; 4]) -> Option<Px> {
    if iw == 0 || ih == 0 || w < 1.0 || h < 1.0 || bytes.len() < (iw * ih * 4) as usize {
        return None;
    }
    let s = (vw / iw as f32).max(vh / ih as f32);
    let (ox, oy) = ((vw - iw as f32 * s) / 2.0, (vh - ih as f32 * s) / 2.0);
    let to = |v: f32, o: f32, max: u32| (((v - o) / s).round().max(0.0) as u32).min(max);
    let (x0, y0) = (to(x, ox, iw - 1), to(y, oy, ih - 1));
    let (x1, y1) = (to(x + w, ox, iw).max(x0 + 1), to(y + h, oy, ih).max(y0 + 1));
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut out = Vec::with_capacity((cw * ch * 4) as usize);
    for row in y0..y1 {
        let a = ((row * iw + x0) * 4) as usize;
        out.extend_from_slice(&bytes[a..a + (cw * 4) as usize]);
    }
    Some((cw, ch, out))
}

/// The frost: the half-size background blurred by `sigma` (full-size pixels)
/// with the cards' `saturate(120%)`.
pub fn bake_frost(half: &image::RgbaImage, sigma: f32) -> Px {
    let s = (sigma / 2.0).max(0.0);
    let b = if s > 0.0 { image::imageops::fast_blur(half, s) } else { half.clone() };
    to_bgra(&b, 1.0, 1.2)
}

/// Blurring an image already blurred by `a` again by `b`: Gaussians add in
/// quadrature. The frost is the background image's own blur plus the glass
/// blur, baked in one pass.
pub fn stacked_blur(a: f32, b: f32) -> f32 {
    (a.max(0.0).powi(2) + b.max(0.0).powi(2)).sqrt()
}

pub fn render_image((w, h, bgra): Px) -> Option<Arc<RenderImage>> {
    let buf = image::RgbaImage::from_raw(w, h, bgra)?;
    let frames: SmallVec<[image::Frame; 1]> = SmallVec::from_elem(image::Frame::new(buf), 1);
    Some(Arc::new(RenderImage::new(frames)))
}

/// Remote covers are fetched over http; anything else is a file.
fn local(path: &str) -> bool {
    !path.starts_with("http://") && !path.starts_with("https://")
}

async fn load_bytes(src: String, ex: BackgroundExecutor) -> Option<Vec<u8>> {
    if local(&src) {
        let path = src.strip_prefix("file://").map(str::to_string).unwrap_or(src);
        ex.spawn(async move { std::fs::read(&path).ok() }).await
    } else {
        // A 300 px variant is plenty for a 96 px glow and a 160 px banner.
        crate::http::get_bytes(super::images::sized(&src, 200.0)).await
    }
}

// ---------------------------------------------------------------- what to draw

/// The background layers for this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    pub mesh: bool,
    /// Album glow opacity (0 = not drawn).
    pub glow: f32,
    /// Background image opacity (0 = not drawn).
    pub bg: f32,
    /// A frosted copy of the background image under the cards.
    pub frost: bool,
    /// Darken layer opacity.
    pub dim: f32,
    /// Cards are see-through (Card opacity applies).
    pub see_through: bool,
}

/// Tauri: `#cover-bg` opacity is `--nx-glow` × `--cover-bg-brightness`; the mesh
/// hides under the cover background and background media; Performance mode
/// (`body.perf`) hides the cover background and the blur and makes the cards
/// solid.
pub fn backdrop(p: &Prefs, has_glow: bool, has_bg: bool) -> Backdrop {
    let pct = |v: f32| (v / 100.0).clamp(0.0, 1.0);
    let cover_on = p.cover_bg && has_glow;
    let glow = if cover_on && !p.perf_mode { pct(p.noxx_glow) * pct(p.cover_bg_brightness) } else { 0.0 };
    let bg = if has_bg { pct(p.bg_opacity) } else { 0.0 };
    let mesh = p.mesh && !cover_on && p.bg_media.is_none();
    Backdrop {
        mesh,
        glow,
        bg,
        frost: bg > 0.0 && p.noxx_blur > 0.0 && !p.perf_mode,
        dim: pct(p.noxx_dim).min(0.9),
        see_through: !p.perf_mode && (glow > 0.0 || bg > 0.0 || mesh),
    }
}

/// Window rects (x, y, w, h; unscaled) of the cards that frost what is behind
/// them: side bar (a card in the Full layout), main panel, right panel, player.
pub fn card_rects(lay: &Layout, rail_card: bool) -> Vec<[f32; 4]> {
    let y = TOPBAR_H;
    let mut out = Vec::with_capacity(4);
    if rail_card {
        out.push([12.0, y, lay.rail_w, lay.body_h]);
    }
    let main_x = 12.0 + lay.rail_w + 8.0;
    out.push([main_x, y, lay.main_w, lay.body_h]);
    if lay.right_w > 0.0 {
        out.push([main_x + lay.main_w + 10.0, y, lay.right_w, lay.body_h]);
    }
    out.push([12.0, lay.vh - 12.0 - NOW_H, lay.vw - 24.0, NOW_H]);
    out
}

// ---------------------------------------------------------------- mesh gradient

/// themes.js `meshColors`: cover colours (Mesh colour from the current cover),
/// greys for the black-and-white look, else the accent and its hue + 40°;
/// "Mesh follows theme intensity" greys them by 1 - intensity.
pub fn mesh_colors(accent: u32, intensity: f32, cover: Option<u32>, use_cover: bool, follow: bool) -> (u32, u32) {
    let shift = |c: u32| {
        let (h, s, l) = crate::palette::hex_to_hsl(c);
        crate::palette::hsl_to_hex((h + 40.0) % 360.0, s, l)
    };
    let (c1, c2) = match cover.filter(|_| use_cover) {
        Some(c) => (c, shift(c)),
        None if intensity / 100.0 < 0.08 => (0x9E9E9E, 0x757575),
        None => (accent, shift(accent)),
    };
    if follow {
        let k = (intensity / 100.0).clamp(0.0, 1.0);
        (crate::palette::mix(c1, 0x9E9E9E, 1.0 - k), crate::palette::mix(c2, 0x9E9E9E, 1.0 - k))
    } else {
        (c1, c2)
    }
}

/// themes.js `meshGradient` rendered to BGRA: the ground, two radial
/// gradients (ellipse at 20% 0% to 70%, at 85% 5% to 65%, CSS farthest-corner
/// sizing) and a fade back to the ground from 35% to 85% down.
pub fn mesh_pixels(w: u32, h: u32, c1: u32, c2: u32, ground: u32, light: bool) -> Px {
    let rgb = |c: u32| [((c >> 16) & 0xFF) as f32, ((c >> 8) & 0xFF) as f32, (c & 0xFF) as f32];
    let (a1, a2) = if light { (0.22, 0.18) } else { (0.55, 0.45) };
    let g = rgb(ground);
    let spots = [(0.85f32, 0.05f32, rgb(c2), a2, 0.65f32), (0.20, 0.0, rgb(c1), a1, 0.70)];
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let fy = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let fx = (x as f32 + 0.5) / w as f32;
            let mut col = g;
            for (cx, cy, c, a, stop) in spots {
                // farthest-side radii, then √2 so the ellipse meets the far corner.
                let rx = cx.max(1.0 - cx) * w as f32;
                let ry = cy.max(1.0 - cy) * h as f32;
                let dx = (fx - cx) * w as f32 / rx;
                let dy = (fy - cy) * h as f32 / ry;
                let t = (dx * dx + dy * dy).sqrt() / std::f32::consts::SQRT_2;
                let k = a * (1.0 - t / stop).clamp(0.0, 1.0);
                for i in 0..3 {
                    col[i] += (c[i] - col[i]) * k;
                }
            }
            let k = ((fy - 0.35) / 0.5).clamp(0.0, 1.0);
            for i in 0..3 {
                col[i] += (g[i] - col[i]) * k;
            }
            out.extend_from_slice(&[col[2].round() as u8, col[1].round() as u8, col[0].round() as u8, 255]);
        }
    }
    (w, h, out)
}

/// The Library and its pages: Minimal shows one Library page with tabs, Full
/// puts every page in the side bar (look-noxx.js).
pub fn full_layout(p: &Prefs) -> bool {
    p.noxx_layout == NoxxLayout::Full
}

pub fn object_fit(f: Fit) -> ObjectFit {
    match f {
        Fit::Fit => ObjectFit::Contain,
        Fit::Zoom => ObjectFit::Cover,
        Fit::Stretch => ObjectFit::Fill,
    }
}

impl NoxxApp {
    /// Start baking the playing cover (and the background image) when they change.
    pub(super) fn sync_glow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for old in self.glow.old.drain(..) {
            let _ = window.drop_image(old);
        }
        let st = self.state.read(cx);
        let p = &st.prefs;
        let want = CoverKey {
            art: st.player.current.as_ref().and_then(|t| t.artwork.clone()).filter(|a| !a.is_empty()),
            banner: p.banner_media.clone(),
            banner_blur: p.banner_blur.round().max(0.0) as u32,
            fade: p.banner_fade.round().clamp(0.0, 100.0) as u32,
        };
        let bg = p.bg_media.clone().map(|path| BgKey { path, blur: p.bg_blur.round().max(0.0) as u32 });
        let frost_sigma = stacked_blur(p.bg_blur, p.noxx_blur).round() as u32;
        let frost_on = p.noxx_blur > 0.0 && !p.perf_mode;
        if Some(&want) != self.glow.key.as_ref() && Some(&want) != self.glow.pending.as_ref() {
            self.start_cover_bake(want, cx);
        }
        if bg != self.glow.bg_key {
            self.glow.bg_key = bg.clone();
            match bg {
                None => {
                    self.glow.old.extend(self.glow.bg.take());
                    self.glow.old.extend(self.glow.frost.take());
                    self.glow.bg_src = None;
                    self.glow.frost_key = None;
                }
                Some(key) => {
                    let task = cx.background_executor().spawn({
                        let key = key.clone();
                        async move { bake_bg(&key.path, key.blur as f32) }
                    });
                    cx.spawn(async move |this, cx| {
                        let baked = task.await;
                        let _ = this.update(cx, |this, cx| {
                            if this.glow.bg_key.as_ref() != Some(&key) {
                                return;
                            }
                            let (img, src) = match baked {
                                Some((px, half)) => (render_image(px), Some((key.path.clone(), half))),
                                None => (None, None),
                            };
                            if img.is_none() {
                                this.info("Couldn't open that image", cx);
                            }
                            this.glow.old.extend(std::mem::replace(&mut this.glow.bg, img));
                            this.glow.bg_src = src;
                            // A new source: the frost is re-baked from it.
                            this.glow.frost_key = None;
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
        }
        // The frost follows the decoded background, so it waits for it.
        let frost_want = self
            .glow
            .bg_src
            .as_ref()
            .filter(|_| frost_on)
            .map(|(path, _)| FrostKey { path: path.clone(), sigma: frost_sigma });
        if frost_want != self.glow.frost_key {
            self.glow.frost_key = frost_want.clone();
            match (frost_want, self.glow.bg_src.clone()) {
                (Some(key), Some((_, half))) => {
                    let sigma = key.sigma as f32;
                    let task = cx.background_executor().spawn(async move { bake_frost(&half, sigma) });
                    cx.spawn(async move |this, cx| {
                        let px = task.await;
                        let _ = this.update(cx, |this, cx| {
                            if this.glow.frost_key.as_ref() != Some(&key) {
                                return;
                            }
                            let img = render_image(px);
                            this.glow.old.extend(std::mem::replace(&mut this.glow.frost, img));
                            cx.notify();
                        });
                    })
                    .detach();
                }
                _ => self.glow.old.extend(self.glow.frost.take()),
            }
        }
    }

    fn start_cover_bake(&mut self, want: CoverKey, cx: &mut Context<Self>) {
        self.glow.pending = Some(want.clone());
        if want.art.is_none() && want.banner.is_none() {
            self.glow.pending = None;
            self.glow.key = Some(want);
            self.glow.old.extend(self.glow.image.take());
            self.glow.old.extend(self.glow.prev.take());
            self.glow.old.extend(self.glow.banner.take());
            self.glow.auto = None;
            return;
        }
        cx.spawn(async move |this, cx| {
            let ex = cx.background_executor().clone();
            let art = match want.art.clone() {
                Some(a) => load_bytes(a, ex.clone()).await,
                None => None,
            };
            let banner = match want.banner.clone() {
                Some(b) if Some(&b) != want.art.as_ref() => load_bytes(b, ex.clone()).await,
                _ => None,
            };
            let (blur, fade) = (want.banner_blur as f32, want.fade as f32 / 100.0);
            let baked = ex.spawn(async move { bake(art.as_deref(), banner.as_deref(), blur, fade) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.glow.pending.as_ref() != Some(&want) {
                    return;
                }
                this.glow.pending = None;
                let new_art = this.glow.key.as_ref().map(|k| &k.art) != Some(&want.art);
                this.glow.key = Some(want);
                let img = baked.glow.and_then(render_image);
                // Only a new cover cross-fades; a banner setting keeps the glow as is.
                if new_art || img.is_none() {
                    this.glow.old.extend(this.glow.prev.take());
                    this.glow.prev = std::mem::replace(&mut this.glow.image, img);
                    this.glow.seq += 1;
                    let seq = this.glow.seq;
                    // Release the old glow once it has faded out.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(260)).await;
                        let _ = this.update(cx, |this, cx| {
                            if this.glow.seq == seq {
                                this.glow.old.extend(this.glow.prev.take());
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                } else {
                    this.glow.old.extend(std::mem::replace(&mut this.glow.image, img));
                }
                this.glow.old.extend(std::mem::replace(&mut this.glow.banner, baked.banner.and_then(render_image)));
                this.glow.auto = baked.auto;
                cx.notify();
            });
        })
        .detach();
    }

    /// What is behind the cards this frame (also decides the see-through theme).
    pub(super) fn backdrop_now(&self, cx: &App) -> Backdrop {
        backdrop(&self.state.read(cx).prefs, self.glow.image.is_some(), self.glow.bg.is_some())
    }

    /// Bake the mesh when its colours or the window shape change.
    fn sync_mesh(&mut self, lay: Layout, on: bool, cx: &mut Context<Self>) {
        if !on {
            self.glow.mesh_key = None;
            self.glow.old.extend(self.glow.mesh.take());
            return;
        }
        let p = &self.state.read(cx).prefs;
        let (accent, intensity, light) = match (p.theme_mode, self.glow.auto) {
            (ThemeMode::Auto, Some(a)) => (a.accent, a.intensity, a.light),
            (ThemeMode::Auto, None) => (p.accent, 0.0, false),
            (m, _) => (p.accent, p.intensity, m == ThemeMode::Light),
        };
        let (c1, c2) = mesh_colors(accent, intensity, self.glow.auto.map(|a| a.accent), p.mesh_cover, p.mesh_follow);
        let w = 160;
        let h = ((w as f32 * lay.vh / lay.vw.max(1.0)).round() as u32).clamp(40, 400);
        let key = MeshKey { c1, c2, light, ground: ground_hex(), w, h };
        if self.glow.mesh_key.as_ref() == Some(&key) {
            return;
        }
        let img = render_image(mesh_pixels(w, h, c1, c2, key.ground, light));
        self.glow.mesh_key = Some(key);
        self.glow.old.extend(std::mem::replace(&mut self.glow.mesh, img));
    }

    /// The layers behind the panels (see the module docs for the order).
    pub(super) fn backdrop_layer(&mut self, lay: Layout, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let b = self.backdrop_now(cx);
        self.sync_mesh(lay, b.mesh, cx);
        let p = &self.state.read(cx).prefs;
        let rail_card = full_layout(p);
        let mut out = Vec::new();
        let full = |el: AnyElement| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .overflow_hidden()
                .child(el)
                .into_any_element()
        };
        if let Some(m) = self.glow.mesh.clone().filter(|_| b.mesh) {
            // Tauri: inset -40px.
            out.push(full(
                div()
                    .absolute()
                    .left(px(-40.0))
                    .top(px(-40.0))
                    .w(px(lay.vw + 80.0))
                    .h(px(lay.vh + 80.0))
                    .child(img(m).size_full().object_fit(ObjectFit::Fill))
                    .into_any_element(),
            ));
        }
        if b.glow > 0.0 {
            // Stretched to 130% of the window, centred (style.css `.cover-bg canvas`).
            let (w, h) = (lay.vw * 1.3, lay.vh * 1.3);
            let seq = self.glow.seq;
            let k = b.glow;
            let layer = |g: Arc<RenderImage>| {
                div()
                    .absolute()
                    .left(px(-(w - lay.vw) / 2.0))
                    .top(px(-(h - lay.vh) / 2.0))
                    .w(px(w))
                    .h(px(h))
                    .child(img(g).size_full().object_fit(ObjectFit::Fill))
            };
            if let Some(g) = self.glow.prev.clone() {
                out.push(full(
                    layer(g)
                        .with_animation(SharedString::from(format!("glow-out-{seq}")), crate::motion::anim(200), move |d, t| {
                            d.opacity((1.0 - t) * k)
                        })
                        .into_any_element(),
                ));
            }
            if let Some(g) = self.glow.image.clone() {
                out.push(full(
                    layer(g)
                        .with_animation(SharedString::from(format!("glow-{seq}")), crate::motion::anim(200), move |d, t| {
                            d.opacity(t * k)
                        })
                        .into_any_element(),
                ));
            }
        }
        if let Some(bg) = self.glow.bg.clone().filter(|_| b.bg > 0.0) {
            out.push(full(img(bg).size_full().object_fit(ObjectFit::Cover).opacity(b.bg).into_any_element()));
        }
        if let Some(fr) = self.glow.frost.clone().filter(|_| b.frost) {
            // Each card's backdrop: the same image, blurred, cut to the card. Cover-fit
            // at window size, so it lines up with the sharp one around the cards.
            let key = (Arc::as_ptr(&fr) as usize, lay.vw.round() as i32, lay.vh.round() as i32);
            if self.glow.frost_cut_key != Some(key) {
                self.glow.frost_cut_key = Some(key);
                let old: Vec<_> = self.glow.frost_cut.drain(..).map(|(_, i)| i).collect();
                self.glow.old.extend(old);
            }
            for [x, y, w, h] in card_rects(&lay, rail_card) {
                let r = [x.round() as i32, y.round() as i32, w.round() as i32, h.round() as i32];
                let piece = match self.glow.frost_cut.iter().find(|(k, _)| *k == r) {
                    Some((_, i)) => Some(i.clone()),
                    None => {
                        let i = frost_piece(&fr, lay.vw, lay.vh, [x, y, w, h]).and_then(render_image);
                        if let Some(i) = &i {
                            self.glow.frost_cut.push((r, i.clone()));
                        }
                        i
                    }
                };
                let Some(piece) = piece else { continue };
                out.push(
                    img(piece)
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .rounded(rx(CARD_R))
                        .object_fit(ObjectFit::Fill)
                        .opacity(b.bg)
                        .into_any_element(),
                );
            }
            // Pieces for card sizes no longer on screen (a resize) go back to the atlas.
            let live: Vec<[i32; 4]> = card_rects(&lay, rail_card)
                .iter()
                .map(|[x, y, w, h]| [x.round() as i32, y.round() as i32, w.round() as i32, h.round() as i32])
                .collect();
            let (keep, drop): (Vec<_>, Vec<_>) = self.glow.frost_cut.drain(..).partition(|(k, _)| live.contains(k));
            self.glow.frost_cut = keep;
            self.glow.old.extend(drop.into_iter().map(|(_, i)| i));
        }
        if b.dim > 0.0 {
            out.push(full(div().size_full().bg(ca(0x000000FF).opacity(b.dim)).into_any_element()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in gpui's `test` macro, which shadows `#[test]`.
    use super::{
        Layout, Prefs, auto_color, backdrop, bake, bake_frost, card_rects, fade_bottom, mesh_colors, mesh_pixels, object_fit,
        stacked_blur, to_bgra,
    };
    use crate::model::Fit;
    use crate::theme::{NOW_H, RIGHT_W, TOPBAR_H};
    use gpui_kit::ObjectFit;

    #[test]
    fn crop_cover_cuts_the_card() {
        // 4x2 image shown in an 8x4 window (scale 2): the right half of the window.
        let bytes: Vec<u8> = (0..8u8).flat_map(|i| [i, 0, 0, 255]).collect();
        let (w, h, px) = super::crop_cover(&bytes, 4, 2, 8.0, 4.0, [4.0, 0.0, 4.0, 4.0]).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!([px[0], px[4], px[8], px[12]], [2, 3, 6, 7]);
    }

    #[test]
    fn banner_fades_out_at_the_bottom() {
        let (_, _, px) = fade_bottom((1, 10, vec![200; 40]), 0.38);
        assert_eq!(&px[0..4], &[200; 4]);
        assert_eq!(&px[36..40], &[0; 4]);
        // A later fade keeps more of the image.
        let (_, _, late) = fade_bottom((1, 10, vec![200; 40]), 0.8);
        assert_eq!(&late[24..28], &[200; 4]);
    }

    #[test]
    fn auto_colour_finds_the_dominant_hue() {
        // Mostly saturated red with some grey.
        let img = image::RgbaImage::from_fn(20, 20, |x, _| {
            if x < 15 {
                image::Rgba([200, 40, 40, 255])
            } else {
                image::Rgba([128, 128, 128, 255])
            }
        });
        let a = auto_color(&img).unwrap();
        let (h, _, _) = crate::palette::hex_to_hsl(a.accent);
        assert!(!(15.0..=345.0).contains(&h), "hue {h}");
        assert!(!a.light);
        assert!(a.intensity >= 20.0);
    }

    #[test]
    fn grey_covers_have_no_accent() {
        let img = image::RgbaImage::from_pixel(10, 10, image::Rgba([90, 90, 90, 255]));
        assert!(auto_color(&img).is_none());
    }

    #[test]
    fn bgra_order_and_brightness() {
        let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([200, 100, 50, 255]));
        let (_, _, px) = to_bgra(&img, 1.0, 1.0);
        assert_eq!(px, vec![50, 100, 200, 255]);
        let (_, _, dark) = to_bgra(&img, 0.5, 1.0);
        assert_eq!(dark[2], 100);
    }

    fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn bakes_glow_banner_and_colour_from_cover_bytes() {
        let cover = png(200, 200, [200, 40, 40]);
        let b = bake(Some(&cover), None, 3.0, 0.38);
        let (w, h, px) = b.glow.unwrap();
        assert_eq!((w, h), (96, 96));
        // saturate(1.2) brightness(.8): red stays the strongest channel (BGRA).
        assert!(px[2] > px[1] && px[2] > px[0]);
        assert_eq!(b.banner.unwrap().0, 160);
        assert!(b.auto.is_some());
        // Banner media replaces the banner, not the glow or the colour.
        let media = png(100, 100, [40, 40, 200]);
        let b2 = bake(Some(&cover), Some(&media), 0.0, 0.38);
        let (_, _, ban) = b2.banner.unwrap();
        assert!(ban[0] > ban[2], "banner is the blue media");
        let (_, _, glow) = b2.glow.unwrap();
        assert!(glow[2] > glow[0], "glow is still the red cover");
        // Junk bytes bake nothing instead of failing.
        let none = bake(Some(b"not an image"), None, 3.0, 0.38);
        assert!(none.glow.is_none() && none.banner.is_none() && none.auto.is_none());
    }

    #[test]
    fn blur_stacks_in_quadrature() {
        assert_eq!(stacked_blur(0.0, 24.0), 24.0);
        assert_eq!(stacked_blur(3.0, 4.0), 5.0);
        assert_eq!(stacked_blur(-2.0, 0.0), 0.0);
    }

    #[test]
    fn frost_is_blurred_and_saturated() {
        let mut half = image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 0, 0, 255]));
        for y in 0..20 {
            for x in 20..40 {
                half.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let (w, h, px) = bake_frost(&half, 8.0);
        assert_eq!((w, h), (40, 20));
        // The hard edge at x = 20 is now a ramp.
        let at = |x: u32| px[((10 * w + x) * 4) as usize];
        assert!(at(19) > 0 && at(19) < 255, "{}", at(19));
        assert!(at(20) > 0 && at(20) < 255, "{}", at(20));
        let (_, _, sharp) = bake_frost(&half, 0.0);
        assert_eq!(sharp[((10 * w + 19) * 4) as usize], 0);
    }

    fn prefs() -> Prefs {
        Prefs::default()
    }

    #[test]
    fn glow_strength_is_album_glow_times_cover_brightness() {
        let p = prefs();
        let b = backdrop(&p, true, false);
        assert!((b.glow - 0.6 * 0.3).abs() < 1e-6, "{}", b.glow);
        assert!(b.see_through && !b.mesh && !b.frost && b.dim == 0.0);
        // No cover yet, or Cover background off: no glow, solid cards.
        assert_eq!(backdrop(&p, false, false).glow, 0.0);
        assert!(!backdrop(&p, false, false).see_through);
        let off = Prefs { cover_bg: false, ..prefs() };
        assert_eq!(backdrop(&off, true, false).glow, 0.0);
        let zero = Prefs { noxx_glow: 0.0, ..prefs() };
        assert_eq!(backdrop(&zero, true, false).glow, 0.0);
    }

    #[test]
    fn background_image_frost_and_dim() {
        let p = Prefs { bg_media: Some("C:/bg.png".into()), bg_opacity: 70.0, noxx_dim: 40.0, ..prefs() };
        let b = backdrop(&p, true, true);
        assert!((b.bg - 0.7).abs() < 1e-6);
        assert!(b.frost, "default Blur is 24 px");
        assert!((b.dim - 0.4).abs() < 1e-6);
        let no_blur = Prefs { noxx_blur: 0.0, ..p.clone() };
        assert!(!backdrop(&no_blur, true, true).frost);
        // Darken works without any background too (it dims the ground).
        let dim_only = Prefs { noxx_dim: 90.0, ..prefs() };
        assert!((backdrop(&dim_only, false, false).dim - 0.9).abs() < 1e-6);
    }

    #[test]
    fn performance_mode_drops_glow_and_blur() {
        let p = Prefs { perf_mode: true, bg_media: Some("x.png".into()), ..prefs() };
        let b = backdrop(&p, true, true);
        assert_eq!(b.glow, 0.0);
        assert!(!b.frost && !b.see_through);
        assert!(b.bg > 0.0, "the image itself stays");
    }

    #[test]
    fn mesh_hides_under_cover_background_and_media() {
        let p = Prefs { mesh: true, ..prefs() };
        assert!(!backdrop(&p, true, false).mesh);
        assert!(backdrop(&p, false, false).mesh, "nothing playing: the mesh shows");
        let no_cover = Prefs { cover_bg: false, ..p.clone() };
        assert!(backdrop(&no_cover, true, false).mesh);
        assert!(backdrop(&no_cover, true, false).see_through);
        let media = Prefs { bg_media: Some("x.png".into()), ..no_cover };
        assert!(!backdrop(&media, true, true).mesh);
    }

    fn lay(right: bool) -> Layout {
        Layout { vw: 1400.0, vh: 900.0, rail_w: 178.0, icons: false, right_w: if right { RIGHT_W } else { 0.0 }, main_w: 800.0, body_h: 900.0 - TOPBAR_H - NOW_H - 22.0 }
    }

    #[test]
    fn card_rects_follow_the_shell() {
        let l = lay(true);
        let r = card_rects(&l, false);
        assert_eq!(r.len(), 3);
        assert_eq!(r[0], [12.0 + 178.0 + 8.0, TOPBAR_H, 800.0, l.body_h]);
        assert_eq!(r[1][0], 12.0 + 178.0 + 8.0 + 800.0 + 10.0);
        assert_eq!(r[2], [12.0, 900.0 - 12.0 - NOW_H, 1400.0 - 24.0, NOW_H]);
        // Full layout: the side bar is a card too.
        let full = card_rects(&lay(false), true);
        assert_eq!(full.len(), 3);
        assert_eq!(full[0], [12.0, TOPBAR_H, 178.0, l.body_h]);
    }

    #[test]
    fn mesh_colours_like_themes_js() {
        // Black and white: greys.
        assert_eq!(mesh_colors(0xB69DF8, 0.0, None, false, false), (0x9E9E9E, 0x757575));
        // Vivid accent, not following intensity: accent and hue + 40.
        let (c1, c2) = mesh_colors(0xB69DF8, 100.0, None, false, false);
        assert_eq!(c1, 0xB69DF8);
        let (h1, _, _) = crate::palette::hex_to_hsl(c1);
        let (h2, _, _) = crate::palette::hex_to_hsl(c2);
        assert!((((h2 - h1) + 360.0) % 360.0 - 40.0).abs() < 2.0, "{h1} {h2}");
        // Following intensity at 50: halfway to grey.
        let (f1, _) = mesh_colors(0xFF0000, 50.0, None, false, true);
        assert_eq!(f1, crate::palette::mix(0xFF0000, 0x9E9E9E, 0.5));
        // From the cover.
        assert_eq!(mesh_colors(0xB69DF8, 60.0, Some(0x20C040), true, false).0, 0x20C040);
        assert_eq!(mesh_colors(0xB69DF8, 60.0, None, true, false).0, 0xB69DF8);
    }

    #[test]
    fn mesh_glows_top_and_fades_to_the_ground() {
        let (w, h, px) = mesh_pixels(100, 60, 0xFF0000, 0x0000FF, 0x0C0C0D, false);
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            (px[i + 2], px[i + 1], px[i], px[i + 3])
        };
        // Near point 1 (20% 0%): red. Near point 2 (85% 5%): blue.
        let (r, _, b, a) = at(20, 0);
        assert!(r > 100 && r > b, "{r} {b}");
        assert_eq!(a, 255);
        let (r2, _, b2, _) = at(85, 3);
        assert!(b2 > 90 && b2 > r2, "{r2} {b2}");
        // Bottom: the ground.
        assert_eq!(at(50, h - 1), (0x0C, 0x0C, 0x0D, 255));
    }

    #[test]
    fn banner_fit_maps_to_object_fit() {
        assert!(matches!(object_fit(Fit::Fit), ObjectFit::Contain));
        assert!(matches!(object_fit(Fit::Zoom), ObjectFit::Cover));
        assert!(matches!(object_fit(Fit::Stretch), ObjectFit::Fill));
    }
}
