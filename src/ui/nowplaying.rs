//! The full now-playing page (nowplaying.js "Large" layout, widened to the
//! main panel): the cover over its blurred banner with the album glow, the
//! song, the controls, then lyrics (or "Up next") and the credits card.

use super::lyrics_view::LyricsSize;
use super::widgets::{cover, soft_shadow, tiny};
use super::{Cmd, Layout, NoxxApp};
use crate::assets::icon;
use crate::model::fmt_time;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

impl NoxxApp {
    pub(super) fn nowplaying_view(&mut self, lay: Layout, dt: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let Some(t) = st.player.current.clone() else {
            return super::widgets::empty_state(
                IconName::Music,
                "Nothing playing",
                Some("Pick a song anywhere to see it here.".into()),
            );
        };
        let p = st.prefs.clone();
        let liked = st.is_liked(&t.key);
        let pos = st.player.position_now();
        let dur = st.player.duration_ms;
        let radio = st.player.radio.clone();
        let shaped = p.np_cover == crate::model::NpCover::Shaped;

        // Two columns: cover + song + controls | lyrics or up next.
        let col_w = ((lay.main_w - 56.0 - 32.0) * 0.44).clamp(260.0, 460.0);
        let art = (lay.body_h - 230.0).clamp(180.0, col_w);

        let banner = self.glow.banner.clone().filter(|_| p.banners);
        let glow_on = p.np_glow && self.glow.image.is_some();
        let bg = banner.map(|b| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(img(b).size_full().object_fit(ObjectFit::Cover).opacity(0.35))
                .child(div().absolute().top_0().left_0().size_full().bg(linear_gradient(
                    180.0,
                    linear_color_stop(c(PANEL).opacity(0.2), 0.0),
                    linear_color_stop(c(PANEL), 0.92),
                )))
        });
        // The glow: the darkened, blurred cover spread behind the cover.
        let glow = self.glow.image.clone().filter(|_| glow_on).map(|g| {
            let k = p.np_glow_intensity / 100.0;
            div()
                .absolute()
                .left(px(-art * 0.15))
                .top(px(-art * 0.15))
                .size(px(art * 1.3))
                .rounded(rx(art))
                .overflow_hidden()
                .opacity(0.85 * k)
                .child(img(g).size_full().object_fit(ObjectFit::Fill))
        });

        let t_like = t.clone();
        let like = self
            .icon_btn("np-like", IconName::Heart, 38.0, 19.0, liked, cx)
            .tooltip(super::widgets::tip(if liked { "Remove from likes" } else { "Add to likes" }))
            .on_click(cx.listener(move |this, _, _, cx| {
                let t = t_like.clone();
                this.state.update(cx, |s, cx| s.toggle_like(&t, cx))
            }));
        let t_more = t.clone();
        let more = self
            .icon_btn("np-more", IconName::Ellipsis, 38.0, 19.0, false, cx)
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let p = ev.position();
                this.open_track_menu(&t_more, None, point(p.x, p.y - gpui_kit::px(330.0)), cx)
            }));
        let t_artist = t.clone();
        let left = div()
            .w(px(col_w))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.0))
            .child(
                div()
                    .relative()
                    .size(px(art))
                    .children(glow)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .when(!shaped, |d| d.rounded(rx(16.0)).shadow(soft_shadow()))
                            .child(if shaped {
                                self.shaped_cover(super::covers::Which::Np, t.artwork.as_deref(), art * 0.84, art, Some(super::covers::Ring::Wave))
                            } else {
                                cover(t.artwork.as_deref(), art, 16.0)
                            }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(like)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .w_full()
                                    .text_center()
                                    .truncate()
                                    .text_size(tx(22.0))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .child(t.title.clone()),
                            )
                            .child(
                                div()
                                    .id("np-artist")
                                    .truncate()
                                    .text_size(tx(14.5))
                                    .text_color(c(DIM))
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(c(TEXT)).underline())
                                    .child(t.artist.clone())
                                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::GoArtist(t_artist.clone()), w, cx))),
                            ),
                    )
                    .child(more),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().w(px(40.0)).text_size(tx(12.5)).text_color(c(DIM)).child(fmt_time(pos)))
                    .child(self.seek_bar("np-seek", None, cx))
                    .child(div().w(px(40.0)).flex().justify_end().text_size(tx(12.5)).text_color(c(DIM)).child(fmt_time(dur))),
            )
            .child(self.transport("np", 52.0, cx))
            .children(radio.map(|r| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(tx(12.5))
                    .text_color(c(DIM))
                    .child(icon(IconName::Radio, 14.0, c(DIM)))
                    .child(format!("{r} is on · the queue keeps filling itself"))
            }));

        // Right column: lyrics with their bar, then credits.
        let lyrics = self.lyrics_panel(LyricsSize::Page, dt, window, cx);
        let mut credits = div()
            .p(px(16.0))
            .rounded(rx(14.0))
            .bg(c(RAISED).opacity(0.8))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(tiny("Credits"))
            .child(div().text_size(tx(14.5)).font_weight(FontWeight::SEMIBOLD).child(t.artist.clone()))
            .child(div().text_size(tx(12.5)).text_color(c(DIM)).child("Main artist"));
        let info = [t.album.clone(), t.genre.clone(), Some(t.source.label().to_string())]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        credits = credits.child(div().text_size(tx(12.5)).text_color(c(MUTE)).child(info));
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.lyrics_bar(cx))
            .child(div().flex_1().min_h_0().child(lyrics))
            .when(p.np_show_credits, |d| d.child(credits));

        div()
            .size_full()
            .relative()
            .children(bg)
            .child(
                div()
                    .id("np-page")
                    .size_full()
                    .relative()
                    .px(px(28.0))
                    .py(px(24.0))
                    .flex()
                    .gap(px(32.0))
                    .child(div().h_full().flex().items_center().child(left))
                    .child(right),
            )
            .into_any_element()
    }
}
