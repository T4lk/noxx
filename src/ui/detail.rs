//! Playlist, album and mix pages (a hero over the virtualized list) and the
//! artist page (banner, Popular, discography, fans also like, about).

use super::home::{card_w, liked_art, per_row};
use super::tracks::RowOpts;
use super::widgets::{Kind, cover, empty_state, soft_shadow, tiny};
use super::{ArtCat, Cmd, Item, Layout, ListSrc, NoxxApp};
use crate::app_state::{Load, PageKey};
use crate::assets::icon;
use crate::model::{PlaylistKind, TrackRow, fmt_count, fmt_total, plural};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// What a hero shows.
struct Hero {
    art: AnyElement,
    kicker: String,
    title: String,
    sub: String,
    description: Option<String>,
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

    fn hero(&self, h: Hero, actions: Vec<AnyElement>) -> AnyElement {
        div()
            .flex_none()
            .relative()
            .px(px(28.0))
            .pt(px(28.0))
            .pb(px(18.0))
            .bg(linear_gradient(
                180.0,
                linear_color_stop(c(HOVER).opacity(0.9), 0.0),
                linear_color_stop(c(PANEL).opacity(0.0), 1.0),
            ))
            .flex()
            .items_end()
            .gap(px(24.0))
            .child(div().rounded(rx(14.0)).shadow(soft_shadow()).child(h.art))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(tiny(h.kicker))
                    .child(
                        div()
                            .text_size(tx(34.0))
                            .line_height(tx(40.0))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(c(TEXT))
                            .line_clamp(2)
                            .child(h.title),
                    )
                    .child(div().text_size(tx(13.5)).text_color(c(DIM)).child(h.sub))
                    .children(h.description.map(|d| {
                        div()
                            .text_size(tx(13.0))
                            .text_color(c(MUTE))
                            .line_clamp(2)
                            .child(d)
                    }))
                    .child(div().mt(px(8.0)).flex().gap(px(8.0)).children(actions)),
            )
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
        let synced = crate::likes::synced_text(st.account.signed_in, st.likes_page.spotify_connected);
        let actions = self.play_buttons("lk", ListSrc::Likes, cx);
        let hero = self.hero(
            Hero {
                art: liked_art(150.0, 14.0),
                kicker: "Playlist".into(),
                title: "Liked Songs".into(),
                sub: format!(
                    "{} · {} · {}",
                    plural(n, "song", "songs"),
                    fmt_total(total),
                    synced
                ),
                description: None,
            },
            actions,
        );
        let body = if n == 0 {
            empty_state(IconName::Heart, "No liked songs yet", Some("Tap the heart on any song.".into()))
        } else {
            self.track_list(ListSrc::Likes, RowOpts { hide_fav: true, like_badges: true }, cx)
        };
        div().size_full().flex().flex_col().child(hero).child(body).into_any_element()
    }

    pub(super) fn page_view(&mut self, key: PageKey, _lay: Layout, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let page = match st.pages.get(&key) {
            Some(Load::Ready(p)) => p.clone(),
            Some(other) => return Self::loading_state(other).unwrap_or_else(|| div().into_any_element()),
            None => return super::widgets::centered_spinner("page-spin"),
        };
        let src = ListSrc::Page(key.clone());
        let total: u64 = page.tracks.iter().map(|t| t.duration_ms).sum();
        let n = page.tracks.len();
        let mut actions = self.play_buttons("pg", src.clone(), cx);
        let local = page.card.kind == PlaylistKind::Local;
        let more_cell = self.cell("pg-more");
        let (pid, pname, tracks) = (page.card.id.clone(), page.card.title.clone(), page.tracks.clone());
        actions.push(
            self.button("pg-more", Some(IconName::Ellipsis), None, Kind::Raised, 34.0, cx)
                .child(super::widgets::probe(&more_cell))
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
        let art = match page.card.kind {
            PlaylistKind::Liked => liked_art(150.0, 14.0),
            _ => cover(page.card.artwork.as_deref(), 150.0, 14.0),
        };
        let hero = self.hero(
            Hero {
                art,
                kicker: page.kicker.clone(),
                title: page.card.title.clone(),
                sub: [page.card.subtitle.clone(), plural(n, "song", "songs"), fmt_total(total)]
                    .into_iter()
                    .filter(|p| !p.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                description: page.description.clone(),
            },
            actions,
        );
        let body = if n == 0 {
            empty_state(
                IconName::ListMusic,
                "This playlist is empty",
                Some("Add songs from their ⋯ menu: Add to playlist.".into()),
            )
        } else {
            self.track_list(src, RowOpts::default(), cx)
        };
        div().size_full().flex().flex_col().child(hero).child(body).into_any_element()
    }

    pub(super) fn artist_view(&mut self, id: &str, lay: Layout, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let a = match st.artists.get(id) {
            Some(Load::Ready(a)) => a.clone(),
            Some(other) => return Self::loading_state(other).unwrap_or_else(|| div().into_any_element()),
            None => return super::widgets::centered_spinner("artist-spin"),
        };
        let cw = lay.content_w();
        let src = ListSrc::ArtistPopular(id.to_string());
        let banner_h = (lay.body_h * 0.36).clamp(200.0, 300.0);

        // ---- hero: banner, name, followers
        let banner = div()
            .relative()
            .w_full()
            .h(px(banner_h))
            .overflow_hidden()
            .children(a.banner.as_deref().map(|b| {
                img(super::widgets::image_source(b))
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .opacity(0.7)
            }))
            .child(
                div().absolute().top_0().left_0().size_full().bg(linear_gradient(
                    180.0,
                    linear_color_stop(c(PANEL).opacity(0.1), 0.0),
                    linear_color_stop(c(PANEL), 1.0),
                )),
            )
            .child(
                div()
                    .absolute()
                    .left(px(28.0))
                    .right(px(28.0))
                    .bottom(px(18.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .when(a.verified, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(icon(IconName::BadgeCheck, 18.0, c(ACCENT)))
                                .child(div().text_size(tx(13.0)).font_weight(FontWeight::SEMIBOLD).child("Verified artist")),
                        )
                    })
                    .child(
                        div()
                            .text_size(tx((lay.main_w * 0.07).clamp(40.0, 72.0)))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(c(TEXT))
                            .truncate()
                            .child(a.artist.name.clone()),
                    )
                    .children(a.artist.followers.map(|f| {
                        div()
                            .text_size(tx(14.0))
                            .text_color(c(DIM))
                            .child(format!("{} followers", fmt_count(f)))
                    })),
            );

        // ---- action bar
        let (id1, id2) = (id.to_string(), id.to_string());
        let play = self
            .surface("ar-play", c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS), 28.0, cx)
            .size(px(56.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon(IconName::Play, 24.0, c(ON_ACCENT)))
            .on_click(cx.listener(move |this, _, _, cx| this.play_artist(&id1, false, cx)));
        let shuffle = self
            .icon_btn("ar-shuffle", IconName::Shuffle, 42.0, 20.0, false, cx)
            .tooltip(super::widgets::tip("Shuffle"))
            .on_click(cx.listener(move |this, _, _, cx| this.play_artist(&id2, true, cx)));
        let aid = id.to_string();
        let follow = self
            .button(
                "ar-follow",
                None,
                Some(if a.following { "Following" } else { "Follow" }.into()),
                if a.following { Kind::Raised } else { Kind::OnRaised },
                34.0,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let aid = aid.clone();
                this.state.update(cx, |s, cx| s.toggle_follow(&aid, cx))
            }));
        let seed = a.popular.first().cloned();
        let radio = self
            .icon_btn("ar-radio", IconName::Radio, 42.0, 20.0, false, cx)
            .tooltip(super::widgets::tip("Artist radio"))
            .on_click(cx.listener(move |this, _, w, cx| {
                if let Some(t) = seed.clone() {
                    this.run(Cmd::StartRadio(t), w, cx)
                }
            }));
        let bar = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(play)
            .child(shuffle)
            .child(follow)
            .child(radio);

        let mut out: Vec<AnyElement> = vec![bar.into_any_element()];
        let rows = self.track_rows(src, 5, RowOpts::default(), cx);
        let more = (a.popular.len() > 5).then(|| self.show_all("ar-all-popular", id, ArtCat::Popular, cx));
        out.push(self.section(
            "Popular",
            more,
            div().flex().flex_col().mx(px(-14.0)).children(rows).into_any_element(),
        ));
        let w = card_w(cw, per_row(cw, 140.0, 18.0), 18.0).min(172.0);
        if !a.albums.is_empty() {
            let cards: Vec<AnyElement> = a.albums.iter().map(|x| self.album_card(x, w, cx)).collect();
            let body = self.hrow("ar-albums", cards, 18.0);
            let more = self.show_all("ar-all-albums", id, ArtCat::Albums, cx);
            out.push(self.section("Albums", Some(more), body));
        }
        if !a.singles.is_empty() {
            let cards: Vec<AnyElement> = a.singles.iter().map(|x| self.album_card(x, w, cx)).collect();
            let body = self.hrow("ar-singles", cards, 18.0);
            let more = self.show_all("ar-all-singles", id, ArtCat::Singles, cx);
            out.push(self.section("Singles and EPs", Some(more), body));
        }
        if !a.playlists.is_empty() {
            let cards: Vec<AnyElement> = a.playlists.iter().map(|x| self.album_card(x, w, cx)).collect();
            let body = self.hrow("ar-playlists", cards, 18.0);
            let more = self.show_all("ar-all-playlists", id, ArtCat::Playlists, cx);
            out.push(self.section("Playlists", Some(more), body));
        }
        if !a.tracks.is_empty() {
            let rows = self.track_rows(ListSrc::ArtistTracks(id.to_string()), 5, RowOpts::default(), cx);
            let total = (a.track_count as usize).max(a.tracks.len());
            let more = self.show_all("ar-all-tracks", id, ArtCat::Tracks, cx);
            out.push(self.section(
                &format!("All tracks · {total}"),
                Some(more),
                div().flex().flex_col().mx(px(-14.0)).children(rows).into_any_element(),
            ));
        }
        if !a.related.is_empty() {
            let cards: Vec<AnyElement> = a.related.iter().map(|x| self.artist_card(x, 132.0, cx)).collect();
            let body = self.hrow("ar-related", cards, 18.0);
            let more = self.show_all("ar-all-related", id, ArtCat::Related, cx);
            out.push(self.section("Fans also like", Some(more), body));
        }
        if let Some(bio) = &a.bio {
            out.push(self.section(
                "About",
                None,
                div()
                    .p(px(20.0))
                    .rounded(rx(16.0))
                    .bg(c(RAISED))
                    .flex()
                    .gap(px(18.0))
                    .child(super::widgets::avatar(a.artist.avatar.as_deref(), 72.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(tx(14.0))
                            .line_height(tx(21.0))
                            .text_color(c(DIM))
                            .child(bio.clone()),
                    )
                    .into_any_element(),
            ));
        }

        // The banner scrolls with the page: pad it out of the page's padding.
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id("artist")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.page_scroll)
                    .child(banner)
                    .child(
                        div()
                            .px(px(28.0))
                            .pt(px(8.0))
                            .pb(px(32.0))
                            .flex()
                            .flex_col()
                            .gap(px(28.0))
                            .children(out),
                    ),
            )
            .child(super::widgets::scrollbar(&self.page_scroll))
            .into_any_element()
    }
}
