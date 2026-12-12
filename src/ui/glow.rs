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

/// What the cover images were (or are being) decoded from.
#[derive(Clone, Debug, PartialEq)]
struct CoverKey {
    art: Option<String>,
    banner: Option<String>,
}

/// What the window-shaped images (album glow, karaoke backdrop, panel banner) were
/// baked for: the decoded sources, the window and panel shape, and the banner look.
#[derive(Clone, Debug, PartialEq)]
struct ShapeKey {
    /// The cover the sources were decoded from (a change cross-fades the glow).
    art: Option<String>,
    /// Identity of the decoded sources.
    src: usize,
    glow_h: u32,
    /// Window width in 32 px steps (the karaoke blur is in window pixels).
    vw: u32,
    banner_w: u32,
    banner_blur: u32,
    fade: u32,
    /// Background › Blur and the card glass blur (window px).
    bg_blur: u32,
    glass: u32,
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
    brightness: u32,
    points: [u32; 4],
    blur: u32,
    /// The card glass blur its frosted copy was baked with (0 = none).
    glass: u32,
}

/// Decoded cover and banner, kept for re-baking at a new window shape.
#[derive(Clone)]
pub struct Sources {
    pub art: Option<Arc<image::RgbaImage>>,
    pub banner: Option<Arc<image::RgbaImage>>,
}

#[derive(Default)]
pub struct Glow {
    key: Option<CoverKey>,
    pending: Option<CoverKey>,
    /// Blurred cover for the window background (and the now-playing glow).
    pub image: Option<Arc<RenderImage>>,
    /// The glow being replaced, faded out under the new one.
    prev: Option<Arc<RenderImage>>,
    /// Lightly blurred cover (or banner media) for the right panel and page banners,
    /// baked at the right panel's shape with Tauri's fade.
    pub banner: Option<Arc<RenderImage>>,
    /// Full-screen karaoke backdrop (lyrics.css `.tvk-bg`: blur 40, brightness .55,
    /// saturate 1.1), baked at the window's shape.
    pub tv: Option<Arc<RenderImage>>,
    pub auto: Option<AutoColor>,
    /// The cover's two colours (themes.js `analyzePixels` accent / accent2) for the
    /// now-playing glow orbs.
    pub pair: Option<(u32, u32)>,
    /// Decoded, shrunk sources the window-shaped images are baked from: the cover and
    /// the banner (banner media, or the cover).
    src: Option<Sources>,
    shape: Option<ShapeKey>,
    shape_pending: Option<ShapeKey>,
    /// Background image (Banners > Background media), blurred as set.
    pub bg: Option<Arc<RenderImage>>,
    bg_key: Option<BgKey>,
    /// Unblurred, half-size copy of the background image for re-baking the frost.
    bg_src: Option<(String, Arc<image::RgbaImage>)>,
    /// The background image blurred by Blur (theme), drawn under the cards only.
    frost: Option<Arc<RenderImage>>,
    frost_key: Option<FrostKey>,
    mesh: Option<Arc<RenderImage>>,
    /// The album glow and the mesh blurred again by the card glass blur, for the
    /// frosted card backdrops (like `frost` for the background image).
    glow_frost: Option<Arc<RenderImage>>,
    mesh_frost: Option<Arc<RenderImage>>,
    /// The mesh being replaced, faded out under the new one (themes.js swaps two layers).
    mesh_prev: Option<Arc<RenderImage>>,
    mesh_key: Option<MeshKey>,
    mesh_seq: u64,
    /// The mesh point being dragged in Settings (1 or 2).
    pub mesh_drag: Option<u8>,
    /// Clock of the mesh float (themes.css `thMeshFloat`).
    epoch: Option<std::time::Instant>,
    pub seq: u64,
    old: Vec<Arc<RenderImage>>,
    /// The frost cut to each card (GPUI clips to rectangles only, so a rounded card
    /// gets its own rounded image): which frost/window it was cut for, and the pieces.
    frost_cut_key: Option<(i32, i32)>,
    /// Frost pieces by (source, card index, card rect).
    frost_cut: Vec<((usize, usize, [i32; 4]), Arc<RenderImage>)>,
}

/// Pixels baked on a worker (BGRA, ready for a RenderImage).
pub type Px = (u32, u32, Vec<u8>);

/// What a cover decode yields: the shrunk sources and the colours.
pub struct Baked {
    pub src: Sources,
    pub auto: Option<AutoColor>,
    pub pair: Option<(u32, u32)>,
}

/// The window-shaped images baked from [`Sources`].
pub struct Shaped {
    pub glow: Option<Px>,
    /// The glow blurred again by the card glass blur (None when the glass is off).
    pub glow_frost: Option<Px>,
    pub tv: Option<Px>,
    pub banner: Option<Px>,
}

/// The window and panel sizes the shaped images are cut for (logical px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub vw: f32,
    pub vh: f32,
    /// Right panel width and height (the banner host, app.js `#rp-banner`).
    pub pw: f32,
    pub ph: f32,
}

/// The album-glow canvas size: 64 px wide at the window's aspect, at least 8 high
/// (app.js:2706-2707 `paintCoverBg`).
pub fn glow_size(vw: f32, vh: f32) -> (u32, u32) {
    (64, ((64.0 * vh / vw.max(1.0)).round() as u32).max(8))
}

/// Banner canvas: 200 px tall at the panel's aspect (Tauri paints at the host size
/// times `canvasScale() * 0.5`; the blur is scaled to match, so only sharpness differs).
pub const BANNER_H: u32 = 200;

pub fn banner_size(pw: f32, ph: f32) -> (u32, u32) {
    let w = ((BANNER_H as f32 * pw / ph.max(1.0)).round() as u32).clamp(16, 400);
    (w, BANNER_H)
}

/// Karaoke backdrop canvas: 96 px wide at the window's aspect.
pub fn tv_size(vw: f32, vh: f32) -> (u32, u32) {
    (96, ((96.0 * vh / vw.max(1.0)).round() as u32).clamp(8, 400))
}

/// app.js `paintArt` (:2642-2664) on the CPU: `img` cover-fitted to `w`×`h` with
/// `zoom`, drawn `2·blur` past every edge so the blur does not fade the borders,
/// Gaussian-blurred by `blur` (canvas px), then cut back to `w`×`h`.
pub fn paint_art(img: &image::RgbaImage, w: u32, h: u32, blur: f32, zoom: f32) -> image::RgbaImage {
    let (iw, ih) = img.dimensions();
    let (w, h) = (w.max(1), h.max(1));
    if iw == 0 || ih == 0 {
        return image::RgbaImage::new(w, h);
    }
    let pad = (blur.max(0.0) * 2.0).ceil() as u32;
    let (cw, ch) = (w + pad * 2, h + pad * 2);
    let s = (cw as f32 / iw as f32).max(ch as f32 / ih as f32) * zoom.max(1.0);
    // The part of the image that lands on the padded canvas, centred.
    let (sw, sh) = ((cw as f32 / s).min(iw as f32), (ch as f32 / s).min(ih as f32));
    let (sx, sy) = (((iw as f32 - sw) / 2.0).max(0.0), ((ih as f32 - sh) / 2.0).max(0.0));
    let crop = image::imageops::crop_imm(img, sx as u32, sy as u32, (sw.round() as u32).max(1), (sh.round() as u32).max(1)).to_image();
    let canvas = image::imageops::resize(&crop, cw, ch, image::imageops::FilterType::Triangle);
    let canvas = if blur > 0.0 { image::imageops::blur(&canvas, blur) } else { canvas };
    image::imageops::crop_imm(&canvas, pad, pad, w, h).to_image()
}

/// The softest the panel banner gets (panel px); the Banner blur setting goes higher.
pub const BANNER_MIN_BLUR: f32 = 22.0;

