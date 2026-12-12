//! Search results (app.js:1271-1280 + discover.js search extras): heading with the
//! sources as pills, the top result as a hero next to the artists, YouTube Music
//! albums, then the tracks with infinite scroll. With no search yet: the recent searches.

use super::chrome::source_icon;
use super::expressive::{CLOVER_4, CLOVER_8, COOKIE_9, COOKIE_12, FLOWER, SOFT_BURST, SUNNY, TILE_R, enter, shape_badge, tile};
use super::home::{CARD_R, card_w, heading, per_row, rise, set_page_layout};
use super::tracks::RowOpts;
use super::widgets::{cover, empty_state, probe, soft_shadow};
use super::{Cmd, Layout, ListSrc, NoxxApp, Route};
use crate::app_state::Load;
use crate::assets::icon;
use crate::model::{AlbumCard, Source, TrackRow, plural};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

impl NoxxApp {
    pub fn album_card(&mut self, a: &AlbumCard, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let id = a.id.clone();
        let sub = match a.year {
            Some(y) => format!("{} · {y}", a.artist),
            None => a.artist.clone(),
        };
        self.card(
            format!("al-{}", a.id),
            cover(a.artwork.as_deref(), w, CARD_R),
            a.title.clone(),
            sub,
            w,
            false,
            move |this, cx| this.go(Route::Album(id.clone()), cx),
            None,
            cx,
        )
    }

