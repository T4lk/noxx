//! The right panel: now playing (cover over its blurred banner, title,
//! "Up next"), lyrics, or the whole queue (drag to reorder, remove, menu).
//! Expressive look: a pill switch on top, sections as tiles with a turning
//! shape badge, rows as round hover pills that rise in when they appear.

use super::expressive::{CLOVER_4, COOKIE_9, COOKIE_12, FLOWER, SUNNY, TILE_R, enter, shape_badge};
use super::widgets::{DragGhost, Fill, Round, cover, scrollbar};
use super::{Cmd, Layout, NoxxApp, RightMode};
use crate::assets::icon;
use crate::model::{TrackRow, fmt_total};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Drag payload for queue rows: the index into "upcoming".
#[derive(Clone)]
pub struct QueueDrag {
    pub ix: usize,
    pub track: TrackRow,
}

/// A queue row being dragged by its grip on a touch screen: the row, how far the
/// finger has moved (UI px) and the row it would land on.
#[derive(Clone, Copy)]
struct Reorder {
    from: usize,
    dy: f32,
    to: usize,
}

thread_local! {
    static REORDER: std::cell::Cell<Option<Reorder>> = const { std::cell::Cell::new(None) };
}

/// Queue rows: height, cover side and the hover pill's radius.
const ROW_H: f32 = 54.0;
const ROW_COVER: f32 = 40.0;
const ROW_R: f32 = 16.0;
/// The header's round mode buttons.
const TAB: f32 = 34.0;

/// The right panel's content swap (lyrics ↔ up next ↔ queue): a short fade
/// and rise, replayed when `epoch` changes.
fn swap_in(d: Div, epoch: u64) -> AnyElement {
    d.with_animation(("rp-swap", epoch), crate::motion::anim(crate::motion::FADE_MS), |d, t| {
        d.opacity(t).mt(px(6.0 * (1.0 - t)))
    })
    .into_any_element()
}

/// A tonal tile (a section of the panel): see-through enough for the banner.
fn tile_bg() -> Div {
    div().rounded(rx(TILE_R)).bg(c(TEXT).opacity(0.045))
}

/// A tile's head: the shape badge, a light title and a caption.
fn tile_head(badge: AnyElement, title: &str, sub: String) -> Div {
    div()
        .min_w_0()
        .flex_1()
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(badge)
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().text_size(tx(17.0)).line_height(tx(21.0)).text_color(c(TEXT)).child(title.to_string()))
                .when(!sub.is_empty(), |d| d.child(div().truncate().text_size(tx(12.0)).text_color(c(DIM)).child(sub))),
        )
}

/// "12 songs · 48 min" for a list.
fn caption(rows: &[TrackRow], more: bool) -> String {
    let n = rows.len();
    if n == 0 {
        return "Nothing queued".into();
    }
    let ms: u64 = rows.iter().map(|t| t.duration_ms).sum();
    let plus = if more { "+" } else { "" };
    let songs = if n == 1 { "1 song".to_string() } else { format!("{n}{plus} songs") };
    if ms >= 60_000 { format!("{songs} · {}{plus}", fmt_total(ms)) } else { songs }
}

/// Entrance ids for a list's rows: stable per song (its key and how many
/// times it came before), so a row only rises in when it is new to the list
/// and a reorder or the next song never replays the others.
fn row_ids(prefix: u64, rows: &[TrackRow]) -> Vec<u64> {
    let mut seen: HashMap<&str, u64> = HashMap::new();
    rows.iter()
        .map(|t| {
            let n = seen.entry(t.key.as_str()).or_insert(0);
            let mut h = DefaultHasher::new();
            (prefix, t.key.as_str(), *n).hash(&mut h);
            *n += 1;
            h.finish()
        })
        .collect()
}

/// The panel's round buttons: tonal (or clear) at rest, accent-filled when `on`.
fn rp_round(size: f32, tonal: bool, on: bool) -> Round {
    Round::new(size, (size * 0.44).round()).fill(Fill::wash(if tonal { 0.07 } else { 0.0 }, 0.13, 0.19)).on(on)
}

