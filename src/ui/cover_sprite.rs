//! Shaped-cover sprites: Tauri draws its shaped covers on a 2D canvas (app.js:2513-2591
//! `drawCover`) or with an SVG clip path (nowplaying.js:152-155, `:235-246`), both
//! anti-aliased by the browser. GPUI clips to rectangles only and has no blur, so the
//! same canvas is drawn here on the CPU with tiny-skia (anti-aliased paths, an image
//! pattern for the art, real dashes, a Gaussian shadow) and shown as one image.
//!
//! Pure drawing, no GPUI: the caller caches the result and only redraws when
//! something it shows changed (nothing during a hold or while paused).

use super::shapes;
use std::f32::consts::{PI, TAU};
use tiny_skia as sk;

/// A straight-alpha colour, channels 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub fn with_alpha(self, a: f32) -> Rgba {
        Rgba { a, ..self }
    }
    fn sk(self) -> sk::Color {
        sk::Color::from_rgba(self.r.clamp(0.0, 1.0), self.g.clamp(0.0, 1.0), self.b.clamp(0.0, 1.0), self.a.clamp(0.0, 1.0))
            .unwrap_or(sk::Color::BLACK)
    }
}

/// Cover art ready to draw: the centre-cropped square of the picture
/// (app.js:2558-2560 draws `side × side` from the middle), premultiplied RGBA.
pub struct Art {
    pix: sk::Pixmap,
    /// The same square as straight-alpha BGRA (what a frame is handed over as), for
    /// [`render`]'s quick path.
    bgra: Vec<u8>,
}

impl Art {
    /// From straight-alpha BGRA pixels (what GPUI decodes), scaled down to at most
    /// `side` pixels across with a Lanczos filter (Canvas `imageSmoothingQuality: high`,
    /// app.js:2491), so drawing it is never a large minification.
    pub fn from_bgra(w: u32, h: u32, bgra: &[u8], side: u32) -> Option<Art> {
        let src = w.min(h);
        if src == 0 || bgra.len() < (w * h * 4) as usize {
            return None;
        }
        let img = image::RgbaImage::from_raw(w, h, bgra[..(w * h * 4) as usize].to_vec())?;
        let crop = image::imageops::crop_imm(&img, (w - src) / 2, (h - src) / 2, src, src).to_image();
        let side = side.max(1);
        // Smaller pictures are scaled up here once (bicubic, as the canvas would draw
        // them), so a frame copies the art 1:1 (see `clip_art`).
        let sq = match side.cmp(&src) {
            std::cmp::Ordering::Less => image::imageops::resize(&crop, side, side, image::imageops::FilterType::Lanczos3),
            std::cmp::Ordering::Greater => image::imageops::resize(&crop, side, side, image::imageops::FilterType::CatmullRom),
            std::cmp::Ordering::Equal => crop,
        };
        let (sw, sh) = sq.dimensions();
        let mut data = sq.into_raw();
        let bgra = data.clone();
        for p in data.chunks_exact_mut(4) {
            p.swap(0, 2); // BGRA -> RGBA
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
        Some(Art { pix: sk::Pixmap::from_vec(data, sk::IntSize::from_wh(sw, sh)?)?, bgra })
    }

    pub fn side(&self) -> u32 {
        self.pix.width()
    }
}

/// A canvas drop shadow of the shape. Like a 2D canvas, `blur` (shadowBlur, Gaussian
/// σ = blur / 2) and `dy` (shadowOffsetY) are in device pixels: the canvas transform
/// does not scale them (HTML canvas spec, "shadows").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub color: Rgba,
    pub blur: f32,
    pub dy: f32,
}

/// The player-bar progress ring (app.js:2565-2590), lengths in layout px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    /// Played fraction 0..1.
    pub progress: f32,
    /// `--primary`.
    pub color: Rgba,
    /// `RING_GAP` between the shape and the ring's inner edge.
    pub gap: f32,
    /// `RING_W` stroke width.
    pub width: f32,
}

