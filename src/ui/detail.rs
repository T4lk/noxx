//! Playlist, album and mix pages (a hero tile over the virtualized list) and the
//! artist page (a hero with the round picture, then Popular, discography, fans also
//! like and about as shape-badged tiles). The hero sits on a blurred copy of the cover
//! with the noxx glow drifting over it, like the Wrapped hero.

use super::ambient::{Orb, OrbState, orb_canvas, orb_pixels, orbs, shade};
use super::expressive::*;
use super::home::{card_w, per_row};
use super::library::head_h;
use super::tracks::RowOpts;
use super::widgets::{avatar, cover, empty_state, soft_shadow};
use super::{ArtCat, Cmd, Item, Layout, ListSrc, NoxxApp};
use crate::app_state::{Load, PageKey};
use crate::assets::icon;
use crate::model::{PlaylistKind, TrackRow, fmt_count, fmt_total, plural};
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Instant;

/// The hero tile's corners.
const HERO_R: f32 = 28.0;
/// An artist section tile's padding on a phone.
const SECTION_PAD_COMPACT: f32 = 14.0;

/// What a hero shows.
struct Hero {
    art: AnyElement,
    /// The picture the backdrop and the glow come from.
    art_src: Option<String>,
    kicker: String,
    title: String,
    sub: String,
    description: Option<String>,
}

/// A cover's two colours and a heavily blurred copy (the hero's backdrop).
struct HeroArt {
    pair: (u32, u32),
    blur: Option<Arc<RenderImage>>,
}

/// The heroes' baked covers and their glow (one hero shows at a time).
#[derive(Default)]
struct HeroCache {
    art: HashMap<String, Arc<HeroArt>>,
    pending: Option<String>,
    /// The glow: for which cover/theme/centre, at which canvas size, and when it was drawn.
    glow: Option<(String, (u32, u32), Arc<RenderImage>, Instant)>,
    old: Vec<Arc<RenderImage>>,
}

thread_local! {
    static HERO: RefCell<HeroCache> = RefCell::new(HeroCache::default());
}

/// The hero's cover size for a tile `w` wide in a body `body_h` tall: smaller on short
/// windows, so the list under it keeps room.
fn hero_art(w: f32, body_h: f32) -> f32 {
    let max: f32 = if w >= 640.0 {
        196.0
    } else if w >= 460.0 {
        148.0
    } else {
        104.0
    };
    (body_h * 0.3).clamp(max.min(112.0), max).floor()
}

/// The phone hero's centred cover: 68% of the tile, less on short screens.
fn compact_art(w: f32, body_h: f32) -> f32 {
    (w * 0.68).min(body_h * 0.38).floor()
}

/// The hero's cover size: [`compact_art`] on a phone, else [`hero_art`].
fn art_for(lay: Layout) -> f32 {
    if lay.compact { compact_art(lay.content_w(), lay.body_h) } else { hero_art(lay.content_w(), lay.body_h) }
}

/// How far the phone's folded bar is in (0..1) with the list scrolled `y` (UI px)
/// under a hero whose cover is `art` tall: it fades in over 48 px as the hero's title
/// (pad, tile padding, cover, gap) passes under the bar.
fn fold_progress(y: f32, art: f32) -> f32 {
    let title_top = 16.0 + 20.0 + art + 16.0;
    ((y - (title_top - 64.0)) / 48.0).clamp(0.0, 1.0)
}

