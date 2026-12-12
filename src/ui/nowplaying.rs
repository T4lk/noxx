//! The full now-playing page (nowplaying.js "Large" layout, widened to the
//! main panel): the cover over its blurred banner with the album glow, the
//! song, the controls, then lyrics (or "Up next") and the credits card.
//! Expressive look: a big round-cornered cover, the song in large light type,
//! round tonal actions, facts as pills, and the right side as tiles with
//! turning shape badges; it all rises in again when the song changes.

use super::lyrics_view::LyricsSize;
use super::expressive::{CLOVER_4, CLOVER_8, COOKIE_9, COOKIE_12, FLOWER, PUFFY_SQUARE, SUNNY, TILE_R, enter, shape_badge};
use super::widgets::{cover, soft_shadow};
use super::{Cmd, Layout, NoxxApp, RightMode, Route};
use crate::assets::icon;
use crate::model::{Source, TrackRow, fmt_count, fmt_time};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::hash::{DefaultHasher, Hash, Hasher};

/// The cover's corners (a little rounder than a tile's).
const ART_R: f32 = TILE_R + 8.0;

/// A stable number for a song's key: entrance animations are keyed by it, so
/// they replay when the song changes rather than on every frame.
fn song_id(key: &str) -> u64 {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    h.finish()
}

/// A small fact as a pill (genre, source, album).
fn np_chip(glyph: Option<IconName>, text: String, color: Hsla) -> Div {
    div()
        .h(px(28.0))
        .max_w(px(240.0))
        .min_w_0()
        .flex_shrink(1.0)
        .px(px(12.0))
        .rounded(rx(14.0))
        .bg(c(TEXT).opacity(0.07))
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(tx(12.5))
        .text_color(color)
        .children(glyph.map(|g| icon(g, 13.0, color)))
        .child(div().min_w_0().truncate().child(text))
}

/// The tiles' surface: a faint wash over the page and its backdrop.
fn np_tile_bg() -> Div {
    div().rounded(rx(TILE_R)).bg(c(TEXT).opacity(0.05))
}

impl NoxxApp {
    pub(super) fn nowplaying_view(&mut self, lay: Layout, dt: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let Some(t) = st.player.current.clone() else {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(18.0))
                .child(shape_badge("np-empty-badge", COOKIE_12, FLOWER, 96.0, c(TEXT).opacity(0.08), IconName::Music, c(DIM), 38.0))
                .child(div().text_size(tx(26.0)).font_weight(FontWeight::LIGHT).text_color(c(TEXT)).child("Nothing playing"))
                .child(div().text_size(tx(14.0)).text_color(c(DIM)).child("Pick a song anywhere to see it here."))
                .into_any_element();
        };
        if lay.compact {
            return self.np_compact(t, lay, dt, window, cx);
        }
        let p = st.prefs.clone();
        let pos = st.player.position_now();
        let dur = st.player.duration_ms;
        let radio = st.player.radio.clone();
        let shaped = p.np_cover == crate::model::NpCover::Shaped;
        let sid = song_id(&t.key);

        // Two columns: cover + song + controls | lyrics or up next.
        let col_w = ((lay.main_w - 56.0 - 36.0) * 0.44).clamp(260.0, 460.0);
        // The actions and the facts row only when there is room for them; the cover
        // takes what is left (page padding, song, seek bar and transport: 236).
        let with_acts = lay.body_h >= 420.0;
        let with_chips = lay.body_h >= 500.0;
        let fixed = 236.0 + if with_acts { 56.0 } else { 0.0 } + if with_chips { 44.0 } else { 0.0 };
        let art = (lay.body_h - fixed).clamp(96.0, col_w);
        let title_size = (col_w / 13.0).clamp(24.0, 32.0);

