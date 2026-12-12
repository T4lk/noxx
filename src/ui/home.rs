//! Home (home.js feed in the Expressive look): greeting with this week's gauges,
//! quick picks, the mixes first-run tile or "Made for you", trending, jump back in,
//! your artists. Also the shared page scaffolding and card helpers.

use super::touch::MenuExt;
use super::expressive::{
    CLOVER_4, CLOVER_8, COOKIE_9, COOKIE_12, FLOWER, PUFFY_SQUARE, SOFT_BURST, SUNNY, TILE_R, count_up, enter, gauge, shape_badge, tile,
};
use super::widgets::{avatar, cover, image_source, load_state, placeholder, pop_shadow, scrollbar, shelf, spinner};
use super::{Layout, ListSrc, NoxxApp, Route};
use crate::app_state::{AppState, Load};
use crate::motion;
use std::time::{Duration, Instant};
use crate::assets::icon;
use crate::model::{ArtistCard, MixCard, MixKind, PlaylistCard, PlaylistKind, TrackRow, WrapPeriod, greeting};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// Cover corners of cards.
pub const CARD_R: f32 = 20.0;
/// Card widths in Home's scrolling rows (mixes and trending, artists, jump back in).
const ROW_CARD: f32 = 184.0;
const ARTIST_CARD: f32 = 150.0;
const SMALL_CARD: f32 = 150.0;

/// Card width in a phone's scrolling row: `n` cards (and a bit of the next) across `w`.
pub fn peek_w(w: f32, n: f32, gap: f32) -> f32 {
    ((w - gap * n.floor()) / n).floor()
}

/// The Liked Songs art: a heart on the highest fill.
pub fn liked_art(size: f32, radius: f32) -> AnyElement {
    div()
        .size(px(size))
        .flex_none()
        .rounded(rx(radius))
        .bg(c(HIGHEST))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(IconName::Heart, size * 0.4, c(TEXT)))
        .into_any_element()
}

/// Width of one of `n` cards across `w` with `gap` between them.
pub fn card_w(w: f32, n: usize, gap: f32) -> f32 {
    ((w - gap * (n as f32 - 1.0)) / n as f32).floor()
}

/// How many quick picks fill whole rows of `cols`: on two columns up to 8, rounded
/// down to even; on three a multiple of 3 (up to 9). Fewer than a row shows as is.
pub fn quick_count(len: usize, cols: usize) -> usize {
    let n = if cols == 2 { len.min(8) & !1 } else { len.min(9) / cols * cols };
    if n == 0 { len.min(cols) } else { n }
}

/// Cards per row for a minimum card width.
pub fn per_row(w: f32, min: f32, gap: f32) -> usize {
    (((w + gap) / (min + gap)).floor() as usize).max(1)
}

/// The small dim line over a page's title (a date, a count; alone on a phone, where the
/// top bar has the title).
pub fn kicker(text: impl Into<SharedString>) -> Div {
    div().text_size(tx(14.0)).text_color(c(DIM)).child(text.into())
}

/// A page's heading: a [`kicker`] over the title in big light type.
pub fn heading(kicker: impl Into<SharedString>, title: impl Into<SharedString>) -> Div {
    // Smaller on a phone.
    let (size, line) = if super::frame_layout().compact { (32.0, 38.0) } else { (40.0, 46.0) };
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(self::kicker(kicker))
        .child(
            div()
                .text_size(tx(size))
                .line_height(tx(line))
                .font_weight(FontWeight::NORMAL)
                .text_color(c(TEXT))
                .child(title.into()),
        )
}

