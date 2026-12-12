//! Track rows and the virtualized track list (`uniform_list`): likes can be
//! thousands of rows, only the visible ones are built.

use super::widgets::{cover, tip};
use super::{Cmd, ListSrc, NoxxApp};
use crate::app_state::{AppState, Load, PageKey};
use crate::assets::icon;
use crate::model::{TrackRow, fmt_time};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cell::Cell;

thread_local! {
    /// Rows lay out for the phone (see [`set_compact_rows`]).
    static COMPACT_ROWS: Cell<bool> = const { Cell::new(false) };
    /// Room above the next [`NoxxApp::track_list`]'s rows (window px; see [`set_list_top`]).
    static LIST_TOP: Cell<f32> = const { Cell::new(0.0) };
}

/// Starts the next [`NoxxApp::track_list`]'s rows `top` window px down: the room for a
/// header laid over the list that scrolls away with it (a phone's detail hero). The
/// rows scroll up through that room; used once, then back to 0.
pub fn set_list_top(top: f32) {
    LIST_TOP.with(|c| c.set(top.max(0.0)));
}

/// Lays track rows out for the phone (`Layout::compact`): cover, title/artist and a
/// visible ⋯ button, no hover actions or columns. Set once per frame.
pub fn set_compact_rows(on: bool) {
    COMPACT_ROWS.with(|c| c.set(on));
}

pub(super) fn compact_rows() -> bool {
    COMPACT_ROWS.with(Cell::get)
}

/// A track row's height: [`row_h`], at least 60 on a phone (a comfortable tap target).
pub fn list_row_h() -> f32 {
    if compact_rows() { row_h().max(60.0) } else { row_h() }
}

/// Scrolls `handle` by a vertical scroll (wheel or touch pan) that landed outside it,
/// clamped to its range. Horizontal ones are left to whatever scrolls sideways there.
fn nudge_scroll(handle: &ScrollHandle, ev: &ScrollEvent, window: &Window) -> bool {
    let d = ev.delta.pixel_delta(window.line_height());
    if d.y.abs() <= d.x.abs() {
        return false;
    }
    let off = handle.offset();
    let max = f32::from(handle.max_offset().y).max(0.0);
    let y = (f32::from(off.y) + f32::from(d.y)).clamp(-max, 0.0);
    if y == f32::from(off.y) {
        return false;
    }
    handle.set_offset(point(off.x, gpui_kit::px(y)));
    true
}

/// The songs of a list, narrowed by its search field (History, My files).
pub fn tracks_of<'a>(st: &'a AppState, src: &ListSrc) -> std::borrow::Cow<'a, [TrackRow]> {
    let lib = st.library.ready();
    let all: &'a [TrackRow] = match src {
        ListSrc::History => return crate::likes::filter_rows(lib.map(|l| l.history.as_slice()).unwrap_or(&[]), &st.lib_query.history),
        ListSrc::Files => return crate::likes::filter_rows(lib.map(|l| l.local_files.as_slice()).unwrap_or(&[]), &st.lib_query.files),
        _ => all_tracks_of(st, src),
    };
    std::borrow::Cow::Borrowed(all)
}

fn all_tracks_of<'a>(st: &'a AppState, src: &ListSrc) -> &'a [TrackRow] {
    let lib = st.library.ready();
    match src {
        // The combined Likes (noxx, SoundCloud, Spotify) under the picked source chip.
        ListSrc::Likes => st.likes_page.view.as_slice(),
        ListSrc::History => lib.map(|l| l.history.as_slice()).unwrap_or(&[]),
        ListSrc::Files => lib.map(|l| l.local_files.as_slice()).unwrap_or(&[]),
        ListSrc::Search => match &st.search {
            Some(Load::Ready(p)) => p.tracks.as_slice(),
            _ => &[],
        },
        ListSrc::Trending => st.home.ready().map(|h| h.trending.as_slice()).unwrap_or(&[]),
        ListSrc::JumpBack => st.home.ready().map(|h| h.jump_back.as_slice()).unwrap_or(&[]),
        ListSrc::Page(k) => match st.pages.get(k) {
            Some(Load::Ready(p)) => p.tracks.as_slice(),
            _ => &[],
        },
        ListSrc::ArtistPopular(id) => match st.artists.get(id) {
            Some(Load::Ready(a)) => a.popular.as_slice(),
            _ => &[],
        },
        ListSrc::ArtistTracks(id) => match st.artists.get(id) {
            Some(Load::Ready(a)) => a.tracks.as_slice(),
            _ => &[],
        },
        ListSrc::Wrapped(p, back) => match st.wrapped.get(&(*p, *back)) {
            Some(Load::Ready(w)) => w.top_songs.as_slice(),
            _ => &[],
        },
    }
}