        let banner = self.glow.banner.clone().filter(|_| p.banners);
        let bg = banner.map(|b| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(div().absolute().top_0().left_0().size_full().opacity(0.35).child(super::widgets::stretched_image(b, ObjectFit::Cover, gpui_kit::px(0.0))))
                .child(div().absolute().top_0().left_0().size_full().bg(linear_gradient(
                    180.0,
                    linear_color_stop(c(PANEL).opacity(0.2), 0.0),
                    linear_color_stop(c(PANEL), 0.92),
                )))
        });
        // The glow (nowplaying.js:453-536): two music-reactive orbs in the cover's
        // colours, on a small canvas stretched over the whole page, centred on the cover.
        let host = self.cell("np-host");
        let cover_cell = self.cell("np-cover");
        let (hb, cb) = (host.get(), cover_cell.get());
        let (hw, hh) = (f32::from(hb.size.width), f32::from(hb.size.height));
        let cover_rect = (
            f32::from(cb.origin.x - hb.origin.x),
            f32::from(cb.origin.y - hb.origin.y),
            f32::from(cb.size.width),
            f32::from(cb.size.height),
        );
        let glow = if hw > 0.0 && cover_rect.2 > 0.0 { self.orb_layer("page", hw, hh, cover_rect, window, cx) } else { None };
        let like = self.np_like_btn(&t, cx);
        let t_more = t.clone();
        let more = self
            .np_round("np-more", IconName::Ellipsis, 44.0, false, cx)
            .tooltip(super::widgets::tip("More"))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let p = ev.position();
                this.open_track_menu(&t_more, None, point(p.x, p.y - gpui_kit::px(330.0)), cx)
            }));
        let t_artist = t.clone();

        // The cover: big round corners and a soft shadow (or the chosen shape).
        let art_el = div()
            .relative()
            .size(px(art))
            .child(super::widgets::probe(&cover_cell))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .when(!shaped, |d| d.rounded(rx(ART_R)).shadow(soft_shadow()))
                    .child(if shaped {
                        self.np_cover("np", t.artwork.as_deref(), art, window, cx)
                    } else {
                        cover(t.artwork.as_deref(), art, ART_R)
                    }),
            );
        // The song in big light type (the end-4 clock's), the artist dim under it.
        let song = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(like)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        div().max_w_full().flex().justify_center().child(
                            self.title_link("np-title", &t, cx)
                                .text_size(tx(title_size))
                                .line_height(tx(title_size * 1.25))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(c(TEXT)),
                        ),
                    )
                    .child(
                        div()
                            .id("np-artist")
                            .max_w_full()
                            .truncate()
                            .text_size(tx(16.0))
                            .text_color(c(DIM))
                            .cursor_pointer()
                            .hover(|s| s.text_color(c(TEXT)).underline())
                            .child(t.artist.clone())
                            .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::GoArtist(t_artist.clone()), w, cx))),
                    ),
            )
            .child(more);
        // Small facts as pills: genre, where it plays from, the album, the radio.
        let source_icon = match t.source {
            Source::YouTube | Source::YouTubeMusic => IconName::CirclePlay,
            Source::Local => IconName::HardDrive,
            _ => IconName::Cloud,
        };
        let mut chips: Vec<Div> = Vec::new();
        if let Some(g) = t.genre.clone().filter(|g| !g.trim().is_empty()) {
            chips.push(np_chip(Some(IconName::AudioLines), g, c(DIM)));
        }
        chips.push(np_chip(Some(source_icon), t.source.label().to_string(), c(DIM)));
        if let Some(a) = t.album.clone().filter(|a| !a.trim().is_empty()) {
            chips.push(np_chip(Some(IconName::Disc3), a, c(DIM)));
        }
        if let Some(r) = radio {
            chips.push(np_chip(Some(IconName::Radio), format!("{r} radio is on"), c(ACCENT)));
        }
        let seek = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(div().w(px(40.0)).text_size(tx(12.5)).text_color(c(DIM)).child(fmt_time(pos)))
            .child(self.seek_bar("np-seek", None, cx))
            .child(div().w(px(40.0)).flex().justify_end().text_size(tx(12.5)).text_color(c(DIM)).child(fmt_time(dur)));
        let left = div()
            .w(px(col_w))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(16.0))
            .child(enter(art_el, ("np-in-cover", sid), 0))
            .child(enter(song, ("np-in-song", sid), 1))
            .when(with_chips, |d| {
                d.child(enter(div().w_full().flex().justify_center().gap(px(6.0)).children(chips), ("np-in-chips", sid), 2))
            })
            .child(div().w_full().flex().flex_col().gap(px(8.0)).child(seek).child(self.transport("np", 60.0, cx)))
            .when(with_acts, |d| d.child(enter(div().child(self.np_actions(&t, cx)), ("np-in-acts", sid), 3)));

        // Right column (nowplaying.js toolbar): Lyrics | Up next, the lyrics
        // bar, lyrics or the up-next list in a tile, then the cards.
        let tab_next = p.lyrics_tab_next;
        let tabs = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .p(px(4.0))
            .rounded(rx(21.0))
            .bg(c(TEXT).opacity(0.06))
            .child(
                self.np_round("np-tab-ly", IconName::MicVocal, 34.0, !tab_next, cx)
                    .tooltip(super::widgets::tip("Lyrics"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.run(Cmd::Prefs(std::rc::Rc::new(|p| p.lyrics_tab_next = false)), w, cx)
                    })),
            )
            .child(
                self.np_round("np-tab-next", IconName::ListMusic, 34.0, tab_next, cx)
                    .tooltip(super::widgets::tip("Up next"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.run(Cmd::Prefs(std::rc::Rc::new(|p| p.lyrics_tab_next = true)), w, cx)
                    })),
            );
        let head = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(tabs)
            .child(div().flex_1().min_w_0().child(if tab_next {
                let n = self.state.read(cx).player.upcoming_len();
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(10.0))
                    .px(px(6.0))
                    .child(div().text_size(tx(20.0)).text_color(c(TEXT)).child("Up next"))
                    .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(match n {
                        0 => String::new(),
                        1 => "1 song".to_string(),
                        n => format!("{n} songs"),
                    }))
                    .into_any_element()
            } else {
                self.lyrics_bar(false, cx)
            }));
        let body = if tab_next {
            self.np_up_next(cx)
        } else {
            self.lyrics_panel(LyricsSize::Page, dt, window, cx)
        };
        let body = np_tile_bg().size_full().overflow_hidden().px(px(if tab_next { 8.0 } else { 12.0 })).child(body);
        // As many tiles as fit side by side (none when the page is short).
        let right_w = lay.main_w - 56.0 - 36.0 - col_w;
        let fit = if lay.body_h < 540.0 { 0 } else { ((right_w + 14.0) / 250.0).floor() as usize };
        let cards = self.np_cards(&t, !tab_next, sid, fit, cx);
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(head)
            .child(div().flex_1().min_h_0().child(body))
            .children(cards);

        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .child(super::widgets::probe(&host))
            .children(bg)
            .children(glow)
            .child(
                div()
                    .id("np-page")
                    .size_full()
                    .relative()
                    .px(px(28.0))
                    .py(px(24.0))
                    .flex()
                    .gap(px(36.0))
                    .child(div().h_full().flex().items_center().child(left))
                    .child(right),
            )
            .into_any_element()
    }

    /// The phone player: a collapse button and the song's menu, the cover (or the
    /// lyrics or the queue in its place, `self.right` picks), the song with like, the
    /// seek bar and transport, then sound, add to playlist, radio, lyrics and queue.
    fn np_compact(&mut self, t: TrackRow, lay: Layout, dt: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let p = st.prefs.clone();
        let dur = st.player.duration_ms;
        let pos = self
            .seek_preview
            .map(|f| (f * dur as f32) as u64)
            .unwrap_or_else(|| st.player.position_now());
        let radio = st.player.radio.clone();
        let local = t.source == Source::Local;
        let sound_marked = !p.sound.is_default() || st.sleep.is_some();
        // The phone has no player bar: "Shaped cover in the bottom bar" shapes this one too.
        let shaped = p.np_cover == crate::model::NpCover::Shaped || p.m3_cover;
        let sid = song_id(&t.key);
        let mode = self.right;
        let w = lay.content_w();
        // No hover on a touch screen: the seek bar's time bubble would stay up after a tap.
        if self.drag.is_none() {
            self.seek_hover = None;
        }

        // Header (44), song (52), seek + times (46), transport (64), actions (44), the
        // gaps and padding: the cover takes the rest, at most the width. What a width-bound
        // cover leaves goes 40% above it, the rest above the actions (a bottom bar).
        let room = lay.body_h - 44.0 - 52.0 - 46.0 - 64.0 - 44.0 - 5.0 * 14.0 - 8.0 - 16.0;
        let art = room.clamp(120.0, w);
        let art_top = ((room - art) * 0.4).max(0.0).floor();
        let cover_only = mode == RightMode::NowPlaying;

        let collapse = self
            .np_round("npc-down", IconName::ChevronDown, 40.0, false, cx)
            .on_click(cx.listener(|this, _, _, cx| {
                if this.back.is_empty() {
                    this.go(Route::Home, cx);
                } else {
                    this.go_back(cx);
                }
            }));
        let t_more = t.clone();
        let more = self
            .np_round("npc-more", IconName::Ellipsis, 40.0, false, cx)
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| this.open_track_menu(&t_more, None, ev.position(), cx)));
        let from = match (&radio, mode) {
            (_, RightMode::Lyrics) => "Lyrics".to_string(),
            (_, RightMode::Queue) => "Queue".to_string(),
            (Some(r), _) => format!("{r} radio"),
            (None, _) => "Now playing".to_string(),
        };
        let header = div()
            .h(px(44.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(collapse)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .child(div().truncate().text_size(tx(13.5)).font_weight(FontWeight::MEDIUM).text_color(c(DIM)).child(from)),
            )
            .child(more);

        // The cover, or the lyrics or the queue in its place.
        let host = self.cell("np-host");
        let cover_cell = self.cell("np-cover");
        let stage: AnyElement = match mode {
            RightMode::Lyrics => {
                let bar = self.lyrics_bar(true, cx);
                let lyrics = self.lyrics_panel(LyricsSize::Panel, dt, window, cx);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(bar)
                    .child(np_tile_bg().flex_1().min_h_0().overflow_hidden().px(px(4.0)).child(lyrics))
                    .into_any_element()
            }
            RightMode::Queue => {
                let q = self.queue_panel(true, cx);
                div().size_full().flex().flex_col().child(q).into_any_element()
            }
            RightMode::NowPlaying => {
                let art_el = div()
                    .relative()
                    .size(px(art))
                    .child(super::widgets::probe(&cover_cell))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .when(!shaped, |d| d.rounded(rx(ART_R)).shadow(soft_shadow()))
                            .child(if shaped {
                                self.np_cover("np", t.artwork.as_deref(), art, window, cx)
                            } else {
                                cover(t.artwork.as_deref(), art, ART_R)
                            }),
                    );
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(enter(art_el, ("np-in-cover", sid), 0))
                    .into_any_element()
            }
        };
        let glow = if mode == RightMode::NowPlaying {
            let (hb, cb) = (host.get(), cover_cell.get());
            let (hw, hh) = (f32::from(hb.size.width), f32::from(hb.size.height));
            let rect = (
                f32::from(cb.origin.x - hb.origin.x),
                f32::from(cb.origin.y - hb.origin.y),
                f32::from(cb.size.width),
                f32::from(cb.size.height),
            );
            if hw > 0.0 && rect.2 > 0.0 { self.orb_layer("page", hw, hh, rect, window, cx) } else { None }
        } else {
            None
        };

        // The song, left-aligned, with like on the right.
        let t_artist = t.clone();
        let song = div()
            .w_full()
            .h(px(52.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div().flex().min_w_0().child(
                            self.title_link("np-title", &t, cx)
                                .text_size(tx(22.0))
                                .line_height(tx(28.0))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(c(TEXT)),
                        ),
                    )
                    .child(
                        div().flex().min_w_0().child(
                            div()
                                .id("np-artist")
                                .min_w_0()
                                .truncate()
                                .text_size(tx(15.0))
                                .text_color(c(DIM))
                                .cursor_pointer()
                                .child(t.artist.clone())
                                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::GoArtist(t_artist.clone()), w, cx))),
                        ),
                    ),
            )
            .child(self.np_like_btn(&t, cx));

        // The seek bar with the times under its ends; the bar's own inset hangs into the
        // padding so the track lines up with the song and the times.
        let seek = div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .child(div().mx(px(-super::playbar::SEEK_PAD)).flex().child(self.seek_bar("np-seek", None, cx)))
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_between()
                    .text_size(tx(12.0))
                    .text_color(c(DIM))
                    .child(fmt_time(pos))
                    .child(fmt_time(dur)),
            );

        // Sound, add to playlist, radio, lyrics, queue.
        let sound = self
            .np_round("npc-sound", IconName::SlidersHorizontal, 44.0, false, cx)
            .when(sound_marked, |d| {
                d.child(div().absolute().top(px(8.0)).right(px(8.0)).size(px(7.0)).rounded_full().bg(c(ACCENT)))
            })
            .child(self.sound_anchor())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_sound_panel(cx)));
        let tp = t.clone();
        let add = self
            .np_round("npc-add", IconName::ListPlus, 44.0, false, cx)
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let items = this.playlist_items(&tp, cx);
                this.open_menu(ev.position(), items, 230.0, cx)
            }));
        let tr = t.clone();
        let radio_b = self
            .np_round("npc-radio", IconName::Radio, 44.0, radio.is_some(), cx)
            .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::StartRadio(tr.clone()), w, cx)));
        let td = t.clone();
        let dl = (!local).then(|| {
            self.np_round("npc-dl", IconName::Download, 44.0, false, cx)
                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::Download(td.clone()), w, cx)))
        });
        let lyrics = self
            .np_round("npc-lyrics", IconName::MicVocal, 44.0, mode == RightMode::Lyrics, cx)
            .on_click(cx.listener(|this, _, _, cx| this.set_right(RightMode::Lyrics, cx)));
        let queue = self
            .np_round("npc-queue", IconName::ListEnd, 44.0, mode == RightMode::Queue, cx)
            .on_click(cx.listener(|this, _, _, cx| this.set_right(RightMode::Queue, cx)));
        let actions = div()
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .child(sound)
            .child(add)
            .child(radio_b)
            .children(dl)
            .child(lyrics)
            .child(queue);

        let banner = self.glow.banner.clone().filter(|_| p.banners);
        let bg = banner.map(|b| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(div().absolute().top_0().left_0().size_full().opacity(0.35).child(super::widgets::stretched_image(b, ObjectFit::Cover, gpui_kit::px(0.0))))
                .child(div().absolute().top_0().left_0().size_full().bg(linear_gradient(
                    180.0,
                    linear_color_stop(c(PANEL).opacity(0.2), 0.0),
                    linear_color_stop(c(PANEL), 0.92),
                )))
        });
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .child(super::widgets::probe(&host))
            .children(bg)
            .children(glow)
            .child(
                div()
                    .id("np-page")
                    .size_full()
                    .relative()
                    .px(px(lay.pad()))
                    // The page fills the window (glow and banner under the status bar and
                    // the tabs); its content keeps clear of them.
                    .pt(px(lay.inset_top + 8.0))
                    .pb(px(16.0 + COMPACT_NAV_H + lay.inset_bottom))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(header)
                    .child(if cover_only {
                        div().flex_none().h(px(art_top + art)).pt(px(art_top)).child(stage)
                    } else {
                        div().flex_1().min_h_0().child(stage)
                    })
                    .child(enter(song, ("np-in-song", sid), 1))
                    .child(seek)
                    .child(self.transport("np", 64.0, cx))
                    .child(if cover_only {
                        div().flex_1().min_h_0().flex().flex_col().justify_end().child(actions)
                    } else {
                        div().flex_none().child(actions)
                    }),
            )
            .into_any_element()
    }

    /// A round button: tonal at rest, filled in the accent when `on`.
    fn np_round(&mut self, key: &str, glyph: IconName, size: f32, on: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let hovered = self.is_hover(key);
        let (rest, hover, press, fg) = if on {
            (c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS), c(ON_ACCENT))
        } else {
            (c(TEXT).opacity(0.08), c(TEXT).opacity(0.14), c(TEXT).opacity(0.2), if hovered { c(TEXT) } else { c(DIM) })
        };
        self.surface(key.to_string(), rest, hover, press, size / 2.0, cx)
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon(glyph, (size * 0.42).round(), fg))
    }

    /// Like / unlike the playing song (a round button, filled while liked).
    fn np_like_btn(&mut self, t: &TrackRow, cx: &mut Context<Self>) -> Stateful<Div> {
        let liked = self.state.read(cx).is_liked(&t.key);
        let tl = t.clone();
        self.np_round("np-like", IconName::Heart, 44.0, liked, cx)
            .tooltip(super::widgets::tip(if liked { "Remove from likes" } else { "Add to likes" }))
            .on_click(cx.listener(move |this, _, _, cx| {
                let t = tl.clone();
                this.state.update(cx, |s, cx| s.toggle_like(&t, cx))
            }))
    }
}