/// `img` fitted to the canvas width (times `zoom`) at the top of a `w`×`h` canvas, its
/// last rows stretched down to the bottom, then Gaussian-blurred by `blur` with `2·blur`
/// of padding so no edge fades in or shows a seam.
pub fn paint_top(img: &image::RgbaImage, w: u32, h: u32, blur: f32, zoom: f32) -> image::RgbaImage {
    let (iw, ih) = img.dimensions();
    let (w, h) = (w.max(1), h.max(1));
    if iw == 0 || ih == 0 {
        return image::RgbaImage::new(w, h);
    }
    let pad = (blur.max(0.0) * 2.0).ceil() as u32;
    let (cw, ch) = (w + pad * 2, h + pad * 2);
    let s = cw as f32 / iw as f32 * zoom.max(1.0);
    let (dw, dh) = (((iw as f32 * s).round() as u32).max(1), ((ih as f32 * s).round() as u32).max(1));
    let fitted = image::imageops::resize(img, dw, dh, image::imageops::FilterType::Triangle);
    let x0 = (dw as i64 - cw as i64) / 2;
    let mut canvas = image::RgbaImage::new(cw, ch);
    for y in 0..ch {
        let sy = y.min(dh - 1);
        for x in 0..cw {
            let sx = (x as i64 + x0).clamp(0, dw as i64 - 1) as u32;
            canvas.put_pixel(x, y, *fitted.get_pixel(sx, sy));
        }
    }
    let canvas = if blur > 0.0 { image::imageops::blur(&canvas, blur) } else { canvas };
    image::imageops::crop_imm(&canvas, pad, pad, w, h).to_image()
}

/// Bake the album glow, the karaoke backdrop and the panel banner for `shape`.
/// Blocking; run on a worker.
pub fn bake_shaped(src: &Sources, shape: Shape, look: ShapeLook) -> Shaped {
    let ShapeLook { banner_blur, fade, bg_blur, glass } = look;
    // app.js:2707: blur 3.5 on the 64 px canvas, `saturate(1.2) brightness(.8)`. The
    // canvas covers 130 % of the window, so a window-px blur is `w / (1.3·vw)` canvas px;
    // Background › Blur stacks on top (noxx: it applies to every background source).
    let (gw, gh) = glow_size(shape.vw, shape.vh);
    let per_px = gw as f32 / (1.3 * shape.vw.max(1.0));
    let glow_sigma = stacked_blur(3.5, bg_blur * per_px);
    let glow = src.art.as_ref().map(|img| to_bgra(&paint_art(img, gw, gh, glow_sigma, 1.0), 0.8, 1.2));
    // The cards' frosted backdrop: the glow blurred again by the glass blur, with the
    // cards' `saturate(120%)`.
    let glow_frost = src
        .art
        .as_ref()
        .filter(|_| glass > 0.0)
        .map(|img| to_bgra(&paint_art(img, gw, gh, stacked_blur(glow_sigma, glass * per_px), 1.0), 0.8, 1.44));
    let tv = src.art.as_ref().map(|img| {
        // lyrics.css:133: `blur(40px) brightness(.55) saturate(1.1)`; 40 window px on a
        // 96 px canvas. The 1.2 scale is applied when drawn.
        let (w, h) = tv_size(shape.vw, shape.vh);
        to_bgra(&paint_art(img, w, h, 40.0 * w as f32 / shape.vw.max(1.0), 1.0), 0.55, 1.1)
    });
    let banner = src.banner.as_ref().map(|img| {
        // app.js:2689-2690, :2696: banner blur in panel px, zoom 1.06, alpha 1 (the
        // opacity is applied when drawn), no filter, and the panel fade
        // `[[0,1],[fade·.55,1],[fade,0],[1,0]]`.
        //
        // noxx: the panel is about three times taller than wide, so cover-fitting a square
        // cover zoomed into a narrow, nearly sharp strip with hard edges. The cover is fitted
        // to the panel's width at the top instead, and blurred enough to read as a glow.
        let (w, h) = banner_size(shape.pw, shape.ph);
        let per_px = h as f32 / shape.ph.max(1.0);
        let blur = banner_blur.max(BANNER_MIN_BLUR) * per_px;
        fade_stops(to_bgra(&paint_top(img, w, h, blur, 1.06), 0.8, 1.1), &rp_fade(fade))
    });
    Shaped { glow, glow_frost, tv, banner }
}

/// The settings [`bake_shaped`] bakes with: banner blur (panel px) and fade (0..1),
/// Background › Blur and the card glass blur (window px).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShapeLook {
    pub banner_blur: f32,
    pub fade: f32,
    pub bg_blur: f32,
    pub glass: f32,
}

/// Saturate BGRA pixels in place (CSS `saturate(k)`, luma-preserving).
pub fn saturate_px((w, h, mut px): Px, k: f32) -> Px {
    for p in px.chunks_exact_mut(4) {
        let (b, g, r) = (p[0] as f32, p[1] as f32, p[2] as f32);
        let l = 0.299 * r + 0.587 * g + 0.114 * b;
        let f = |v: f32| (l + (v - l) * k).clamp(0.0, 255.0).round() as u8;
        p[0] = f(b);
        p[1] = f(g);
        p[2] = f(r);
    }
    (w, h, px)
}

/// The part of a `w`×`h` image stretched over the window rect `layer` under the window
/// rect `card`, as BGRA pixels (at least 1×1): the album glow's frosted card pieces.
pub fn crop_fill(bytes: &[u8], iw: u32, ih: u32, [lx, ly, lw, lh]: [f32; 4], [x, y, w, h]: [f32; 4]) -> Option<Px> {
    if iw == 0 || ih == 0 || lw <= 0.0 || lh <= 0.0 || bytes.len() < (iw * ih * 4) as usize {
        return None;
    }
    let (sx, sy) = (iw as f32 / lw, ih as f32 / lh);
    let x0 = (((x - lx) * sx).floor().max(0.0) as u32).min(iw - 1);
    let y0 = (((y - ly) * sy).floor().max(0.0) as u32).min(ih - 1);
    let x1 = (((x + w - lx) * sx).ceil().max(0.0) as u32).min(iw).max(x0 + 1);
    let y1 = (((y + h - ly) * sy).ceil().max(0.0) as u32).min(ih).max(y0 + 1);
    let cw = x1 - x0;
    let mut out = Vec::with_capacity((cw * (y1 - y0) * 4) as usize);
    for row in y0..y1 {
        let a = ((row * iw + x0) * 4) as usize;
        out.extend_from_slice(&bytes[a..a + (cw * 4) as usize]);
    }
    Some((cw, y1 - y0, out))
}

/// The single background source the Background control picks (W1's settings): the
/// prefs behind it are `cover_bg` (album glow), `mesh` (+ `mesh_brightness`) and
/// `bg_media` (image); Background › Blur (`bg_blur`) applies to whichever is active.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BgSource {
    None,
    AlbumGlow,
    Mesh,
    Image,
}

/// The source the prefs show (the image wins, then the album glow, then the mesh, as
/// [`backdrop`] layers them).
#[allow(dead_code)]
pub fn bg_source(p: &Prefs) -> BgSource {
    if p.bg_media.is_some() {
        BgSource::Image
    } else if p.cover_bg {
        BgSource::AlbumGlow
    } else if p.mesh && p.mesh_brightness > 0.0 {
        BgSource::Mesh
    } else {
        BgSource::None
    }
}