/// Points around the ring (app.js:2566 `STEPS`).
pub const RING_STEPS: usize = 240;
/// The dotted rest: dash `[0.1, 5.5]`, round caps, alpha 0.4 (app.js:2575-2577).
pub const RING_DASH: [f32; 2] = [0.1, 5.5];
pub const RING_REST_ALPHA: f32 = 0.4;

/// One frame of a shaped cover. Layout px are scaled by `scale` into the sprite's
/// device pixels (Tauri: `ctx.setTransform(k)`, `k = devicePixelRatio · zoom`).
pub struct Scene<'a> {
    /// Sprite width and height, device px.
    pub side: u32,
    /// Device px per layout px.
    pub scale: f32,
    pub a: &'a [f32],
    pub b: &'a [f32],
    pub e: f32,
    pub rot: f32,
    /// Shape centre, layout px from the sprite's top left.
    pub cx: f32,
    pub cy: f32,
    /// Outline radius for a profile radius of 1, layout px.
    pub radius: f32,
    /// Outline points (app.js:2533 K = 360; nowplaying.js:238 every 3rd = 120).
    pub points: usize,
    /// Fill under the art (and the shadow's source).
    pub fill: Rgba,
    pub shadow: Option<Shadow>,
    /// Side of the art square centred on the shape, layout px.
    pub art_d: f32,
    pub ring: Option<Ring>,
}

fn polygon(pts: &[(f32, f32)], dx: f32, dy: f32) -> Option<sk::Path> {
    let mut pb = sk::PathBuilder::new();
    for (i, &(x, y)) in pts.iter().enumerate() {
        if i == 0 {
            pb.move_to(x + dx, y + dy);
        } else {
            pb.line_to(x + dx, y + dy);
        }
    }
    pb.close();
    pb.finish()
}

fn polyline(pts: impl Iterator<Item = (f32, f32)>) -> Option<sk::Path> {
    let mut pb = sk::PathBuilder::new();
    for (i, (x, y)) in pts.enumerate() {
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.finish()
}

/// Is there a dot (`dot` long, one every `period`) on a line of `left` that starts `phase` into
/// the pattern?
fn dot_ahead(phase: f32, left: f32, period: f32, dot: f32) -> bool {
    left > 0.0 && (phase < dot || phase + left > period + 0.01)
}

fn solid(c: Rgba) -> sk::Paint<'static> {
    let mut p = sk::Paint::default();
    p.set_color(c.sk());
    p.anti_alias = true;
    p
}

/// Box radii of three box blurs that together approximate a Gaussian of `sigma`
/// (Kovesi, "Fast almost-Gaussian filtering").
pub fn box_radii(sigma: f32) -> [usize; 3] {
    if sigma <= 0.0 {
        return [0; 3];
    }
    let n = 3.0f32;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let (wlf, s2) = (wl as f32, sigma * sigma);
    let m = ((12.0 * s2 - n * wlf * wlf - 4.0 * n * wlf - 3.0 * n) / (-4.0 * wlf - 4.0)).round() as i32;
    let mut out = [0usize; 3];
    for (i, o) in out.iter_mut().enumerate() {
        let w = if (i as i32) < m { wl } else { wu };
        *o = ((w - 1) / 2) as usize;
    }
    out
}

/// One box blur pass along rows (`stride` 1) or columns, zero outside.
fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| if horizontal { line * w + i } else { i * w + line };
    let inv = 1.0 / (2 * r + 1) as f32;
    for line in 0..lines {
        let mut acc = 0.0f32;
        for i in 0..r.min(len) {
            acc += src[at(line, i)];
        }
        for i in 0..len {
            if i + r < len {
                acc += src[at(line, i + r)];
            }
            dst[at(line, i)] = acc * inv;
            if i >= r {
                acc -= src[at(line, i - r)];
            }
        }
    }
}

/// An almost-Gaussian blur of a `w × h` coverage buffer, zero outside it.
pub fn blur(buf: &mut [f32], w: usize, h: usize, sigma: f32) {
    let radii = box_radii(sigma);
    if radii.iter().all(|r| *r == 0) {
        return;
    }
    let mut tmp = vec![0.0f32; buf.len()];
    for r in radii {
        box_pass(buf, &mut tmp, w, h, r, true);
        box_pass(&tmp, buf, w, h, r, false);
    }
}

