//! The right panel: now playing (cover over its blurred banner, title,
//! "Up next"), lyrics, or the whole queue (drag to reorder, remove, menu).

use super::widgets::{DragGhost, cover, scrollbar, tiny};
use super::{Cmd, Layout, NoxxApp, RightMode};
use crate::assets::icon;
use crate::model::TrackRow;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// Drag payload for queue rows: the index into "upcoming".
#[derive(Clone)]
pub struct QueueDrag {
    pub ix: usize,
    pub track: TrackRow,
}

impl NoxxApp {
    /// One upcoming song (44 px): drag to reorder, click to play, × to remove.
    pub fn queue_row(&mut self, t: &TrackRow, ix: usize, removable: bool, cx: &mut Context<Self>) -> AnyElement {
        let tm = t.clone();
        let drag = QueueDrag { ix, track: t.clone() };
        let group: SharedString = "q-row".into();
        div()
            .id(SharedString::from(format!("q-{ix}")))
            .group(group.clone())
            .h(px(46.0))
            .w_full()
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(rx(9.0))
            .cursor_pointer()
            .hover(|s| s.bg(c(RAISED)))
            .on_drag(drag, |d: &QueueDrag, _offset, _w, cx| {
                cx.new(|_| DragGhost {
                    title: d.track.title.clone().into(),
                    artist: d.track.artist.clone().into(),
                    artwork: d.track.artwork.clone(),
                })
            })
            .drag_over::<QueueDrag>(|s, _, _, _| s.bg(c(HOVER)))
            .on_drop(cx.listener(move |this, d: &QueueDrag, _, cx| {
                let from = d.ix;
                this.state.update(cx, |s, cx| s.move_upcoming(from, ix, cx));
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.state.update(cx, |s, cx| s.play_upcoming(ix, cx))))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_track_menu(&tm, Some(ix), ev.position, cx)),
            )
            .child(cover(t.artwork.as_deref(), 34.0, 6.0))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(tx(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t.title.clone()),
                    )
                    .child(
                        div().flex().child(
                            self.artist_link(SharedString::from(format!("q-a-{ix}")), t, cx)
                                .text_size(tx(12.0))
                                .text_color(c(DIM)),
                        ),
                    ),
            )
            .when(removable, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("q-x-{ix}")))
                        .size(px(26.0))
                        .flex_none()
                        .rounded(rx(7.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .invisible()
                        .group_hover(group.clone(), |s| s.visible())
                        .hover(|s| s.bg(c(HOVER)))
                        .child(icon(IconName::X, 14.0, c(DIM)))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            cx.stop_propagation();
                            this.run(Cmd::RemoveUpcoming(ix), w, cx)
                        })),
                )
                .child(
                    div()
                        .invisible()
                        .group_hover(group, |s| s.visible())
                        .child(icon(IconName::GripVertical, 14.0, c(MUTE))),
                )
            })
            .into_any_element()
    }

    /// Cover + title + artist, centred (the panel's now-playing head).
    fn np_head(&mut self, inner_w: f32, small: bool, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let cur = st.player.current.clone();
        let Some(t) = cur else {
            return div()
                .w_full()
                .h(px(inner_w))
                .rounded(rx(12.0))
                .bg(c(RAISED))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(icon(IconName::Music, 36.0, c(MUTE)))
                .child(div().text_size(tx(13.5)).text_color(c(DIM)).child("Nothing playing"))
                .into_any_element();
        };
        if small {
            return div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(cover(t.artwork.as_deref(), 52.0, 9.0))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(div().flex().child(self.title_link("rp-title-s", &t, cx).text_size(tx(15.5)).font_weight(FontWeight::EXTRA_BOLD)))
                        .child(div().flex().child(self.artist_link("rp-artist-s", &t, cx).text_size(tx(13.0)).text_color(c(DIM)))),
                )
                .into_any_element();
        }
        let shaped = st.prefs.np_cover == crate::model::NpCover::Shaped;
        let info = [t.genre.clone(), Some(t.source.label().to_string())]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .id("rp-cover")
                    .cursor_pointer()
                    .when(!shaped, |d| d.rounded(rx(12.0)).shadow(super::widgets::soft_shadow()))
                    .child(if shaped {
                        self.shaped_cover(super::covers::Which::Np, t.artwork.as_deref(), inner_w * 0.84, inner_w, Some(super::covers::Ring::Wave))
                    } else {
                        cover(t.artwork.as_deref(), inner_w, 12.0)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_now_playing(cx))),
            )
            .child(
                div().mt(px(14.0)).w_full().flex().justify_center().child(
                    self.title_link("rp-title", &t, cx)
                        .text_size(tx(19.0))
                        .font_weight(FontWeight::EXTRA_BOLD),
                ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(self.artist_link("rp-artist", &t, cx).text_size(tx(13.5)).text_color(c(DIM))),
            )
            .child(div().w_full().truncate().text_center().text_size(tx(11.5)).text_color(c(MUTE)).child(info))
            .into_any_element()
    }

    pub(super) fn right_panel(&mut self, lay: Layout, dt: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let w = lay.right_w;
        let inner = w - 24.0;
        let mode = self.right;
        let banner = self
            .glow
            .banner
            .clone()
            .filter(|_| {
                let p = &self.state.read(cx).prefs;
                p.banners && p.track_banners && self.state.read(cx).player.current.is_some()
            });
        let bg = banner.map(|b| {
            let p = &self.state.read(cx).prefs;
            let fade = p.banner_fade / 100.0;
            let (fit, alpha) = (super::glow::object_fit(p.banner_fit), 0.55 * (p.banner_opacity / 100.0).clamp(0.0, 1.0));
            let h = (w * 1.6).max(200.0);
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(w))
                .h(px(h))
                .child(img(b).size_full().object_fit(fit).opacity(alpha))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(c(PANEL).opacity(0.15), 0.0),
                            linear_color_stop(c(PANEL).opacity(0.0), (fade * 1.8).clamp(0.4, 1.0)),
                        )),
                )
        });
        let body: AnyElement = match mode {
            RightMode::NowPlaying => {
                let tabs = self.rp_tabs(cx);
                let head = self.np_head(inner, false, cx);
                let (show_next, folded) = {
                    let p = &self.state.read(cx).prefs;
                    (p.np_show_next, p.np_next_folded)
                };
                let up = if show_next && !folded { self.state.read(cx).player.upcoming(30) } else { Vec::new() };
                let rows: Vec<AnyElement> = up.iter().enumerate().map(|(i, t)| self.queue_row(t, i, false, cx)).collect();
                let empty = rows.is_empty();
                // nowplaying.js: click the heading to fold "Up next" (remembered);
                // the chevron turns in 150 ms.
                let fold_head = self
                    .surface("rp-next-fold", c(PANEL).opacity(0.0), c(HOVER), c(HIGHEST), 6.0, cx)
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .py(px(2.0))
                    .cursor_pointer()
                    .tooltip(super::widgets::tip("Fold or unfold up next"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.run(Cmd::Prefs(std::rc::Rc::new(|p| p.np_next_folded = !p.np_next_folded)), w, cx)
                    }))
                    .child(div().text_size(tx(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(c(MUTE)).child("Up next"))
                    .child(
                        icon(IconName::ChevronDown, 12.0, c(MUTE)).with_animation(
                            ("rp-next-chev", folded as u64),
                            crate::motion::anim(150),
                            move |s, t| {
                                // Unfolded points down; folded turns a quarter to the right-pointing chevron.
                                let k = if folded { t } else { 1.0 - t };
                                s.with_transformation(Transformation::rotate(radians(-std::f32::consts::FRAC_PI_2 * k)))
                            },
                        ),
                    );
                let mut col = div().size_full().flex().flex_col().p(px(12.0)).gap(px(14.0)).child(tabs).child(head);
                if show_next {
                    col = col.child(div().flex().child(fold_head));
                    if !folded {
                        col = col.child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .relative()
                                .child(
                                    div()
                                        .id("upnext")
                                        .size_full()
                                        .overflow_y_scroll()
                                        .track_scroll(&self.right_scroll)
                                        .children(rows)
                                        .when(empty, |d| d.child(div().px(px(6.0)).text_size(tx(13.0)).text_color(c(MUTE)).child("Nothing queued"))),
                                )
                                .child(scrollbar(&self.right_scroll)),
                        );
                    }
                }
                col.into_any_element()
            }
            RightMode::Lyrics => {
                let tabs = self.rp_tabs(cx);
                let head = self.np_head(inner, true, cx);
                let lyrics = self.lyrics_panel(super::lyrics_view::LyricsSize::Panel, dt, window, cx);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .p(px(12.0))
                    .gap(px(10.0))
                    .child(tabs)
                    .child(head)
                    .child(self.lyrics_bar(cx))
                    .child(div().flex_1().min_h_0().child(lyrics))
                    .into_any_element()
            }
            RightMode::Queue => self.queue_panel(cx),
        };
        div()
            .id("right")
            .w(px(w))
            .flex_none()
            .h_full()
            .relative()
            .rounded(rx(CARD_R))
            .bg(c(PANEL))
            .overflow_hidden()
            .children(bg)
            .child(body)
            .into_any_element()
    }

    /// The panel toolbar's tabs (lyrics.js `.ly-tabs`): Lyrics | Up next, plus
    /// the queue and full-screen lyrics.
    fn rp_tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mode = self.right;
        let ly = self
            .icon_btn("rp-tab-ly", IconName::MicVocal, 30.0, 15.0, mode == RightMode::Lyrics, cx)
            .rounded(rx(15.0))
            .tooltip(super::widgets::tip("Lyrics"))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.right != RightMode::Lyrics {
                    this.set_right(RightMode::Lyrics, cx)
                }
            }));
        let next = self
            .icon_btn("rp-tab-next", IconName::ListMusic, 30.0, 15.0, mode == RightMode::NowPlaying, cx)
            .rounded(rx(15.0))
            .tooltip(super::widgets::tip("Up next"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.right = RightMode::NowPlaying;
                cx.notify();
            }));
        let queue = self
            .icon_btn("rp-queue", IconName::ListEnd, 30.0, 15.0, false, cx)
            .tooltip(super::widgets::tip("Open queue"))
            .on_click(cx.listener(|this, _, _, cx| this.set_right(RightMode::Queue, cx)));
        let open = self
            .icon_btn("rp-tv", IconName::Expand, 30.0, 15.0, false, cx)
            .tooltip(super::widgets::tip("Full-screen lyrics (F)"))
            .on_click(cx.listener(|this, _, window, cx| this.set_tv(true, window, cx)));
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(div().flex().items_center().gap(px(2.0)).p(px(3.0)).rounded(rx(18.0)).bg(c(GROUND).opacity(0.25)).child(ly).child(next))
            .child(div().flex_1())
            .child(queue)
            .when(mode != RightMode::Lyrics, |d| d.child(open))
            .into_any_element()
    }

    fn queue_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let cur = st.player.current.clone();
        let user_n = st.player.user_queue.len();
        let up = st.player.upcoming(300);
        let radio = st.player.radio.clone();
        let mut col = div().flex().flex_col().gap(px(2.0));
        col = col.child(div().px(px(6.0)).pb(px(6.0)).child(tiny("Now playing")));
        if let Some(t) = &cur {
            col = col.child(
                div()
                    .h(px(46.0))
                    .px(px(6.0))
                    .rounded(rx(9.0))
                    .bg(c(RAISED))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(cover(t.artwork.as_deref(), 34.0, 6.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(div().truncate().text_size(tx(14.0)).font_weight(FontWeight::SEMIBOLD).child(t.title.clone()))
                            .child(div().flex().child(self.artist_link("q-cur-a", t, cx).text_size(tx(12.0)).text_color(c(DIM)))),
                    )
                    .child(icon(IconName::AudioLines, 15.0, c(ACCENT))),
            );
        }
        if user_n > 0 {
            let clear = self
                .surface("q-clear", c(PANEL).opacity(0.0), c(HOVER), c(HIGHEST), 7.0, cx)
                .px(px(8.0))
                .py(px(2.0))
                .cursor_pointer()
                .text_size(tx(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(DIM))
                .child("Clear")
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.clear_user_queue(cx))));
            col = col.child(
                div()
                    .mt(px(14.0))
                    .px(px(6.0))
                    .pb(px(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(tiny("Next in queue"))
                    .child(clear),
            );
        }
        for (i, t) in up.iter().enumerate() {
            if i == user_n {
                let label = match &radio {
                    Some(r) => format!("Next up · {r}"),
                    None => "Next up".to_string(),
                };
                col = col.child(div().mt(px(14.0)).px(px(6.0)).pb(px(6.0)).child(tiny(label)));
            }
            col = col.child(self.queue_row(t, i, true, cx));
        }
        if up.is_empty() {
            col = col.child(div().mt(px(14.0)).px(px(6.0)).text_size(tx(13.0)).text_color(c(MUTE)).child("Nothing queued"));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(12.0))
            .gap(px(10.0))
            .child(
                div()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(tx(18.0)).font_weight(FontWeight::EXTRA_BOLD).child("Queue"))
                    .child(
                        self.icon_btn("queue-close", IconName::X, 30.0, 15.0, false, cx)
                            .tooltip(super::widgets::tip("Back to now playing"))
                            .on_click(cx.listener(|this, _, _, cx| this.set_right(RightMode::Queue, cx))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(div().id("queue").size_full().overflow_y_scroll().track_scroll(&self.right_scroll).child(col))
                    .child(scrollbar(&self.right_scroll)),
            )
            .into_any_element()
    }
}