impl NoxxApp {
    /// An artist name that opens the artist page (discover.js: the player bar
    /// and panel artist, nowplaying.js credits). Callers set size and colour.
    pub(super) fn artist_link(&mut self, key: impl Into<SharedString>, t: &TrackRow, cx: &mut Context<Self>) -> Stateful<Div> {
        let at = t.clone();
        div()
            .id(key.into())
            .min_w_0()
            .truncate()
            .cursor_pointer()
            .hover(|s| s.text_color(c(TEXT)).underline())
            .child(t.artist.clone())
            .on_click(cx.listener(move |this, _, w, cx| {
                cx.stop_propagation();
                this.run(Cmd::GoArtist(at.clone()), w, cx)
            }))
    }

    /// A song title that opens its album when it has one (the menu's "Go to album").
    pub(super) fn title_link(&mut self, key: impl Into<SharedString>, t: &TrackRow, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = div().id(key.into()).min_w_0().truncate().child(t.title.clone());
        if t.album.is_none() {
            return d;
        }
        let at = t.clone();
        d.cursor_pointer()
            .hover(|s| s.underline())
            .on_click(cx.listener(move |this, _, w, cx| {
                cx.stop_propagation();
                this.run(Cmd::GoAlbum(at.clone()), w, cx)
            }))
    }

