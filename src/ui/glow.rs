//! Album glow, banners and the background image. GPUI cannot blur at draw
//! time, so covers are decoded, shrunk and blurred once on a worker thread
//! (like the switcher's ambient/background images) and drawn stretched.
//! The same pass measures the cover's colour for the "Auto (album)" theme.

use super::NoxxApp;
use gpui_kit::*;
use smallvec::SmallVec;
use std::sync::Arc;

/// Theme colours measured from a cover (themes.js "deriveAuto").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoColor {
    pub accent: u32,
    pub light: bool,
    pub intensity: f32,
    pub brightness: f32,
}

#[derive(Default)]
pub struct Glow {
    /// Cover the images below were made from.
    pub key: Option<String>,
    /// Darkened, blurred cover for the window background.
    pub image: Option<Arc<RenderImage>>,
    /// Lightly blurred cover for the right panel and page banners.
    pub banner: Option<Arc<RenderImage>>,
    pub auto: Option<AutoColor>,
    /// Background image (Banners > Background media), blurred as set.
    pub bg: Option<Arc<RenderImage>>,
    pub bg_key: Option<(String, u32)>,
    pub seq: u64,
    pending: Option<String>,
    old: Vec<Arc<RenderImage>>,
}

/// Pixels baked on a worker (BGRA, ready for a RenderImage).
pub struct Baked {
    pub glow: (u32, u32, Vec<u8>),
    pub banner: (u32, u32, Vec<u8>),
    pub auto: Option<AutoColor>,
}

fn to_bgra(img: &image::RgbaImage, bright: f32, sat: f32) -> (u32, u32, Vec<u8>) {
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
pub fn fade_bottom((w, h, mut px): (u32, u32, Vec<u8>), from: f32) -> (u32, u32, Vec<u8>) {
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

/// Decode, shrink and blur a cover. Blocking; run on a worker.
pub fn bake(path: &str) -> Option<Baked> {
    let img = image::open(path).ok()?;
    let small = img.thumbnail(96, 96);
    let glow = small.fast_blur(6.0).to_rgba8();
    let banner = img.thumbnail(160, 160).fast_blur(3.0).to_rgba8();
    Some(Baked {
        glow: to_bgra(&glow, 0.55, 1.25),
        banner: fade_bottom(to_bgra(&banner, 0.8, 1.1), 0.38),
        auto: auto_color(&img.thumbnail(48, 48).to_rgba8()),
    })
}

/// A background image blurred by `radius`.
pub fn bake_bg(path: &str, radius: f32) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::open(path).ok()?;
    let small = img.thumbnail(1280, 1280);
    let out = if radius > 0.0 { small.fast_blur(radius) } else { small };
    Some(to_bgra(&out.to_rgba8(), 1.0, 1.0))
}

pub fn render_image((w, h, bgra): (u32, u32, Vec<u8>)) -> Option<Arc<RenderImage>> {
    let buf = image::RgbaImage::from_raw(w, h, bgra)?;
    let frames: SmallVec<[image::Frame; 1]> = SmallVec::from_elem(image::Frame::new(buf), 1);
    Some(Arc::new(RenderImage::new(frames)))
}

/// Only local files are baked; remote covers get a glow once the backend
/// hands over a cached path.
fn local(path: &str) -> bool {
    !path.starts_with("http://") && !path.starts_with("https://")
}

impl NoxxApp {
    /// Start baking the playing cover (and the background image) when they change.
    pub(super) fn sync_glow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for old in self.glow.old.drain(..) {
            let _ = window.drop_image(old);
        }
        let st = self.state.read(cx);
        let art = st.player.current.as_ref().and_then(|t| t.artwork.clone());
        let banner_media = st.prefs.banner_media.clone();
        let bg = st.prefs.bg_media.clone().map(|p| (p, st.prefs.bg_blur as u32));
        // Banner media replaces the cover's banner.
        let want = banner_media.or(art).filter(|a| local(a));
        if want != self.glow.key && want != self.glow.pending {
            self.glow.pending = want.clone();
            match want {
                None => {
                    self.glow.key = None;
                    self.glow.old.extend(self.glow.image.take());
                    self.glow.old.extend(self.glow.banner.take());
                    self.glow.auto = None;
                }
                Some(path) => {
                    let task = cx.background_executor().spawn({
                        let path = path.clone();
                        async move { bake(&path) }
                    });
                    cx.spawn(async move |this, cx| {
                        let baked = task.await;
                        let _ = this.update(cx, |this, cx| {
                            if this.glow.pending.as_deref() != Some(path.as_str()) {
                                return;
                            }
                            this.glow.pending = None;
                            this.glow.key = Some(path);
                            let (img, ban, auto) = match baked {
                                Some(b) => (render_image(b.glow), render_image(b.banner), b.auto),
                                None => (None, None, None),
                            };
                            this.glow.old.extend(std::mem::replace(&mut this.glow.image, img));
                            this.glow.old.extend(std::mem::replace(&mut this.glow.banner, ban));
                            this.glow.auto = auto;
                            this.glow.seq += 1;
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
        }
        if bg != self.glow.bg_key {
            self.glow.bg_key = bg.clone();
            match bg {
                None => self.glow.old.extend(self.glow.bg.take()),
                Some((path, blur)) => {
                    let task = cx
                        .background_executor()
                        .spawn(async move { bake_bg(&path, blur as f32) });
                    cx.spawn(async move |this, cx| {
                        let px = task.await;
                        let _ = this.update(cx, |this, cx| {
                            let img = px.and_then(render_image);
                            if img.is_none() {
                                this.info("Couldn't open that image", cx);
                            }
                            this.glow.old.extend(std::mem::replace(&mut this.glow.bg, img));
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{auto_color, fade_bottom, to_bgra};

    #[test]
    fn banner_fades_out_at_the_bottom() {
        let (_, _, px) = fade_bottom((1, 10, vec![200; 40]), 0.38);
        assert_eq!(&px[0..4], &[200; 4]);
        assert_eq!(&px[36..40], &[0; 4]);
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
}