    pub(super) fn search_view(&mut self, lay: Layout, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        set_page_layout(&lay);
        // Compact: the field is on this page's top bar, so clearing it goes back to the
        // recent searches.
        let cleared = lay.compact && self.search.read(cx).value().trim().is_empty();
        let st = self.state.read(cx);
        let cw = lay.content_w();
        let source = st.search_source;
        let page = match &st.search {
            _ if cleared => {
                let recent = if st.prefs.search_history { st.recent_searches.clone() } else { Vec::new() };
                return self.recent_view(lay, recent, cx);
            }
            None => {
                let recent = st.recent_searches.clone();
                return self.recent_view(lay, recent, cx);
            }
            Some(Load::Ready(p)) => p.clone(),
            Some(Load::Failed(e)) => {
                let e = e.clone();
                let head = self.search_head(lay, "Search".into(), "Search".into(), source, cx);
                // Again with what the field holds (else the last search).
                let el = super::widgets::failed_state(
                    &e,
                    cx.listener(|this, _, _, cx| {
                        let typed = this.search.read(cx).value().trim().to_string();
                        let q = if typed.is_empty() { this.state.read(cx).recent_searches.first().cloned().unwrap_or_default() } else { typed };
                        this.state.update(cx, |s, cx| s.search(&q, cx));
                    }),
                );
                return self.page("search", vec![head, el]);
            }
            Some(other) => {
                // A phone: rows' outlines pulse where the results will land.
                if lay.compact {
                    super::tracks::set_compact_rows(true);
                    let head = self.search_head(lay, "Searching…".into(), format!("Searching {}…", source.label()), source, cx);
                    let rows = div().mx(px(-8.0)).child(super::widgets::skeleton_rows(8)).into_any_element();
                    return self.page("search", vec![head, rows]);
                }
                let el = Self::loading_state(other).unwrap_or_else(|| div().into_any_element());
                let head = self.search_head(lay, "Searching…".into(), "Search".into(), source, cx);
                return self.page("search", vec![head, el]);
            }
        };
        let albums_on = st.prefs.albums_in_search;
        let artists_on = st.prefs.search_artists;

        // Infinite scroll: within ~600 px of the end, load the next page.
        let off = -f32::from(self.page_scroll.offset().y);
        let max = f32::from(self.page_scroll.max_offset().y);
        if page.has_more && max > 0.0 && max - off < 600.0 {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| this.state.update(cx, |s, cx| s.search_more(cx)));
            })
            .detach();
        }

        let kicker = format!("{} · {}", plural(page.tracks.len(), "track", "tracks"), page.source.label());
        let mut out: Vec<AnyElement> = vec![self.search_head(lay, format!("“{}”", page.query), kicker, page.source, cx)];

        // The top result as a hero, the artists beside it when there is room.
        let wide = cw >= 820.0;
        let hero = page.tracks.first().map(|t| self.search_hero(t, wide, lay.compact, cx));
        let artists = if artists_on && !page.artists.is_empty() {
            let cards: Vec<AnyElement> = page.artists.iter().map(|a| self.artist_card(a, 96.0, cx)).collect();
            let row = self.hrow("search-artists", rise("search-artists", 2, cards), if lay.compact { 12.0 } else { 16.0 });
            Some(
                tile(
                    shape_badge("search-artists-b", CLOVER_8, COOKIE_9, 48.0, c(ACCENT), IconName::MicVocal, c(ON_ACCENT), 20.0),
                    "Artists",
                    plural(page.artists.len(), "artist", "artists"),
                    row,
                )
                .min_w_0(),
            )
        } else {
            None
        };
        match (hero, artists) {
            (Some(h), Some(a)) if wide => out.push(
                div()
                    .flex()
                    .gap(px(16.0))
                    .child(enter(div().flex_1().min_w_0().flex().child(h), "search-hero-in", 1))
                    .child(enter(div().w(relative(0.42)).flex_none().flex().child(a.flex_1()), "search-art-in", 2))
                    .into_any_element(),
            ),
            (h, a) => {
                out.extend(h.map(|h| enter(div().w_full().flex().child(h), "search-hero-in", 1)));
                out.extend(a.map(|a| enter(a, "search-art-in", 2)));
            }
        }

        if albums_on && !page.albums.is_empty() {
            // Compact: about two and a half cards across, the next one peeking in.
            let (w, gap) = if lay.compact {
                (((cw - 2.0 * 14.0) / 2.4).floor(), 14.0)
            } else {
                (card_w(cw, per_row(cw, 130.0, 20.0), 20.0).min(160.0), 20.0)
            };
            let cards: Vec<AnyElement> = page.albums.iter().map(|a| self.album_card(a, w, cx)).collect();
            let body = self.shelf(lay, "search-albums", rise("search-albums", 4, cards), gap);
            out.push(self.home_section("search-albums", 3, IconName::Disc3, (FLOWER, CLOVER_4), "Albums", None, body));
        }

        if page.tracks.is_empty() {
            out.push(empty_state(
                IconName::Search,
                "Nothing found.",
                Some(format!("Try other words, or search {} instead.", other_source_hint(page.source))),
            ));
        } else {
            let rows = self.track_rows(ListSrc::Search, usize::MAX, RowOpts::default(), cx);
            let mut list = div().flex().flex_col().mx(px(-8.0)).children(rows);
            if page.has_more {
                list = list.child(
                    div()
                        .h(px(48.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(super::widgets::spinner("search-more", 20.0, c(DIM))),
                );
            }
            let sub = format!("{} from {}", plural(page.tracks.len(), "song", "songs"), page.source.label());
            if lay.compact {
                // On a phone the rows take the full width, under a plain header.
                let play = self
                    .icon_btn("search-play-all", IconName::Play, 44.0, 18.0, true, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.play_all(&ListSrc::Search, false, cx)));
                let head = div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_size(tx(18.0)).text_color(c(TEXT)).child("Tracks"))
                            .child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child(sub)),
                    )
                    .child(play);
                out.push(enter(
                    div().w_full().flex().flex_col().gap(px(8.0)).child(head).child(list),
                    "search-tracks-in",
                    4,
                ));
                return self.page("search", out);
            }
            let play = self
                .pill("search-play-all", Some(IconName::Play), "Play all", false, 38.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.play_all(&ListSrc::Search, false, cx)));
            let t = tile(
                shape_badge("search-tracks-b", COOKIE_9, SOFT_BURST, 48.0, c(ACCENT), IconName::ListMusic, c(ON_ACCENT), 20.0),
                "Tracks",
                sub,
                list.into_any_element(),
            );
            out.push(enter(
                div().w_full().relative().child(t).child(div().absolute().top(px(25.0)).right(px(20.0)).child(play)),
                "search-tracks-in",
                4,
            ));
        }
        self.page("search", out)
    }

    /// The results' heading, with the sources to search as pills. Compact: the query is
    /// in the top bar, so just the kicker over a row of source chips.
    fn search_head(&mut self, lay: Layout, title: String, kicker: String, current: Source, cx: &mut Context<Self>) -> AnyElement {
        let mut chips = Vec::new();
        for s in Source::SEARCHABLE {
            chips.push(
                self.pill(&format!("search-src-{}", s.label()), Some(source_icon(s)), s.label(), s == current, 38.0, cx)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.state.read(cx).search_source != s {
                            this.run(Cmd::SetSource(s), w, cx)
                        }
                    }))
                    .into_any_element(),
            );
        }
        if lay.compact {
            return div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(enter(div().truncate().text_size(tx(14.0)).text_color(c(DIM)).child(kicker), "search-head", 0))
                .child(enter(div().child(self.shelf(lay, "search-src", chips, 8.0)), "search-src", 1))
                .into_any_element();
        }
        let pills = div().flex().flex_wrap().gap(px(8.0)).children(chips);
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .justify_between()
            .gap(px(16.0))
            .child(enter(heading(kicker, title).min_w_0(), "search-head", 0))
            .child(enter(pills, "search-src", 1))
            .into_any_element()
    }

    /// The top result: a big cover, the title in large light type, play and shuffle.
    /// Compact: tighter, with a "more" button for the menu a right-click opens.
    fn search_hero(&mut self, t: &TrackRow, wide: bool, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let size = if wide {
            148.0
        } else if compact {
            96.0
        } else {
            112.0
        };
        let tm = t.clone();
        let tm_aux = t.clone();
        let more = compact.then(|| {
            let cell = self.cell("search-hero-more");
            let tm = t.clone();
            self.icon_btn("search-hero-more", IconName::Ellipsis, 40.0, 18.0, false, cx)
                .child(probe(&cell))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let b = cell.get();
                    this.open_track_menu(&tm, None, point(b.left(), b.bottom()), cx)
                }))
        });
        let play = self
            .pill("search-hero-play", Some(IconName::Play), "Play", true, 42.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.play_from(&ListSrc::Search, 0, cx)));
        let shuffle = self
            .pill("search-hero-shuffle", Some(IconName::Shuffle), if compact { "Shuffle" } else { "Shuffle all" }, false, 42.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.play_all(&ListSrc::Search, true, cx)));
        let (ts, lh) = if wide {
            (32.0, 38.0)
        } else if compact {
            (22.0, 28.0)
        } else {
            (26.0, 32.0)
        };
        let space = if compact { 16.0 } else { 24.0 };
        div()
            .id("search-hero")
            .flex_1()
            .min_w_0()
            .p(px(space))
            .rounded(rx(TILE_R))
            .bg(c(RAISED))
            .flex()
            .items_center()
            .gap(px(space))
            .child(div().flex_none().rounded(rx(24.0)).shadow(soft_shadow()).child(cover(t.artwork.as_deref(), size, 24.0)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(shape_badge("search-hero-b", SUNNY, COOKIE_12, 30.0, c(ACCENT), IconName::Sparkles, c(ON_ACCENT), 14.0))
                            .child(div().flex_1().text_size(tx(13.5)).text_color(c(DIM)).child("Top result"))
                            .children(more),
                    )
                    .child(div().truncate().text_size(tx(ts)).line_height(tx(lh)).text_color(c(TEXT)).child(t.title.clone()))
                    .child(div().truncate().text_size(tx(15.0)).text_color(c(DIM)).child(t.artist.clone()))
                    .child(div().pt(px(10.0)).flex().flex_wrap().gap(px(10.0)).child(play).child(shuffle)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_track_menu(&tm, None, ev.position, cx)),
            )
            .on_aux_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if this.wants_aux_menu(ev) {
                    this.open_track_menu(&tm_aux, None, ev.position(), cx)
                }
            }))
            .into_any_element()
    }

    /// No search yet: recent searches as pills (or a hint).
    fn recent_view(&mut self, lay: Layout, recent: Vec<String>, cx: &mut Context<Self>) -> AnyElement {
        let source = self.state.read(cx).search_source;
        let mut out: Vec<AnyElement> = vec![self.search_head(lay, "Search".into(), "Find something to play".into(), source, cx)];
        if lay.compact {
            out.push(self.recent_list(recent, source, cx));
            return self.page("search", out);
        }
        if recent.is_empty() {
            out.push(empty_state(
                IconName::Search,
                "Find something to play",
                Some("Search SoundCloud, YouTube or YouTube Music. Pick the source above or in the search box.".into()),
            ));
            return self.page("search", out);
        }
        let mut chips = div().flex().flex_wrap().gap(px(10.0));
        for (i, q) in recent.iter().enumerate() {
            let q2 = q.clone();
            let chip = self
                .pill(&format!("rs-{i}"), Some(IconName::Clock), q, false, 40.0, cx)
                .max_w(px(360.0))
                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::Search(q2.clone()), w, cx)));
            chips = chips.child(enter(chip, ("rs-in", i as u64), 2 + i.min(8)));
        }
        let clear = self
            .pill("rs-clear", Some(IconName::X), "Clear", false, 36.0, cx)
            .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::ClearRecent, w, cx)));
        let t = tile(
            shape_badge("rs-badge", COOKIE_9, FLOWER, 48.0, c(ACCENT), IconName::Clock, c(ON_ACCENT), 20.0),
            "Recent searches",
            plural(recent.len(), "search", "searches"),
            chips.into_any_element(),
        );
        out.push(enter(
            div().w_full().relative().child(t).child(div().absolute().top(px(26.0)).right(px(20.0)).child(clear)),
            "rs-tile-in",
            1,
        ));
        self.page("search", out)
    }
}