/// Four covers as a 2x2 collage, each quarter rounding its own outer corner (a
/// clipping parent would only cut a plain rectangle).
pub fn quad_collage(covers: &[String], size: f32, radius: f32) -> AnyElement {
    if covers.len() < 4 {
        return cover(covers.first().map(|s| s.as_str()), size, radius);
    }
    let h = size / 2.0;
    let q = |i: usize| -> AnyElement {
        let r = rx(radius);
        let corner = move |d: Img| match i {
            0 => d.rounded_tl(r),
            1 => d.rounded_tr(r),
            2 => d.rounded_bl(r),
            _ => d.rounded_br(r),
        };
        let pcorner = move |d: Div| match i {
            0 => d.rounded_tl(r),
            1 => d.rounded_tr(r),
            2 => d.rounded_bl(r),
            _ => d.rounded_br(r),
        };
        corner(img(image_source(&super::images::sized(&covers[i], h))).size(px(h)).flex_none().object_fit(ObjectFit::Cover))
            .with_loading(move || pcorner(placeholder(h, 0.0)).into_any_element())
            .with_fallback(move || pcorner(placeholder(h, 0.0)).into_any_element())
            .into_any_element()
    };
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .flex_col()
        .child(div().flex().child(q(0)).child(q(1)))
        .child(div().flex().child(q(2)).child(q(3)))
        .into_any_element()
}

/// Cards of a row rising in one after the other, from the `k0`-th step of the page.
pub fn rise(id: &'static str, k0: usize, items: Vec<AnyElement>) -> Vec<AnyElement> {
    items
        .into_iter()
        .enumerate()
        .map(|(i, el)| enter(div().flex_none().child(el), (id, i as u64), k0 + i.min(8)))
        .collect()
}