/// Draws one frame. Returns `(width, height, straight-alpha BGRA)` for a GPUI image.
pub fn render(s: &Scene, art: Option<&Art>) -> Option<(u32, u32, Vec<u8>)> {
    let k = s.scale;
    let poly = shapes::outline(s.a, s.b, s.e, s.cx * k, s.cy * k, s.radius * k, s.rot, s.points.max(3));
    let path = polygon(&poly, 0.0, 0.0)?;
    if let Some(art) = art.filter(|a| plain_clip(s, a)) {
        return Some(clip_art(s.side, &path, art));
    }
    let mut pix = sk::Pixmap::new(s.side, s.side)?;

    // 1. The shadow under the shape (app.js:2546-2552: fill() with shadowColor set
    //    paints the blurred, offset silhouette first). The pixmap is still empty here.
    if let Some(sh) = s.shadow {
        let mut m = sk::Pixmap::new(s.side, s.side)?;
        if let Some(moved) = polygon(&poly, 0.0, sh.dy) {
            m.fill_path(&moved, &solid(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), sk::FillRule::Winding, sk::Transform::identity(), None);
        }
        let (w, h) = (s.side as usize, s.side as usize);
        let mut cov: Vec<f32> = m.data().chunks_exact(4).map(|p| p[3] as f32 / 255.0).collect();
        blur(&mut cov, w, h, sh.blur / 2.0);
        let c = sh.color;
        for (p, a) in pix.data_mut().chunks_exact_mut(4).zip(cov) {
            let a = (a * c.a).clamp(0.0, 1.0);
            let q = |v: f32| (v * a * 255.0 + 0.5) as u8;
            p.copy_from_slice(&[q(c.r), q(c.g), q(c.b), (a * 255.0 + 0.5) as u8]);
        }
    }

    // 2. The fill (`--container-high` in the bar), then the art clipped to the shape
    //    (app.js:2551-2563): a centre-cropped square `art_d` across.
    pix.fill_path(&path, &solid(s.fill), sk::FillRule::Winding, sk::Transform::identity(), None);
    if let Some(art) = art {
        let d = s.art_d * k;
        let sc = d / art.side().max(1) as f32;
        let ts = sk::Transform::from_row(sc, 0.0, 0.0, sc, s.cx * k - d / 2.0, s.cy * k - d / 2.0);
        let paint = sk::Paint {
            shader: sk::Pattern::new(art.pix.as_ref(), sk::SpreadMode::Pad, sk::FilterQuality::Bicubic, 1.0, ts),
            anti_alias: true,
            ..Default::default()
        };
        pix.fill_path(&path, &paint, sk::FillRule::Winding, sk::Transform::identity(), None);
    }

    // 3. The ring (app.js:2565-2590): dotted from the played point to the end, then
    //    the played arc solid from the top. Both follow the shape, smooth (no wave).
    if let Some(ring) = s.ring {
        let p = ring.progress.clamp(0.0, 1.0);
        let pt = |i: usize| {
            let phi = -PI / 2.0 + TAU * i as f32 / RING_STEPS as f32;
            let r = shapes::radius_at(s.a, s.b, s.e, phi - s.rot) * s.radius + ring.gap + ring.width / 2.0;
            ((s.cx + phi.cos() * r) * k, (s.cy + phi.sin() * r) * k)
        };
        let stroke = |dash: Option<sk::StrokeDash>| sk::Stroke {
            width: ring.width * k,
            line_cap: sk::LineCap::Round,
            line_join: sk::LineJoin::Round,
            dash,
            ..Default::default()
        };
        let rest_from = (p * RING_STEPS as f32).round() as usize;
        if let Some(rest) = polyline((rest_from..=RING_STEPS).map(pt)) {
            // Tauri starts the dash at the played point (app.js:2578-2582), so its dots
            // creep along as the song plays. Here the dash is phased by the arc length
            // from the top, so the dots keep their places and the played arc covers them.
            let period = (RING_DASH[0] + RING_DASH[1]) * k;
            let step = |i: usize| {
                let (a, b) = (pt(i), pt(i + 1));
                (b.0 - a.0).hypot(b.1 - a.1)
            };
            let along: f32 = (0..rest_from).map(step).sum();
            let left: f32 = (rest_from..RING_STEPS).map(step).sum();
            // Near the end no dot is left; tiny-skia would log an error for every frame.
            if dot_ahead(along % period, left, period, RING_DASH[0] * k) {
                let dash = sk::StrokeDash::new(vec![RING_DASH[0] * k, RING_DASH[1] * k], along % period);
                pix.stroke_path(&rest, &solid(ring.color.with_alpha(ring.color.a * RING_REST_ALPHA)), &stroke(dash), sk::Transform::identity(), None);
            }
        }
        if p > 0.0 {
            let played = ((p * RING_STEPS as f32).round() as usize).max(2);
            if let Some(arc) = polyline((0..=played).map(pt)) {
                pix.stroke_path(&arc, &solid(ring.color), &stroke(None), sk::Transform::identity(), None);
            }
        }
    }

    let (w, h) = (pix.width(), pix.height());
    let mut data = pix.take();
    for p in data.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a == 0 {
            p.copy_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
        p.swap(0, 2); // RGBA -> BGRA
    }
    Some((w, h, data))
}

