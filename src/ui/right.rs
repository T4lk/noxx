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

/// The right panel's content swap (lyrics ↔ up next ↔ queue): a short fade
/// and rise, replayed when `epoch` changes.
fn swap_in(d: Div, epoch: u64) -> AnyElement {
    d.with_animation(("rp-swap", epoch), crate::motion::anim(crate::motion::FADE_MS), |d, t| {
        d.opacity(t).mt(px(6.0 * (1.0 - t)))
    })
    .into_any_element()
}

impl NoxxApp {
    /// One upcoming song (44 px): drag to reorder, click to play, × to remove.
    pub fn queue_row(&mut self, t: &TrackRow, ix: usize, removable: bool, cx: &mut Context<Self>) -> AnyElement {
        let tm = t.clone();
        let drag = QueueDrag { ix, track: t.clone() };
        let group: SharedString = "q-row".into();
        let x_btn = removable.then(|| {
            self.surface(format!("q-x-{ix}"), c(HOVER).opacity(0.0), c(HOVER), c(HIGHEST), 7.0, cx)
                .size(px(26.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(IconName::X, 14.0, c(DIM)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.run(Cmd::RemoveUpcoming(ix), w, cx)
                }))
        });
        self.surface(format!("q-{ix}"), c(RAISED).opacity(0.0), c(RAISED), c(HIGHEST), 9.0, cx)
            .group(group.clone())
            .h(px(46.0))
            .w_full()
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .cursor_pointer()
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
            .when_some(x_btn, |d, x| {
                d.child(div().invisible().group_hover(group.clone(), |s| s.visible()).child(x))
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
    fn np_head(&mut self, inner_w: f32, small: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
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
                .child(div().relative().child(cover(t.artwork.as_deref(), 52.0, 9.0)).child(super::widgets::probe(&self.cell("rp-cover"))))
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
                    .relative()
                    .child(super::widgets::probe(&self.cell("rp-cover")))
                    .cursor_pointer()
                    .when(!shaped, |d| d.rounded(rx(12.0)).shadow(super::widgets::soft_shadow()))
                    .child(if shaped {
                        self.np_cover("rp", t.artwork.as_deref(), inner_w.min(super::covers::NP_COVER_MAX), window, cx)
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
        // app.js:2685-2700 `#rp-banner`: the whole panel (inset 0), baked at the panel's
        // shape with the fade (glow.rs), drawn at the banner opacity, under
        // style.css:208-214's `::after` wash (surface 15 % → 55 % at 45 % → 75 %).
        let bg = banner.map(|b| {
            let p = &self.state.read(cx).prefs;
            let alpha = (p.banner_opacity / 100.0).clamp(0.0, 1.0);
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(img(b).size_full().object_fit(ObjectFit::Fill).opacity(alpha).rounded(rx(CARD_R)))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        // Only the top 45 %: the second wash takes over from there, so
                        // the two never stack (that stacking drew a hard line at 45 %).
                        .h(relative(0.45))
                        .rounded_t(rx(CARD_R))
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(c(PANEL).opacity(0.15), 0.0),
                            linear_color_stop(c(PANEL).opacity(0.55), 1.0),
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .top(relative(0.45))
                        .left_0()
                        .w_full()
                        .h(relative(0.55))
                        .rounded_b(rx(CARD_R))
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(c(PANEL).opacity(0.55), 0.0),
                            linear_color_stop(c(PANEL).opacity(0.75), 1.0),
                        )),
                )
        });
        // The now-playing glow orbs behind the cover (nowplaying.js:453-536), in the
        // Now playing and Lyrics views.
        let host = self.cell("rp-host");
        let orbs = if matches!(mode, RightMode::NowPlaying | RightMode::Lyrics) {
            let (hb, cb) = (host.get(), self.cell("rp-cover").get());
            let (hw, hh) = (f32::from(hb.size.width), f32::from(hb.size.height));
            let rect = (
                f32::from(cb.origin.x - hb.origin.x),
                f32::from(cb.origin.y - hb.origin.y),
                f32::from(cb.size.width),
                f32::from(cb.size.height),
            );
            if hw > 0.0 && rect.2 > 0.0 { self.orb_layer("rail", hw, hh, rect, window, cx) } else { None }
        } else {
            None
        };
        let body: AnyElement = match mode {
            RightMode::NowPlaying => {
                let tabs = self.rp_tabs(cx);
                let head = self.np_head(inner, false, window, cx);
                let (show_next, folded) = {
                    let p = &self.state.read(cx).prefs;
                    (p.np_show_next, p.np_next_folded)
                };
                // Fold / unfold: the list fades and slides (≤150 ms); folding keeps
                // it on screen while it fades out.
                let now = std::time::Instant::now();
                let mut changed = false;
                let fold_gen = match self.next_fold {
                    Some((f, _, g)) if f == folded => g,
                    Some((_, _, g)) => {
                        self.next_fold = Some((folded, now, g + 1));
                        changed = true;
                        g + 1
                    }
                    None => {
                        self.next_fold = Some((folded, now - std::time::Duration::from_secs(1), 0));
                        0
                    }
                };
                let fold_ms = crate::motion::ui_ms(150);
                let since = self.next_fold.map(|(_, at, _)| now.saturating_duration_since(at)).unwrap_or_default();
                let leaving = folded && (since.as_millis() as u64) < fold_ms;
                if leaving && changed {
                    // One repaint once the fade is over takes the list away.
                    let left = std::time::Duration::from_millis(fold_ms + 5);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(left).await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                }
                let list_on = !folded || leaving;
                let up = if show_next && list_on { self.state.read(cx).player.upcoming(30) } else { Vec::new() };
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
                let mut col = div().flex_1().min_h_0().flex().flex_col().gap(px(14.0)).child(head);
                if show_next {
                    col = col.child(div().flex().child(fold_head));
                    if list_on {
                        let list = div()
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
                                .child(scrollbar(&self.right_scroll));
                        let list = if leaving {
                            list.with_animation(("rp-next-out", fold_gen), crate::motion::anim(fold_ms), |d, t| {
                                d.opacity(1.0 - t).mt(px(-6.0 * t))
                            })
                            .into_any_element()
                        } else {
                            list.with_animation(("rp-next-in", fold_gen), crate::motion::anim(150), |d, t| {
                                d.opacity(t).mt(px(-6.0 * (1.0 - t)))
                            })
                            .into_any_element()
                        };
                        col = col.child(list);
                    }
                }
                let epoch = self.right_gen;
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .p(px(12.0))
                    .gap(px(14.0))
                    .child(tabs)
                    .child(swap_in(col, epoch))
                    .into_any_element()
            }
            RightMode::Lyrics => {
                let tabs = self.rp_tabs(cx);
                let head = self.np_head(inner, true, window, cx);
                let lyrics = self.lyrics_panel(super::lyrics_view::LyricsSize::Panel, dt, window, cx);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .p(px(12.0))
                    .gap(px(10.0))
                    .child(tabs)
                    .child(swap_in(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(head)
                            .child(self.lyrics_bar(cx))
                            .child(div().flex_1().min_h_0().child(lyrics)),
                        self.right_gen,
                    ))
                    .into_any_element()
            }
            RightMode::Queue => {
                let q = self.queue_panel(cx);
                swap_in(div().size_full().child(q), self.right_gen)
            }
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
            .child(super::widgets::probe(&host))
            .children(bg)
            .children(orbs)
            .child(body)
            .into_any_element()
    }

    /// The panel toolbar's tabs (lyrics.js `.ly-tabs`): Lyrics | Up next, plus
    /// the queue and full-screen lyrics.
    fn rp_tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mode = self.right;
        // The accent thumb slides between Lyrics and Up next.
        let sel = match mode {
            RightMode::Lyrics => Some("rp-tab-ly"),
            RightMode::NowPlaying => Some("rp-tab-next"),
            RightMode::Queue => None,
        };
        let (thumb, grp) = self.group_pill("rp-tabs", sel, c(ACCENT), 15.0, crate::motion::Path::Slide, crate::motion::FADE_MS);
        let ly = self
            .seg_icon(&grp, "rp-tab-ly", IconName::MicVocal, mode == RightMode::Lyrics, cx)
            .tooltip(super::widgets::tip("Lyrics"))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.right != RightMode::Lyrics {
                    this.set_right(RightMode::Lyrics, cx)
                }
            }));
        let next = self
            .seg_icon(&grp, "rp-tab-next", IconName::ListMusic, mode == RightMode::NowPlaying, cx)
            .tooltip(super::widgets::tip("Up next"))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.right != RightMode::NowPlaying {
                    this.right_gen += 1;
                    this.right = RightMode::NowPlaying;
                }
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
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(3.0))
                    .rounded(rx(18.0))
                    .bg(c(GROUND).opacity(0.25))
                    .child(thumb)
                    .child(ly)
                    .child(next),
            )
            .child(div().flex_1())
            .child(queue)
            .when(mode != RightMode::Lyrics, |d| d.child(open))
            .into_any_element()
    }

    /// One option of an icon segmented control: clear when picked (the
    /// group's sliding thumb shows through), a fading hover otherwise.
    fn seg_icon(&mut self, grp: &str, key: &str, glyph: IconName, on: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let hovered = self.is_hover(key);
        let clear = c(PANEL).opacity(0.0);
        let fg = if on {
            c(ON_ACCENT)
        } else if hovered {
            c(TEXT)
        } else {
            c(DIM)
        };
        let probe = self.pill_probe(grp, key);
        self.surface(key.to_string(), clear, if on { clear } else { c(HOVER) }, if on { clear } else { c(HIGHEST) }, 15.0, cx)
            .child(probe)
            .size(px(30.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon(glyph, 15.0, fg))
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
