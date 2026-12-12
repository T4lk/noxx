//! An artist's category pages (Tauri `dc-artist-cat`): every popular song, all
//! uploads (more load as you scroll), albums, singles, playlists and related artists.

use super::expressive::{CLOVER_4, CLOVER_8, COOKIE_9, COOKIE_12, FLOWER, PUFFY_SQUARE, SOFT_BURST, SUNNY, enter, shape_badge};
use super::home::{card_w, per_row, rise};
use super::tracks::RowOpts;
use super::{ArtCat, Layout, ListSrc, NoxxApp, Route};
use crate::app_state::Load;
use crate::model::plural;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

impl ArtCat {
    pub fn title(self) -> &'static str {
        match self {
            ArtCat::Popular => "Popular",
            ArtCat::Tracks => "All tracks",
            ArtCat::Albums => "Albums",
            ArtCat::Singles => "Singles and EPs",
            ArtCat::Playlists => "Playlists",
            ArtCat::Related => "Fans also like",
        }
    }
}

/// Whether more uploads should be requested: the list is near its end (`last` is
/// the last visible row of `count`) and a next page exists.
pub fn wants_more(last: usize, count: usize, has_next: bool) -> bool {
    has_next && last + 6 >= count
}

impl NoxxApp {
    pub(super) fn artist_cat_view(&mut self, id: &str, cat: ArtCat, lay: Layout, cx: &mut Context<Self>) -> AnyElement {
        let a = match self.state.read(cx).artists.get(id) {
            Some(Load::Ready(a)) => a.clone(),
            Some(Load::Failed(e)) => {
                let aid = id.to_string();
                return super::widgets::failed_state(
                    e,
                    cx.listener(move |this, _, _, cx| {
                        let aid = aid.clone();
                        this.state.update(cx, |s, cx| {
                            s.artists.remove(&aid);
                            s.ensure_artist(&aid, cx)
                        })
                    }),
                );
            }
            _ if lay.compact && matches!(cat, ArtCat::Popular | ArtCat::Tracks) => {
                super::tracks::set_compact_rows(true);
                return div().size_full().px(px(lay.pad())).pt(px(16.0)).child(super::widgets::skeleton_rows(8)).into_any_element();
            }
            _ => return super::widgets::centered_spinner("artist-cat-spin"),
        };
        super::tracks::set_compact_rows(lay.compact);
        let back = self
            .icon_btn("ac-back", IconName::ChevronLeft, 42.0, 20.0, false, cx)
            .rounded(rx(21.0))
            .bg(c(TEXT).opacity(0.08))
            .tooltip(super::widgets::tip("Back to artist"))
            .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)));
        let name = a.artist.name.clone();
        let (glyph, glyph_shapes) = match cat {
            ArtCat::Popular => (IconName::Flame, (SUNNY, SOFT_BURST)),
            ArtCat::Tracks => (IconName::ListMusic, (COOKIE_9, CLOVER_8)),
            ArtCat::Albums => (IconName::Disc3, (FLOWER, CLOVER_4)),
            ArtCat::Singles => (IconName::Music, (PUFFY_SQUARE, COOKIE_12)),
            ArtCat::Playlists => (IconName::ListMusic, (CLOVER_4, FLOWER)),
            ArtCat::Related => (IconName::User, (CLOVER_8, COOKIE_9)),
        };
        let (sub, tracks_src) = match cat {
            ArtCat::Popular => (
                format!("{name} · {}", plural(a.popular.len(), "song", "songs")),
                Some(ListSrc::ArtistPopular(id.to_string())),
            ),
            ArtCat::Tracks => {
                let total = (a.track_count as usize).max(a.tracks.len());
                let loaded = if a.tracks_next.is_some() { format!(" · {} loaded", a.tracks.len()) } else { String::new() };
                (format!("{name} · {}{loaded}", plural(total, "track", "tracks")), Some(ListSrc::ArtistTracks(id.to_string())))
            }
            ArtCat::Albums => (format!("{name} · {}", plural(a.albums.len(), "album", "albums")), None),
            ArtCat::Singles => (format!("{name} · {}", plural(a.singles.len(), "release", "releases")), None),
            ArtCat::Playlists => (format!("{name} · {}", plural(a.playlists.len(), "playlist", "playlists")), None),
            ArtCat::Related => (format!("Artists {name}'s fans listen to"), None),
        };
        let mut actions: Vec<AnyElement> = Vec::new();
        if let Some(src) = tracks_src.clone() {
            actions = self.play_buttons("ac", src, lay.compact, cx);
            if cat == ArtCat::Tracks && a.tracks_failed && a.tracks_next.is_some() {
                let aid = id.to_string();
                actions.push(
                    self.pill("ac-retry", Some(IconName::RefreshCw), "Load more", false, 38.0, cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let aid = aid.clone();
                            this.state.update(cx, |s, cx| {
                                if let Some(Load::Ready(a)) = s.artists.get_mut(&aid) {
                                    a.tracks_failed = false;
                                }
                                s.artist_more(&aid, cx)
                            })
                        }))
                        .into_any_element(),
                );
            }
        }
        // A phone's top bar has the back button already.
        let compact = lay.compact;
        // A swipe on the head scrolls what is under it.
        let forward: Box<dyn Fn(&ScrollEvent, &mut Window, &mut App)> =
            if tracks_src.is_some() { Box::new(self.scroll_list_from_header(cx)) } else { Box::new(self.scroll_page_from_header(cx)) };
        let head = div()
            .flex_none()
            .on_scroll(move |ev, w, cx| forward(ev, w, cx))
            .px(px(lay.pad()))
            .pt(px(if compact { 16.0 } else { 24.0 }))
            .pb(px(12.0))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(if compact { 12.0 } else { 16.0 }))
            .when(!compact, |d| d.child(enter(div().flex_none().child(back), "ac-back-in", 0)))
            .child(enter(
                div()
                    .flex_1()
                    .when(compact, |d| d.w_full())
                    .when(!compact, |d| d.min_w(px(200.0)))
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(if compact {
                        shape_badge("ac-badge", glyph_shapes.0, glyph_shapes.1, 40.0, c(ACCENT), glyph, c(ON_ACCENT), 17.0)
                    } else {
                        shape_badge("ac-badge", glyph_shapes.0, glyph_shapes.1, 48.0, c(ACCENT), glyph, c(ON_ACCENT), 20.0)
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(sub))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(tx(if compact { 26.0 } else { 34.0 }))
                                    .line_height(tx(if compact { 31.0 } else { 40.0 }))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(c(TEXT))
                                    .child(cat.title()),
                            ),
                    ),
                "ac-head-in",
                0,
            ))
            .child(enter(div().flex().gap(px(8.0)).children(actions), "ac-act-in", 1))
            .into_any_element();

        if let Some(src) = tracks_src {
            let n = match cat {
                ArtCat::Popular => a.popular.len(),
                _ => a.tracks.len(),
            };
            let body = if n == 0 {
                super::widgets::empty_state(
                    IconName::Music,
                    if cat == ArtCat::Popular { "No popular songs yet" } else { "No tracks yet" },
                    None,
                )
            } else {
                self.track_list(src, RowOpts::default(), cx)
            };
            return div().size_full().flex().flex_col().child(head).child(body).into_any_element();
        }

        let cw = lay.content_w();
        // Two columns on a phone, artists included.
        let gap = if compact { 12.0 } else { 18.0 };
        let w = if compact { card_w(cw, 2, gap) } else { card_w(cw, per_row(cw, 150.0, gap), gap).min(190.0) };
        let aw = if compact { w } else { 132.0 };
        let cards: Vec<AnyElement> = match cat {
            ArtCat::Albums => a.albums.iter().map(|x| self.album_card(x, w, cx)).collect(),
            ArtCat::Singles => a.singles.iter().map(|x| self.album_card(x, w, cx)).collect(),
            ArtCat::Playlists => a.playlists.iter().map(|x| self.album_card(x, w, cx)).collect(),
            _ => a.related.iter().map(|x| self.artist_card(x, aw, cx)).collect(),
        };
        let body = if cards.is_empty() {
            super::widgets::empty_state(IconName::Music, "Nothing here yet", None)
        } else {
            self.grid(rise("ac-grid", 2, cards), gap)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .child(div().flex_1().min_h_0().child(self.lay_page(lay, "artist-cat", vec![body])))
            .into_any_element()
    }

    /// Play (or shuffle) everything of an artist: the popular songs, then every other upload
    /// loaded so far.
    pub fn play_artist(&mut self, id: &str, shuffle: bool, cx: &mut Context<Self>) {
        let list = match self.state.read(cx).artists.get(id) {
            Some(Load::Ready(a)) => a.play_queue(),
            _ => return,
        };
        self.state.update(cx, |s, cx| {
            if shuffle {
                s.shuffle_list(list, cx)
            } else {
                s.play_list(list, 0, Some(false), cx)
            }
        });
    }

    /// The "Show all" link on the right of an artist page section.
    pub(super) fn show_all(&mut self, key: &'static str, id: &str, cat: ArtCat, cx: &mut Context<Self>) -> AnyElement {
        let id = id.to_string();
        self.pill(key, None, "Show all", false, 34.0, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.go(Route::ArtistCat(id.clone(), cat), cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::wants_more;

    #[test]
    fn loads_more_near_the_end_only_with_a_cursor() {
        assert!(wants_more(45, 50, true));
        assert!(!wants_more(10, 50, true));
        assert!(!wants_more(49, 50, false));
    }
}