impl NoxxApp {
    /// Compact, empty field: the recent searches as full-width rows (or a prompt).
    fn recent_list(&mut self, recent: Vec<String>, source: Source, cx: &mut Context<Self>) -> AnyElement {
        if recent.is_empty() {
            return enter(
                div().w_full().child(empty_state(
                    IconName::Search,
                    "Find something to play",
                    Some(format!("Type above to search {}, or pick another source.", source.label())),
                )),
                "rs-empty-in",
                2,
            );
        }
        let clear = self
            .pill("rs-clear", None, "Clear", false, 36.0, cx)
            .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::ClearRecent, w, cx)));
        let mut col = div()
            .flex()
            .flex_col()
            .mx(px(-8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .pb(px(4.0))
                    .child(div().text_size(tx(18.0)).text_color(c(TEXT)).child("Recent searches"))
                    .child(clear),
            );
        for (i, q) in recent.iter().enumerate() {
            let q2 = q.clone();
            let (q_fill, q_drop) = (q.clone(), q.clone());
            // Puts the query in the field to edit, without searching.
            let fill = self
                .surface(format!("rs-{i}-fill"), c(TEXT).opacity(0.0), c(TEXT).opacity(0.1), c(TEXT).opacity(0.16), 20.0, cx)
                .size(px(40.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                // An arrow pointing up-left, at the field.
                .child(icon(IconName::ArrowUpLeft, 17.0, c(DIM)))
                .tooltip(super::widgets::tip("Edit this search"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let h = this.search.read(cx).focus_handle(cx);
                    this.search.update(cx, |s, cx| s.set_value(q_fill.clone(), window, cx));
                    // Keep the recent searches up (not the last results) until it runs.
                    this.state.update(cx, |s, cx| {
                        s.search = None;
                        cx.notify();
                    });
                    window.focus(&h, cx);
                    cx.notify();
                }));
            let drop = self
                .icon_btn(format!("rs-{i}-drop"), IconName::X, 40.0, 16.0, false, cx)
                .tooltip(super::widgets::tip("Remove"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let q = q_drop.clone();
                    this.state.update(cx, |s, cx| {
                        s.recent_searches.retain(|r| r != &q);
                        cx.notify();
                    });
                }));
            let row = self
                .surface(format!("rs-{i}"), c(TEXT).opacity(0.0), c(TEXT).opacity(0.06), c(TEXT).opacity(0.12), 16.0, cx)
                .h(px(52.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(14.0))
                .cursor_pointer()
                .child(
                    div()
                        .size(px(36.0))
                        .flex_none()
                        .rounded_full()
                        .bg(c(TEXT).opacity(0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(IconName::Clock, 16.0, c(DIM))),
                )
                .child(div().flex_1().min_w_0().truncate().text_size(tx(15.0)).text_color(c(TEXT)).child(q.clone()))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .child(fill)
                        .child(drop),
                )
                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::Search(q2.clone()), w, cx)));
            col = col.child(enter(row, ("rs-in", i as u64), 2 + i.min(8)));
        }
        col.into_any_element()
    }
}

fn other_source_hint(s: crate::model::Source) -> &'static str {
    use crate::model::Source;
    match s {
        Source::SoundCloud => "YouTube",
        _ => "SoundCloud",
    }
}
