//! The full now-playing page (nowplaying.js "Large" layout, widened to the
//! main panel): the cover over its blurred banner with the album glow, the
//! song, the controls, then lyrics (or "Up next") and the credits card.

use super::lyrics_view::LyricsSize;
use super::widgets::{cover, soft_shadow, tiny};
use super::{Cmd, Layout, NoxxApp, RightMode, Route};
use crate::assets::icon;
use crate::model::{Source, TrackRow, fmt_count, fmt_time};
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
        let t_like = t.clone();
        let like = self
            .icon_btn("np-like", IconName::Heart, 38.0, 19.0, liked, cx)
            .when(liked, |d| d.child(div().absolute().size_full().flex().items_center().justify_center().child(crate::assets::heart(true, 19.0, c(ACCENT)))))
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
                    .child(super::widgets::probe(&cover_cell))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .when(!shaped, |d| d.rounded(rx(16.0)).shadow(soft_shadow()))
                            .child(if shaped {
                                self.np_cover("np", t.artwork.as_deref(), art, window, cx)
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
                                self.title_link("np-title", &t, cx)
                                    .max_w_full()
                                    .text_size(tx(22.0))
                                    .font_weight(FontWeight::EXTRA_BOLD),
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
            .child(self.np_actions(&t, cx))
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

        // Right column (nowplaying.js toolbar): Lyrics | Up next, the lyrics
        // bar, lyrics or the up-next list, then the cards.
        let tab_next = p.lyrics_tab_next;
        let tabs = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(3.0))
            .rounded(rx(16.0))
            .bg(c(GROUND).opacity(0.25))
            .child(
                self.icon_btn("np-tab-ly", IconName::MicVocal, 28.0, 14.0, !tab_next, cx)
                    .rounded(rx(14.0))
                    .tooltip(super::widgets::tip("Lyrics"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.run(Cmd::Prefs(std::rc::Rc::new(|p| p.lyrics_tab_next = false)), w, cx)
                    })),
            )
            .child(
                self.icon_btn("np-tab-next", IconName::ListMusic, 28.0, 14.0, tab_next, cx)
                    .rounded(rx(14.0))
                    .tooltip(super::widgets::tip("Up next"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.run(Cmd::Prefs(std::rc::Rc::new(|p| p.lyrics_tab_next = true)), w, cx)
                    })),
            );
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(tabs)
            .child(div().flex_1().min_w_0().child(if tab_next {
                div()
                    .px(px(6.0))
                    .text_size(tx(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(MUTE))
                    .child("Up next")
                    .into_any_element()
            } else {
                self.lyrics_bar(cx)
            }));
        let body = if tab_next {
            self.np_up_next(cx)
        } else {
            self.lyrics_panel(LyricsSize::Page, dt, window, cx)
        };
        let cards = self.np_cards(&t, !tab_next, cx);
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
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
                    .gap(px(32.0))
                    .child(div().h_full().flex().items_center().child(left))
                    .child(right),
            )
            .into_any_element()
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
            .icon_btn("np-add", IconName::ListPlus, 36.0, 17.0, false, cx)
            .tooltip(super::widgets::tip("Add to playlist"))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let items = this.playlist_items(&tp, cx);
                this.open_menu(ev.position(), items, 230.0, cx)
            }));
        let tr = t.clone();
        let radio = self
            .icon_btn("np-radio", IconName::Radio, 36.0, 17.0, radio_on, cx)
            .tooltip(super::widgets::tip(if radio_on { "Radio is on: restart it from this song" } else { "Start radio" }))
            .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::StartRadio(tr.clone()), w, cx)));
        let tl = t.clone();
        let link = has_link.then(|| {
            self.icon_btn("np-link", IconName::Link, 36.0, 17.0, false, cx)
                .tooltip(super::widgets::tip("Copy link"))
                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::CopyLink(tl.clone()), w, cx)))
        });
        let td = t.clone();
        let dl = (!local).then(|| {
            self.icon_btn("np-dl", IconName::Download, 36.0, 17.0, false, cx)
                .tooltip(super::widgets::tip("Download"))
                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::Download(td.clone()), w, cx)))
        });
        let queue = self
            .icon_btn("np-queue", IconName::ListEnd, 36.0, 17.0, false, cx)
            .tooltip(super::widgets::tip("Open queue"))
            .on_click(cx.listener(|this, _, _, cx| this.open_queue(cx)));
        let tv = self
            .icon_btn("np-tv", IconName::Expand, 36.0, 17.0, false, cx)
            .tooltip(super::widgets::tip("Full-screen lyrics (F)"))
            .on_click(cx.listener(|this, _, window, cx| this.set_tv(true, window, cx)));
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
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
                .items_center()
                .justify_center()
                .text_size(tx(14.0))
                .text_color(c(DIM))
                .child("Nothing queued")
                .into_any_element();
        }
        let rows: Vec<AnyElement> = up.iter().enumerate().map(|(i, t)| self.queue_row(t, i, true, cx)).collect();
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id("np-upnext")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.right_scroll)
                    .children(rows),
            )
            .child(super::widgets::scrollbar(&self.right_scroll))
            .into_any_element()
    }

    /// The cards under the lyrics (nowplaying.js): About the artist (SoundCloud),
    /// Credits, and Next in queue while the lyrics show.
    fn np_cards(&mut self, t: &TrackRow, with_next: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let st = self.state.read(cx);
        let p = st.prefs.clone();
        let signed_in = st.account.signed_in;
        let next = with_next.then(|| st.player.upcoming(1).into_iter().next()).flatten();
        let named = !t.artist.trim().is_empty() && !t.artist.to_lowercase().starts_with("unknown");
        let sc_id = t
            .artist_id
            .clone()
            .filter(|id| t.source == Source::SoundCloud && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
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
                    self.surface("np-follow", if following { c(TEXT).opacity(0.0) } else { c(TEXT).opacity(0.1) }, c(HOVER), c(HIGHEST), 14.0, cx)
                        .h(px(28.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .border_1()
                        .border_color(c(TEXT).opacity(0.25))
                        .cursor_pointer()
                        .text_size(tx(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if following { "Following" } else { "Follow" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = fid.clone();
                            this.state.update(cx, |s, cx| s.toggle_follow(&id, cx))
                        }))
                });
                let stats = a.artist.followers.map(|n| format!("{} followers", fmt_count(n)));
                let name = self
                    .artist_link("np-a-name", t, cx)
                    .text_size(tx(15.0))
                    .font_weight(FontWeight::BOLD);
                cards.push(
                    self.np_card("artist", "About the artist", cx)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.0))
                                .child(cover(a.artist.avatar.as_deref(), 48.0, 24.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(name)
                                        .children(stats.map(|s| div().text_size(tx(12.0)).text_color(c(DIM)).child(s))),
                                )
                                .children(follow),
                        )
                        .children(a.bio.filter(|b| !b.trim().is_empty()).map(|b| {
                            div().text_size(tx(12.0)).text_color(c(DIM)).line_clamp(3).child(b.trim().to_string())
                        }))
                        .into_any_element(),
                );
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
                div().child(t.artist.clone()).into_any_element()
            };
            let ta = t.clone();
            let show = named.then(|| {
                div()
                    .id("np-c-open")
                    .text_size(tx(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(DIM))
                    .cursor_pointer()
                    .hover(|s| s.text_color(c(TEXT)).underline())
                    .child("Show artist")
                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::GoArtist(ta.clone()), w, cx)))
            });
            cards.push(
                self.np_card("credits", "Credits", cx)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().flex().text_size(tx(14.5)).font_weight(FontWeight::SEMIBOLD).child(name))
                                    .child(div().text_size(tx(12.0)).text_color(c(DIM)).child(role)),
                            )
                            .children(show),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(tx(12.0))
                            .text_color(c(MUTE))
                            .child(icon(source_icon, 13.0, c(MUTE)))
                            .child(t.source.label())
                            .when(!facts.is_empty(), |d| d.child(div().truncate().child(format!("· {facts}")))),
                    )
                    .into_any_element(),
            );
        }

        if let Some(n) = next {
            let row = self
                .surface("np-q-row", c(HOVER).opacity(0.0), c(HOVER), c(HIGHEST), 9.0, cx)
                .flex()
                .items_center()
                .gap(px(10.0))
                .p(px(4.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.play_upcoming(0, cx))))
                .child(cover(n.artwork.as_deref(), 36.0, 6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_size(tx(13.5)).font_weight(FontWeight::SEMIBOLD).child(n.title.clone()))
                        .child(self.artist_link("np-q-artist", &n, cx).text_size(tx(12.0)).text_color(c(DIM))),
                );
            let open = div()
                .id("np-q-open")
                .text_size(tx(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(DIM))
                .cursor_pointer()
                .hover(|s| s.text_color(c(TEXT)).underline())
                .child("Open queue")
                .on_click(cx.listener(|this, _, _, cx| this.open_queue(cx)));
            cards.push(
                div()
                    .flex_1()
                    .min_w_0()
                    .p(px(14.0))
                    .rounded(rx(14.0))
                    .bg(c(RAISED).opacity(0.8))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(div().flex().items_center().justify_between().child(tiny("Next in queue")).child(open))
                    .child(row)
                    .into_any_element(),
            );
        }
        (!cards.is_empty()).then(|| div().flex().gap(px(12.0)).children(cards).into_any_element())
    }

    /// A card shell with its title and a × that hides it (Settings > Interface brings it back).
    fn np_card(&mut self, which: &'static str, title: &'static str, cx: &mut Context<Self>) -> Div {
        let hide = self
            .icon_btn(SharedString::from(format!("np-hide-{which}")), IconName::X, 22.0, 12.0, false, cx)
            .tooltip(super::widgets::tip("Hide this card"))
            .on_click(cx.listener(move |this, _, w, cx| {
                let f: std::rc::Rc<dyn Fn(&mut crate::model::Prefs)> = if which == "artist" {
                    std::rc::Rc::new(|p| p.np_show_artist = false)
                } else {
                    std::rc::Rc::new(|p| p.np_show_credits = false)
                };
                this.run(Cmd::Prefs(f), w, cx);
                this.info("Hidden. Bring it back in Settings > Interface", cx);
            }));
        div()
            .flex_1()
            .min_w_0()
            .p(px(14.0))
            .rounded(rx(14.0))
            .bg(c(RAISED).opacity(0.8))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(div().flex().items_center().justify_between().child(tiny(title)).child(hide))
    }
}