impl NoxxApp {
    /// One upcoming song: drag to reorder, click to play, × to remove; a
    /// round pill on hover. `touch` (compact): a menu button and a grip to drag it by
    /// instead (the list's own scrolling keeps the rest of the row), and a swipe left
    /// removes it.
    pub fn queue_row(&mut self, t: &TrackRow, ix: usize, removable: bool, touch: bool, cx: &mut Context<Self>) -> AnyElement {
        let tm = t.clone();
        let tmore = t.clone();
        let drag = QueueDrag { ix, track: t.clone() };
        let group: SharedString = "q-row".into();
        let x_btn = (removable && !touch).then(|| {
            self.round_btn(format!("q-x-{ix}"), IconName::X, rp_round(28.0, false, false), cx)
                .tooltip(super::widgets::tip("Remove from queue"))
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.run(Cmd::RemoveUpcoming(ix), w, cx)
                }))
        });
        let more = touch.then(|| {
            self.round_btn(format!("q-more-{ix}"), IconName::Ellipsis, rp_round(40.0, false, false), cx)
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_track_menu(&tmore, Some(ix), ev.position(), cx)
                }))
        });
        // Touch reordering: this row lifted and following the finger, or where it lands.
        let lift = REORDER.get().filter(|r| r.from == ix).map(|r| r.dy);
        let target = REORDER.get().is_some_and(|r| r.to == ix && r.from != ix);
        let grip = touch.then(|| {
            div()
                .relative()
                .size(px(40.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(IconName::GripVertical, 18.0, c(DIM)))
                .child(super::touch::touch_pan(format!("q-grip-{ix}"), move |this, moved, done, cx| this.queue_reorder(ix, moved, done, cx), cx))
        });
        let clear = c(TEXT).opacity(0.0);
        let row = self
            .surface(format!("q-{ix}"), clear, c(TEXT).opacity(0.07), c(TEXT).opacity(0.12), ROW_R, cx)
            .group(group.clone())
            .h(px(ROW_H))
            .w_full()
            .pl(px(7.0))
            .pr(px(6.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .when(!touch, |d| {
                d.on_drag(drag, |d: &QueueDrag, _offset, _w, cx| {
                    cx.new(|_| DragGhost {
                        title: d.track.title.clone().into(),
                        artist: d.track.artist.clone().into(),
                        artwork: d.track.artwork.clone(),
                    })
                })
            })
            .drag_over::<QueueDrag>(|s, _, _, _| s.bg(c(ACCENT).opacity(0.14)))
            .on_drop(cx.listener(move |this, d: &QueueDrag, _, cx| {
                let from = d.ix;
                this.state.update(cx, |s, cx| s.move_upcoming(from, ix, cx));
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.state.update(cx, |s, cx| s.play_upcoming(ix, cx))))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_track_menu(&tm, Some(ix), ev.position, cx)),
            )
            // Where a touch drag lands: the same wash as a mouse drag's.
            .when(target, |d| d.bg(c(ACCENT).opacity(0.14)))
            .child(cover(t.artwork.as_deref(), ROW_COVER, 12.0))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(tx(14.0))
                            .font_weight(FontWeight::MEDIUM)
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
            .map(|d| {
                if touch {
                    return d.children(more).children(grip);
                }
                d.when_some(x_btn, |d, x| {
                    // Only on hover, so titles get the whole width otherwise.
                    d.child(
                        div()
                            .hidden()
                            .group_hover(group, |s| s.flex())
                            .flex_none()
                            .items_center()
                            .gap(px(2.0))
                            .child(x)
                            .child(icon(IconName::GripVertical, 14.0, c(MUTE))),
                    )
                })
            });
        if !touch {
            return row.into_any_element();
        }
        // Swiped left, the row uncovers the red "remove" under it; past 40% of its width
        // (or flung) it goes. Lifted (dragged by its grip), it floats over the list.
        let key = format!("q-swipe-{ix}");
        let dx = self.swipe_at(&key).min(0.0);
        let cell = self.cell(&format!("q-cell-{ix}"));
        let w_cell = cell.clone();
        let swipe = removable.then(|| {
            let key = key.clone();
            super::touch::swipe(
                key.clone(),
                super::touch::Axis::X,
                |this, _, _| REORDER.get().is_none() && this.drag.is_none(),
                move |this, r, _, cx| {
                    let w = f32::from(w_cell.get().size.width) / scale().max(0.01);
                    if w > 0.0 && r.past(-1.0, w * 0.4, 1000.0) {
                        this.swipe_then(&key, -w, 160, cx, move |this, cx| this.state.update(cx, |s, cx| s.remove_upcoming(ix, cx)));
                    } else {
                        super::touch::settle_swipe(&key, 0.0, 200);
                    }
                },
                cx,
            )
        });
        let under = (dx < 0.0).then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(rx(ROW_R))
                .bg(c(DANGER))
                .flex()
                .items_center()
                .justify_end()
                .pr(px(20.0))
                .child(icon(IconName::Trash, 20.0, c(ON_ACCENT)))
        });
        let row = div()
            .relative()
            .left(px(dx))
            .when_some(lift, |d, dy| d.top(px(dy)).rounded(rx(ROW_R)).bg(c(RAISED)).shadow(super::widgets::soft_shadow()))
            .child(row);
        let el = div()
            .relative()
            .w_full()
            .child(super::widgets::probe(&cell))
            .children(under)
            .child(row)
            .children(swipe);
        // Drawn after the rest of the list, so the lifted row stays on top of it.
        if lift.is_some() { deferred(el).with_priority(1).into_any_element() } else { el.into_any_element() }
    }

    /// A queue row's grip moved by `moved` (finger travel; `done` on release): the row
    /// follows, the row it would land on lights up, and the release moves it there.
    fn queue_reorder(&mut self, ix: usize, moved: Point<Pixels>, done: bool, cx: &mut Context<Self>) {
        let k = scale().max(0.01);
        let dy = f32::from(moved.y) / k;
        let from = self.cell(&format!("q-cell-{ix}")).get();
        let mid = f32::from(from.origin.y) + f32::from(from.size.height) / 2.0 + f32::from(moved.y);
        // The upcoming rows drawn (the queue view shows at most 300).
        let n = self.state.read(cx).player.upcoming_len().min(300);
        let to = (0..n)
            .filter_map(|j| {
                let b = self.cells.get(format!("q-cell-{j}").as_str())?.get();
                (f32::from(b.size.height) > 0.0).then(|| (j, (f32::from(b.origin.y) + f32::from(b.size.height) / 2.0 - mid).abs()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(j, _)| j)
            .unwrap_or(ix);
        if done {
            REORDER.set(None);
            if to != ix {
                crate::system::haptic::tick(crate::system::haptic::HapticKind::Confirm);
                self.state.update(cx, |s, cx| s.move_upcoming(ix, to, cx));
            }
        } else {
            REORDER.set(Some(Reorder { from: ix, dy, to }));
        }
        cx.notify();
    }

    /// The song playing now as a queue row: a tonal accent pill.
    fn playing_row(&mut self, t: &TrackRow, cx: &mut Context<Self>) -> AnyElement {
        let tm = t.clone();
        let playing = self.state.read(cx).player.playing;
        div()
            .id("q-cur")
            .h(px(ROW_H + 6.0))
            .w_full()
            .pl(px(10.0))
            .pr(px(14.0))
            .rounded(rx((ROW_H + 6.0) / 2.0))
            .bg(c(ACCENT).opacity(0.16))
            .flex()
            .items_center()
            .gap(px(12.0))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_track_menu(&tm, None, ev.position, cx)),
            )
            .child(cover(t.artwork.as_deref(), ROW_COVER, ROW_COVER / 2.0))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(div().truncate().text_size(tx(14.0)).font_weight(FontWeight::MEDIUM).child(t.title.clone()))
                    .child(div().flex().child(self.artist_link("q-cur-a", t, cx).text_size(tx(12.0)).text_color(c(DIM)))),
            )
            .child(icon(if playing { IconName::AudioLines } else { IconName::Pause }, 16.0, c(ACCENT)))
            .into_any_element()
    }

    /// Like and the song menu, as round tonal buttons.
    fn np_like(&mut self, key: &str, t: &TrackRow, size: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let liked = self.state.read(cx).is_liked(&t.key);
        let tl = t.clone();
        self.round_btn(key, IconName::Heart, rp_round(size, true, liked), cx)
            .tooltip(super::widgets::tip(if liked { "Remove from likes" } else { "Add to likes" }))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let t = tl.clone();
                this.state.update(cx, |s, cx| s.toggle_like(&t, cx))
            }))
    }

    fn np_more(&mut self, key: &str, t: &TrackRow, size: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let tm = t.clone();
        self.round_btn(key, IconName::Ellipsis, rp_round(size, true, false), cx)
            .tooltip(super::widgets::tip("More"))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.open_track_menu(&tm, None, ev.position(), cx)
            }))
    }

    /// Cover + title + artist, centred (the panel's now-playing head).
    fn np_head(&mut self, inner_w: f32, small: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let cur = st.player.current.clone();
        let Some(t) = cur else {
            return tile_bg()
                .w_full()
                .h(px(if small { 96.0 } else { inner_w }))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.0))
                .child(shape_badge("rp-empty-badge", COOKIE_12, FLOWER, if small { 44.0 } else { 72.0 }, c(TEXT).opacity(0.1), IconName::Music, c(DIM), if small { 20.0 } else { 30.0 }))
                .child(div().text_size(tx(15.0)).text_color(c(DIM)).child("Nothing playing"))
                .into_any_element();
        };
        if small {
            let like = self.np_like("rp-like-s", &t, 36.0, cx);
            return tile_bg()
                .p(px(8.0))
                .pr(px(10.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(div().relative().child(cover(t.artwork.as_deref(), 52.0, 16.0)).child(super::widgets::probe(&self.cell("rp-cover"))))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(div().flex().child(self.title_link("rp-title-s", &t, cx).text_size(tx(16.0)).font_weight(FontWeight::MEDIUM)))
                        .child(div().flex().child(self.artist_link("rp-artist-s", &t, cx).text_size(tx(13.0)).text_color(c(DIM)))),
                )
                .child(like)
                .into_any_element();
        }
        let shaped = st.prefs.np_cover == crate::model::NpCover::Shaped;
        let info = [t.genre.clone(), Some(t.source.label().to_string())]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let like = self.np_like("rp-like", &t, 38.0, cx);
        let more = self.np_more("rp-more", &t, 38.0, cx);
        const ART_R: f32 = 28.0;
        div()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .id("rp-cover")
                    .relative()
                    .child(super::widgets::probe(&self.cell("rp-cover")))
                    .cursor_pointer()
                    .when(!shaped, |d| d.rounded(rx(ART_R)).shadow(super::widgets::soft_shadow()))
                    .child(if shaped {
                        self.np_cover("rp", t.artwork.as_deref(), inner_w.min(super::covers::NP_COVER_MAX), window, cx)
                    } else {
                        cover(t.artwork.as_deref(), inner_w, ART_R)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_now_playing(cx))),
            )
            .child(
                div()
                    .mt(px(16.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(like)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div().max_w_full().flex().justify_center().child(
                                    self.title_link("rp-title", &t, cx)
                                        .text_size(tx(20.0))
                                        .line_height(tx(27.0))
                                        .font_weight(FontWeight::MEDIUM),
                                ),
                            )
                            .child(
                                div()
                                    .max_w_full()
                                    .flex()
                                    .justify_center()
                                    .child(self.artist_link("rp-artist", &t, cx).text_size(tx(14.0)).text_color(c(DIM))),
                            ),
                    )
                    .child(more),
            )
            .when(!info.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(8.0))
                        .max_w_full()
                        .h(px(22.0))
                        .px(px(10.0))
                        .rounded(rx(11.0))
                        .bg(c(TEXT).opacity(0.06))
                        .flex()
                        .items_center()
                        .child(div().truncate().text_size(tx(11.5)).text_color(c(DIM)).child(info)),
                )
            })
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
                .child(div().absolute().top_0().left_0().size_full().opacity(alpha).child(super::widgets::stretched_image(b, ObjectFit::Fill, rx(CARD_R))))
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
        let tabs = self.rp_tabs(cx);
        let body: AnyElement = match mode {
            RightMode::NowPlaying => {
                let head = self.np_head(inner, false, window, cx);
                let next = self.up_next_tile(cx);
                let col = div().flex_1().min_h_0().flex().flex_col().gap(px(14.0)).child(head).children(next);
                swap_in(col, self.right_gen)
            }
            RightMode::Lyrics => {
                let head = self.np_head(inner, true, window, cx);
                let lyrics = self.lyrics_panel(super::lyrics_view::LyricsSize::Panel, dt, window, cx);
                swap_in(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(head)
                        .child(self.lyrics_bar(false, cx))
                        .child(div().flex_1().min_h_0().child(lyrics)),
                    self.right_gen,
                )
            }
            RightMode::Queue => {
                let q = self.queue_panel(false, cx);
                swap_in(div().flex_1().min_h_0().flex().flex_col().child(q), self.right_gen)
            }
        };
        let card = div()
            .id("right")
            .size_full()
            .relative()
            .rounded(rx(CARD_R))
            .bg(c(PANEL))
            .overflow_hidden()
            .child(super::widgets::probe(&host))
            .children(bg)
            .children(orbs)
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .p(px(12.0))
                    .gap(px(14.0))
                    .child(tabs)
                    .child(body),
            );
        // Resize edge, like the side bar's: 10 px over the gap left of the panel, a 3 px
        // round accent line on hover; drag to resize, double-click for the default width.
        let box_cell = self.cell("right-box");
        let dragging = self.drag.as_ref().is_some_and(|d| d.key.as_ref() == "right-span");
        let edge = div()
            .id("right-edge")
            .group("right-edge")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-9.0))
            .w(px(10.0))
            .py(px(18.0))
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(3.0))
                    .h_full()
                    .rounded(rx(1.5))
                    .when(dragging, |d| d.bg(c(ACCENT).opacity(0.6)))
                    .group_hover("right-edge", |d| d.bg(c(ACCENT).opacity(0.6))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        this.end_drag(cx);
                        this.right_arm = true;
                        this.state.update(cx, |s, cx| s.update_prefs(cx, |p| p.right_width = RIGHT_W));
                    } else {
                        this.begin_right_drag(box_cell.get(), ev.position, cx);
                    }
                }),
            );
        div()
            .w(px(w))
            .flex_none()
            .h_full()
            .relative()
            .child(super::widgets::probe(&self.cell("right-box")))
            .child(card)
            .child(edge)
            .into_any_element()
    }

    /// Starts dragging the right panel's edge: the width follows the pointer live
    /// (prefs in memory only) and is saved once on release.
    fn begin_right_drag(&mut self, panel: Bounds<Pixels>, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let k = crate::theme::scale();
        // The span runs from the window's left edge to the panel's right edge, so the
        // value under the pointer is its x; the width is the rest of the span.
        let right = f32::from(panel.right()).max(1.0);
        self.cell("right-span").set(Bounds { origin: point(gpui_kit::px(0.0), panel.origin.y), size: size(gpui_kit::px(right), panel.size.height) });
        let edge = right / k;
        let set = move |this: &mut NoxxApp, x: f32, cx: &mut Context<NoxxApp>| {
            let w = (edge - x).clamp(RIGHT_MIN_W, RIGHT_MAX_W).round();
            this.state.update(cx, |s, cx| {
                if s.prefs.right_width != w {
                    s.prefs.right_width = w;
                    cx.notify();
                }
            });
        };
        let d = super::SliderDrag {
            key: "right-span".into(),
            lo: 0.0,
            hi: edge,
            step: 0.0,
            vertical: false,
            live: std::rc::Rc::new(set),
            commit: Some(std::rc::Rc::new(move |this: &mut NoxxApp, x: f32, cx: &mut Context<NoxxApp>| {
                set(this, x, cx);
                this.state.update(cx, |s, cx| s.update_prefs(cx, |_| {}));
            })),
            last: f32::from(pos.x) / k,
        };
        // A press alone must not move it: wait for the pointer to move.
        self.drag = Some(d);
        cx.notify();
    }

    /// "Up next" under the cover: a tile whose head (badge, count, total time)
    /// folds the list away; `None` when the pref hides it.
    fn up_next_tile(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (show_next, folded) = {
            let p = &self.state.read(cx).prefs;
            (p.np_show_next, p.np_next_folded)
        };
        if !show_next {
            return None;
        }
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
        let (up, more) = {
            let p = &self.state.read(cx).player;
            (p.upcoming(30), p.upcoming_len() > 30)
        };
        let sub = caption(&up, more);
        let ids = row_ids(1, &up);
        let rows: Vec<AnyElement> = if list_on {
            up.iter()
                .enumerate()
                .map(|(i, t)| {
                    let row = self.queue_row(t, i, false, false, cx);
                    enter(div().child(row), ("rp-next-row", ids[i]), i.min(7))
                })
                .collect()
        } else {
            Vec::new()
        };
        let empty = up.is_empty();
        // nowplaying.js: click the heading to fold "Up next" (remembered);
        // the chevron turns in 150 ms.
        let chev_turn = div().with_animation(("rp-next-chev", folded as u64), crate::motion::anim(150), move |s, t| {
            // Unfolded points down; folded turns a quarter to the right-pointing chevron.
            let k = if folded { t } else { 1.0 - t };
            s.child(
                icon(IconName::ChevronDown, 14.0, c(DIM)).with_transformation(Transformation::rotate(radians(-std::f32::consts::FRAC_PI_2 * k))),
            )
        });
        let chevron = div()
            .size(px(32.0))
            .flex_none()
            .rounded(rx(16.0))
            .bg(c(TEXT).opacity(0.07))
            .flex()
            .items_center()
            .justify_center()
            .child(chev_turn);
        let head = self
            .surface("rp-next-fold", c(TEXT).opacity(0.0), c(TEXT).opacity(0.04), c(TEXT).opacity(0.08), TILE_R - 4.0, cx)
            .flex()
            .items_center()
            .gap(px(8.0))
            .p(px(8.0))
            .cursor_pointer()
            .tooltip(super::widgets::tip("Fold or unfold up next"))
            .on_click(cx.listener(|this, _, w, cx| {
                this.run(Cmd::Prefs(std::rc::Rc::new(|p| p.np_next_folded = !p.np_next_folded)), w, cx)
            }))
            .child(tile_head(
                shape_badge("rp-next-badge", COOKIE_12, COOKIE_9, 40.0, c(ACCENT), IconName::ListMusic, c(ON_ACCENT), 18.0),
                "Up next",
                sub,
            ))
            .child(chevron);
        let mut tile = tile_bg().p(px(4.0)).flex().flex_col().child(head);
        if list_on {
            let list = div()
                .flex_1()
                .min_h_0()
                .relative()
                .child(
                    div()
                        .id("upnext")
                        .size_full()
                        .overflow_y_scroll().restrict_scroll_to_axis()
                        .track_scroll(&self.right_scroll)
                        .pb(px(4.0))
                        .children(rows)
                        .when(empty, |d| d.child(div().px(px(14.0)).py(px(10.0)).text_size(tx(13.0)).text_color(c(MUTE_TEXT)).child("Nothing queued"))),
                )
                .child(scrollbar(&self.right_scroll));
            let list = if leaving {
                list.with_animation(("rp-next-out", fold_gen), crate::motion::anim(fold_ms), |d, t| d.opacity(1.0 - t).mt(px(-6.0 * t)))
                    .into_any_element()
            } else {
                list.with_animation(("rp-next-in", fold_gen), crate::motion::anim(150), |d, t| d.opacity(t).mt(px(-6.0 * (1.0 - t))))
                    .into_any_element()
            };
            tile = tile.flex_1().min_h_0().child(list);
        }
        Some(tile.into_any_element())
    }

    /// The panel's header: Now playing | Lyrics | Queue as round buttons on a
    /// tonal pill, the accent pill sliding to the open one; full-screen lyrics
    /// on the right.
    fn rp_tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mode = self.right;
        let sel = match mode {
            RightMode::NowPlaying => "rp-tab-next",
            RightMode::Lyrics => "rp-tab-ly",
            RightMode::Queue => "rp-tab-q",
        };
        let (thumb, grp) = self.group_pill("rp-tabs", Some(sel), c(ACCENT), TAB / 2.0, crate::motion::Path::Slide, crate::motion::FADE_MS);
        let next = self
            .seg_icon(&grp, "rp-tab-next", IconName::Disc3, mode == RightMode::NowPlaying, cx)
            .tooltip(super::widgets::tip("Now playing"))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.right != RightMode::NowPlaying {
                    this.right_gen += 1;
                    this.right = RightMode::NowPlaying;
                }
                cx.notify();
            }));
        let ly = self
            .seg_icon(&grp, "rp-tab-ly", IconName::MicVocal, mode == RightMode::Lyrics, cx)
            .tooltip(super::widgets::tip("Lyrics"))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.right != RightMode::Lyrics {
                    this.set_right(RightMode::Lyrics, cx)
                }
            }));
        let queue = self
            .seg_icon(&grp, "rp-tab-q", IconName::ListEnd, mode == RightMode::Queue, cx)
            .tooltip(super::widgets::tip("Queue"))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.right != RightMode::Queue {
                    this.set_right(RightMode::Queue, cx)
                }
            }));
        let open = self
            .round_btn("rp-tv", IconName::Expand, rp_round(TAB + 6.0, true, false), cx)
            .tooltip(super::widgets::tip("Full-screen lyrics (F)"))
            .on_click(cx.listener(|this, _, window, cx| this.set_tv(true, window, cx)));
        let label = match mode {
            RightMode::NowPlaying => "Now playing",
            RightMode::Lyrics => "Lyrics",
            RightMode::Queue => "Queue",
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(3.0))
                    .rounded(rx(TAB / 2.0 + 3.0))
                    .bg(c(TEXT).opacity(0.07))
                    .child(thumb)
                    .child(next)
                    .child(ly)
                    .child(queue),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .pl(px(4.0))
                    .text_size(tx(15.0))
                    .text_color(c(DIM))
                    .child(label)
                    .with_animation(("rp-tab-label", self.right_gen), crate::motion::anim(crate::motion::FADE_MS), |d, t| {
                        d.opacity(t).ml(px(-8.0 * (1.0 - t)))
                    }),
            )
            .when(mode != RightMode::Lyrics, |d| d.child(open))
            .into_any_element()
    }

    /// One option of an icon segmented control: clear when picked (the
    /// group's sliding thumb shows through), a fading round hover otherwise.
    fn seg_icon(&mut self, grp: &str, key: &str, glyph: IconName, on: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = if on { Round::new(TAB, 16.0).fill(Fill::wash(0.0, 0.0, 0.0)).fg(c(ON_ACCENT)) } else { Round::new(TAB, 16.0) };
        let probe = self.pill_probe(grp, key);
        self.round_btn(key.to_string(), glyph, look, cx).child(probe)
    }

    /// The whole queue in tiles (the panel's Queue view; compact Now Playing's with `touch`).
    pub(super) fn queue_panel(&mut self, touch: bool, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let cur = st.player.current.clone();
        let user_n = st.player.user_queue.len();
        let up = st.player.upcoming(300);
        let more = st.player.upcoming_len() > up.len();
        let radio = st.player.radio.clone();
        let ids = row_ids(2, &up);
        let mut k = 0usize;

        // Now playing: the tile's head counts the whole queue.
        let mut all = up.clone();
        all.extend(cur.iter().cloned());
        let mut now = tile_bg()
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(div().p(px(6.0)).flex().child(tile_head(
                shape_badge("q-badge", COOKIE_12, COOKIE_9, 40.0, c(ACCENT), IconName::ListEnd, c(ON_ACCENT), 18.0),
                "Queue",
                caption(&all, more),
            )));
        if let Some(t) = &cur {
            let row = self.playing_row(t, cx);
            let id = row_ids(3, std::slice::from_ref(t))[0];
            now = now.child(enter(div().child(row), ("q-cur-in", id), 0));
            k += 1;
        }
        let mut col = div().flex().flex_col().gap(px(12.0)).pb(px(8.0)).child(now);

        // "Play next" / "Add to queue" songs.
        if user_n > 0 {
            let clear = self
                .surface("q-clear", c(TEXT).opacity(0.07), c(TEXT).opacity(0.13), c(TEXT).opacity(0.19), 15.0, cx)
                .h(px(30.0))
                .px(px(14.0))
                .flex()
                .flex_none()
                .items_center()
                .cursor_pointer()
                .text_size(tx(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT))
                .child("Clear")
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.clear_user_queue(cx))));
            let mut t = tile_bg().p(px(6.0)).flex().flex_col().child(
                div()
                    .p(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(tile_head(
                        shape_badge("q-user-badge", CLOVER_4, SUNNY, 36.0, c(ACCENT).opacity(0.2), IconName::ListPlus, c(ACCENT), 16.0),
                        "Next in queue",
                        caption(&up[..user_n.min(up.len())], false),
                    ))
                    .child(clear),
            );
            for (i, tr) in up.iter().enumerate().take(user_n) {
                let row = self.queue_row(tr, i, true, touch, cx);
                t = t.child(enter(div().child(row), ("q-row", ids[i]), k.min(8)));
                k += 1;
            }
            col = col.child(t);
        }

        // The context (or radio) after it.
        if up.len() > user_n || up.is_empty() {
            let glyph = if radio.is_some() { IconName::Radio } else { IconName::ListMusic };
            let rest = &up[user_n.min(up.len())..];
            let sub = match &radio {
                Some(r) => format!("{r} · {}", caption(rest, more)),
                None => caption(rest, more),
            };
            let mut t = tile_bg().p(px(6.0)).flex().flex_col().child(div().p(px(6.0)).flex().child(tile_head(
                shape_badge("q-next-badge", FLOWER, CLOVER_4, 36.0, c(ACCENT).opacity(0.2), glyph, c(ACCENT), 16.0),
                "Next up",
                sub,
            )));
            for (i, tr) in up.iter().enumerate().skip(user_n) {
                let row = self.queue_row(tr, i, true, touch, cx);
                t = t.child(enter(div().child(row), ("q-row", ids[i]), k.min(8)));
                k += 1;
            }
            if up.is_empty() {
                t = t.child(div().px(px(14.0)).pb(px(10.0)).text_size(tx(13.0)).text_color(c(MUTE_TEXT)).child("Nothing queued"));
            }
            col = col.child(t);
        }

        div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(div().id("queue").size_full().overflow_y_scroll().restrict_scroll_to_axis().track_scroll(&self.right_scroll).child(col))
            .child(scrollbar(&self.right_scroll))
            .into_any_element()
    }
}

