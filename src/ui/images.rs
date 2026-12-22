//! Image memory: a bounded cache for every `img()` in the window, and the size variant
//! of a cover URL that fits where it is shown.
//!
//! Without an image cache GPUI keeps each decoded image (and its atlas texture) in the
//! app-wide asset cache forever, so browsing grows memory without limit. [`Images`]
//! counts decoded bytes and, at the start of each frame, drops the least recently used
//! images that the last frame did not draw until it is under its budget. An image on
//! screen is drawn every frame, so it is never dropped from under the view.

use gpui_kit::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Decoded bytes kept before old images go (RGBA, so a 300 px cover is ~360 KB).
pub const BUDGET: usize = 96 * 1024 * 1024;

struct Entry {
    item: ImageCacheItem,
    /// Frame this image was last drawn in.
    frame: u64,
    /// Decoded size once loaded.
    bytes: usize,
}

pub struct Images {
    map: HashMap<u64, Entry>,
    frame: u64,
    budget: usize,
}

fn key(r: &Resource) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    r.hash(&mut h);
    h.finish()
}

pub fn decoded_bytes(img: &RenderImage) -> usize {
    (0..img.frame_count())
        .map(|i| {
            let s = img.size(i);
            s.width.0.max(0) as usize * s.height.0.max(0) as usize * 4
        })
        .sum()
}

impl Images {
    pub fn new(cx: &mut App) -> Entity<Images> {
        let e = cx.new(|_| Images { map: HashMap::new(), frame: 0, budget: BUDGET });
        cx.observe_release(&e, |c, cx| {
            for (_, e) in c.map.drain() {
                if let Some(Ok(img)) = e.item.get() {
                    cx.drop_image(img, None);
                }
            }
        })
        .detach();
        e
    }

    /// Call once per window render, before the views build their images.
    pub fn begin_frame(&mut self, window: &mut Window, cx: &mut App) {
        for e in self.map.values_mut() {
            if e.bytes == 0 {
                if let Some(Ok(img)) = e.item.get() {
                    e.bytes = decoded_bytes(&img);
                }
            }
        }
        for k in evict(&self.map.iter().map(|(k, e)| (*k, e.frame, e.bytes)).collect::<Vec<_>>(), self.frame, self.budget) {
            if let Some(e) = self.map.remove(&k)
                && let Some(Ok(img)) = e.item.get()
            {
                cx.drop_image(img, Some(window));
            }
        }
        self.frame += 1;
    }
}

/// Which images to drop: least recently drawn first, never one drawn in `last` (the
/// frame on screen), until the total is within `budget`.
fn evict(entries: &[(u64, u64, usize)], last: u64, budget: usize) -> Vec<u64> {
    let mut total: usize = entries.iter().map(|e| e.2).sum();
    if total <= budget {
        return Vec::new();
    }
    let mut old: Vec<&(u64, u64, usize)> = entries.iter().filter(|e| e.1 < last).collect();
    old.sort_by_key(|e| e.1);
    let mut out = Vec::new();
    for e in old {
        if total <= budget {
            break;
        }
        total -= e.2;
        out.push(e.0);
    }
    out
}

impl ImageCache for Images {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let frame = self.frame;
        let e = self.map.entry(key(resource)).or_insert_with(|| Entry {
            item: ImageCacheItem::new(resource, cx),
            frame,
            bytes: 0,
        });
        e.frame = frame;
        e.item.use_image(window)
    }
}

// ---------------------------------------------------------------- size variants

thread_local! {
    /// Device pixels per layout px (UI scale × display scale), set each render.
    static DEVICE_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.5) };
}

/// Records the window's device pixels per layout px (UI scale × display scale), so
/// [`sized`] picks variants like Tauri's `art()` (app.js:100-106, `devicePixelRatio`
/// × zoom). Before the first render it assumes 1.5.
pub fn set_device_scale(k: f32) {
    if k.is_finite() && k > 0.0 {
        DEVICE_SCALE.with(|d| d.set(k));
    }
}

/// The variant of a cover URL that is at least `px` device pixels wide (for a cover
/// drawn at `px` layout pixels at the window's device scale, see [`set_device_scale`]).
/// SoundCloud (`-large`, `-t300x300`…), YouTube Music / Google (`=w544-h544…`) and
/// YouTube video thumbnails (`hq720`, `mqdefault`…) are resized; anything else (local
/// files, unknown hosts) is returned as is.
pub fn sized(url: &str, px: f32) -> String {
    let want = (px * DEVICE_SCALE.with(|d| d.get())).ceil() as u32;
    if url.contains("sndcdn.com") {
        let v = match want {
            0..=67 => "t67x67",
            68..=100 => "large",
            101..=300 => "t300x300",
            _ => "t500x500",
        };
        return sc_variant(url, v);
    }
    if url.contains("googleusercontent.com") || url.contains("ggpht.com") {
        if let Some(p) = url.rfind('=') {
            let n = want.clamp(60, 544);
            return format!("{}=w{n}-h{n}-l90-rj", &url[..p]);
        }
        return url.to_string();
    }
    if url.contains("i.ytimg.com/vi/") {
        if let Some(p) = url.rfind('/') {
            let file = if want <= 160 { "mqdefault.jpg" } else { "hq720.jpg" };
            let base = &url[..p];
            // Keep webp / custom thumbs (`vi_webp`, `hqdefault.jpg?sqp=…`) as they are.
            if url[p + 1..].starts_with("hq720") || url[p + 1..].starts_with("mqdefault") || url[p + 1..].starts_with("hqdefault") || url[p + 1..].starts_with("sddefault") || url[p + 1..].starts_with("maxresdefault") {
                return format!("{base}/{file}");
            }
        }
    }
    url.to_string()
}