/// Switch the prefs to one source. Image keeps (or waits for) `bg_media`; the caller
/// opens the picker when none is set. The mesh comes back at full brightness if it
/// was at 0.
#[allow(dead_code)]
pub fn set_bg_source(p: &mut Prefs, s: BgSource) {
    p.cover_bg = s == BgSource::AlbumGlow;
    p.mesh = s == BgSource::Mesh;
    if s == BgSource::Mesh && p.mesh_brightness <= 0.0 {
        p.mesh_brightness = 100.0;
    }
    if s != BgSource::Image {
        p.bg_media = None;
    }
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

/// The right-panel banner fade, app.js:2696 `rpFade`.
pub fn rp_fade(fade: f32) -> [(f32, f32); 4] {
    let f = fade.clamp(0.0, 1.0);
    [(0.0, 1.0), (f * 0.55, 1.0), (f, 0.0), (1.0, 0.0)]
}

/// Alpha of a top-to-bottom gradient with `stops` (offset, alpha) at `t`, like a
/// canvas `createLinearGradient` (linear between stops, flat past the ends).
pub fn stop_alpha(stops: &[(f32, f32)], t: f32) -> f32 {
    let Some(first) = stops.first() else { return 1.0 };
    if t <= first.0 {
        return first.1;
    }
    for w in stops.windows(2) {
        let ((a, va), (b, vb)) = (w[0], w[1]);
        if t <= b {
            return if b > a { va + (vb - va) * (t - a) / (b - a) } else { vb };
        }
    }
    stops.last().map(|s| s.1).unwrap_or(1.0)
}

/// Fade a BGRA image's alpha down its height by gradient `stops` (app.js `paintArt`'s
/// `destination-in` fade): banners melt into whatever panel they sit on, see-through
/// or not, without a hard edge (no masks at draw time in GPUI). The colour is kept
/// (straight alpha), so the fade does not darken.
pub fn fade_stops((w, h, mut px): Px, stops: &[(f32, f32)]) -> Px {
    for y in 0..h {
        // Canvas pixel centres.
        let k = stop_alpha(stops, (y as f32 + 0.5) / h.max(1) as f32).clamp(0.0, 1.0);
        for x in 0..w {
            let i = ((y * w + x) * 4 + 3) as usize;
            px[i] = (px[i] as f32 * k).round() as u8;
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

/// themes.js `analyzePixels` (:319-356): the heaviest of 24 saturation-weighted hue
/// bins (pixels with s ≥ .15 and .1 ≤ l ≤ .9) is the accent, the heaviest bin at least
/// 60° away the second colour (else the accent's hue + 40°). Without any coloured
/// pixel the accent is the average colour. nowplaying.js `coverColor` runs it on a
/// 32×32 copy (:93-98).
pub fn cover_pair(img: &image::RgbaImage) -> Option<(u32, u32)> {
    #[derive(Clone, Copy, Default)]
    struct Bin {
        w: f32,
        r: f32,
        g: f32,
        b: f32,
        n: u32,
    }
    let mut bins = [Bin::default(); 24];
    let (mut fr, mut fg, mut fb) = (0.0f32, 0.0f32, 0.0f32);
    let total = img.pixels().len();
    if total == 0 {
        return None;
    }
    for p in img.pixels() {
        let [r, g, b, _] = p.0;
        fr += r as f32;
        fg += g as f32;
        fb += b as f32;
        let (rn, gn, bn) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
        let (max, min) = (rn.max(gn).max(bn), rn.min(gn).min(bn));
        let (d, l) = (max - min, (max + min) / 2.0);
        let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
        if s < 0.15 || !(0.1..=0.9).contains(&l) {
            continue;
        }
        let hd = if max == rn {
            ((gn - bn) / d + if gn < bn { 6.0 } else { 0.0 }) * 60.0
        } else if max == gn {
            ((bn - rn) / d + 2.0) * 60.0
        } else {
            ((rn - gn) / d + 4.0) * 60.0
        };
        let e = &mut bins[((hd / 15.0).floor().max(0.0) as usize).min(23)];
        e.w += s;
        e.r += r as f32;
        e.g += g as f32;
        e.b += b as f32;
        e.n += 1;
    }
    let hex = |r: f32, g: f32, b: f32| (r.round() as u32) << 16 | (g.round() as u32) << 8 | b.round() as u32;
    let avg = |b: &Bin| hex(b.r / b.n as f32, b.g / b.n as f32, b.b / b.n as f32);
    let best = (0..24).filter(|&i| bins[i].n > 0).max_by(|&a, &b| bins[a].w.total_cmp(&bins[b].w));
    let n = total as f32;
    let accent = best.map(|i| avg(&bins[i])).unwrap_or_else(|| hex(fr / n, fg / n, fb / n));
    let second = best.and_then(|bi| {
        let hue = |i: usize| (i as f32 + 0.5) * 15.0;
        (0..24)
            .filter(|&i| i != bi && bins[i].n > 0)
            .filter(|&i| {
                let diff = (hue(i) - hue(bi)).abs();
                diff.min(360.0 - diff) >= 60.0
            })
            .max_by(|&a, &b| bins[a].w.total_cmp(&bins[b].w))
    });
    let accent2 = match second {
        Some(i) => avg(&bins[i]),
        None => {
            let (h, s, l) = crate::palette::hex_to_hsl(accent);
            crate::palette::hsl_to_hex((h + 40.0) % 360.0, s, l)
        }
    };
    Some((accent, accent2))
}

/// Decode and shrink a cover (and the banner media, when set), and measure its
/// colours. Blocking; run on a worker.
pub fn bake(art: Option<&[u8]>, banner: Option<&[u8]>) -> Baked {
    let art = art.and_then(|b| image::load_from_memory(b).ok());
    let ban = banner.and_then(|b| image::load_from_memory(b).ok());
    let auto = art.as_ref().and_then(|img| auto_color(&img.thumbnail(48, 48).to_rgba8()));
    let pair = art.as_ref().and_then(|img| cover_pair(&img.resize_exact(32, 32, image::imageops::FilterType::Triangle).to_rgba8()));
    let src = Sources {
        art: art.as_ref().map(|img| Arc::new(img.thumbnail(256, 256).to_rgba8())),
        banner: ban.as_ref().or(art.as_ref()).map(|img| Arc::new(img.thumbnail(400, 400).to_rgba8())),
    };
    Baked { src, auto, pair }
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
    // themes.js:614: the mesh is on with a brightness above 0.
    let mesh = p.mesh && p.mesh_brightness > 0.0 && !cover_on && p.bg_media.is_none();
    Backdrop {
        mesh,
        glow,
        bg,
        // The cards frost whatever background is showing (noxx: not only the image).
        frost: p.noxx_blur > 0.0 && !p.perf_mode && (bg > 0.0 || glow > 0.0 || mesh),
        dim: pct(p.noxx_dim).min(0.9),
        see_through: !p.perf_mode && (glow > 0.0 || bg > 0.0 || mesh),
    }
}

/// Window rects (x, y, w, h; unscaled) of the cards that frost what is behind
/// them: side bar (a card in the Full layout), main panel, right panel, player.
pub fn card_rects(lay: &Layout, rail_card: bool) -> Vec<[f32; 4]> {
    // Compact: the page is full-bleed under a plain top bar and tab bar, no floating cards.
    if lay.compact {
        return Vec::new();
    }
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

/// The corner radius of card `i` of [`card_rects`]: the Expressive side bar and
/// playbar tiles are rounder than the main and right panels. A frost piece with the
/// wrong radius showed its corner past the card's.
pub fn card_radius(i: usize, n: usize, rail_card: bool) -> f32 {
    if (rail_card && i == 0) || i + 1 == n { super::expressive::TILE_R } else { CARD_R }
}

// ---------------------------------------------------------------- mesh gradient

/// themes.js `meshColors` (:595-611): the cover's two colours (Mesh colour from the
/// current cover), greys for the black-and-white look, else the accent and the second
/// accent (or the accent's hue + 40°); "Mesh follows theme intensity" greys them by
/// 1 - intensity.
pub fn mesh_colors(accent: u32, accent2: Option<u32>, intensity: f32, cover: Option<(u32, u32)>, use_cover: bool, follow: bool) -> (u32, u32) {
    let shift = |c: u32| {
        let (h, s, l) = crate::palette::hex_to_hsl(c);
        crate::palette::hsl_to_hex((h + 40.0) % 360.0, s, l)
    };
    let (c1, c2) = match cover.filter(|_| use_cover) {
        Some(pair) => pair,
        None if intensity / 100.0 < 0.08 => (0x9E9E9E, 0x757575),
        None => (accent, accent2.unwrap_or_else(|| shift(accent))),
    };
    if follow {
        let k = (intensity / 100.0).clamp(0.0, 1.0);
        (crate::palette::mix(c1, 0x9E9E9E, 1.0 - k), crate::palette::mix(c2, 0x9E9E9E, 1.0 - k))
    } else {
        (c1, c2)
    }
}

/// The mesh centres and alpha scale (themes.js `--mesh-p1x/y`, `--mesh-p2x/y` and
/// `meshBrightness / 100`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshLook {
    /// Point 1 and point 2, 0..1 of the layer.
    pub p1: (f32, f32),
    pub p2: (f32, f32),
    pub scale: f32,
}

impl Default for MeshLook {
    fn default() -> Self {
        MeshLook { p1: (0.20, 0.0), p2: (0.85, 0.05), scale: 1.0 }
    }
}

impl MeshLook {
    pub fn of(p: &Prefs) -> MeshLook {
        let m = p.mesh_cfg;
        MeshLook {
            p1: (m.p1.x / 100.0, m.p1.y / 100.0),
            p2: (m.p2.x / 100.0, m.p2.y / 100.0),
            scale: (p.mesh_brightness / 100.0).clamp(0.0, 1.0),
        }
    }
}

/// themes.js `meshGradient` (:588-594) rendered to BGRA: the ground, two radial
/// gradients (ellipse at point 1 to 70 %, at point 2 to 65 %, CSS farthest-corner
/// sizing, alphas .55/.45 dark or .22/.18 light times the brightness) and a fade back
/// to the ground from 35 % to 85 % down.
pub fn mesh_pixels(w: u32, h: u32, c1: u32, c2: u32, ground: u32, light: bool, look: MeshLook) -> Px {
    let rgb = |c: u32| [((c >> 16) & 0xFF) as f32, ((c >> 8) & 0xFF) as f32, (c & 0xFF) as f32];
    let (a1, a2) = if light { (0.22, 0.18) } else { (0.55, 0.45) };
    let (a1, a2) = (a1 * look.scale, a2 * look.scale);
    let g = rgb(ground);
    let spots = [(look.p2.0, look.p2.1, rgb(c2), a2, 0.65f32), (look.p1.0, look.p1.1, rgb(c1), a1, 0.70)];
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let fy = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let fx = (x as f32 + 0.5) / w as f32;
            let mut col = g;
            for (cx, cy, c, a, stop) in spots {
                // farthest-side radii, then √2 so the ellipse meets the far corner.
                let rx = (cx.max(1.0 - cx) * w as f32).max(1.0);
                let ry = (cy.max(1.0 - cy) * h as f32).max(1.0);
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

/// The mesh layer's CSS `filter: blur(--mesh-blur)` (0–60 window px) on a mesh baked
/// `w` px wide for a layer `layer_w` window px wide.
pub fn blur_mesh((w, h, px): Px, blur_px: f32, layer_w: f32) -> Px {
    let sigma = blur_px * w as f32 / layer_w.max(1.0);
    if sigma < 0.05 {
        return (w, h, px);
    }
    match image::RgbaImage::from_raw(w, h, px) {
        Some(img) => (w, h, image::imageops::blur(&img, sigma).into_raw()),
        None => (w, h, vec![0; (w * h * 4) as usize]),
    }
}

/// themes.js:494 `--mesh-speed`: one pass of `thMeshFloat` takes `120 / (speed·0.2 + 1)`
/// seconds; speed 0 is static.
pub fn mesh_float_secs(speed: f32) -> Option<f32> {
    (speed > 0.0).then(|| 120.0 / (speed * 0.2 + 1.0))
}

/// CSS `ease-in-out`.
fn ease_in_out(t: f32) -> f32 {
    // cubic-bezier(.42, 0, .58, 1), solved on x by bisection.
    let bez = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if bez(0.42, 0.58, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(0.0, 1.0, (lo + hi) / 2.0)
}

/// themes.css:22-28 `thMeshFloat` at `secs` into the animation (`ease-in-out infinite
/// alternate`, the timing function per keyframe interval): 0 % scale 1, 50 % scale 1.06
/// translate (2 %, 1.5 %), 100 % scale 1.03 translate (−1.5 %, 1 %). Returns
/// (scale, translate x, translate y) with the translation in fractions of the layer.
pub fn mesh_float(secs: f32, dur: f32) -> (f32, f32, f32) {
    let dur = dur.max(0.001);
    let n = (secs / dur).floor();
    let mut p = secs / dur - n;
    if (n as i64) % 2 == 1 {
        p = 1.0 - p;
    }
    let keys = [(1.0f32, 0.0f32, 0.0f32), (1.06, 0.02, 0.015), (1.03, -0.015, 0.01)];
    let (a, b, u) = if p < 0.5 { (keys[0], keys[1], p * 2.0) } else { (keys[1], keys[2], (p - 0.5) * 2.0) };
    let e = ease_in_out(u);
    let l = |x: f32, y: f32| x + (y - x) * e;
    (l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
}

/// Where a `w`×`h` layer at (`x`, `y`) lands under `transform: scale(s) translate(tx, ty)`
/// about its centre (translations in fractions of the layer): (x, y, w, h).
pub fn transformed(x: f32, y: f32, w: f32, h: f32, (s, tx, ty): (f32, f32, f32)) -> (f32, f32, f32, f32) {
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    (cx + s * (tx * w - w / 2.0), cy + s * (ty * h - h / 2.0), w * s, h * s)
}

/// Whether the effective theme is light (Auto follows the cover's brightness).
pub fn is_light(p: &Prefs, auto: Option<AutoColor>) -> bool {
    match (p.theme_mode, auto) {
        (ThemeMode::Auto, Some(a)) => a.light,
        (ThemeMode::Auto, None) => false,
        (m, _) => m == ThemeMode::Light,
    }
}

/// The Library and its pages: Minimal shows one Library page with tabs, Full
/// puts every page in the side bar (look-noxx.js).
pub fn full_layout(p: &Prefs) -> bool {
    p.noxx_layout == NoxxLayout::Full
}

#[allow(dead_code)]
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
            self.glow.old.extend(self.glow.tv.take());
            self.glow.old.extend(self.glow.glow_frost.take());
            self.glow.src = None;
            self.glow.shape = None;
            self.glow.shape_pending = None;
            self.glow.auto = None;
            self.glow.pair = None;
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
            let baked = ex.spawn(async move { bake(art.as_deref(), banner.as_deref()) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.glow.pending.as_ref() != Some(&want) {
                    return;
                }
                this.glow.pending = None;
                this.glow.key = Some(want);
                this.glow.src = Some(baked.src);
                // The shaped images follow on the next frame (sync_shape).
                this.glow.shape_pending = None;
                this.glow.auto = baked.auto;
                this.glow.pair = baked.pair;
                cx.notify();
            });
        })
        .detach();
    }

    /// Re-bake the album glow, the karaoke backdrop and the panel banner when the
    /// decoded cover, the window shape, the panel shape or the banner look change.
    fn sync_shape(&mut self, lay: Layout, cx: &mut Context<Self>) {
        let Some(src) = self.glow.src.clone() else { return };
        let p = &self.state.read(cx).prefs;
        let pw = if lay.right_w > 0.0 { lay.right_w } else { RIGHT_W };
        let shape = Shape { vw: lay.vw.max(1.0), vh: lay.vh.max(1.0), pw, ph: lay.body_h.max(1.0) };
        let id = src.art.as_ref().map(|a| Arc::as_ptr(a) as usize).unwrap_or(0)
            ^ src.banner.as_ref().map(|b| Arc::as_ptr(b) as usize).unwrap_or(0).rotate_left(7);
        let want = ShapeKey {
            art: self.glow.key.as_ref().and_then(|k| k.art.clone()),
            src: id,
            glow_h: glow_size(shape.vw, shape.vh).1,
            vw: (shape.vw / 32.0).round() as u32,
            banner_w: banner_size(shape.pw, shape.ph).0,
            banner_blur: p.banner_blur.round().max(0.0) as u32,
            fade: p.banner_fade.round().clamp(0.0, 100.0) as u32,
            bg_blur: if p.perf_mode { 0 } else { p.bg_blur.round().max(0.0) as u32 },
            glass: if p.perf_mode { 0 } else { p.noxx_blur.round().max(0.0) as u32 },
        };
        if Some(&want) == self.glow.shape.as_ref() || Some(&want) == self.glow.shape_pending.as_ref() {
            return;
        }
        self.glow.shape_pending = Some(want.clone());
        let look = ShapeLook {
            banner_blur: want.banner_blur as f32,
            fade: want.fade as f32 / 100.0,
            bg_blur: want.bg_blur as f32,
            glass: want.glass as f32,
        };
        let task = cx.background_executor().spawn(async move { bake_shaped(&src, shape, look) });
        cx.spawn(async move |this, cx| {
            let shaped = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.glow.shape_pending.as_ref() != Some(&want) {
                    return;
                }
                this.glow.shape_pending = None;
                let new_art = this.glow.shape.as_ref().map(|k| &k.art) != Some(&want.art);
                this.glow.shape = Some(want);
                let img = shaped.glow.and_then(render_image);
                // Only a new cover cross-fades (app.js:2709-2719, 200 ms); a resize or
                // a banner setting swaps in place.
                if new_art || img.is_none() || this.glow.image.is_none() {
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
                this.glow.old.extend(std::mem::replace(&mut this.glow.glow_frost, shaped.glow_frost.and_then(render_image)));
                this.glow.frost_cut_key = None;
                this.glow.old.extend(std::mem::replace(&mut this.glow.tv, shaped.tv.and_then(render_image)));
                this.glow.old.extend(std::mem::replace(&mut this.glow.banner, shaped.banner.and_then(render_image)));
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
            self.glow.old.extend(self.glow.mesh_frost.take());
            return;
        }
        let p = &self.state.read(cx).prefs;
        let (accent, intensity, light) = match (p.theme_mode, self.glow.auto) {
            (ThemeMode::Auto, Some(a)) => (a.accent, a.intensity, a.light),
            (ThemeMode::Auto, None) => (p.accent, 0.0, false),
            (m, _) => (p.accent, p.intensity, m == ThemeMode::Light),
        };
        // themes.js:599: "Mesh colour from the current cover" uses both cover colours.
        // Auto mode's effective accent2 is the cover's second colour (themes.js:301, :603).
        let accent2 = self.glow.pair.filter(|_| p.theme_mode == ThemeMode::Auto).map(|p| p.1);
        let (c1, c2) = mesh_colors(accent, accent2, intensity, self.glow.pair, p.mesh_cover, p.mesh_follow);
        let look = MeshLook::of(p);
        // The mesh's own blur (Configure) with Background › Blur stacked on top.
        let bg_blur = if p.perf_mode { 0.0 } else { p.bg_blur };
        let blur = stacked_blur(p.mesh_cfg.blur, bg_blur);
        let glass = if p.perf_mode { 0.0 } else { p.noxx_blur.max(0.0) };
        // The layer is the window plus 40 px each side (themes.css:19 `inset: -40px`).
        let (lw, lh) = (lay.vw + 80.0, lay.vh + 80.0);
        let w = 160;
        let h = ((w as f32 * lh / lw.max(1.0)).round() as u32).clamp(40, 400);
        let pc = |v: f32| (v * 1000.0).round() as u32;
        let key = MeshKey {
            c1,
            c2,
            light,
            ground: ground_hex(),
            w,
            h,
            brightness: pc(look.scale),
            points: [pc(look.p1.0), pc(look.p1.1), pc(look.p2.0), pc(look.p2.1)],
            blur: (blur * 10.0).round() as u32,
            glass: glass.round() as u32,
        };
        if self.glow.mesh_key.as_ref() == Some(&key) {
            return;
        }
        // A colour change cross-fades (themes.js:629-633, 200 ms); dragging a point or
        // a resize repaints in place.
        let recolour = self
            .glow
            .mesh_key
            .as_ref()
            .is_some_and(|k| (k.c1, k.c2, k.light, k.ground, k.brightness) != (key.c1, key.c2, key.light, key.ground, key.brightness));
        let base = mesh_pixels(w, h, c1, c2, key.ground, light, look);
        // The cards' frosted copy: blurred again by the glass blur, `saturate(120%)`.
        let frost = (glass > 0.0).then(|| render_image(saturate_px(blur_mesh(base.clone(), stacked_blur(blur, glass), lw), 1.2))).flatten();
        self.glow.old.extend(std::mem::replace(&mut self.glow.mesh_frost, frost));
        let img = render_image(blur_mesh(base, blur, lw));
        self.glow.mesh_key = Some(key);
        if recolour {
            self.glow.old.extend(self.glow.mesh_prev.take());
            self.glow.mesh_prev = std::mem::replace(&mut self.glow.mesh, img);
            self.glow.mesh_seq += 1;
            let seq = self.glow.mesh_seq;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(260)).await;
                let _ = this.update(cx, |this, cx| {
                    if this.glow.mesh_seq == seq {
                        this.glow.old.extend(this.glow.mesh_prev.take());
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            self.glow.old.extend(std::mem::replace(&mut self.glow.mesh, img));
        }
    }

    /// The cards' frosted backdrops: whatever background shows, blurred again by the
    /// card glass blur and cut to each card. The image and the album glow are static,
    /// so each card gets a pre-cut, rounded piece (GPUI clips to rectangles only); the
    /// mesh floats, so its frosted copy moves inside a clip at the card instead (its
    /// corners are a soft gradient, so the square clip does not show).
    /// `resizing`: a side panel's edge is being dragged or its width eases. Cutting a
    /// piece is a crop and a texture upload on this thread, and the cards change size
    /// every frame then, so each card keeps its last piece (stretched to the new rect;
    /// it is a blur, so that does not show) and gets a fresh cut once the resize ends.
    /// Cutting every frame made dragging the side bar stutter.
    fn frost_layers(&mut self, lay: &Layout, rail_card: bool, b: &Backdrop, pose: (f32, f32, f32), resizing: bool) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let cards = card_rects(lay, rail_card);
        let key = (lay.vw.round() as i32, lay.vh.round() as i32);
        if self.glow.frost_cut_key != Some(key) {
            self.glow.frost_cut_key = Some(key);
            let old: Vec<_> = self.glow.frost_cut.drain(..).map(|(_, i)| i).collect();
            self.glow.old.extend(old);
        }
        if b.mesh
            && let Some(m) = self.glow.mesh_frost.clone()
        {
            let (mx, my, mw, mh) = transformed(-40.0, -40.0, lay.vw + 80.0, lay.vh + 80.0, pose);
            for (i, [x, y, w, h]) in cards.iter().enumerate() {
                out.push(
                    div()
                        .absolute()
                        .left(px(*x))
                        .top(px(*y))
                        .w(px(*w))
                        .h(px(*h))
                        .rounded(rx(card_radius(i, cards.len(), rail_card)))
                        .overflow_hidden()
                        .child(img(m.clone()).absolute().left(px(mx - x)).top(px(my - y)).w(px(mw)).h(px(mh)).object_fit(ObjectFit::Fill))
                        .into_any_element(),
                );
            }
        }
        // (source, opacity, how it maps to the window).
        let mut sources: Vec<(Arc<RenderImage>, f32, bool)> = Vec::new();
        if b.glow > 0.0
            && let Some(g) = self.glow.glow_frost.clone()
        {
            sources.push((g, b.glow, false));
        }
        if b.bg > 0.0
            && let Some(f) = self.glow.frost.clone()
        {
            sources.push((f, b.bg, true));
        }
        let mut live = Vec::new();
        for (src, alpha, cover_fit) in sources {
            let id = Arc::as_ptr(&src) as usize;
            for (ci, [x, y, w, h]) in cards.iter().enumerate() {
                let r = [x.round() as i32, y.round() as i32, w.round() as i32, h.round() as i32];
                let exact = self.glow.frost_cut.iter().find(|(k, _)| *k == (id, ci, r)).cloned();
                // Resizing: this card's previous piece, whatever its rect was.
                let held = if exact.is_none() && resizing {
                    self.glow.frost_cut.iter().rev().find(|(k, _)| k.0 == id && k.1 == ci).cloned()
                } else {
                    None
                };
                let piece = match exact.or(held) {
                    Some((k, i)) => {
                        live.push(k);
                        Some(i)
                    }
                    None => {
                        live.push((id, ci, r));
                        let cut = if cover_fit {
                            frost_piece(&src, lay.vw, lay.vh, [*x, *y, *w, *h])
                        } else {
                            // The glow canvas is stretched over 130 % of the window, centred.
                            let layer = [-lay.vw * 0.15, -lay.vh * 0.15, lay.vw * 1.3, lay.vh * 1.3];
                            let sz = src.size(0);
                            src.as_bytes(0)
                                .and_then(|bytes| crop_fill(bytes, sz.width.0 as u32, sz.height.0 as u32, layer, [*x, *y, *w, *h]))
                        };
                        let i = cut.and_then(render_image);
                        if let Some(i) = &i {
                            self.glow.frost_cut.push(((id, ci, r), i.clone()));
                        }
                        i
                    }
                };
                let Some(piece) = piece else { continue };
                out.push(
                    div()
                        .absolute()
                        .left(px(*x))
                        .top(px(*y))
                        .w(px(*w))
                        .h(px(*h))
                        .opacity(alpha)
                        .child(super::widgets::stretched_image(piece, ObjectFit::Fill, rx(card_radius(ci, cards.len(), rail_card))))
                        .into_any_element(),
                );
            }
        }
        // Pieces no longer on screen (a resize, a new cover) go back to the atlas.
        let (keep, drop): (Vec<_>, Vec<_>) = self.glow.frost_cut.drain(..).partition(|(k, _)| live.contains(k));
        self.glow.frost_cut = keep;
        self.glow.old.extend(drop.into_iter().map(|(_, i)| i));
        out
    }

    /// The layers behind the panels (see the module docs for the order).
    pub(super) fn backdrop_layer(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let b = self.backdrop_now(cx);
        self.sync_mesh(lay, b.mesh, cx);
        self.sync_shape(lay, cx);
        let p = &self.state.read(cx).prefs;
        let rail_card = full_layout(p);
        let (speed, reduce) = (p.mesh_cfg.speed, p.reduce_motion);
        let mut out = Vec::new();
        // themes.css:22 `thMeshFloat`: the mesh drifts while a speed is set, unless
        // reduce motion is on. It is slow ambient motion, so frames come only as often as
        // it moves half a pixel, and not at all while the window is in the background.
        let float = mesh_float_secs(speed).filter(|_| b.mesh && !reduce && self.glow.mesh.is_some());
        let (lw, lh) = (lay.vw + 80.0, lay.vh + 80.0);
        let pose = match float {
            Some(dur) => {
                if window.is_window_active() {
                    crate::motion::request_tick_in(crate::motion::ambient_interval(0.2 * lw.max(lh) / dur), window, cx);
                }
                mesh_float(self.glow.epoch.get_or_insert_with(std::time::Instant::now).elapsed().as_secs_f32(), dur)
            }
            None => (1.0, 0.0, 0.0),
        };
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
        if b.mesh {
            // Tauri: inset -40px, transformed by the float about its centre.
            let (x, y, w, h) = transformed(-40.0, -40.0, lw, lh, pose);
            let layer = |m: Arc<RenderImage>| {
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .child(img(m).size_full().object_fit(ObjectFit::Fill))
            };
            let seq = self.glow.mesh_seq;
            if let Some(m) = self.glow.mesh_prev.clone() {
                out.push(full(
                    layer(m)
                        .with_animation(SharedString::from(format!("mesh-out-{seq}")), crate::motion::anim(200), |d, t| d.opacity(1.0 - t))
                        .into_any_element(),
                ));
            }
            if let Some(m) = self.glow.mesh.clone() {
                let el = if self.glow.mesh_prev.is_some() {
                    layer(m)
                        .with_animation(SharedString::from(format!("mesh-in-{seq}")), crate::motion::anim(200), |d, t| d.opacity(t))
                        .into_any_element()
                } else {
                    layer(m).into_any_element()
                };
                out.push(full(el));
            }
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
            out.push(full(
                div().size_full().opacity(b.bg).child(super::widgets::stretched_image(bg, ObjectFit::Cover, gpui_kit::px(0.0))).into_any_element(),
            ));
        }
        if b.frost {
            let resizing = self.side_resizing();
            out.extend(self.frost_layers(&lay, rail_card, &b, pose, resizing));
        }
        if b.dim > 0.0 {
            out.push(full(div().size_full().bg(ca(0x000000FF).opacity(b.dim)).into_any_element()));
        }
        out
    }
}

impl NoxxApp {
    /// The mesh settings (themes.js:88-103 meshBrightness / "Configure"): brightness,
    /// then the Configure panel inline (Tauri opens it as a modal): a preview with the
    /// two draggable colour points, Speed, Blur and Reset. Settings › Effects shows them
    /// under the mesh toggles.
    /// A titled slider row (the pre-W1 settings helper, for the mesh rows).
    #[allow(clippy::too_many_arguments)]
    pub fn slider_row(
        &mut self,
        key: &str,
        title: &str,
        desc: Option<&str>,
        ends: Option<(&str, &str)>,
        range: (f32, f32, f32),
        reset: f32,
        get: fn(&Prefs) -> f32,
        set: fn(&mut Prefs, f32),
        fmt: fn(f32) -> String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let v = get(&self.state.read(cx).prefs);
        let (lo, hi, step) = range;
        let slider = self.slider(key, v, lo, hi, step, Some(reset), None, move |this, v, cx| this.set_prefs(cx, |p| set(p, v)), cx);
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(div().text_size(tx(14.5)).font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
                    .child(div().text_size(tx(13.5)).text_color(c(DIM)).child(fmt(v))),
            )
            .child(slider)
            .children(ends.map(|(a, b)| {
                div()
                    .flex()
                    .justify_between()
                    .text_size(tx(11.5))
                    .text_color(c(MUTE))
                    .child(a.to_string())
                    .child(b.to_string())
            }))
            .children(desc.map(|d| div().text_size(tx(12.5)).line_height(tx(18.0)).text_color(c(DIM)).child(d.to_string())))
            .into_any_element()
    }

    pub fn mesh_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let pct = |v: f32| format!("{v:.0}%");
        let mut out = vec![self.slider_row(
            "mesh-bright",
            "Mesh gradient brightness",
            Some("0 turns the mesh off."),
            Some(("Off", "Full")),
            (0.0, 100.0, 5.0),
            100.0,
            |p| p.mesh_brightness,
            |p, v| p.mesh_brightness = v,
            pct,
            cx,
        )];
        out.push(self.mesh_points_editor(cx));
        out.push(self.slider_row(
            "mesh-speed",
            "Mesh speed",
            Some("How fast the mesh drifts. 0 keeps it still."),
            Some(("Still", "Fast")),
            (0.0, 100.0, 1.0),
            0.0,
            |p| p.mesh_cfg.speed,
            |p, v| p.mesh_cfg.speed = v,
            |v| format!("{v:.0}"),
            cx,
        ));
        out.push(self.slider_row(
            "mesh-blur",
            "Mesh blur",
            None,
            Some(("Sharp", "Soft")),
            (0.0, 60.0, 2.0),
            0.0,
            |p| p.mesh_cfg.blur,
            |p, v| p.mesh_cfg.blur = v,
            |v| format!("{v:.0}px"),
            cx,
        ));
        out
    }

    /// The Configure preview: the live mesh with its two points as dots to drag.
    fn mesh_points_editor(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let cfg = self.state.read(cx).prefs.mesh_cfg;
        let cell = self.cell("mesh-editor");
        let dot = |n: u8, x: f32, y: f32, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("mesh-dot-{n}")))
                .absolute()
                .left(gpui_kit::relative(x / 100.0))
                .top(gpui_kit::relative(y / 100.0))
                .ml(px(-9.0))
                .mt(px(-9.0))
                .size(px(18.0))
                .rounded_full()
                .bg(c(0xFFFFFF))
                .border_2()
                .border_color(ca(0x00000099))
                .cursor_grab()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.glow.mesh_drag = Some(n);
                        cx.stop_propagation();
                    }),
                )
        };
        let preview = self.glow.mesh.clone();
        let reset = self
            .button("mesh-reset", None, Some("Reset".into()), super::widgets::Kind::OnRaised, 30.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.set_prefs(cx, |p| p.mesh_cfg = noxx_core::prefs::MeshCfg::default())));
        let editor = div()
            .id("mesh-editor")
            .relative()
            .w_full()
            .h(px(120.0))
            .rounded(rx(10.0))
            .bg(c(GROUND))
            .child(super::widgets::probe(&cell))
            .children(preview.map(|m| img(m).absolute().top_0().left_0().size_full().rounded(rx(10.0)).object_fit(ObjectFit::Fill)))
            .child(dot(1, cfg.p1.x, cfg.p1.y, cx))
            .child(dot(2, cfg.p2.x, cfg.p2.y, cx))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let Some(n) = this.glow.mesh_drag else { return };
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.glow.mesh_drag = None;
                    return;
                }
                let b = this.cell("mesh-editor").get();
                let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                if w <= 0.0 || h <= 0.0 {
                    return;
                }
                let x = (f32::from(ev.position.x - b.origin.x) / w * 100.0).clamp(0.0, 100.0).round();
                let y = (f32::from(ev.position.y - b.origin.y) / h * 100.0).clamp(0.0, 100.0).round();
                this.set_prefs(cx, move |p| {
                    let pt = if n == 1 { &mut p.mesh_cfg.p1 } else { &mut p.mesh_cfg.p2 };
                    pt.x = x;
                    pt.y = y;
                });
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.glow.mesh_drag = None));
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_size(tx(14.5)).font_weight(FontWeight::SEMIBOLD).child("Mesh colour points"))
                    .child(reset),
            )
            .child(div().text_size(tx(12.5)).text_color(c(DIM)).child("Drag the dots to move the two colours."))
            .child(editor)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn panel_banner_fits_the_width_and_fills_the_height() {
        // A square cover on a tall canvas: no clear rows below it, no seam.
        let img = image::RgbaImage::from_pixel(40, 40, image::Rgba([200, 80, 40, 255]));
        let out = super::paint_top(&img, 30, 90, 4.0, 1.0);
        assert_eq!(out.dimensions(), (30, 90));
        for y in [0, 45, 89] {
            let p = out.get_pixel(15, y).0;
            assert!(p[3] > 250 && (p[0] as i32 - 200).abs() < 4, "row {y}: {p:?}");
        }
    }

    // Not `super::*`: that brings in gpui's `test` macro, which shadows `#[test]`.
    use super::{
        BgSource, Layout, MeshLook, Prefs, Shape, ShapeLook, auto_color, bg_source, crop_fill, saturate_px, set_bg_source, backdrop, bake, bake_frost, bake_shaped, blur_mesh, card_rects, cover_pair,
        fade_stops, glow_size, mesh_colors, mesh_float, mesh_float_secs, mesh_pixels, object_fit, paint_art, rp_fade,
        stacked_blur, stop_alpha, to_bgra, transformed,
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
    fn banner_fades_like_rp_fade() {
        // app.js:2696: opaque to fade·.55, clear from fade on.
        assert_eq!(rp_fade(0.4), [(0.0, 1.0), (0.4 * 0.55, 1.0), (0.4, 0.0), (1.0, 0.0)]);
        let st = rp_fade(0.4);
        assert_eq!(stop_alpha(&st, 0.1), 1.0);
        assert!((stop_alpha(&st, 0.31) - 0.5).abs() < 1e-3);
        assert_eq!(stop_alpha(&st, 0.7), 0.0);
        let (_, _, px) = fade_stops((1, 10, vec![200; 40]), &st);
        assert_eq!(&px[0..4], &[200; 4]);
        // Only the alpha fades; the colour is kept.
        assert_eq!(&px[36..40], &[200, 200, 200, 0]);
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
    fn bakes_sources_and_colours_from_cover_bytes() {
        let cover = png(600, 600, [200, 40, 40]);
        let b = bake(Some(&cover), None);
        assert_eq!(b.src.art.as_ref().unwrap().dimensions(), (256, 256));
        assert_eq!(b.src.banner.as_ref().unwrap().dimensions(), (400, 400));
        assert!(b.auto.is_some());
        let (a, _) = b.pair.unwrap();
        assert_eq!(a >> 16, 200);
        // Banner media replaces the banner source, not the art or the colour.
        let media = png(100, 100, [40, 40, 200]);
        let b2 = bake(Some(&cover), Some(&media));
        assert_eq!(b2.src.banner.as_ref().unwrap().get_pixel(0, 0).0[2], 200);
        assert_eq!(b2.src.art.as_ref().unwrap().get_pixel(0, 0).0[0], 200);
        // Junk bytes bake nothing instead of failing.
        let none = bake(Some(b"not an image"), None);
        assert!(none.src.art.is_none() && none.src.banner.is_none() && none.auto.is_none() && none.pair.is_none());
    }

    #[test]
    fn shaped_images_follow_the_window_and_panel() {
        let b = bake(Some(&png(300, 300, [200, 40, 40])), None);
        let shape = Shape { vw: 1600.0, vh: 900.0, pw: 320.0, ph: 800.0 };
        let look = ShapeLook { banner_blur: 24.0, fade: 0.4, bg_blur: 0.0, glass: 0.0 };
        let s = bake_shaped(&b.src, shape, look);
        assert!(s.glow_frost.is_none(), "no glass blur, no frosted copy");
        // app.js:2706: 64 wide at the window's aspect (cropped, not stretched).
        let (w, h, px) = s.glow.unwrap();
        assert_eq!((w, h), glow_size(1600.0, 900.0));
        assert_eq!((w, h), (64, 36));
        // saturate(1.2) brightness(.8): red stays the strongest channel (BGRA).
        assert!(px[2] > px[1] && px[2] > px[0]);
        let (bw, bh, ban) = s.banner.unwrap();
        assert_eq!((bw, bh), (80, 200));
        assert_eq!(ban[3], 255, "the banner top is opaque");
        assert_eq!(ban[ban.len() - 1], 0, "and the bottom is clear");
        assert_eq!(s.tv.unwrap().0, 96);
        // Background › Blur softens the glow; the glass blur bakes a frosted copy.
        let two = bake(Some(&png_split(300, 300)), None);
        let sharp = bake_shaped(&two.src, shape, look).glow.unwrap().2;
        let soft = bake_shaped(&two.src, shape, ShapeLook { bg_blur: 40.0, glass: 24.0, ..look });
        let soft_px = soft.glow.unwrap().2;
        let edge = |px: &[u8], x: u32| px[((18 * 64 + x) * 4 + 2) as usize];
        assert!(edge(&soft_px, 28) < edge(&sharp, 28), "{} {}", edge(&soft_px, 28), edge(&sharp, 28));
        assert_eq!(soft.glow_frost.unwrap().0, 64);
    }

    fn png_split(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, _| image::Rgba(if x < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn crop_fill_maps_the_stretched_layer() {
        // 4×2 image stretched over a 40×20 layer at (-10, 0): card (10, 0, 20, 10) is
        // image columns 2..4, row 0.
        let bytes: Vec<u8> = (0..8u8).flat_map(|i| [i, 0, 0, 255]).collect();
        let (w, h, px) = crop_fill(&bytes, 4, 2, [-10.0, 0.0, 40.0, 20.0], [10.0, 0.0, 20.0, 10.0]).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!([px[0], px[4]], [2, 3]);
        // A card off the layer still gets a pixel.
        assert!(crop_fill(&bytes, 4, 2, [0.0, 0.0, 40.0, 20.0], [100.0, 100.0, 5.0, 5.0]).is_some());
    }

    #[test]
    fn saturate_keeps_greys() {
        let (_, _, g) = saturate_px((1, 1, vec![90, 90, 90, 255]), 1.2);
        assert_eq!(g, vec![90, 90, 90, 255]);
        let (_, _, c) = saturate_px((1, 1, vec![50, 100, 200, 255]), 1.2);
        assert!(c[2] > 200 && c[0] < 50);
    }

    #[test]
    fn one_background_source_at_a_time() {
        let mut p = prefs();
        set_bg_source(&mut p, BgSource::Mesh);
        assert_eq!(bg_source(&p), BgSource::Mesh);
        assert!(p.mesh && !p.cover_bg);
        set_bg_source(&mut p, BgSource::AlbumGlow);
        assert_eq!(bg_source(&p), BgSource::AlbumGlow);
        assert!(!p.mesh);
        p.bg_media = Some("x.png".into());
        assert_eq!(bg_source(&p), BgSource::Image);
        set_bg_source(&mut p, BgSource::None);
        assert_eq!(bg_source(&p), BgSource::None);
        assert!(p.bg_media.is_none() && !p.cover_bg && !p.mesh);
        // The mesh comes back visible.
        let mut q = Prefs { mesh_brightness: 0.0, ..prefs() };
        set_bg_source(&mut q, BgSource::Mesh);
        assert_eq!(q.mesh_brightness, 100.0);
    }

    #[test]
    fn paint_art_crops_like_cover_fit() {
        // A wide image with a red left half and a blue right half.
        let img = image::RgbaImage::from_fn(200, 100, |x, _| image::Rgba(if x < 100 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }));
        let out = paint_art(&img, 10, 20, 0.0, 1.0);
        assert_eq!(out.dimensions(), (10, 20));
        // Tall canvas: only the middle is used, the left edge is still red.
        assert!(out.get_pixel(0, 10).0[0] > 200);
        assert!(out.get_pixel(9, 10).0[2] > 200);
    }

    #[test]
    fn cover_pair_finds_two_hues() {
        let img = image::RgbaImage::from_fn(32, 32, |x, _| image::Rgba(if x < 20 { [220, 30, 30, 255] } else { [30, 30, 220, 255] }));
        let (a, b) = cover_pair(&img).unwrap();
        assert_eq!(a, 0xDC1E1E);
        assert_eq!(b, 0x1E1EDC);
        // One hue: the second colour is the accent's hue + 40.
        let red = image::RgbaImage::from_pixel(8, 8, image::Rgba([220, 30, 30, 255]));
        let (a, b) = cover_pair(&red).unwrap();
        let (h1, _, _) = crate::palette::hex_to_hsl(a);
        let (h2, _, _) = crate::palette::hex_to_hsl(b);
        assert!((((h2 - h1) + 360.0) % 360.0 - 40.0).abs() < 2.0);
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
        assert!(b.see_through && !b.mesh && b.dim == 0.0);
        // The cards frost the glow too (default glass blur 24).
        assert!(b.frost);
        assert!(!backdrop(&Prefs { noxx_blur: 0.0, ..prefs() }, true, false).frost);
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
        Layout { vw: 1400.0, vh: 900.0, rail_w: 178.0, icons: false, right_w: if right { RIGHT_W } else { 0.0 }, main_w: 800.0, body_h: 900.0 - TOPBAR_H - NOW_H - 22.0, compact: false, inset_top: 0.0, inset_bottom: 0.0 }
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
        assert_eq!(mesh_colors(0xB69DF8, None, 0.0, None, false, false), (0x9E9E9E, 0x757575));
        // Vivid accent, not following intensity: accent and hue + 40.
        let (c1, c2) = mesh_colors(0xB69DF8, None, 100.0, None, false, false);
        assert_eq!(c1, 0xB69DF8);
        let (h1, _, _) = crate::palette::hex_to_hsl(c1);
        let (h2, _, _) = crate::palette::hex_to_hsl(c2);
        assert!((((h2 - h1) + 360.0) % 360.0 - 40.0).abs() < 2.0, "{h1} {h2}");
        // A second accent replaces the shifted hue.
        assert_eq!(mesh_colors(0xB69DF8, Some(0x123456), 100.0, None, false, false).1, 0x123456);
        // Following intensity at 50: halfway to grey.
        let (f1, _) = mesh_colors(0xFF0000, None, 50.0, None, false, true);
        assert_eq!(f1, crate::palette::mix(0xFF0000, 0x9E9E9E, 0.5));
        // From the cover: both of its colours.
        assert_eq!(mesh_colors(0xB69DF8, None, 60.0, Some((0x20C040, 0x4020C0)), true, false), (0x20C040, 0x4020C0));
        assert_eq!(mesh_colors(0xB69DF8, None, 60.0, None, true, false).0, 0xB69DF8);
    }

    #[test]
    fn mesh_glows_top_and_fades_to_the_ground() {
        let (w, h, px) = mesh_pixels(100, 60, 0xFF0000, 0x0000FF, 0x0C0C0D, false, MeshLook::default());
        let at = |px: &[u8], x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            (px[i + 2], px[i + 1], px[i], px[i + 3])
        };
        // Near point 1 (20% 0%): red. Near point 2 (85% 5%): blue.
        let (r, _, b, a) = at(&px, 20, 0);
        assert!(r > 100 && r > b, "{r} {b}");
        assert_eq!(a, 255);
        let (r2, _, b2, _) = at(&px, 85, 3);
        assert!(b2 > 90 && b2 > r2, "{r2} {b2}");
        // Bottom: the ground.
        assert_eq!(at(&px, 50, h - 1), (0x0C, 0x0C, 0x0D, 255));
        // Moved points and half brightness.
        let look = MeshLook { p1: (0.5, 0.2), p2: (0.9, 0.9), scale: 0.5 };
        let (_, _, moved) = mesh_pixels(100, 60, 0xFF0000, 0x0000FF, 0x0C0C0D, false, look);
        let (r3, _, _, _) = at(&moved, 50, 12);
        assert!(r3 > 40 && r3 < r, "{r3} {r}");
        // Brightness 0: just the ground.
        let off = MeshLook { scale: 0.0, ..MeshLook::default() };
        let (_, _, g) = mesh_pixels(10, 6, 0xFF0000, 0x0000FF, 0x0C0C0D, false, off);
        assert_eq!(&g[0..4], &[0x0D, 0x0C, 0x0C, 255]);
    }

    #[test]
    fn mesh_blur_scales_to_the_layer() {
        let mut px = vec![0u8; 40 * 10 * 4];
        for y in 0..10 {
            for x in 20..40 {
                px[((y * 40 + x) * 4) as usize] = 255;
            }
        }
        let (_, _, same) = blur_mesh((40, 10, px.clone()), 0.0, 400.0);
        assert_eq!(same, px);
        let (_, _, soft) = blur_mesh((40, 10, px), 60.0, 400.0);
        let v = soft[((5 * 40 + 19) * 4) as usize];
        assert!(v > 0 && v < 255, "{v}");
    }

    #[test]
    fn mesh_float_keyframes() {
        assert_eq!(mesh_float_secs(0.0), None);
        assert_eq!(mesh_float_secs(100.0), Some(120.0 / 21.0));
        let near = |a: (f32, f32, f32), b: (f32, f32, f32)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4 && (a.2 - b.2).abs() < 1e-4;
        assert!(near(mesh_float(0.0, 10.0), (1.0, 0.0, 0.0)));
        assert!(near(mesh_float(5.0, 10.0), (1.06, 0.02, 0.015)));
        assert!(near(mesh_float(9.9999, 10.0), (1.03, -0.015, 0.01)));
        // Alternate: the second pass runs backwards.
        assert!(near(mesh_float(15.0, 10.0), (1.06, 0.02, 0.015)));
        assert!(near(mesh_float(19.9999, 10.0), (1.0, 0.0, 0.0)));
        // ease-in-out: a quarter of the way is less than a quarter of the move.
        let q = mesh_float(1.25, 10.0);
        assert!(q.0 > 1.0 && q.0 < 1.015);
    }

    #[test]
    fn transform_scales_about_the_centre() {
        assert_eq!(transformed(0.0, 0.0, 100.0, 50.0, (1.0, 0.0, 0.0)), (0.0, 0.0, 100.0, 50.0));
        let (x, y, w, h) = transformed(0.0, 0.0, 100.0, 50.0, (2.0, 0.0, 0.0));
        assert_eq!((x, y, w, h), (-50.0, -25.0, 200.0, 100.0));
        // scale(s) translate(t): the shift is scaled too.
        let (x, _, _, _) = transformed(0.0, 0.0, 100.0, 50.0, (2.0, 0.1, 0.0));
        assert_eq!(x, -30.0);
    }

    #[test]
    fn banner_fit_maps_to_object_fit() {
        assert!(matches!(object_fit(Fit::Fit), ObjectFit::Contain));
        assert!(matches!(object_fit(Fit::Zoom), ObjectFit::Cover));
        assert!(matches!(object_fit(Fit::Stretch), ObjectFit::Fill));
    }
}
