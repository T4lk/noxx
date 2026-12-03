//! Home (home.js feed in the noxx minimal look): greeting, quick picks,
//! the mixes first-run card or "Made for you", trending, jump back in,
//! your artists. Also the shared page scaffolding and card helpers.

use super::widgets::{Kind, avatar, collage, cover, page_title, scrollbar, section_title};
use super::{Layout, ListSrc, NoxxApp, Route};
use crate::app_state::Load;
use crate::assets::icon;
use crate::model::{ArtistCard, MixCard, MixKind, PlaylistCard, PlaylistKind, TrackRow, greeting};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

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

/// Cards per row for a minimum card width.
pub fn per_row(w: f32, min: f32, gap: f32) -> usize {
    (((w + gap) / (min + gap)).floor() as usize).max(1)
}

impl NoxxApp {
    /// A scrolling page with the main panel's padding.
    pub fn page(&mut self, id: &'static str, children: Vec<AnyElement>) -> AnyElement {
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id(id)
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.page_scroll)
                    .child(
                        div()
                            .px(px(28.0))
                            .pt(px(24.0))
                            .pb(px(32.0))
                            .flex()
                            .flex_col()
                            .gap(px(28.0))
                            .children(children),
                    ),
            )
            .child(scrollbar(&self.page_scroll))
            .into_any_element()
    }

    /// A section: title (+ optional right-side element) above content.
    pub fn section(&self, title: &str, right: Option<AnyElement>, body: AnyElement) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_title(title.to_string()))
                    .children(right),
            )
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
            .gap(px(8.0))
            .cursor_pointer()
            .when(round, |d| d.items_center())
            .hover(|s| s.opacity(0.88))
            .child(art)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .when(round, |d| d.items_center())
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .when(round, |d| d.text_center())
                            .text_size(tx(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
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
            d = d.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| m(this, ev.position, cx)),
            );
        }
        d.into_any_element()
    }

    pub fn track_card(&mut self, t: &TrackRow, ix: usize, src: ListSrc, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let tm = t.clone();
        self.card(
            format!("tc-{:?}-{ix}", std::mem::discriminant(&src)),
            cover(t.artwork.as_deref(), w, 12.0),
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
            liked_art(w, 12.0)
        } else {
            cover(p.artwork.as_deref(), w, 12.0)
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
        let art = div()
            .relative()
            .size(px(w))
            .flex_none()
            .child(collage(&m.covers, w, 12.0))
            .children(band.map(|h| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(30.0))
                    .rounded_b(rx(12.0))
                    .bg(hsla(h / 360.0, 0.55, 0.38, 0.92))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .text_size(tx(12.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(c(0xFFFFFF))
                    .child(div().min_w_0().truncate().child(m.title.clone()))
            }))
            .children(daily.map(|(label, num)| {
                div()
                    .absolute()
                    .left(px(10.0))
                    .right(px(10.0))
                    .bottom(px(8.0))
                    .flex()
                    .flex_col()
                    .text_color(c(0xFFFFFF))
                    .child(div().truncate().text_size(tx(12.5)).font_weight(FontWeight::BOLD).child(label))
                    .children(num.map(|n| div().text_size(tx(26.0)).line_height(tx(28.0)).font_weight(FontWeight::EXTRA_BOLD).child(n)))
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

    /// A horizontally scrolling row.
    pub fn hrow(&self, id: &'static str, items: Vec<AnyElement>, gap: f32) -> AnyElement {
        div()
            .id(id)
            .w_full()
            .overflow_x_scroll()
            .child(div().flex().gap(px(gap)).pb(px(6.0)).children(items))
            .into_any_element()
    }

    pub(super) fn home_view(&mut self, lay: Layout, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let home = match &st.home {
            Load::Ready(h) => h.clone(),
            other => {
                let el = Self::loading_state(other).unwrap_or_else(|| div().into_any_element());
                return self.page("home", vec![page_title(greet()).into_any_element(), el]);
            }
        };
        let jump = st.prefs.jump_back;
        let cw = lay.content_w();
        let mut out: Vec<AnyElement> = vec![page_title(greet()).into_any_element()];

        // Quick picks: 3 columns of 54 px tiles.
        let tw = card_w(cw, 3, 10.0);
        let mut tiles = Vec::new();
        for (i, p) in home.quick_picks.iter().take(9).enumerate() {
            let id = p.id.clone();
            let kind = p.kind;
            // The art rounds its own left corners: the tile's rounding does not clip it.
            let art = if kind == PlaylistKind::Liked {
                div()
                    .size(px(54.0))
                    .flex_none()
                    .rounded_l(rx(10.0))
                    .bg(c(HIGHEST))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(IconName::Heart, 54.0 * 0.4, c(TEXT)))
                    .into_any_element()
            } else {
                super::widgets::cover_left(p.artwork.as_deref(), 54.0, 10.0)
            };
            tiles.push(
                self.surface(format!("qp-{i}"), c(RAISED), c(HOVER), c(HIGHEST), 10.0, cx)
                    .w(px(tw))
                    .h(px(54.0))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .child(art)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(tx(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.title.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let r = match (kind, id.as_str()) {
                            (PlaylistKind::Mix, _) => Route::Mix(id.clone()),
                            (_, "history") => Route::Library(super::LibTab::History),
                            _ => Route::Playlist(id.clone()),
                        };
                        this.go(r, cx)
                    }))
                    .into_any_element(),
            );
        }
        out.push(self.grid(tiles, 10.0));

        if home.mixes_pending {
            let building = home.mixes_building;
            let action: AnyElement = if building {
                super::widgets::spinner("mixes-spin", 22.0, c(DIM)).into_any_element()
            } else {
                self.button("make-mixes", Some(IconName::RefreshCw), Some("Make mixes now".into()), Kind::Accent, 34.0, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.refresh_mixes(cx))))
                    .into_any_element()
            };
            out.push(
                div()
                    .w_full()
                    .p(px(20.0))
                    .rounded(rx(16.0))
                    .bg(c(RAISED))
                    .flex()
                    .items_center()
                    .gap(px(18.0))
                    .child(
                        div()
                            .size(px(44.0))
                            .flex_none()
                            .rounded_full()
                            .bg(c(HIGHEST))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::Sparkles, 18.0, c(TEXT))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div().text_size(tx(17.0)).font_weight(FontWeight::BOLD).child(if building {
                                    "Making your mixes…"
                                } else {
                                    "Your mixes show up after a few plays"
                                }),
                            )
                            .child(div().text_size(tx(14.0)).text_color(c(DIM)).child(
                                "Like and play a few songs. noxx turns what you listen to into Daily Mixes, genre and era mixes, artist mixes and On Repeat.",
                            )),
                    )
                    .child(action)
                    .into_any_element(),
            );
        }

        // home.js sections, in its default order.
        let groups: [(&'static str, &'static str, &[MixKind]); 5] = [
            ("Made for you", "mixes-daily", &[MixKind::Daily]),
            ("On Repeat", "mixes-repeat", &[MixKind::Repeat]),
            ("Your genre mixes", "mixes-genre", &[MixKind::Genre]),
            ("Your era mixes", "mixes-era", &[MixKind::Era]),
            ("Artist mixes", "mixes-artist", &[MixKind::Artist]),
        ];
        let mw = card_w(cw, per_row(cw, 170.0, 16.0).clamp(3, 6), 16.0);
        for (title, id, kinds) in groups {
            let cards: Vec<AnyElement> = home
                .made_for_you
                .iter()
                .filter(|m| kinds.contains(&m.kind))
                .take(12)
                .map(|m| self.mix_card(m, mw, cx))
                .collect();
            if !cards.is_empty() {
                let body = self.hrow(id, cards, 16.0);
                out.push(self.section(title, None, body));
            }
        }

        if !home.sc_mixes.is_empty() {
            let cards: Vec<AnyElement> = home.sc_mixes.iter().take(12).map(|p| self.playlist_card(p, mw, cx)).collect();
            let body = self.hrow("sc-mixes-row", cards, 16.0);
            out.push(self.section("From SoundCloud", None, body));
        }

        if !home.artists.is_empty() {
            let w = card_w(cw, per_row(cw, 120.0, 18.0), 18.0).min(150.0);
            let cards: Vec<AnyElement> = home.artists.iter().map(|a| self.artist_card(a, w, cx)).collect();
            let body = self.hrow("artists-row", cards, 18.0);
            out.push(self.section("Your artists", None, body));
        }

        if !home.trending.is_empty() {
            let w = card_w(cw, per_row(cw, 170.0, 16.0).clamp(3, 6), 16.0);
            let cards: Vec<AnyElement> = home
                .trending
                .iter()
                .take(24)
                .enumerate()
                .map(|(i, t)| self.track_card(t, i, ListSrc::Trending, w, cx))
                .collect();
            let body = self.hrow("trend-row", cards, 16.0);
            let title = if home.trending_title.is_empty() { "Trending now" } else { home.trending_title.as_str() };
            out.push(self.section(title, None, body));
        }

        if jump && !home.jump_back.is_empty() {
            let w = card_w(cw, 6, 14.0);
            let cards: Vec<AnyElement> = home
                .jump_back
                .iter()
                .take(12)
                .enumerate()
                .map(|(i, t)| self.track_card(t, i, ListSrc::JumpBack, w, cx))
                .collect();
            let body = self.hrow("jump-row", cards, 14.0);
            out.push(self.section("Jump back in", None, body));
        }
        self.page("home", out)
    }
}

fn greet() -> &'static str {
    use std::time::{SystemTime, UNIX_EPOCH};
    // Local hour without a time-zone crate: the offset comes from the
    // backend later; until then UTC is a fine guess for the greeting.
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    greeting(((secs / 3600) % 24) as u32)
}