    /// The now-playing actions under the transport: add to playlist, radio,
    /// copy link, download, the queue and full-screen lyrics.
    fn np_actions(&mut self, t: &TrackRow, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let radio_on = st.player.radio.is_some();
        let has_link = t.url.is_some();
        let local = t.source == Source::Local;
        let tp = t.clone();
        let add = self
            .np_round("np-add", IconName::ListPlus, 40.0, false, cx)
            .tooltip(super::widgets::tip("Add to playlist"))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let items = this.playlist_items(&tp, cx);
                this.open_menu(ev.position(), items, 230.0, cx)
            }));
        let tr = t.clone();
        let radio = self
            .np_round("np-radio", IconName::Radio, 40.0, radio_on, cx)
            .tooltip(super::widgets::tip(if radio_on { "Radio is on: restart it from this song" } else { "Start radio" }))
            .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::StartRadio(tr.clone()), w, cx)));
        let tl = t.clone();
        let link = has_link.then(|| {
            self.np_round("np-link", IconName::Link, 40.0, false, cx)
                .tooltip(super::widgets::tip("Copy link"))
                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::CopyLink(tl.clone()), w, cx)))
        });
        let td = t.clone();
        let dl = (!local).then(|| {
            self.np_round("np-dl", IconName::Download, 40.0, false, cx)
                .tooltip(super::widgets::tip("Download"))
                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::Download(td.clone()), w, cx)))
        });
        let queue = self
            .np_round("np-queue", IconName::ListEnd, 40.0, false, cx)
            .tooltip(super::widgets::tip("Open queue"))
            .on_click(cx.listener(|this, _, _, cx| this.open_queue(cx)));
        let tv = self
            .np_round("np-tv", IconName::Expand, 40.0, false, cx)
            .tooltip(super::widgets::tip("Full-screen lyrics (F)"))
            .on_click(cx.listener(|this, _, window, cx| this.set_tv(true, window, cx)));
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(add)
            .child(radio)
            .children(link)
            .children(dl)
            .child(queue)
            .child(tv)
            .into_any_element()
    }

    /// Leave now playing for the queue in the right panel (nowplaying.js "Open queue").
    pub(super) fn open_queue(&mut self, cx: &mut Context<Self>) {
        if self.right != RightMode::Queue {
            self.right_gen += 1;
        }
        self.right = RightMode::Queue;
        if self.route == Route::NowPlaying {
            if self.back.is_empty() {
                self.go(Route::Home, cx);
            } else {
                self.go_back(cx);
            }
        }
        cx.notify();
    }

    /// The up-next list in place of the lyrics (the panel's "Up next" tab).
    fn np_up_next(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let up = self.state.read(cx).player.upcoming(50);
        if up.is_empty() {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.0))
                .child(shape_badge("np-q-empty", PUFFY_SQUARE, CLOVER_8, 72.0, c(TEXT).opacity(0.08), IconName::ListMusic, c(DIM), 28.0))
                .child(div().text_size(tx(18.0)).font_weight(FontWeight::LIGHT).text_color(c(DIM)).child("Nothing queued"))
                .into_any_element();
        }
        let rows: Vec<AnyElement> = up.iter().enumerate().map(|(i, t)| self.queue_row(t, i, true, false, cx)).collect();
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id("np-upnext")
                    .size_full()
                    .overflow_y_scroll().restrict_scroll_to_axis()
                    .track_scroll(&self.right_scroll)
                    .py(px(8.0))
                    .children(rows),
            )
            .child(super::widgets::scrollbar(&self.right_scroll))
            .into_any_element()
    }

    /// The tiles under the lyrics (nowplaying.js): About the artist (SoundCloud),
    /// Credits, and Next in queue while the lyrics show.
    fn np_cards(&mut self, t: &TrackRow, with_next: bool, sid: u64, fit: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let st = self.state.read(cx);
        let p = st.prefs.clone();
        let signed_in = st.account.signed_in;
        let next = with_next.then(|| st.player.upcoming(1).into_iter().next()).flatten();
        let named = !t.artist.trim().is_empty() && !t.artist.to_lowercase().starts_with("unknown");
        let sc_id = t
            .artist_id
            .clone()
            .filter(|id| t.source == Source::SoundCloud && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
        if fit == 0 {
            return None;
        }
        let mut cards: Vec<AnyElement> = Vec::new();

        if p.np_show_artist && let Some(id) = sc_id {
            let page = match self.state.read(cx).artists.get(&id) {
                None => {
                    self.state.update(cx, |s, cx| s.ensure_artist(&id, cx));
                    None
                }
                Some(l) => l.ready().cloned(),
            };
            if let Some(a) = page {
                let following = a.following;
                let fid = id.clone();
                let follow = signed_in.then(|| {
                    self.pill("np-follow", following.then_some(IconName::Check), if following { "Following" } else { "Follow" }, !following, 32.0, cx)
                        .text_size(tx(13.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = fid.clone();
                            this.state.update(cx, |s, cx| s.toggle_follow(&id, cx))
                        }))
                });
                let stats = a.artist.followers.map(|n| format!("{} followers", fmt_count(n))).unwrap_or_default();
                let name = self.artist_link("np-a-name", t, cx).text_size(tx(15.5)).font_weight(FontWeight::MEDIUM);
                let card = self
                    .np_card("artist", COOKIE_12, FLOWER, IconName::User, "About the artist", stats, None, cx)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(cover(a.artist.avatar.as_deref(), 44.0, 22.0))
                            .child(div().flex_1().min_w_0().flex().child(name))
                            .children(follow),
                    )
                    .children(a.bio.filter(|b| !b.trim().is_empty()).map(|b| {
                        div().text_size(tx(12.5)).text_color(c(DIM)).line_clamp(3).child(b.trim().to_string())
                    }));
                cards.push(enter(card, ("np-in-artist", sid), 4));
            }
        }

        if p.np_show_credits {
            let role = match t.source {
                Source::YouTube | Source::YouTubeMusic => "Channel",
                Source::Local => "Artist",
                _ => "Main artist",
            };
            let source_icon = match t.source {
                Source::YouTube | Source::YouTubeMusic => IconName::CirclePlay,
                Source::Local => IconName::HardDrive,
                _ => IconName::Cloud,
            };
            let facts = [t.album.clone(), t.genre.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let name = if named {
                self.artist_link("np-c-name", t, cx).into_any_element()
            } else {
                div().truncate().child(t.artist.clone()).into_any_element()
            };
            let ta = t.clone();
            let show = named.then(|| {
                self.pill("np-c-open", None, "Show artist", false, 32.0, cx)
                    .text_size(tx(13.0))
                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::GoArtist(ta.clone()), w, cx)))
            });
            let sub = if facts.is_empty() { t.source.label().to_string() } else { format!("{} · {facts}", t.source.label()) };
            let card = self
                .np_card("credits", SUNNY, COOKIE_9, source_icon, "Credits", sub, None, cx)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().flex().text_size(tx(15.5)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(name))
                                .child(div().text_size(tx(12.5)).text_color(c(DIM)).child(role)),
                        )
                        .children(show),
                );
            cards.push(enter(card, ("np-in-credits", sid), 5));
        }

        if let Some(n) = next {
            let row = self
                .surface("np-q-row", c(TEXT).opacity(0.0), c(TEXT).opacity(0.07), c(TEXT).opacity(0.12), 16.0, cx)
                .flex()
                .items_center()
                .gap(px(12.0))
                .p(px(6.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.play_upcoming(0, cx))))
                .child(cover(n.artwork.as_deref(), 40.0, 12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_size(tx(14.0)).font_weight(FontWeight::MEDIUM).child(n.title.clone()))
                        .child(div().flex().child(self.artist_link("np-q-artist", &n, cx).text_size(tx(12.5)).text_color(c(DIM)))),
                );
            let open = self
                .np_round("np-q-open", IconName::ListEnd, 32.0, false, cx)
                .tooltip(super::widgets::tip("Open queue"))
                .on_click(cx.listener(|this, _, _, cx| this.open_queue(cx)))
                .into_any_element();
            let card = self.np_card("next", CLOVER_4, PUFFY_SQUARE, IconName::ListMusic, "Next in queue", String::new(), Some(open), cx).child(row);
            cards.push(enter(card, ("np-in-next", sid), 6));
        }
        cards.truncate(fit);
        (!cards.is_empty()).then(|| div().flex().gap(px(14.0)).children(cards).into_any_element())
    }

    /// A tile with a turning shape badge, a light title and caption, and on the
    /// right either `action` or a × that hides it (Settings > Interface brings it back).
    #[allow(clippy::too_many_arguments)]
    fn np_card(
        &mut self,
        which: &'static str,
        a: usize,
        b: usize,
        glyph: IconName,
        title: &'static str,
        sub: String,
        action: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Div {
        let action = action.unwrap_or_else(|| {
            let key = format!("np-hide-{which}");
            let hovered = self.is_hover(&key);
            self.surface(key, c(TEXT).opacity(0.0), c(TEXT).opacity(0.1), c(TEXT).opacity(0.16), 14.0, cx)
                .size(px(28.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon(IconName::X, 13.0, if hovered { c(TEXT) } else { c(MUTE) }))
                .tooltip(super::widgets::tip("Hide this card"))
                .on_click(cx.listener(move |this, _, w, cx| {
                    let f: std::rc::Rc<dyn Fn(&mut crate::model::Prefs)> = if which == "artist" {
                        std::rc::Rc::new(|p| p.np_show_artist = false)
                    } else {
                        std::rc::Rc::new(|p| p.np_show_credits = false)
                    };
                    this.run(Cmd::Prefs(f), w, cx);
                    this.info("Hidden. Bring it back in Settings > Interface", cx);
                }))
                .into_any_element()
        });
        let badge = shape_badge(
            SharedString::from(format!("np-badge-{which}")),
            a,
            b,
            38.0,
            c(ACCENT),
            glyph,
            c(ON_ACCENT),
            17.0,
        );
        np_tile_bg()
            .flex_1()
            .min_w_0()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(badge)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().text_size(tx(16.0)).line_height(tx(20.0)).text_color(c(TEXT)).child(title))
                            .when(!sub.is_empty(), |d| d.child(div().truncate().text_size(tx(12.0)).text_color(c(DIM)).child(sub))),
                    )
                    .child(action),
            )
    }
}