/// `…-large.jpg` / `…-t500x500.png?x` -> `…-<v>.jpg`.
fn sc_variant(url: &str, v: &str) -> String {
    const SIZES: [&str; 12] = [
        "original", "t500x500", "crop", "t300x300", "large", "t67x67", "badge", "small", "tiny", "mini", "t200x200", "t120x120",
    ];
    let (path, query) = match url.find('?') {
        Some(q) => (&url[..q], &url[q..]),
        None => (url, ""),
    };
    let Some(dot) = path.rfind('.') else { return url.to_string() };
    let Some(dash) = path[..dot].rfind('-') else { return url.to_string() };
    if !SIZES.contains(&&path[dash + 1..dot]) {
        return url.to_string();
    }
    format!("{}-{v}{}{query}", &path[..dash], &path[dot..])
}

#[cfg(test)]
mod tests {
    use super::{decoded_bytes, evict, sized};
    use gpui_kit::RenderImage;

    #[test]
    fn soundcloud_sizes_fit_the_use() {
        let u = "https://i1.sndcdn.com/artworks-abc-t500x500.jpg";
        assert_eq!(sized(u, 40.0), "https://i1.sndcdn.com/artworks-abc-t67x67.jpg");
        assert_eq!(sized(u, 54.0), "https://i1.sndcdn.com/artworks-abc-large.jpg");
        assert_eq!(sized(u, 180.0), "https://i1.sndcdn.com/artworks-abc-t300x300.jpg");
        assert_eq!(sized(u, 300.0), u);
        assert_eq!(
            sized("https://i1.sndcdn.com/avatars-x-000-large.jpg?abc", 120.0),
            "https://i1.sndcdn.com/avatars-x-000-t300x300.jpg?abc"
        );
        // Not a size suffix: untouched.
        assert_eq!(sized("https://i1.sndcdn.com/visuals-abc-def.jpg", 40.0), "https://i1.sndcdn.com/visuals-abc-def.jpg");
    }

    #[test]
    fn youtube_sizes_fit_the_use() {
        let g = "https://yt3.googleusercontent.com/KeFb=w544-h544-l90-rj";
        assert_eq!(sized(g, 40.0), "https://yt3.googleusercontent.com/KeFb=w60-h60-l90-rj");
        assert_eq!(sized(g, 160.0), "https://yt3.googleusercontent.com/KeFb=w240-h240-l90-rj");
        let v = "https://i.ytimg.com/vi/abc/hq720.jpg";
        assert_eq!(sized(v, 40.0), "https://i.ytimg.com/vi/abc/mqdefault.jpg");
        assert_eq!(sized(v, 300.0), v);
        assert_eq!(sized("C:\\covers\\a.jpg", 40.0), "C:\\covers\\a.jpg");
    }

    #[test]
    fn eviction_keeps_what_is_on_screen() {
        // (key, last frame drawn, bytes); frame 9 is on screen.
        let e = [(1, 2, 50), (2, 9, 50), (3, 5, 50), (4, 9, 50)];
        assert!(evict(&e, 9, 200).is_empty());
        assert_eq!(evict(&e, 9, 120), vec![1, 3]);
        // Over budget with only visible images: nothing goes.
        assert_eq!(evict(&e, 9, 10), vec![1, 3]);
        assert_eq!(evict(&[(2, 9, 500)], 9, 10), Vec::<u64>::new());
    }

    #[test]
    fn decoded_size_counts_rgba() {
        let buf = image::RgbaImage::new(300, 300);
        let frames: smallvec::SmallVec<[image::Frame; 1]> = smallvec::SmallVec::from_elem(image::Frame::new(buf), 1);
        assert_eq!(decoded_bytes(&RenderImage::new(frames)), 300 * 300 * 4);
    }

    /// Live: decoded bytes of 20 trending covers as a 40 px row thumbnail, before
    /// (every cover at t500x500) and after (`sized`). No window, nothing played.
    /// `cargo test --release row_thumbnail_bytes -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn row_thumbnail_bytes() {
        let dir = std::env::temp_dir().join(format!("noxx-img-{}", std::process::id()));
        // SAFETY: set before any other thread reads the environment in this test.
        unsafe { std::env::set_var("NOXX_DATA_DIR", &dir) };
        let core = noxx_core::Core::start(noxx_core::Paths::detect().unwrap(), crate::VERSION).unwrap();
        let rt = core.rt.clone();
        let tracks = rt.block_on(core.soundcloud().trending()).unwrap();
        let http = reqwest::Client::new();
        let size = |url: String| {
            let http = http.clone();
            rt.block_on(async move {
                let b = http.get(&url).send().await.ok()?.bytes().await.ok()?;
                let i = image::load_from_memory(&b).ok()?;
                Some(i.width() as usize * i.height() as usize * 4)
            })
            .unwrap_or(0)
        };
        let (mut before, mut after, mut n) = (0, 0, 0);
        for t in tracks.iter().filter(|t| !t.artwork.is_empty()).take(20) {
            let big = t.artwork.replace("-large.", "-t500x500.");
            before += size(big.clone());
            after += size(sized(&big, 40.0));
            n += 1;
        }
        println!("{n} row covers: {} KB decoded at t500x500, {} KB sized for 40 px", before / 1024, after / 1024);
        assert!(after * 10 < before);
        core.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