/// Options for a list's rows.
#[derive(Clone, Copy, Default)]
pub struct RowOpts {
    /// Hide the small heart (the Likes list: every row is liked).
    pub hide_fav: bool,
    /// Small badges naming the services a song is liked on (the Likes list).
    pub like_badges: bool,
}

impl NoxxApp {
    /// A listener for a header above the track list (a hero, a page head): vertical
    /// scrolls and touch pans that start on it scroll the list, so the page moves from
    /// anywhere, not only from the rows.
    pub fn scroll_list_from_header(&self, cx: &mut Context<Self>) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
        let list = self.list_scroll.clone();
        cx.listener(move |_, ev: &ScrollEvent, window, cx| {
            let handle = list.0.borrow().base_handle.clone();
            if nudge_scroll(&handle, ev, window) {
                cx.notify();
            }
        })
    }

    /// Like [`Self::scroll_list_from_header`], for a header above a [`Self::page`].
    pub fn scroll_page_from_header(&self, cx: &mut Context<Self>) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
        let handle = self.page_scroll.clone();
        cx.listener(move |_, ev: &ScrollEvent, window, cx| {
            if nudge_scroll(&handle, ev, window) {
                cx.notify();
            }
        })
    }

    /// A finished secondary click: a long press on touch, or a right click. Opens a
    /// menu only if none is open (a right button's press may have opened it already).
    pub fn wants_aux_menu(&self, ev: &ClickEvent) -> bool {
        ev.is_secondary() && self.menu.is_none()
    }

    pub fn play_from(&mut self, src: &ListSrc, ix: usize, cx: &mut Context<Self>) {
        let list = tracks_of(self.state.read(cx), src).to_vec();
        self.state.update(cx, |s, cx| s.play_list(list, ix, None, cx));
    }

    pub fn play_all(&mut self, src: &ListSrc, shuffle: bool, cx: &mut Context<Self>) {
        let list = tracks_of(self.state.read(cx), src).to_vec();
        self.state.update(cx, |s, cx| {
            if shuffle {
                s.shuffle_list(list, cx)
            } else {
                s.play_list(list, 0, Some(false), cx)
            }
        });
    }

    /// A row's hover action: a round button whose tonal fill fades in.
    fn row_act(&mut self, cx: &mut Context<Self>, key: String, glyph: IconName, on: bool) -> Stateful<Div> {
        self.surface(key, c(TEXT).opacity(0.0), c(TEXT).opacity(0.1), c(TEXT).opacity(0.16), 16.0, cx)
            .size(px(32.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(if on && glyph == IconName::Heart {
                crate::assets::heart(true, 16.0, c(ACCENT))
            } else {
                icon(glyph, 16.0, if on { c(ACCENT) } else { c(DIM) })
            })
    }

    /// One track row (`row_h()`, a 16-radius hover pill): index, cover, title/artist,
    /// round hover actions, small heart, duration. The song playing sits on a tonal
    /// accent pill.
    pub fn track_row(
        &mut self,
        t: &TrackRow,
        ix: usize,
        src: &ListSrc,
        opts: RowOpts,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if compact_rows() {
            return self.track_row_compact(t, ix, src, opts, cx);
        }
        let st = self.state.read(cx);
        let playing = st.player.current.as_ref().is_some_and(|c| c.key == t.key);
        let is_playing = playing && st.player.playing;
        let liked = st.is_liked(&t.key);
        let badges: Vec<crate::model::LikeSource> = if opts.like_badges {
            st.likes_page.badges.get(&t.key).cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        let id = SharedString::from(format!("tr-{:?}-{ix}", std::mem::discriminant(src)));
        let src2 = src.clone();
        let src3 = src.clone();
        let src4 = src.clone();
        let src5 = src.clone();
        let t_menu = t.clone();
        let t_aux = t.clone();
        let t_like = t.clone();
        let t_queue = t.clone();
        let t_menu2 = t.clone();
        let artist_t = t.clone();
        let group: SharedString = "track-row".into();
        let index = if playing {
            icon(
                if is_playing { IconName::AudioLines } else { IconName::Play },
                15.0,
                c(ACCENT),
            )
            .into_any_element()
        } else {
            div()
                .text_size(tx(13.0))
                .text_color(c(MUTE))
                .child((ix + 1).to_string())
                .into_any_element()
        };
        let actions = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .child(
                self.row_act(cx, format!("{id}-like"), IconName::Heart, liked)
                    .tooltip(tip(if liked { "Remove from likes" } else { "Add to likes" }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let t = t_like.clone();
                        this.state.update(cx, |s, cx| s.toggle_like(&t, cx));
                    })),
            )
            .child(
                self.row_act(cx, format!("{id}-q"), IconName::ListEnd, false)
                    .tooltip(tip("Add to queue"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let t = t_queue.clone();
                        this.state.update(cx, |s, cx| s.add_to_queue(t, false, cx));
                    })),
            )
            .child(
                self.row_act(cx, format!("{id}-more"), IconName::Ellipsis, false).on_click(cx.listener(
                    move |this, ev: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position();
                        this.open_row_menu(&t_menu2, &src3, pos, cx);
                    },
                )),
            );
        let (rest, hover, press) = if playing {
            (c(ACCENT).opacity(0.14), c(ACCENT).opacity(0.2), c(ACCENT).opacity(0.26))
        } else {
            (c(TEXT).opacity(0.0), c(TEXT).opacity(0.07), c(TEXT).opacity(0.12))
        };
        let (art, art_r) = row_avatar();
        self.surface(id, rest, hover, press, 16.0, cx)
            .group(group)
            .h(px(row_h()))
            .w_full()
            .pl(px(8.0))
            .pr(px(12.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let _ = ev;
                this.play_from(&src2, ix, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.open_row_menu(&t_menu, &src4, ev.position, cx);
                }),
            )
            .on_aux_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if this.wants_aux_menu(ev) {
                    this.open_row_menu(&t_aux, &src5, ev.position(), cx);
                }
            }))
            .child(div().w(px(28.0)).flex_none().flex().justify_center().child(index))
            .child(cover(t.artwork.as_deref(), art, art_r))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(tx(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if playing { c(ACCENT) } else { c(TEXT) })
                            .child(t.title.clone()),
                    )
                    .child(
                        div().flex().min_w_0().child(
                            div()
                                .id("artist")
                                .truncate()
                                .text_size(tx(13.5))
                                .text_color(c(DIM))
                                .hover(|s| s.text_color(c(TEXT)).underline())
                                .child(t.artist.clone())
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.run(Cmd::GoArtist(artist_t.clone()), w, cx);
                                })),
                        ),
                    ),
            )
            .children((!badges.is_empty()).then(|| like_badges(&badges)))
            .child(actions)
            .when(liked && !opts.hide_fav, |d| d.child(crate::assets::heart(true, 13.0, c(ACCENT))))
            .child(
                div()
                    .w(px(44.0))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_size(tx(13.0))
                    .text_color(c(MUTE))
                    .child(fmt_time(t.duration_ms)),
            )
            .into_any_element()
    }

    /// A phone row (at least 60 tall): cover, title/artist and a ⋯ button for the track
    /// menu, which a long press opens too. A tap plays, like a click on desktop.
    fn track_row_compact(&mut self, t: &TrackRow, ix: usize, src: &ListSrc, opts: RowOpts, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let playing = st.player.current.as_ref().is_some_and(|c| c.key == t.key);
        let liked = st.is_liked(&t.key);
        let id = SharedString::from(format!("tr-{:?}-{ix}", std::mem::discriminant(src)));
        let (src_play, src_menu, src_right, src_aux) = (src.clone(), src.clone(), src.clone(), src.clone());
        let (t_menu, t_right, t_aux) = (t.clone(), t.clone(), t.clone());
        // A neutral tonal fill: an accent tint all but vanishes on the mono themes.
        let (rest, hover, press) = if playing {
            (c(TEXT).opacity(0.08), c(TEXT).opacity(0.12), c(TEXT).opacity(0.16))
        } else {
            (c(TEXT).opacity(0.0), c(TEXT).opacity(0.07), c(TEXT).opacity(0.12))
        };
        let more = self
            .surface(format!("{id}-more"), c(TEXT).opacity(0.0), c(TEXT).opacity(0.1), c(TEXT).opacity(0.16), 20.0, cx)
            .size(px(40.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(icon(IconName::Ellipsis, 18.0, c(DIM)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.open_row_menu(&t_menu, &src_menu, ev.position(), cx);
            }));
        let art = row_avatar().0.max(48.0);
        self.surface(id, rest, hover, press, 16.0, cx)
            .h(px(list_row_h()))
            .w_full()
            .pl(px(8.0))
            .pr(px(2.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.play_from(&src_play, ix, cx)))
            // A long press (or a right click in the desktop preview) opens the menu.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_row_menu(&t_right, &src_right, ev.position, cx)),
            )
            .on_aux_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if this.wants_aux_menu(ev) {
                    this.open_row_menu(&t_aux, &src_aux, ev.position(), cx);
                }
            }))
            .child(cover(t.artwork.as_deref(), art, 10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(playing, |d| d.child(icon(IconName::AudioLines, 14.0, c(ACCENT))))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(tx(15.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if playing { c(ACCENT) } else { c(TEXT) })
                                    .child(t.title.clone()),
                            ),
                    )
                    .child(div().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(t.artist.clone())),
            )
            .when(liked && !opts.hide_fav, |d| d.child(crate::assets::heart(true, 13.0, c(ACCENT))))
            .child(more)
            .into_any_element()
    }

    /// The virtualized list of `src`, filling the space it is given.
    pub fn track_list(&mut self, src: ListSrc, opts: RowOpts, cx: &mut Context<Self>) -> AnyElement {
        let count = tracks_of(self.state.read(cx), &src).len();
        let src2 = src.clone();
        // On a phone the rows' highlight lines up with the content edge, like the cards
        // and search field above (the cover sits 8 px inside it).
        let side = if compact_rows() { COMPACT_PAD } else { 20.0 };
        let top = LIST_TOP.with(|c| c.replace(0.0));
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(
                uniform_list(
                    "tracks",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _w, cx| {
                        let rows: Vec<TrackRow> = {
                            let all = tracks_of(this.state.read(cx), &src2);
                            let end = range.end.min(all.len());
                            all[range.start.min(end)..end].to_vec()
                        };
                        // Infinite scroll for search results.
                        if src2 == ListSrc::Search && range.end + 6 >= count {
                            cx.spawn(async move |this, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.state.update(cx, |s, cx| s.search_more(cx))
                                });
                            })
                            .detach();
                        }
                        // Infinite scroll for an artist's uploads.
                        if let ListSrc::ArtistTracks(id) = &src2 {
                            let has_next = matches!(this.state.read(cx).artists.get(id), Some(Load::Ready(a)) if a.tracks_next.is_some());
                            if super::artist_cat::wants_more(range.end, count, has_next) {
                                let id = id.clone();
                                cx.spawn(async move |this, cx| {
                                    let _ = this.update(cx, |this, cx| {
                                        this.state.update(cx, |s, cx| s.artist_more(&id, cx))
                                    });
                                })
                                .detach();
                            }
                        }
                        rows.iter()
                            .enumerate()
                            .map(|(k, t)| this.track_row(t, range.start + k, &src2, opts, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.list_scroll)
                .size_full()
                .px(px(side))
                .when(top > 0.0, |d| d.pt(gpui_kit::px(top)))
                .pb(px(16.0)),
            )
            .child(
                super::widgets::scrollbar(&self.list_scroll),
            )
            .into_any_element()
    }

    /// A short, non-virtualized list (artist "Popular", previews).
    pub fn track_rows(&mut self, src: ListSrc, max: usize, opts: RowOpts, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows: Vec<TrackRow> = tracks_of(self.state.read(cx), &src).iter().take(max).cloned().collect();
        rows.iter()
            .enumerate()
            .map(|(i, t)| self.track_row(t, i, &src, opts, cx))
            .collect()
    }
}

/// The Likes list's service badges ("noxx", "SoundCloud", "Spotify").
fn like_badges(sources: &[crate::model::LikeSource]) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .gap(px(4.0))
        .children(sources.iter().map(|s| {
            div()
                .h(px(20.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .rounded(rx(10.0))
                .bg(c(TEXT).opacity(0.08))
                .text_size(tx(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(DIM))
                .child(s.label())
        }))
        .into_any_element()
}

#[allow(dead_code)]
fn _page_key_is_hashable(k: PageKey) -> PageKey {
    k
}
