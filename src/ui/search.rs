//! Search results (app.js:1271-1280 + discover.js search extras): title,
//! YouTube Music albums, artists, then the tracks with infinite scroll.
//! With no search yet: the recent searches.

use super::home::{card_w, per_row};
use super::tracks::RowOpts;
use super::widgets::{cover, empty_state, page_title};
use super::{Cmd, Layout, ListSrc, NoxxApp, Route};
use crate::app_state::Load;
use crate::assets::icon;
use crate::model::{AlbumCard, plural};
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
            cover(a.artwork.as_deref(), w, 10.0),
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
        let st = self.state.read(cx);
        let cw = lay.content_w();
        let page = match &st.search {
            None => {
                let recent = st.recent_searches.clone();
                return self.recent_view(recent, cx);
            }
            Some(Load::Ready(p)) => p.clone(),
            Some(other) => {
                let el = Self::loading_state(other).unwrap_or_else(|| div().into_any_element());
                return self.page("search", vec![page_title("Searching…").into_any_element(), el]);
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

        let mut out: Vec<AnyElement> = vec![
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(page_title(format!("Results for “{}”", page.query)))
                .child(
                    div()
                        .text_size(tx(13.5))
                        .text_color(c(DIM))
                        .child(format!("{} · {}", plural(page.tracks.len(), "track", "tracks"), page.source.label())),
                )
                .into_any_element(),
        ];

        if albums_on && !page.albums.is_empty() {
            let w = card_w(cw, per_row(cw, 130.0, 20.0), 20.0).min(150.0);
            let cards: Vec<AnyElement> = page.albums.iter().map(|a| self.album_card(a, w, cx)).collect();
            let body = self.hrow("search-albums", cards, 20.0);
            out.push(self.section("Albums", None, body));
        }
        if artists_on && !page.artists.is_empty() {
            let w = 96.0;
            let cards: Vec<AnyElement> = page.artists.iter().map(|a| self.artist_card(a, w, cx)).collect();
            let body = self.hrow("search-artists", cards, 18.0);
            out.push(self.section("Artists", None, body));
        }

        if page.tracks.is_empty() {
            out.push(empty_state(
                IconName::Search,
                "Nothing found.",
                Some(format!("Try other words, or search {} instead.", other_source_hint(page.source))),
            ));
        } else {
            let rows = self.track_rows(ListSrc::Search, usize::MAX, RowOpts::default(), cx);
            let mut list = div().flex().flex_col().mx(px(-14.0)).children(rows);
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
            out.push(self.section("Tracks", None, list.into_any_element()));
        }
        self.page("search", out)
    }

    /// No search yet: recent searches (or a hint).
    fn recent_view(&mut self, recent: Vec<String>, cx: &mut Context<Self>) -> AnyElement {
        let mut out: Vec<AnyElement> = vec![page_title("Search").into_any_element()];
        if recent.is_empty() {
            out.push(empty_state(
                IconName::Search,
                "Find something to play",
                Some("Search SoundCloud, YouTube or YouTube Music. Pick the source in the search box.".into()),
            ));
            return self.page("search", out);
        }
        let mut rows = Vec::new();
        for (i, q) in recent.iter().enumerate() {
            let q2 = q.clone();
            rows.push(
                self.surface(format!("rs-{i}"), c(PANEL).opacity(0.0), c(RAISED), c(HOVER), 10.0, cx)
                    .h(px(44.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .child(icon(IconName::Clock, 16.0, c(DIM)))
                    .child(div().flex_1().truncate().text_size(tx(15.0)).child(q.clone()))
                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::Search(q2.clone()), w, cx)))
                    .into_any_element(),
            );
        }
        let clear = self
            .button("rs-clear", None, Some("Clear".into()), super::widgets::Kind::Raised, 30.0, cx)
            .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::ClearRecent, w, cx)));
        out.push(self.section(
            "Recent searches",
            Some(clear.into_any_element()),
            div().flex().flex_col().mx(px(-12.0)).children(rows).into_any_element(),
        ));
        self.page("search", out)
    }
}

fn other_source_hint(s: crate::model::Source) -> &'static str {
    use crate::model::Source;
    match s {
        Source::SoundCloud => "YouTube",
        _ => "SoundCloud",
    }
}