/// Whether frame `s` is only `art` clipped to the shape: no shadow, ring or visible
/// fill, the art exactly covering the sprite pixel for pixel (the now-playing cover).
fn plain_clip(s: &Scene, art: &Art) -> bool {
    let half = s.side as f32 / 2.0;
    s.shadow.is_none()
        && s.ring.is_none()
        && s.fill.a <= 0.0
        && art.side() == s.side
        && art.pix.height() == s.side
        && (s.art_d * s.scale - s.side as f32).abs() < 1.0
        && (s.cx * s.scale - half).abs() < 0.5
        && (s.cy * s.scale - half).abs() < 0.5
}

/// [`render`]'s quick path for a [`plain_clip`] frame: an anti-aliased coverage mask
/// of the shape, then the art's own pixels copied row by row with the edge pixels'
/// alpha scaled by their coverage. No resampling, no blending, no premultiply round
/// trip: a morph frame of a big cover costs a few milliseconds instead of tens.
fn clip_art(side: u32, path: &sk::Path, art: &Art) -> (u32, u32, Vec<u8>) {
    let w = side as usize;
    let mut out = vec![0u8; w * w * 4];
    let Some(mut mask) = sk::Mask::new(side, side) else { return (side, side, out) };
    mask.fill_path(path, sk::FillRule::Winding, true, sk::Transform::identity());
    for (y, row) in mask.data().chunks_exact(w).enumerate() {
        let Some(x0) = row.iter().position(|&v| v != 0) else { continue };
        let x1 = w - row.iter().rev().position(|&v| v != 0).unwrap_or(0);
        let (a, b) = ((y * w + x0) * 4, (y * w + x1) * 4);
        out[a..b].copy_from_slice(&art.bgra[a..b]);
        for (px, &v) in out[a..b].chunks_exact_mut(4).zip(&row[x0..x1]) {
            if v != 255 {
                px[3] = ((px[3] as u32 * v as u32 + 127) / 255) as u8;
            }
        }
    }
    (side, side, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::shapes::PROFILES;

    const WHITE: Rgba = Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

    /// Whenever the ring strokes its dots, tiny-skia finds at least one.
    #[test]
    fn dots_are_only_drawn_where_there_are_some() {
        let (dot, period) = (RING_DASH[0], RING_DASH[0] + RING_DASH[1]);
        let mut skipped = 0;
        for phase in (0..56).map(|i| i as f32 * 0.1) {
            for left in (1..80).map(|i| i as f32 * 0.1) {
                let line = polyline([(0.0, 0.0), (left, 0.0)].into_iter()).unwrap();
                let found = line.dash(&sk::StrokeDash::new(vec![dot, RING_DASH[1]], phase).unwrap(), 1.0).is_some();
                let ahead = dot_ahead(phase, left, period, dot);
                assert!(!ahead || found, "phase {phase}, left {left}");
                skipped += !ahead as u32;
            }
        }
        assert!(skipped > 100);
    }

    fn scene<'a>(p: &'a [f32]) -> Scene<'a> {
        Scene {
            side: 100,
            scale: 1.0,
            a: p,
            b: p,
            e: 0.0,
            rot: 0.0,
            cx: 50.0,
            cy: 50.0,
            radius: 30.0,
            points: 360,
            fill: WHITE,
            shadow: None,
            art_d: 64.0,
            ring: None,
        }
    }

    fn alpha(img: &(u32, u32, Vec<u8>), x: u32, y: u32) -> u8 {
        img.2[((y * img.0 + x) * 4 + 3) as usize]
    }

    #[test]
    fn the_edge_is_antialiased_not_stepped() {
        let circle = &PROFILES[4];
        let img = render(&scene(circle), None).unwrap();
        assert_eq!((img.0, img.1), (100, 100));
        assert_eq!(alpha(&img, 50, 50), 255, "inside");
        assert_eq!(alpha(&img, 2, 2), 0, "outside");
        // Along a row crossing the edge the coverage ramps through partial values,
        // and around the whole outline many distinct partial levels appear.
        let mut partial = std::collections::BTreeSet::new();
        for y in 0..100 {
            for x in 0..100 {
                let a = alpha(&img, x, y);
                if a > 0 && a < 255 {
                    partial.insert(a);
                }
            }
        }
        // (tiny-skia resolves coverage in 1/16 steps; row strips gave none at all.)
        assert!(partial.len() > 10, "only {} partial levels", partial.len());
    }

    #[test]
    fn art_is_clipped_to_the_shape_and_cropped_square() {
        // A 4×2 BGRA picture: left half blue, right half red. The centre crop is
        // the middle 2×2 (one blue column, one red column).
        let blue = [255u8, 0, 0, 255];
        let red = [0u8, 0, 255, 255];
        let row: Vec<u8> = [blue, blue, red, red].concat();
        let px = [row.clone(), row].concat();
        let art = Art::from_bgra(4, 2, &px, 64).unwrap();
        // Scaled up to the side asked for.
        assert_eq!(art.side(), 64);
        let circle = &PROFILES[4];
        let img = render(&scene(circle), Some(&art)).unwrap();
        let at = |x: u32, y: u32| {
            let i = ((y * 100 + x) * 4) as usize;
            [img.2[i], img.2[i + 1], img.2[i + 2], img.2[i + 3]]
        };
        // BGRA out: left of centre blue, right of centre red, corners empty.
        assert!(at(35, 50)[0] > 200 && at(35, 50)[2] < 60, "{:?}", at(35, 50));
        assert!(at(65, 50)[2] > 200 && at(65, 50)[0] < 60, "{:?}", at(65, 50));
        assert_eq!(at(3, 3), [0, 0, 0, 0]);
    }

    #[test]
    fn the_quick_clip_matches_the_canvas_path() {
        // A plain now-playing frame (no fill, shadow or ring; art 1:1) takes the quick
        // path; it must look like the full drawing of the same frame.
        let mut px = Vec::new();
        for y in 0..80u32 {
            for x in 0..80u32 {
                px.extend_from_slice(&[(x * 3) as u8, (y * 3) as u8, 128, 255]);
            }
        }
        let art = Art::from_bgra(80, 80, &px, 80).unwrap();
        let (a, b) = (&PROFILES[0], &PROFILES[3]);
        let mut sc = scene(a);
        sc.b = b;
        sc.e = 0.4;
        sc.side = 80;
        sc.cx = 40.0;
        sc.cy = 40.0;
        sc.radius = 40.0;
        sc.art_d = 80.0;
        sc.fill = Rgba { a: 0.0, ..WHITE };
        assert!(plain_clip(&sc, &art));
        let quick = render(&sc, Some(&art)).unwrap();
        // The same frame through the canvas path (a fill that does not show).
        sc.fill = Rgba { a: 1e-9, ..WHITE };
        assert!(!plain_clip(&sc, &art));
        let slow = render(&sc, Some(&art)).unwrap();
        let worst = quick.2.iter().zip(&slow.2).enumerate().filter(|(i, _)| {
            // Colour of nearly clear edge pixels is noise after un-premultiplying.
            let a = i - i % 4 + 3;
            i % 4 == 3 || quick.2[a] > 64
        }).map(|(_, (q, s))| (*q as i32 - *s as i32).abs()).max().unwrap();
        assert!(worst <= 6, "worst channel difference {worst}");
    }

    #[test]
    fn the_shadow_is_soft_and_below() {
        let circle = &PROFILES[4];
        let mut sc = scene(circle);
        sc.fill = WHITE;
        sc.shadow = Some(Shadow { color: Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0x48 as f32 / 255.0 }, blur: 10.0, dy: 4.0 });
        let img = render(&sc, None).unwrap();
        // Just under the shape: some shadow; above it, less; far away, none.
        let below = alpha(&img, 50, 83);
        let above = alpha(&img, 50, 17);
        assert!(below > 0 && below < 0x48, "below {below}");
        assert!(above < below, "above {above} below {below}");
        assert_eq!(alpha(&img, 50, 99), 0);
        // The fall-off is gradual (a blur, not a hard copy).
        let ramp: Vec<u8> = (81..92).map(|y| alpha(&img, 50, y)).collect();
        assert!(ramp.windows(2).all(|w| w[0] >= w[1]), "{ramp:?}");
        assert!(ramp.iter().collect::<std::collections::BTreeSet<_>>().len() > 5, "{ramp:?}");
    }

    #[test]
    fn ring_is_dotted_ahead_and_solid_behind() {
        let circle = &PROFILES[4];
        let mut sc = scene(circle);
        sc.side = 120;
        sc.cx = 60.0;
        sc.cy = 60.0;
        sc.fill = Rgba { a: 0.0, ..WHITE };
        sc.ring = Some(Ring { progress: 0.25, color: WHITE, gap: 5.0, width: 2.4 });
        let img = render(&sc, None).unwrap();
        // The ring centre line: radius 30 + 5 + 1.2 around (60, 60).
        let r = 36.2f32;
        let on = |deg: f32| {
            let t = deg.to_radians();
            alpha(&img, (60.0 + t.cos() * r).round() as u32, (60.0 + t.sin() * r).round() as u32)
        };
        // Played: the top to 3 o'clock, solid and opaque all the way.
        assert!((-88..-2).step_by(4).all(|d| on(d as f32) > 200), "played arc");
        // Rest: gaps between dots, and dots no brighter than 40 %.
        let rest: Vec<u8> = (10..170).map(|d| on(d as f32)).collect();
        assert!(rest.iter().any(|a| *a < 20), "gaps");
        assert!(rest.iter().any(|a| *a > 40), "dots");
        assert!(rest.iter().all(|a| *a <= 103), "rest alpha 0.4: {rest:?}");
        // The dots stay where they are as the played arc grows.
        let mut later = sc;
        later.ring = Some(Ring { progress: 0.3, color: WHITE, gap: 5.0, width: 2.4 });
        let img2 = render(&later, None).unwrap();
        let on2 = |deg: f32| {
            let t = deg.to_radians();
            alpha(&img2, (60.0 + t.cos() * r).round() as u32, (60.0 + t.sin() * r).round() as u32)
        };
        let moved = (40..170).filter(|d| (on(*d as f32) as i32 - on2(*d as f32) as i32).abs() > 8).count();
        assert!(moved <= 2, "{moved} ring pixels changed ahead of the played arc");
    }

    #[test]
    fn blur_keeps_mass_and_spreads_like_a_gaussian() {
        let (w, h) = (81usize, 81usize);
        let mut b = vec![0.0f32; w * h];
        b[40 * w + 40] = 1.0;
        let sigma = 5.0;
        blur(&mut b, w, h, sigma);
        let sum: f32 = b.iter().sum();
        assert!((sum - 1.0).abs() < 1e-3, "{sum}");
        let var: f32 = (0..w).map(|x| (x as f32 - 40.0).powi(2) * (0..h).map(|y| b[y * w + x]).sum::<f32>()).sum();
        assert!((var.sqrt() - sigma).abs() < 0.6, "σ ≈ {}", var.sqrt());
        assert_eq!(box_radii(0.0), [0, 0, 0]);
    }
}