/// "3 h 12 min" / "45 min".
fn fmt_listened(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Pull to refresh: pulled this far down (unscaled px) at a page's top, it reloads.
const PULL_REFRESH: f32 = 72.0;
/// The longest a refresh spinner waits for the new feed, and the shortest it shows.
const REFRESH_MAX: Duration = Duration::from_secs(8);
const REFRESH_MIN: Duration = Duration::from_millis(500);

/// A page's pull to refresh ([`NoxxApp::refresh_page`]): `run` reloads it, and `feed`
/// tells the feed on screen apart from the one that replaces it ([`feed_id`]), which
/// ends the spinner.
pub struct Refresh {
    pub run: fn(&mut AppState, &mut Context<AppState>),
    pub feed: usize,
}

/// Identifies a loaded feed by where its lists live: a reload builds new lists while the
/// old ones are still held, so a new feed never has the same addresses.
pub fn feed_id<T>(load: &Load<T>, lists: impl Fn(&T) -> [usize; 3]) -> usize {
    match load {
        Load::Ready(t) => lists(t).iter().fold(3, |a, p| a.rotate_left(7) ^ p),
        Load::Loading => 1,
        Load::Failed(_) => 2,
    }
}

thread_local! {
    /// Pages reloading from a pull: since when, and the feed being replaced.
    static REFRESHING: std::cell::RefCell<std::collections::HashMap<&'static str, (Instant, usize)>> = Default::default();
}

/// Whether the page `id` still waits for a fresh feed (it was `feed` when pulled).
fn refreshing(id: &'static str, feed: usize) -> bool {
    REFRESHING.with(|m| {
        let mut m = m.borrow_mut();
        let Some(&(at, was)) = m.get(id) else { return false };
        let age = at.elapsed();
        let on = age < REFRESH_MIN || (was == feed && age < REFRESH_MAX);
        if !on {
            m.remove(id);
        }
        on
    })
}

/// This week's numbers for the home gauges.
struct WeekStats {
    minutes: u64,
    last_minutes: Option<u64>,
    plays: u32,
    skips: u32,
    streak: u32,
    genre: Option<(String, u32)>,
}

impl NoxxApp {
    /// A scrolling page with the main panel's padding (the frame's [`Layout::pad`]).
    pub fn page(&mut self, id: &'static str, children: Vec<AnyElement>) -> AnyElement {
        self.page_frame(id, children).into_any_element()
    }

    /// [`Self::page`] with pull to refresh on a phone: pulled down more than
    /// [`PULL_REFRESH`] at its top, it reloads (`refresh`), with a spinner in a raised
    /// circle that follows the finger and turns until the new feed is in.
    pub fn refresh_page(&mut self, id: &'static str, children: Vec<AnyElement>, refresh: Refresh, cx: &mut Context<Self>) -> AnyElement {
        let frame = self.page_frame(id, children);
        if !super::frame_layout().compact {
            return frame.into_any_element();
        }
        let key = format!("pull-{id}");
        let pulled = self.swipe_at(&key).max(0.0);
        let Refresh { run, feed } = refresh;
        let busy = refreshing(id, feed);
        let pull = super::touch::swipe(
            key.clone(),
            super::touch::Axis::Y,
            // Only from the very top, and not while it reloads.
            move |this, _, _| !refreshing(id, feed) && f32::from(this.page_scroll.offset().y) >= -0.5,
            move |this, r, _, cx| {
                if r.d > PULL_REFRESH {
                    crate::system::haptic::tick(crate::system::haptic::HapticKind::Confirm);
                    REFRESHING.with(|m| m.borrow_mut().insert(id, (Instant::now(), feed)));
                    this.state.update(cx, |s, cx| run(s, cx));
                }
                super::touch::settle_swipe(&key, 0.0, motion::FADE_MS);
            },
            cx,
        );
        let spinner_el = (pulled > 0.5 || busy).then(|| {
            let reached = pulled > PULL_REFRESH;
            let top = if busy { 16.0 } else { -44.0 + pulled.min(PULL_REFRESH * 1.6) * 0.8 };
            let glyph = if busy {
                spinner("pull-spin", 20.0, c(ACCENT))
            } else {
                icon(IconName::RefreshCw, 20.0, if reached { c(ACCENT) } else { c(DIM) })
                    .with_transformation(Transformation::rotate(radians(pulled / PULL_REFRESH * std::f32::consts::PI)))
                    .into_any_element()
            };
            div()
                .absolute()
                .top(px(top))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .size(px(40.0))
                        .rounded_full()
                        .bg(c(RAISED))
                        .shadow(pop_shadow())
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(if busy { 1.0 } else { (pulled / PULL_REFRESH).min(1.0) })
                        .child(glyph),
                )
        });
        frame.child(pull).children(spinner_el).into_any_element()
    }

    fn page_frame(&mut self, id: &'static str, children: Vec<AnyElement>) -> Div {
        let lay = super::frame_layout();
        let (pad, compact) = (lay.pad(), lay.compact);
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id(id)
                    .size_full()
                    .overflow_y_scroll().restrict_scroll_to_axis()
                    .track_scroll(&self.page_scroll)
                    .child(
                        div()
                            .px(px(pad))
                            .pt(px(if compact { 16.0 } else { 24.0 }))
                            .pb(px(32.0))
                            .flex()
                            .flex_col()
                            .gap(px(if compact { 24.0 } else { 28.0 }))
                            .children(children),
                    ),
            )
            .child(scrollbar(&self.page_scroll))
    }

    /// An Expressive section: a small turning shape badge and the title in light type
    /// (rising in as the `k`-th step of the page), then the body.
    #[allow(clippy::too_many_arguments)]
    pub fn home_section(
        &self,
        id: &'static str,
        k: usize,
        glyph: IconName,
        shapes: (usize, usize),
        title: &str,
        right: Option<AnyElement>,
        body: AnyElement,
    ) -> AnyElement {
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(shape_badge((id, 0u64), shapes.0, shapes.1, 36.0, c(BRIGHT), glyph, c(TEXT), 16.0))
                    .child(div().min_w_0().truncate().text_size(tx(21.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(title.to_string())),
            )
            .children(right);
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(enter(head, (id, 1u64), k))
            .child(body)
            .into_any_element()
    }

    /// A square-cover card with two lines under it.
    #[allow(clippy::too_many_arguments)]
    pub fn card(
        &mut self,
        key: String,
        art: AnyElement,
        title: String,
        sub: String,
        w: f32,
        round: bool,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        on_menu: Option<Box<dyn Fn(&mut Self, Point<Pixels>, &mut Context<Self>)>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut d = div()
            .id(SharedString::from(key))
            .w(px(w))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .cursor_pointer()
            .when(round, |d| d.items_center())
            .hover(|s| s.opacity(0.85))
            .child(art)
            .child(
                div()
                    .w_full()
                    .px(px(2.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .when(round, |d| d.items_center())
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .when(round, |d| d.text_center())
                            .text_size(tx(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(TEXT))
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .when(round, |d| d.text_center())
                            .text_size(tx(13.5))
                            .text_color(c(DIM))
                            .child(sub),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)));
        if let Some(m) = on_menu {
            d = d.on_menu(m, cx);
        }
        d.into_any_element()
    }

    pub fn track_card(&mut self, t: &TrackRow, ix: usize, src: ListSrc, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let tm = t.clone();
        self.card(
            format!("tc-{:?}-{ix}", std::mem::discriminant(&src)),
            cover(t.artwork.as_deref(), w, CARD_R),
            t.title.clone(),
            t.artist.clone(),
            w,
            false,
            move |this, cx| this.play_from(&src, ix, cx),
            Some(Box::new(move |this, pos, cx| this.open_track_menu(&tm, None, pos, cx))),
            cx,
        )
    }

    pub fn playlist_card(&mut self, p: &PlaylistCard, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let id = p.id.clone();
        let kind = p.kind;
        let art = if kind == PlaylistKind::Liked {
            liked_art(w, CARD_R)
        } else {
            cover(p.artwork.as_deref(), w, CARD_R)
        };
        self.card(
            format!("pc-{}", p.id),
            art,
            p.title.clone(),
            p.subtitle.clone(),
            w,
            false,
            move |this, cx| {
                let r = match kind {
                    PlaylistKind::Mix => Route::Mix(id.clone()),
                    PlaylistKind::Album => Route::Album(id.clone()),
                    _ => Route::Playlist(id.clone()),
                };
                this.go(r, cx)
            },
            None,
            cx,
        )
    }

    pub fn mix_card(&mut self, m: &MixCard, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let id = m.id.clone();
        let band = match m.kind {
            MixKind::Daily | MixKind::Station => None,
            _ => Some(m.hue),
        };
        // home.js coverHtml: "Daily Mix" over a big number for Daily Mixes.
        let daily = (m.kind == MixKind::Daily).then(|| {
            let num = m.title.rsplit(' ').next().and_then(|n| n.parse::<u32>().ok());
            (num.map(|_| "Daily Mix".to_string()).unwrap_or_else(|| m.title.clone()), num.map(|n| format!("{n:02}")))
        });
        // Daily Mixes: a shade under the label so it reads on any cover.
        let shade = daily.is_some().then(|| {
            div().absolute().left_0().right_0().bottom_0().h(relative(0.55)).rounded_b(rx(CARD_R)).bg(linear_gradient(
                180.0,
                linear_color_stop(ca(0x00000000), 0.0),
                linear_color_stop(ca(0x000000AA), 1.0),
            ))
        });
        let art = div()
            .relative()
            .size(px(w))
            .flex_none()
            .child(quad_collage(&m.covers, w, CARD_R))
            .children(shade)
            .children(band.map(|h| {
                div()
                    .absolute()
                    .left(px(8.0))
                    .right(px(8.0))
                    .bottom(px(8.0))
                    .h(px(30.0))
                    .rounded(rx(15.0))
                    // The mix's own hue as a turn within the accent's family (±25°): mixes
                    // stay apart but follow the theme, grey in the black-and-white look.
                    // Deep enough for white text on any theme.
                    .bg(Hsla::from(rgb(crate::theme::family(h / 360.0 * 50.0 - 25.0, Some(34.0)))).opacity(0.92))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .text_size(tx(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(0xFFFFFF))
                    .child(div().min_w_0().truncate().child(m.title.clone()))
            }))
            .children(daily.map(|(label, num)| {
                div()
                    .absolute()
                    .left(px(14.0))
                    .right(px(14.0))
                    .bottom(px(10.0))
                    .flex()
                    .flex_col()
                    .text_color(c(0xFFFFFF))
                    .child(div().truncate().text_size(tx(12.5)).font_weight(FontWeight::MEDIUM).child(label))
                    .children(num.map(|n| div().text_size(tx(34.0)).line_height(tx(36.0)).font_weight(FontWeight::NORMAL).child(n)))
            }))
            .into_any_element();
        self.card(
            format!("mc-{}", m.id),
            art,
            m.title.clone(),
            m.subtitle.clone(),
            w,
            false,
            move |this, cx| this.go(Route::Mix(id.clone()), cx),
            None,
            cx,
        )
    }

    pub fn artist_card(&mut self, a: &ArtistCard, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let id = a.id.clone();
        let sub = a
            .followers
            .map(|f| format!("{} followers", crate::model::fmt_count(f)))
            .unwrap_or_else(|| "Artist".into());
        self.card(
            format!("ac-{}", a.id),
            avatar(a.avatar.as_deref(), w),
            a.name.clone(),
            sub,
            w,
            true,
            move |this, cx| this.go(Route::Artist(id.clone()), cx),
            None,
            cx,
        )
    }

    /// A row of cards that wraps.
    pub fn grid(&self, items: Vec<AnyElement>, gap: f32) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .gap(px(gap))
            .children(items)
            .into_any_element()
    }

    /// This week's listening (and last week's minutes), asked for once.
    fn home_week(&mut self, cx: &mut Context<Self>) -> Option<WeekStats> {
        let mut missing = Vec::new();
        let st = self.state.read(cx);
        let this = match st.wrapped.get(&(WrapPeriod::Week, 0)) {
            Some(Load::Ready(w)) => Some(WeekStats {
                minutes: w.minutes,
                last_minutes: None,
                plays: w.plays,
                skips: w.skips,
                streak: w.streak,
                genre: w.genres.first().cloned(),
            }),
            Some(_) => None,
            None => {
                missing.push(0);
                None
            }
        };
        let last = match st.wrapped.get(&(WrapPeriod::Week, 1)) {
            Some(Load::Ready(w)) => Some(w.minutes),
            Some(_) => None,
            None => {
                missing.push(1);
                None
            }
        };
        if !missing.is_empty() {
            self.state.update(cx, |s, cx| {
                for back in missing {
                    s.load_wrapped(WrapPeriod::Week, back, cx);
                }
            });
        }
        this.map(|w| WeekStats { last_minutes: last, ..w }).filter(|w| w.minutes > 0 || w.plays > 0)
    }

    /// The greeting, the date and this week's gauges.
    fn home_header(&mut self, lay: Layout, cx: &mut Context<Self>) -> AnyElement {
        let now = chrono::Local::now();
        use chrono::Timelike;
        let week = self.home_week(cx);
        let sub = match &week {
            Some(w) => format!("{} of music this week", fmt_listened(w.minutes)),
            None => "Pick something and press play".to_string(),
        };
        let greet = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(enter(kicker(now.format("%A, %B %-d").to_string()), "home-h0", 0))
            .child(enter(
                div()
                    .text_size(tx(if lay.compact { 34.0 } else { 42.0 }))
                    .line_height(tx(if lay.compact { 40.0 } else { 48.0 }))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(c(TEXT))
                    .child(greeting(now.hour())),
                "home-h1",
                0,
            ))
            .child(enter(div().text_size(tx(15.0)).text_color(c(DIM)).child(sub), "home-h2", 1));

        let mut gauges = div().flex().flex_wrap().gap(px(12.0)).when(lay.compact, |d| d.w_full());
        // A phone: two chips a row, each half the width.
        let chip_w = lay.compact.then(|| card_w(lay.content_w(), 2, 12.0));
        if let Some(w) = week {
            let chip = |k: u64, frac: f32, glyph: IconName, value: AnyElement, label: String| {
                enter(
                    div()
                        .when_some(chip_w, |d, w| d.w(px(w)).min_w_0().pr(px(10.0)))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .p(px(8.0))
                        .pr(px(18.0))
                        .rounded(rx(TILE_R))
                        .bg(c(RAISED))
                        .child(gauge(("home-gauge", k), frac, 44.0, 4.5, c(ACCENT), c(TEXT).opacity(0.12), Some((glyph, c(TEXT)))))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(value)
                                .child(div().truncate().text_size(tx(12.0)).text_color(c(DIM)).child(label)),
                        ),
                    ("home-gauge-in", k),
                    2 + k as usize,
                )
            };
            let big = |s: String| div().text_size(tx(21.0)).line_height(tx(24.0)).text_color(c(TEXT)).child(s).into_any_element();
            // Minutes: the ring fills toward last week's.
            let (frac, label) = match w.last_minutes {
                Some(l) if l > 0 => ((w.minutes as f32 / l as f32).min(1.0), format!("min · {} last wk", crate::model::fmt_thousands(l))),
                _ => (1.0, "min this week".to_string()),
            };
            gauges = gauges.child(chip(0, frac, IconName::Clock, count_up("home-min", w.minutes, 21.0, FontWeight::NORMAL, c(TEXT)), label));
            gauges = gauges.child(chip(
                1,
                w.streak as f32 / 7.0,
                IconName::Flame,
                big(crate::model::plural(w.streak as usize, "day", "days")),
                "streak".into(),
            ));
            if let Some((name, pct)) = w.genre {
                gauges = gauges.child(chip(2, pct as f32 / 100.0, IconName::AudioLines, big(format!("{pct}%")), name.to_lowercase()));
            }
            let through = w.plays as f32 / (w.plays + w.skips).max(1) as f32;
            gauges = gauges.child(chip(3, through, IconName::Play, big(format!("{}%", (through * 100.0).round() as u32)), "played through".into()));
        }
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .justify_between()
            .gap(px(20.0))
            .when(lay.compact, |d| d.flex_col().items_start())
            .child(greet)
            .child(gauges)
            .into_any_element()
    }

    /// Quick picks: big rounded tiles with rounded covers.
    fn home_quick(&mut self, picks: &[PlaylistCard], cw: f32, cx: &mut Context<Self>) -> AnyElement {
        let cols = if cw < 560.0 { 2 } else { 3 };
        let tw = card_w(cw, cols, 12.0);
        let mut tiles = Vec::new();
        for (i, p) in picks.iter().take(quick_count(picks.len(), cols)).enumerate() {
            let id = p.id.clone();
            let kind = p.kind;
            let art = if kind == PlaylistKind::Liked {
                liked_art(56.0, 14.0)
            } else {
                cover(p.artwork.as_deref(), 56.0, 14.0)
            };
            let t = self
                .surface(format!("qp-{i}"), c(RAISED), c(HOVER), c(HIGHEST), 20.0, cx)
                .w(px(tw))
                .h(px(72.0))
                .p(px(8.0))
                .flex()
                .items_center()
                .gap(px(14.0))
                .cursor_pointer()
                .child(art)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(tx(15.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(TEXT))
                        .child(p.title.clone()),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let r = match (kind, id.as_str()) {
                        (PlaylistKind::Mix, _) => Route::Mix(id.clone()),
                        (_, "history") => Route::Library(super::LibTab::History),
                        _ => Route::Playlist(id.clone()),
                    };
                    this.go(r, cx)
                }));
            tiles.push(enter(t, ("home-qp-in", i as u64), 2 + i));
        }
        self.grid(tiles, 12.0)
    }

    /// No mixes yet: what makes them, and a button to make them now.
    fn home_mixes_tile(&mut self, building: bool, cx: &mut Context<Self>) -> AnyElement {
        let action: AnyElement = if building {
            super::widgets::spinner("mixes-spin", 22.0, c(DIM)).into_any_element()
        } else {
            self.pill("make-mixes", Some(IconName::RefreshCw), "Make mixes now", true, 42.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.refresh_mixes(cx))))
                .into_any_element()
        };
        let t = tile(
            shape_badge("home-mixes-b", COOKIE_12, FLOWER, 48.0, c(ACCENT), IconName::Sparkles, c(ON_ACCENT), 20.0),
            if building { "Making your mixes…" } else { "Your mixes show up after a few plays" },
            "Daily Mixes, genre and era mixes, artist mixes and On Repeat".into(),
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .child(div().flex_1().min_w(px(200.0)).text_size(tx(14.0)).text_color(c(DIM)).child(
                    "Like and play a few songs. noxx turns what you listen to into mixes made for you.",
                ))
                .child(action)
                .into_any_element(),
        )
        .w_full();
        enter(t, "home-mixes-in", 3)
    }

    pub(super) fn home_view(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let header = self.home_header(lay, cx);
        let st = self.state.read(cx);
        let home = match &st.home {
            Load::Ready(h) => h.clone(),
            other => {
                let el = load_state(other.failed(), lay.compact, |this, cx| this.state.update(cx, |s, cx| s.load_home(cx)), cx);
                return self.page("home", vec![header, el]);
            }
        };
        let feed = feed_id(&st.home, |h| [h.made_for_you.as_ptr() as usize, h.quick_picks.as_ptr() as usize, h.trending.as_ptr() as usize]);
        let jump = st.prefs.jump_back;
        let cw = lay.content_w();
        let mut out: Vec<AnyElement> = vec![header];
        if let Some(banner) = self.wrapped_banner(lay, window, cx) {
            out.push(enter(div().w_full().child(banner), "home-banner-in", 2));
        }
        if !home.quick_picks.is_empty() {
            out.push(self.home_quick(&home.quick_picks, cw, cx));
        }
        if home.mixes_pending {
            out.push(self.home_mixes_tile(home.mixes_building, cx));
        }

        // home.js sections, in its default order.
        let groups: [(&'static str, &'static str, &[MixKind], IconName, (usize, usize)); 5] = [
            ("Made for you", "mixes-daily", &[MixKind::Daily], IconName::Sparkles, (COOKIE_12, FLOWER)),
            ("On Repeat", "mixes-repeat", &[MixKind::Repeat], IconName::Repeat, (CLOVER_4, COOKIE_9)),
            ("Your genre mixes", "mixes-genre", &[MixKind::Genre], IconName::AudioLines, (FLOWER, CLOVER_8)),
            ("Your era mixes", "mixes-era", &[MixKind::Era], IconName::Calendar, (PUFFY_SQUARE, COOKIE_12)),
            ("Artist mixes", "mixes-artist", &[MixKind::Artist], IconName::MicVocal, (SOFT_BURST, FLOWER)),
        ];
        // Fixed card sizes in the scrolling rows: fitted to the width they grew, then
        // shrank as one more fitted, so every section below bounced while a side panel
        // was dragged. Now a resize shows more or fewer cards and nothing moves.
        // A phone: sized to show two cards and a bit of the third.
        let mw = if lay.compact { peek_w(cw, 2.3, 12.0) } else { ROW_CARD };
        let gap = |g: f32| if lay.compact { 12.0 } else { g };
        for (title, id, kinds, glyph, shapes) in groups {
            let mut cards: Vec<AnyElement> = home
                .made_for_you
                .iter()
                .filter(|m| kinds.contains(&m.kind))
                .take(12)
                .map(|m| self.mix_card(m, mw, cx))
                .collect();
            if id == "mixes-daily" {
                // SoundCloud's own: Daily Drops and Weekly Wave lead, its Your Mixes follow noxx's.
                let (featured, rest): (Vec<&PlaylistCard>, Vec<&PlaylistCard>) =
                    home.sc_mixes.iter().partition(|p| p.id.contains(":new-for-you:") || p.id.contains(":weekly:"));
                let mut lead: Vec<AnyElement> = featured.into_iter().map(|p| self.playlist_card(p, mw, cx)).collect();
                lead.append(&mut cards);
                lead.extend(rest.into_iter().map(|p| self.playlist_card(p, mw, cx)));
                cards = lead;
            }
            if !cards.is_empty() {
                let k = out.len().min(6);
                let body = shelf(id, lay.bleed(), rise(id, k + 1, cards), gap(16.0));
                out.push(self.home_section(id, k, glyph, shapes, title, None, body));
            }
        }

        if !home.sc_stations.is_empty() {
            let cards: Vec<AnyElement> = home.sc_stations.iter().take(12).map(|p| self.playlist_card(p, mw, cx)).collect();
            let k = out.len().min(6);
            let body = shelf("sc-mixes-row", lay.bleed(), rise("sc-mixes-row", k + 1, cards), gap(16.0));
            out.push(self.home_section("sc-mixes-row", k, IconName::Radio, (COOKIE_9, SUNNY), "SoundCloud stations", None, body));
        }

        if !home.artists.is_empty() {
            let w = if lay.compact { peek_w(cw, 3.3, 12.0) } else { ARTIST_CARD };
            let cards: Vec<AnyElement> = home.artists.iter().map(|a| self.artist_card(a, w, cx)).collect();
            let k = out.len().min(6);
            let body = shelf("artists-row", lay.bleed(), rise("artists-row", k + 1, cards), gap(18.0));
            out.push(self.home_section("artists-row", k, IconName::User, (CLOVER_8, COOKIE_9), "Your artists", None, body));
        }

        if !home.trending.is_empty() {
            let w = mw;
            let cards: Vec<AnyElement> = home
                .trending
                .iter()
                .take(24)
                .enumerate()
                .map(|(i, t)| self.track_card(t, i, ListSrc::Trending, w, cx))
                .collect();
            let title = if home.trending_title.is_empty() { "Trending now" } else { home.trending_title.as_str() };
            let k = out.len().min(6);
            let body = shelf("trend-row", lay.bleed(), rise("trend-row", k + 1, cards), gap(16.0));
            out.push(self.home_section("trend-row", k, IconName::Flame, (SUNNY, SOFT_BURST), title, None, body));
        }

        if jump && !home.jump_back.is_empty() {
            let w = if lay.compact { peek_w(cw, 2.8, 12.0) } else { SMALL_CARD };
            let cards: Vec<AnyElement> = home
                .jump_back
                .iter()
                .take(12)
                .enumerate()
                .map(|(i, t)| self.track_card(t, i, ListSrc::JumpBack, w, cx))
                .collect();
            let k = out.len().min(6);
            let body = shelf("jump-row", lay.bleed(), rise("jump-row", k + 1, cards), gap(14.0));
            out.push(self.home_section("jump-row", k, IconName::RotateCcw, (CLOVER_4, PUFFY_SQUARE), "Jump back in", None, body));
        }
        self.refresh_page("home", out, Refresh { run: AppState::load_home, feed }, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{card_w, fmt_listened, per_row, quick_count};

    #[test]
    fn quick_picks_fill_whole_rows() {
        assert_eq!(quick_count(7, 2), 6);
        assert_eq!(quick_count(9, 2), 8);
        assert_eq!(quick_count(12, 2), 8);
        assert_eq!(quick_count(7, 3), 6);
        assert_eq!(quick_count(9, 3), 9);
        assert_eq!(quick_count(1, 2), 1);
        assert_eq!(quick_count(2, 3), 2);
    }

    #[test]
    fn listening_time_reads_naturally() {
        assert_eq!(fmt_listened(45), "45 min");
        assert_eq!(fmt_listened(120), "2 h");
        assert_eq!(fmt_listened(192), "3 h 12 min");
    }

    #[test]
    fn cards_fill_the_row() {
        assert_eq!(per_row(1000.0, 170.0, 16.0), 5);
        assert_eq!(card_w(1000.0, 5, 16.0), 187.0);
    }
}