#[cfg(test)]
mod resize_tests {
    use crate::theme::{RIGHT_MAX_W, RIGHT_MIN_W, RIGHT_W};
    use crate::ui::expressive::TILE_R;
    use crate::ui::glow::card_radius;
    use crate::ui::right_width;

    #[test]
    fn right_panel_width_stays_in_range_and_room() {
        assert_eq!(right_width(RIGHT_W, 2000.0), RIGHT_W);
        assert_eq!(right_width(100.0, 2000.0), RIGHT_MIN_W);
        assert_eq!(right_width(900.0, 2000.0), RIGHT_MAX_W);
        // A narrow window: no wider than the room left, never under the minimum.
        assert_eq!(right_width(450.0, 350.0), 350.0);
        assert_eq!(right_width(450.0, 100.0), RIGHT_MIN_W);
        assert_eq!(right_width(f32::NAN, 2000.0), RIGHT_W);
    }

    #[test]
    fn old_prefs_files_get_the_default_right_width() {
        let mut v = serde_json::to_value(crate::model::Prefs::default()).unwrap();
        v.as_object_mut().unwrap().remove("right_width");
        let p: crate::model::Prefs = serde_json::from_value(v).unwrap();
        assert_eq!(p.right_width, RIGHT_W);
    }

    #[test]
    fn frost_corners_match_their_cards() {
        // Full layout: side bar, main, right, playbar.
        assert_eq!(card_radius(0, 4, true), TILE_R);
        assert_eq!(card_radius(1, 4, true), crate::theme::CARD_R);
        assert_eq!(card_radius(2, 4, true), crate::theme::CARD_R);
        assert_eq!(card_radius(3, 4, true), TILE_R);
        // Minimal: main and playbar only.
        assert_eq!(card_radius(0, 2, false), crate::theme::CARD_R);
        assert_eq!(card_radius(1, 2, false), TILE_R);
    }
}