/// Like [`super::widgets::probe`], and draws again when the size changed, so whatever
/// reads `cell` (the glow's canvas, the rows' room under the hero) catches up at once.
fn probe_refresh(cell: &super::BoundsCell) -> impl IntoElement {
    let cell = cell.clone();
    canvas(
        move |b, window, _| {
            let changed = cell.get().size != b.size;
            cell.set(b);
            if changed {
                window.on_next_frame(|w, _| w.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// `image` stretched over its host with the host's corners (`r`), its outermost texel
/// all round left outside the host. GPUI packs images into an atlas with no gaps and
/// samples them linearly, so a small picture stretched 10-30× picked up whatever sat
/// next to it in the atlas along its edges: a band 10-20 px wide down the tile's sides
/// that changed (flickered) whenever the atlas around it changed. The image's own edge
/// texel is what gets blended in now. The image should be ≥ 3×3, a margin included.
fn edge_safe_image(image: Arc<RenderImage>, r: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let s = image.size(0);
            let (tw, th) = (s.width.0 as f32 - 2.0, s.height.0 as f32 - 2.0);
            if tw < 1.0 || th < 1.0 {
                return;
            }
            // One texel in host px.
            let (ex, ey) = (b.size.width / tw, b.size.height / th);
            let outer = Bounds::new(point(b.origin.x - ex, b.origin.y - ey), size(b.size.width + ex * 2.0, b.size.height + ey * 2.0));
            let _ = window.paint_image(b, outer, Corners::all(rx(r)), image.clone(), 0, false);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A stable animation key for a page.
fn page_hash(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// The error of a failed load.
pub(super) fn failed_of<T>(l: Option<&Load<T>>) -> Option<String> {
    match l {
        Some(Load::Failed(e)) => Some(e.clone()),
        _ => None,
    }
}

/// "A · B · C" without empty or repeated parts.
fn join_parts(parts: impl IntoIterator<Item = String>) -> String {
    let mut out: Vec<String> = Vec::new();
    for p in parts {
        let p = p.trim().to_string();
        if !p.is_empty() && !out.contains(&p) {
            out.push(p);
        }
    }
    out.join(" · ")
}

impl NoxxApp {
    /// The track menu, plus "Remove from this playlist" in your own playlists.
    pub fn open_row_menu(&mut self, t: &TrackRow, src: &ListSrc, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let mut items = self.track_menu_items(t, None, cx);
        if let ListSrc::Page(PageKey::Playlist(id)) = src
            && id.starts_with("local:")
        {
            let at = items.iter().position(|i| matches!(i, Item::Sep)).unwrap_or(items.len());
            items.insert(
                at,
                Item::act(
                    "Remove from this playlist",
                    Some(IconName::X),
                    Cmd::RemoveFromPlaylist(id.clone(), t.key.clone()),
                ),
            );
        }
        self.open_menu(pos, items, 230.0, cx);
    }

    /// A cover's colours and blur, baked once on a worker from the image cache.
    fn detail_art(&mut self, src: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Option<Arc<HeroArt>> {
        let src = src?;
        let url = super::images::sized(src, 200.0);
        let (hit, busy) = HERO.with(|h| {
            let h = h.borrow();
            (h.art.get(&url).cloned(), h.pending.is_some())
        });
        if hit.is_some() || busy {
            return hit;
        }
        let res: Resource = if url.starts_with("http://") || url.starts_with("https://") {
            Resource::Uri(SharedUri::from(url.clone()))
        } else {
            std::path::PathBuf::from(url.clone()).into()
        };
        let Some(Ok(img)) = self.images.update(cx, |c, cx| c.load(&res, window, cx)) else { return None };
        let isz = img.size(0);
        let bytes = img.as_bytes(0)?.to_vec();
        let (w, h) = (isz.width.0.max(0) as u32, isz.height.0.max(0) as u32);
        HERO.with(|h| h.borrow_mut().pending = Some(url.clone()));
        let task = cx.background_executor().spawn(async move { detail_bake(w, h, bytes) });
        cx.spawn(async move |this, cx| {
            let baked = task.await;
            let _ = this.update(cx, |_, cx| {
                let (pair, px) = baked.unwrap_or(((0x8B8B91, 0x6A6A70), None));
                let blur = px.and_then(super::glow::render_image);
                HERO.with(|h| {
                    let mut h = h.borrow_mut();
                    h.pending = None;
                    h.art.insert(url, Arc::new(HeroArt { pair, blur }));
                    if h.art.len() > 32 {
                        let drop: Vec<String> = h.art.keys().take(12).cloned().collect();
                        for k in drop {
                            if let Some(img) = h.art.remove(&k).and_then(Arc::into_inner).and_then(|a| a.blur) {
                                h.old.push(img);
                            }
                        }
                    }
                });
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// The noxx glow in the cover's colours around `centre` (host px, with the art's
    /// width). Painted once per (cover, canvas size, theme) and reused: it does not drift,
    /// so a still page draws nothing new (a fresh texture every few frames lands
    /// elsewhere in the atlas and the stretched edges shimmered).
    fn detail_glow(&mut self, url: &str, host: (f32, f32), centre: (f32, f32, f32), pair: (u32, u32), cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = &self.state.read(cx).prefs;
        let light = super::glow::is_light(p, self.glow.auto);
        let (hw, hh) = host;
        if hw < 1.0 || hh < 1.0 {
            return None;
        }
        let (w, h) = orb_canvas(hw, hh);
        // The centre in whole canvas px, so a sub-pixel change of the host cannot repaint it.
        let (sx, sy) = (w as f32 / hw, h as f32 / hh);
        let (cx0, cy0, base) = ((centre.0 * sx).round() + 1.0, (centre.1 * sy).round() + 1.0, (centre.2 * sx).round());
        let key = format!("{url}|{light}|{cx0}|{cy0}|{base}|{:06x}{:06x}", pair.0, pair.1);
        let img_ = HERO.with(|cell| {
            let mut hc = cell.borrow_mut();
            let due = match &hc.glow {
                Some((k, size, _, _)) => *k != key || *size != (w, h),
                None => true,
            };
            if due {
                let t = 1.0f32;
                let st = OrbState { energy: 0.55 + 0.2 * (t * 1.1).sin(), mid: 0.5 + 0.2 * (t * 0.8 + 1.7).sin(), t };
                let (a, b) = (shade(pair.0, 0.2, light), shade(pair.1, 0.14, light));
                let mut o: Vec<Orb> = orbs(&st, 0.7, (cx0, cy0, base), a, b).to_vec();
                // A third, faint orb off to the side of the tile.
                o.push(Orb {
                    x: w as f32 * (0.55 + 0.25 * (t * 0.23).cos()),
                    y: h as f32 * (0.4 + 0.2 * (t * 0.37).sin()),
                    r: base * 1.1,
                    alpha: 0.3,
                    rgb: b,
                });
                if let Some(img) = super::glow::render_image(orb_pixels(w + 2, h + 2, &o))
                    && let Some((_, _, old, _)) = hc.glow.replace((key, (w, h), img, Instant::now()))
                {
                    hc.old.push(old);
                }
            }
            hc.glow.as_ref().map(|g| g.2.clone())
        })?;
        // Exactly over the host (whatever its size this frame), corners rounded with it.
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .opacity(if light { 0.65 } else { 0.85 })
                .child(edge_safe_image(img_, HERO_R))
                .into_any_element(),
        )
    }

    /// A blurred cover filling the hero, sinking into the tile's fill at the bottom.
    fn detail_backdrop(art: Option<&Arc<HeroArt>>, id: u64) -> Option<AnyElement> {
        let blur = art?.blur.clone()?;
        let base = c(RAISED);
        // Stretched over the tile (see `edge_safe_image`), and the fade-in on a plain layer
        // above it (an animated image loses its rounded corners).
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(div().absolute().top_0().left_0().size_full().opacity(0.55).child(edge_safe_image(blur, HERO_R)))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .rounded(rx(HERO_R))
                        .bg(base)
                        .with_animation(("detail-bg", id), motion::anim(220), |d, t| d.opacity(1.0 - t)),
                )
                .child(div().absolute().top_0().left_0().size_full().rounded(rx(HERO_R)).bg(linear_gradient(
                    90.0,
                    linear_color_stop(base.opacity(0.15), 0.0),
                    linear_color_stop(base.opacity(0.85), 1.0),
                )))
                .into_any_element(),
        )
    }

    /// The hero tile: the big cover (or picture) and the title, over the cover's blur
    /// and glow. On a phone (`lay.compact`) everything stacks, centred.
    #[allow(clippy::too_many_arguments)]
    fn detail_hero(&mut self, key: &str, h: Hero, round: bool, lay: Layout, actions: Vec<AnyElement>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (w, body_h, compact) = (lay.content_w(), lay.body_h, lay.compact);
        for old in HERO.with(|c| std::mem::take(&mut c.borrow_mut().old)) {
            let _ = window.drop_image(old);
        }
        let id = page_hash(key);
        let wide = !compact && w >= 640.0;
        // Side by side unless the tile is really narrow (the list below needs the room).
        let stack = compact || w < 280.0;
        let art_size = if compact { compact_art(w, body_h) } else { hero_art(w, body_h) };
        let cell = self.cell("detail-hero");
        // The tile's last measured size in whole px (the first frame guesses).
        let msz = cell.get().size;
        let (mw, mh) = (f32::from(msz.width).round(), f32::from(msz.height).round());
        let hw = if mw > 0.0 { mw } else { w };
        let hh = if mh > 0.0 { mh } else { art_size + 56.0 };
        let art = self.detail_art(h.art_src.as_deref(), window, cx);
        let url = h.art_src.as_deref().map(|s| super::images::sized(s, 200.0)).unwrap_or_default();
        let centre = if compact {
            (hw / 2.0, 20.0 + art_size / 2.0, art_size * 1.4)
        } else if !stack {
            (if wide { 32.0 } else { 20.0 } + art_size / 2.0, hh / 2.0, art_size * 1.5)
        } else {
            (hw * 0.3, hh * 0.3, art_size * 1.6)
        };
        let glow = art.as_ref().and_then(|a| self.detail_glow(&url, (hw, hh), centre, if crate::theme::is_mono() { crate::theme::accent_pair() } else { a.pair }, cx));
        let backdrop = Self::detail_backdrop(art.as_ref(), id);
        let title_size = if wide {
            (w * 0.05).clamp(34.0, 52.0)
        } else if compact || w >= 460.0 {
            30.0
        } else {
            24.0
        };
        // A phone: semibold, a touch tighter.
        let (title_lh, title_weight) = if compact { (34.0, FontWeight::SEMIBOLD) } else { (title_size * 1.12, FontWeight::MEDIUM) };
        let shadow_r = if round { art_size / 2.0 } else { 24.0 };
        let kicker = div()
            .h(px(26.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .rounded(rx(13.0))
            .bg(c(TEXT).opacity(0.1))
            .text_size(tx(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(TEXT))
            .child(h.kicker);
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .when(compact, |d| d.w_full().items_center().text_center())
            // A phone drops the "Playlist" / "Artist" chip: the page says what it is.
            .when(!compact, |d| d.child(enter(div().flex().child(kicker), ("detail-k", id), 1)))
            .child(enter(
                div()
                    .when(compact, |d| d.w_full())
                    .text_size(tx(title_size))
                    .line_height(tx(title_lh))
                    .font_weight(title_weight)
                    .text_color(c(TEXT))
                    .line_clamp(2)
                    .child(h.title),
                ("detail-t", id),
                2,
            ))
            .child(enter(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .when(compact, |d| d.w_full())
                    .child(div().when(compact, |d| d.truncate()).text_size(tx(14.0)).text_color(c(DIM)).child(h.sub))
                    .children(h.description.map(|d| div().text_size(tx(13.0)).text_color(c(MUTE)).line_clamp(2).child(d))),
                ("detail-s", id),
                3,
            ))
            .child(enter(
                div().pt(px(6.0)).flex().flex_wrap().items_center().when(compact, |d| d.justify_center()).gap(px(10.0)).children(actions),
                ("detail-a", id),
                4,
            ));
        let pic = div()
            .flex_none()
            .rounded(rx(shadow_r))
            .shadow(soft_shadow())
            .child(h.art);
        div()
            .id("detail-hero")
            .w_full()
            .relative()
            .rounded(rx(HERO_R))
            .overflow_hidden()
            .bg(c(RAISED))
            .child(probe_refresh(&cell))
            .children(backdrop)
            .children(glow)
            .child(
                div()
                    .relative()
                    .w_full()
                    .px(px(if wide { 32.0 } else if compact { 16.0 } else { 20.0 }))
                    .py(px(if wide { 28.0 } else { 20.0 }))
                    .flex()
                    .when(stack, |d| d.flex_col())
                    .when(!stack || compact, |d| d.items_center())
                    .gap(px(if wide { 32.0 } else if compact { 16.0 } else { 18.0 }))
                    .child(div().flex_none().with_animation(("detail-art", id), stagger(0, 0), |d, t| d.opacity(t).mt(px(12.0 * (1.0 - t)))).child(pic))
                    .child(text),
            )
            .into_any_element()
    }

    /// Hero cover art at `size` for a playlist card (Liked Songs: a heart on a cookie).
    fn detail_cover(kind: PlaylistKind, src: Option<&str>, size: f32) -> AnyElement {
        match kind {
            PlaylistKind::Liked => div()
                .size(px(size))
                .rounded(rx(24.0))
                .bg(c(ACCENT).opacity(0.16))
                .flex()
                .items_center()
                .justify_center()
                .child(shape_badge("detail-liked", COOKIE_12, FLOWER, size * 0.72, c(ACCENT), IconName::Heart, c(ON_ACCENT), size * 0.26))
                .into_any_element(),
            _ => cover(src, size, 24.0),
        }
    }

    /// The list under a hero: the hero padded like a page, then the rows. A swipe or
    /// wheel on the hero scrolls the list too.
    fn detail_list_page(&self, lay: Layout, hero: AnyElement, body: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(px(lay.pad()))
                    .pt(px(if lay.compact { 16.0 } else { 20.0 }))
                    .pb(px(if lay.compact { 10.0 } else { 14.0 }))
                    .on_scroll(self.scroll_list_from_header(cx))
                    .child(hero),
            )
            .child(body)
            .into_any_element()
    }

    /// A page still loading (track-list skeletons on a phone) or failed (with a retry).
    fn detail_loading(&self, failed: Option<String>, lay: Layout, retry: impl Fn(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        match failed {
            Some(e) => super::widgets::failed_state(&e, cx.listener(move |this, _, _, cx| retry(this, cx))),
            _ if lay.compact => {
                super::tracks::set_compact_rows(true);
                div().size_full().px(px(lay.pad())).pt(px(16.0)).child(super::widgets::skeleton_rows(8)).into_any_element()
            }
            _ => super::widgets::centered_spinner("page-spin"),
        }
    }

    /// Phone: the rows' room above them for the hero laid over the list (window px),
    /// from the hero block's last measured height (a guess on the very first frame).
    fn overlay_top(&mut self, lay: Layout) -> f32 {
        let h = f32::from(self.cell("detail-block").get().size.height);
        if h > 0.0 { h } else { (art_for(lay) + 250.0) * scale() }
    }

    /// Phone: the list fills the page and the hero lies over its top, moved up with the
    /// scroll so it leaves with the rows; the folded bar ([`Self::detail_mini_head`])
    /// fades and slides in as the hero's title reaches the top. Both let scrolls through
    /// to the list, so a swipe on them moves it.
    fn detail_overlay_page(&mut self, lay: Layout, hero: AnyElement, mini: AnyElement, body: AnyElement) -> AnyElement {
        let block = self.cell("detail-block");
        let y = (-f32::from(self.list_scroll.0.borrow().base_handle.offset().y)).max(0.0);
        let o = fold_progress(y / scale(), art_for(lay));
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(body)
            .child(
                div()
                    .id("detail-block")
                    .absolute()
                    .top(gpui_kit::px(-y))
                    .left_0()
                    .w_full()
                    .px(px(lay.pad()))
                    .pt(px(16.0))
                    .pb(px(10.0))
                    .block_mouse_except_scroll()
                    .child(probe_refresh(&block))
                    .child(hero),
            )
            .when(o > 0.0, |d| {
                d.child(
                    div()
                        .id("detail-mini")
                        .absolute()
                        .top(px(-12.0 * (1.0 - o)))
                        .left_0()
                        .w_full()
                        .px(px(lay.pad()))
                        .py(px(8.0))
                        .bg(c(PANEL))
                        .opacity(o)
                        .block_mouse_except_scroll()
                        .child(mini),
                )
            })
            .into_any_element()
    }

    /// The folded hero: a small cover, the title and subtitle, and a round Play.
    fn detail_mini_head(&mut self, key: &str, art: AnyElement, title: String, sub: String, src: ListSrc, cx: &mut Context<Self>) -> AnyElement {
        let play = self
            .surface(format!("{key}-mini-play"), c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS), 22.0, cx)
            .size(px(44.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(icon(IconName::Play, 18.0, c(ON_ACCENT)))
            .on_click(cx.listener(move |this, _, _, cx| this.play_all(&src, false, cx)));
        div()
            .w_full()
            .h(px(68.0))
            .px(px(10.0))
            .rounded(rx(TILE_R))
            .bg(c(RAISED))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(div().flex_none().child(art))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(div().truncate().text_size(tx(16.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(title))
                    .child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child(sub)),
            )
            .child(play)
            .into_any_element()
    }

    pub(super) fn playlist_view(&mut self, id: &str, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if id != "likes" {
            return self.page_view(PageKey::Playlist(id.to_string()), lay, window, cx);
        }
        let st = self.state.read(cx);
        // The same combined list as the Likes page (under its source chip).
        let likes = &st.likes_page.view;
        let total: u64 = likes.iter().map(|t| t.duration_ms).sum();
        let n = likes.len();
        let first = likes.iter().find_map(|t| t.artwork.clone());
        let synced = crate::likes::synced_text(st.account.signed_in, st.likes_page.spotify_connected);
        super::tracks::set_compact_rows(lay.compact);
        let sub = join_parts([plural(n, "song", "songs"), fmt_total(total), synced.to_string()]);
        let overlay = lay.compact && n > 0;
        if overlay {
            let top = self.overlay_top(lay);
            super::tracks::set_list_top(top);
        }
        let body = if n == 0 {
            empty_state(IconName::Heart, "No liked songs yet", Some("Tap the heart on any song.".into()))
        } else {
            self.track_list(ListSrc::Likes, RowOpts { hide_fav: true, like_badges: true }, cx)
        };
        let actions = self.play_buttons("lk", ListSrc::Likes, lay.compact, cx);
        let hero = self.detail_hero(
            "likes",
            Hero {
                art: Self::detail_cover(PlaylistKind::Liked, None, art_for(lay)),
                art_src: first,
                kicker: "Playlist".into(),
                title: "Liked Songs".into(),
                sub: sub.clone(),
                description: None,
            },
            false,
            lay,
            actions,
            window,
            cx,
        );
        if overlay {
            let art = Self::detail_cover(PlaylistKind::Liked, None, 48.0);
            let mini = self.detail_mini_head("lk", art, "Liked Songs".into(), sub, ListSrc::Likes, cx);
            return self.detail_overlay_page(lay, hero, mini, body);
        }
        self.detail_list_page(lay, hero, body, cx)
    }

    pub(super) fn page_view(&mut self, key: PageKey, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let page = match st.pages.get(&key) {
            Some(Load::Ready(p)) => p.clone(),
            other => {
                let k = key.clone();
                let failed = failed_of(other);
                return self.detail_loading(failed, lay, move |this, cx| {
                    let k = k.clone();
                    this.state.update(cx, |s, cx| {
                        s.pages.remove(&k);
                        s.ensure_page(&k, cx)
                    })
                }, cx);
            }
        };
        super::tracks::set_compact_rows(lay.compact);
        let src = ListSrc::Page(key.clone());
        let total: u64 = page.tracks.iter().map(|t| t.duration_ms).sum();
        let n = page.tracks.len();
        let art_src = page.card.artwork.clone().or_else(|| page.tracks.iter().find_map(|t| t.artwork.clone()));
        // The subtitle may already count the songs ("12 songs"): no repeats.
        let sub = join_parts(page.card.subtitle.split(" · ").map(str::to_string).chain([plural(n, "song", "songs"), fmt_total(total)]));
        let overlay = lay.compact && n > 0;
        if overlay {
            let top = self.overlay_top(lay);
            super::tracks::set_list_top(top);
        }
        let body = if n == 0 {
            empty_state(
                IconName::ListMusic,
                "This playlist is empty",
                Some("Add songs from their ⋯ menu: Add to playlist.".into()),
            )
        } else {
            self.track_list(src.clone(), RowOpts::default(), cx)
        };
        let mini = overlay.then(|| {
            let art = Self::detail_cover(page.card.kind, art_src.as_deref(), 48.0);
            self.detail_mini_head("pg", art, page.card.title.clone(), sub.clone(), src.clone(), cx)
        });
        let mut actions = self.play_buttons("pg", src.clone(), lay.compact, cx);
        if lay.compact && n > 0 {
            let tracks = page.tracks.clone();
            actions.push(
                self.lib_round("pg-dl", IconName::Download, head_h(true), cx)
                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::DownloadAll(tracks.clone()), w, cx)))
                    .into_any_element(),
            );
        }
        let local = page.card.kind == PlaylistKind::Local;
        let more_cell = self.cell("pg-more");
        let (pid, pname, tracks) = (page.card.id.clone(), page.card.title.clone(), page.tracks.clone());
        actions.push(
            self.lib_round("pg-more", IconName::Ellipsis, head_h(lay.compact), cx)
                .child(super::widgets::probe(&more_cell))
                .tooltip(super::widgets::tip("More"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let b = more_cell.get();
                    let mut items = Vec::new();
                    if local {
                        items.push(Item::act(
                            "Rename",
                            Some(IconName::Brush),
                            Cmd::RenamePlaylist(pid.clone(), pname.clone()),
                        ));
                    }
                    items.push(Item::act("Download all", Some(IconName::Download), Cmd::DownloadAll(tracks.clone())));
                    if let Some(first) = tracks.first() {
                        items.push(Item::act("Start radio", Some(IconName::Radio), Cmd::StartRadio(first.clone())));
                    }
                    if local {
                        items.push(Item::Sep);
                        items.push(
                            Item::act("Delete", Some(IconName::Trash), Cmd::DeletePlaylist(pid.clone(), pname.clone()))
                                .danger(),
                        );
                    }
                    this.open_menu(point(b.left(), b.bottom() + gpui_kit::px(6.0)), items, 210.0, cx);
                }))
                .into_any_element(),
        );
        let art = Self::detail_cover(page.card.kind, page.card.artwork.as_deref(), art_for(lay));
        let hero = self.detail_hero(
            &format!("{key:?}"),
            Hero {
                art,
                art_src,
                kicker: page.kicker.clone(),
                title: page.card.title.clone(),
                sub,
                description: page.description.clone(),
            },
            false,
            lay,
            actions,
            window,
            cx,
        );
        if let Some(mini) = mini {
            return self.detail_overlay_page(lay, hero, mini, body);
        }
        self.detail_list_page(lay, hero, body, cx)
    }

    /// An artist page section: a tile with a shape badge, a title, a caption and an
    /// optional element on the right, then the body. Tighter on a phone (`compact`).
    #[allow(clippy::too_many_arguments)]
    fn detail_section(&self, id: u64, k: usize, shapes: (usize, usize), glyph: IconName, fill: (Hsla, Hsla), title: &str, sub: String, right: Option<AnyElement>, body: AnyElement, compact: bool) -> AnyElement {
        let (badge, glyph_size) = if compact { (36.0, 16.0) } else { (44.0, 19.0) };
        let tile = div()
            .w_full()
            .p(px(if compact { SECTION_PAD_COMPACT } else { 20.0 }))
            .rounded(rx(TILE_R))
            .bg(c(RAISED))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(if compact { 12.0 } else { 14.0 }))
                    .child(shape_badge(("detail-sec-b", id << 4 | k as u64), shapes.0, shapes.1, badge, fill.0, glyph, fill.1, glyph_size))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().when(compact, |d| d.truncate()).text_size(tx(18.0)).text_color(c(TEXT)).child(title.to_string()))
                            .when(!sub.is_empty(), |d| d.child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child(sub))),
                    )
                    .children(right),
            )
            .child(body);
        enter(tile, ("detail-sec", id << 4 | k as u64), k + 1)
    }

    pub(super) fn artist_view(&mut self, id: &str, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let a = match st.artists.get(id) {
            Some(Load::Ready(a)) => a.clone(),
            other => {
                let aid = id.to_string();
                let failed = failed_of(other);
                return self.detail_loading(failed, lay, move |this, cx| {
                    let aid = aid.clone();
                    this.state.update(cx, |s, cx| {
                        s.artists.remove(&aid);
                        s.ensure_artist(&aid, cx)
                    })
                }, cx);
            }
        };
        let light = super::glow::is_light(&st.prefs, self.glow.auto);
        super::tracks::set_compact_rows(lay.compact);
        let cw = lay.content_w();
        let hid = page_hash(&format!("artist:{id}"));
        let src = ListSrc::ArtistPopular(id.to_string());

        // ---- hero: the round picture, name, followers, actions
        let (id1, id2) = (id.to_string(), id.to_string());
        let h = head_h(lay.compact);
        let play = self
            .pill("ar-play", Some(IconName::Play), "Play", true, h, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.play_artist(&id1, false, cx)));
        // A phone fits Play, Shuffle, Follow and radio on one line with a round Shuffle.
        let shuffle = if lay.compact {
            self.lib_round("ar-shuffle", IconName::Shuffle, h, cx)
        } else {
            self.pill("ar-shuffle", Some(IconName::Shuffle), "Shuffle", false, h, cx)
        };
        let shuffle = shuffle.on_click(cx.listener(move |this, _, _, cx| this.play_artist(&id2, true, cx)));
        let aid = id.to_string();
        let follow = self
            .pill(
                "ar-follow",
                Some(if a.following { IconName::Check } else { IconName::Plus }),
                if a.following { "Following" } else { "Follow" },
                false,
                h,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let aid = aid.clone();
                this.state.update(cx, |s, cx| s.toggle_follow(&aid, cx))
            }));
        let seed = a.popular.first().cloned();
        let radio = self
            .lib_round("ar-radio", IconName::Radio, h, cx)
            .tooltip(super::widgets::tip("Artist radio"))
            .on_click(cx.listener(move |this, _, w, cx| {
                if let Some(t) = seed.clone() {
                    this.run(Cmd::StartRadio(t), w, cx)
                }
            }));
        let actions = vec![play.into_any_element(), shuffle.into_any_element(), follow.into_any_element(), radio.into_any_element()];
        let pic = art_for(lay);
        let mut sub = Vec::new();
        if let Some(f) = a.artist.followers {
            sub.push(format!("{} followers", fmt_count(f)));
        }
        if a.track_count > 0 {
            sub.push(plural(a.track_count as usize, "track", "tracks"));
        }
        let hero = self.detail_hero(
            &format!("artist:{id}"),
            Hero {
                art: avatar(a.artist.avatar.as_deref(), pic),
                art_src: a.artist.avatar.clone().or_else(|| a.banner.clone()),
                kicker: if a.verified { "Verified artist".into() } else { "Artist".into() },
                title: a.artist.name.clone(),
                sub: join_parts(sub),
                description: None,
            },
            true,
            lay,
            actions,
            window,
            cx,
        );
        // Badges in the picture's colour once it is baked.
        let fill = a
            .artist
            .avatar
            .as_deref()
            .and_then(|s| HERO.with(|h| h.borrow().art.get(&super::images::sized(s, 200.0)).map(|x| x.pair.0)))
            .map(|p| (tint(p, light), on_tint(light)))
            .unwrap_or((c(ACCENT), c(ON_ACCENT)));

        let mut out: Vec<AnyElement> = vec![hero];
        let mut k = 0;
        let rows = self.track_rows(src, 5, RowOpts::default(), cx);
        let more = (a.popular.len() > 5).then(|| self.show_all("ar-all-popular", id, ArtCat::Popular, cx));
        if !rows.is_empty() {
            out.push(self.detail_section(
                hid,
                k,
                (SUNNY, COOKIE_9),
                IconName::Flame,
                fill,
                "Popular",
                "The songs people play most".into(),
                more,
                div().flex().flex_col().mx(px(-8.0)).children(rows).into_any_element(),
                lay.compact,
            ));
            k += 1;
        }
        // A phone shows a bit over two cards, so the row reads as scrollable.
        let w = if lay.compact {
            ((cw - 2.0 * SECTION_PAD_COMPACT) * 0.44).floor()
        } else {
            card_w(cw - 40.0, per_row(cw - 40.0, 150.0, 8.0), 8.0).min(180.0)
        };
        let discs = [
            (&a.albums, "Albums", ArtCat::Albums, "ar-albums", "ar-all-albums", (COOKIE_12, FLOWER), IconName::Disc3, "album", "albums"),
            (&a.singles, "Singles and EPs", ArtCat::Singles, "ar-singles", "ar-all-singles", (CLOVER_4, CLOVER_8), IconName::Music2, "release", "releases"),
            (&a.playlists, "Playlists", ArtCat::Playlists, "ar-playlists", "ar-all-playlists", (PUFFY_SQUARE, SOFT_BURST), IconName::ListMusic, "playlist", "playlists"),
        ];
        for (list, title, cat, row_id, all_id, shapes, glyph, one, many) in discs {
            if list.is_empty() {
                continue;
            }
            let cards: Vec<AnyElement> = list.iter().map(|x| self.lib_album_card(x, w, cx)).collect();
            let body = div().mx(px(-6.0)).child(self.hrow(row_id, cards, 8.0)).into_any_element();
            let more = self.show_all(all_id, id, cat, cx);
            out.push(self.detail_section(hid, k, shapes, glyph, fill, title, plural(list.len(), one, many), Some(more), body, lay.compact));
            k += 1;
        }
        if !a.tracks.is_empty() {
            let rows = self.track_rows(ListSrc::ArtistTracks(id.to_string()), 5, RowOpts::default(), cx);
            let total = (a.track_count as usize).max(a.tracks.len());
            let more = self.show_all("ar-all-tracks", id, ArtCat::Tracks, cx);
            out.push(self.detail_section(
                hid,
                k,
                (COOKIE_9, SUNNY),
                IconName::AudioLines,
                fill,
                "All tracks",
                format!("{} · newest first", plural(total, "upload", "uploads")),
                Some(more),
                div().flex().flex_col().mx(px(-8.0)).children(rows).into_any_element(),
                lay.compact,
            ));
            k += 1;
        }
        if !a.related.is_empty() {
            let aw = w.min(150.0);
            let cards: Vec<AnyElement> = a.related.iter().map(|x| self.lib_artist_card(x, aw, cx)).collect();
            let body = div().mx(px(-6.0)).child(self.hrow("ar-related", cards, 8.0)).into_any_element();
            let more = self.show_all("ar-all-related", id, ArtCat::Related, cx);
            out.push(self.detail_section(hid, k, (FLOWER, COOKIE_12), IconName::Headphones, fill, "Fans also like", "Artists their listeners play".into(), Some(more), body, lay.compact));
            k += 1;
        }
        if let Some(bio) = &a.bio {
            let body = div()
                .flex()
                .gap(px(18.0))
                // The hero shows the picture already; a phone gives the text the width.
                .when(!lay.compact, |d| d.child(div().flex_none().rounded_full().shadow(soft_shadow()).child(avatar(a.artist.avatar.as_deref(), 72.0))))
                .child(div().flex_1().when(lay.compact, |d| d.min_w_0()).text_size(tx(14.0)).line_height(tx(21.0)).text_color(c(DIM)).child(bio.clone()))
                .into_any_element();
            out.push(self.detail_section(hid, k, (SOFT_BURST, PUFFY_SQUARE), IconName::Info, fill, "About", a.artist.name.clone(), None, body, lay.compact));
        }
        self.lay_page(lay, "artist", out)
    }
}

/// A cover's two colours and a blurred copy (BGRA kept), for a hero's backdrop.
fn detail_bake(w: u32, h: u32, bgra: Vec<u8>) -> Option<((u32, u32), Option<(u32, u32, Vec<u8>)>)> {
    let img = image::RgbaImage::from_raw(w, h, bgra)?;
    let small = image::imageops::resize(&img, 48, 48, image::imageops::FilterType::Triangle);
    // The cache keeps BGRA: swap to RGBA for the colours.
    let mut rgba = small.clone();
    for p in rgba.pixels_mut() {
        p.0.swap(0, 2);
    }
    let pair = super::glow::cover_pair(&rgba)?;
    // Blur with a margin and keep the inside, so the borders don't fade to clear; one
    // texel more all round for `edge_safe_image`.
    let blur = image::imageops::blur(&small, 5.0);
    let m = 9;
    let inner = image::imageops::crop_imm(&blur, m, m, 48 - 2 * m, 48 - 2 * m).to_image();
    let (bw, bh) = inner.dimensions();
    Some((pair, Some((bw, bh, inner.into_raw()))))
}

#[cfg(test)]
mod tests {
    use super::{detail_bake, hero_art, join_parts, page_hash};

    #[test]
    fn hero_art_shrinks_on_short_windows() {
        assert_eq!(hero_art(900.0, 1000.0), 196.0);
        assert_eq!(hero_art(500.0, 1000.0), 148.0);
        assert_eq!(hero_art(900.0, 200.0), 112.0);
        assert_eq!(hero_art(400.0, 1000.0), 104.0);
    }

    #[test]
    fn page_hash_is_stable_and_distinct() {
        assert_eq!(page_hash("artist:1"), page_hash("artist:1"));
        assert_ne!(page_hash("artist:1"), page_hash("artist:2"));
    }

    #[test]
    fn parts_join_without_repeats() {
        let p = ["Playlist", "12 songs", "", "12 songs", "51 min"].map(String::from);
        assert_eq!(join_parts(p), "Playlist · 12 songs · 51 min");
    }

    #[test]
    fn bake_gives_a_blur() {
        let px: Vec<u8> = (0..64u32 * 64).flat_map(|i| [(i % 251) as u8, (i / 64 * 4) as u8, 200, 255]).collect();
        if let Some((_, blur)) = detail_bake(64, 64, px) {
            let (w, h, bytes) = blur.expect("blur");
            assert_eq!((w, h), (30, 30));
            assert_eq!(bytes.len(), 30 * 30 * 4);
        }
    }
}
