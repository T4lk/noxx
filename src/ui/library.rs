//! Library (the minimal look's "Library" with tabs): Songs (likes), Playlists,
//! History, My files; and Downloads. Each page opens with a header tile (a shape
//! badge, the title in large light type, a caption and pill actions). Long lists are
//! virtualized: the header stays put and only the visible rows are built.

use super::expressive::*;
use super::home::{card_w, per_row};
use super::tracks::RowOpts;
use super::widgets::{avatar, cover, empty_state};
use super::{LibTab, Layout, ListSrc, NoxxApp, Route};
use crate::assets::icon;
use crate::likes::ListSearch;
use crate::model::{AlbumCard, ArtistCard, DownloadState, LikeSource, LikesFilter, PlaylistCard, PlaylistKind, Source, fmt_count, fmt_total, plural};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashMap;

/// Grid cards' corners.
const CARD_R: f32 = 20.0;
/// Header pills' height.
const PILL_H: f32 = 42.0;
/// Header buttons' height: [`PILL_H`], or a bigger tap target on a phone.
pub(super) fn head_h(compact: bool) -> f32 {
    if compact { 48.0 } else { PILL_H }
}
thread_local! {
    /// Phone tab chip rows (Library, Settings): each one's scroll and the chip it last opened on.
    static CHIP_ROWS: RefCell<HashMap<&'static str, (ScrollHandle, usize)>> = RefCell::new(HashMap::new());
}

/// One line of phone chips that scrolls sideways out to the screen edges (like the
/// home shelves). `open`: the open chip and how many there are; when it changes the
/// row scrolls to it. These rows overflow by a chip or two, so a chip in the back half
/// scrolls to the end, else to the start.
pub(super) fn hscroll(id: &'static str, row: AnyElement, open: Option<(usize, usize)>) -> AnyElement {
    let handle = open.map(|(ix, n)| {
        CHIP_ROWS.with(|m| {
            let mut m = m.borrow_mut();
            let (h, last) = m.entry(id).or_insert_with(|| (ScrollHandle::new(), usize::MAX));
            if *last != ix {
                *last = ix;
                let x = if 2 * ix >= n { -1.0e4 } else { 0.0 };
                h.set_offset(point(gpui_kit::px(x), gpui_kit::px(0.0)));
            }
            h.clone()
        })
    });
    div()
        .id(id)
        .mx(px(-COMPACT_PAD))
        .flex()
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .when_some(handle, |d, h| d.track_scroll(&h))
        .child(div().flex().flex_none().px(px(COMPACT_PAD)).child(row))
        .into_any_element()
}

/// Rows that get an entrance (longer lists just appear).
const ENTER_MAX: usize = 24;

/// The badge of a Library page: two shapes it breathes between, and its glyph.
fn lib_badge(tab: LibTab) -> (usize, usize, IconName) {
    match tab {
        LibTab::Likes => (COOKIE_12, FLOWER, IconName::Heart),
        LibTab::Playlists => (PUFFY_SQUARE, CLOVER_4, IconName::ListMusic),
        LibTab::History => (SUNNY, COOKIE_9, IconName::Clock),
        LibTab::Downloads => (CLOVER_8, SOFT_BURST, IconName::Download),
        LibTab::Files => (COOKIE_9, PUFFY_SQUARE, IconName::FileMusic),
    }
}

impl NoxxApp {
    /// noxx's tab chips: pills, the filled accent pill sliding to the picked one. They
    /// wrap onto more lines, or (`wrap` false) stay on one, for a horizontal scroller.
    pub fn chips<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        options: &[(T, String)],
        current: T,
        on_pick: impl Fn(&mut Self, T, &mut Context<Self>) + Clone + 'static,
        wrap: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sel = options.iter().position(|(v, _)| *v == current).map(|i| format!("{key}-{i}"));
        let (thumb, grp) = self.group_pill(&format!("chips:{key}"), sel.as_deref(), c(ACCENT), 17.0, crate::motion::Path::Slide, crate::motion::FADE_MS);
        let mut row = div().relative().flex().when(wrap, |d| d.flex_wrap()).items_center().gap(px(8.0)).child(thumb);
        for (i, (val, label)) in options.iter().enumerate() {
            let on = *val == current;
            let k = format!("{key}-{i}");
            let hovered = self.is_hover(&k);
            let probe = self.pill_probe(&grp, &k);
            let val = *val;
            let pick = on_pick.clone();
            let clear = c(TEXT).opacity(0.0);
            row = row.child(
                self.surface(
                    k,
                    if on { clear } else { c(TEXT).opacity(0.07) },
                    if on { clear } else { c(TEXT).opacity(0.12) },
                    if on { clear } else { c(TEXT).opacity(0.17) },
                    17.0,
                    cx,
                )
                .child(probe)
                .flex_none()
                .h(px(34.0))
                .px(px(16.0))
                .flex()
                .items_center()
                .text_size(tx(13.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on {
                    c(ON_ACCENT)
                } else if hovered {
                    c(TEXT)
                } else {
                    c(DIM)
                })
                .cursor_pointer()
                .child(label.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    pick(this, val, cx);
                    cx.notify();
                })),
            );
        }
        row.into_any_element()
    }

    /// The page's title in its header tile (the minimal layout's tabs sit above it).
    fn lib_title(&self, tab: LibTab) -> &'static str {
        match tab {
            LibTab::Likes => "Likes",
            LibTab::Playlists => "Playlists",
            LibTab::History => "History",
            LibTab::Files => "My files",
            LibTab::Downloads => "Downloads",
        }
    }

    /// The Library tabs (the full layout's rail has its own). On a phone: one scrolling
    /// line of chips, Downloads included.
    fn lib_tabs(&mut self, tab: LibTab, compact: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !compact && super::glow::full_layout(&self.state.read(cx).prefs) {
            return None;
        }
        let show_local = self.state.read(cx).prefs.show_local;
        let mut opts = vec![
            // The phone's chip names the page it opens.
            (LibTab::Likes, if compact { "Likes" } else { "Songs" }.to_string()),
            (LibTab::Playlists, "Playlists".to_string()),
            (LibTab::History, "History".to_string()),
        ];
        if show_local {
            opts.push((LibTab::Files, "My files".to_string()));
        }
        if compact {
            opts.push((LibTab::Downloads, "Downloads".to_string()));
        }
        let chips = self.chips("lib-tab", &opts, tab, |this, t, cx| this.go(Route::Library(t), cx), !compact, cx);
        let open = opts.iter().position(|o| o.0 == tab).map(|i| (i, opts.len()));
        Some(if compact { hscroll("lib-tabs", chips, open) } else { chips })
    }


    /// [`Self::page`] with the layout's padding (narrower on a phone).
    pub(super) fn lay_page(&mut self, lay: Layout, id: &'static str, children: Vec<AnyElement>) -> AnyElement {
        super::home::set_page_layout(&lay);
        self.page(id, children)
    }

    /// A page's header: the tabs, then the tile with the badge, the title, a caption
    /// and the actions.
    /// On a phone the actions always go on their own line, under the title.
    fn lib_head(&self, tab: LibTab, title: &str, tabs: Option<AnyElement>, sub: String, actions: Vec<AnyElement>, compact: bool) -> AnyElement {
        if compact {
            // A phone: the top bar says Library and the chips name the tab, so no title
            // tile: one line, the count on the left and the actions on the right.
            let line = div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(div().flex_1().min_w_0().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(count_caption(&sub)))
                .child(div().flex_none().flex().items_center().gap(px(8.0)).children(actions));
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .children(tabs)
                .child(enter(line, ("lib-head", tab as u64), 0))
                .into_any_element();
        }
        let (a, b, glyph) = lib_badge(tab);
        let (badge, glyph_size, title_size, title_lh) = if compact { (44.0, 18.0, 26.0, 31.0) } else { (56.0, 23.0, 32.0, 38.0) };
        let tile = div()
            .relative()
            .w_full()
            .rounded(rx(TILE_R))
            .bg(c(RAISED))
            .child(div().absolute().top_0().left_0().size_full().rounded(rx(TILE_R)).bg(linear_gradient(
                90.0,
                linear_color_stop(c(ACCENT).opacity(0.10), 0.0),
                linear_color_stop(c(ACCENT).opacity(0.0), 0.7),
            )))
            .child(
                div()
                    .relative()
                    .w_full()
                    .px(px(if compact { 16.0 } else { 20.0 }))
                    .py(px(if compact { 14.0 } else { 16.0 }))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(if compact { 14.0 } else { 16.0 }))
                    .child(
                        div()
                            .flex_1()
                            .when(compact, |d| d.w_full())
                            .when(!compact, |d| d.min_w(px(240.0)))
                            .flex()
                            .items_center()
                            .gap(px(if compact { 14.0 } else { 18.0 }))
                            .child(shape_badge(("lib-badge", tab as u64), a, b, badge, c(ACCENT), glyph, c(ON_ACCENT), glyph_size))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(tx(title_size))
                                            .line_height(tx(title_lh))
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(c(TEXT))
                                            .truncate()
                                            .child(title.to_string()),
                                    )
                                    .when(!sub.is_empty(), |d| d.child(div().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(sub))),
                            ),
                    )
                    .child(div().flex().flex_wrap().items_center().gap(px(8.0)).children(actions)),
            );
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(if compact { 12.0 } else { 14.0 }))
            .children(tabs)
            .child(enter(tile, ("lib-head", tab as u64), 0))
            .into_any_element()
    }

    /// [`Self::lib_head`] padded like the page, above a virtualized list.
    fn list_head(&self, lay: Layout, tab: LibTab, title: &str, tabs: Option<AnyElement>, sub: String, actions: Vec<AnyElement>) -> AnyElement {
        div()
            .flex_none()
            .pb(px(if lay.compact { 2.0 } else { 0.0 }))
            .px(px(lay.pad()))
            .pt(px(if lay.compact { 16.0 } else { 20.0 }))
            .pb(px(12.0))
            .child(self.lib_head(tab, title, tabs, sub, actions, lay.compact))
            .into_any_element()
    }

    /// A round tonal icon button (the header's sync, ⋯, radio).
    pub(super) fn lib_round(&mut self, key: &str, glyph: IconName, h: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        self.surface(key.to_string(), c(TEXT).opacity(0.1), c(TEXT).opacity(0.16), c(TEXT).opacity(0.22), h / 2.0, cx)
            .size(px(h))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon(glyph, 18.0, c(TEXT)))
    }

    /// Play (filled) + Shuffle (tonal) pills for a list ([`head_h`] tall).
    pub fn play_buttons(&mut self, key: &str, src: ListSrc, compact: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s1 = src.clone();
        let s2 = src;
        let h = head_h(compact);
        vec![
            self.pill(&format!("{key}-play"), Some(IconName::Play), "Play", true, h, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.play_all(&s1, false, cx)))
                .into_any_element(),
            self.pill(&format!("{key}-shuffle"), Some(IconName::Shuffle), "Shuffle", false, h, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.play_all(&s2, true, cx)))
                .into_any_element(),
        ]
    }

    /// A grid card (radius 20): the art, a title and a line under it; the fill fades in
    /// on hover.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lib_card(
        &mut self,
        key: String,
        art: AnyElement,
        title: String,
        sub: String,
        w: f32,
        round: bool,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.surface(key, c(TEXT).opacity(0.04), c(TEXT).opacity(0.09), c(TEXT).opacity(0.14), CARD_R, cx)
            .w(px(w))
            .flex_none()
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .when(round, |d| d.items_center())
            .cursor_pointer()
            .child(art)
            .child(
                div()
                    .w_full()
                    .px(px(4.0))
                    .pb(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .when(round, |d| d.text_center())
                            .text_size(tx(14.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(TEXT))
                            .child(title),
                    )
                    .child(div().w_full().truncate().when(round, |d| d.text_center()).text_size(tx(13.0)).text_color(c(DIM)).child(sub)),
            )
            .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
    }

    /// A playlist as a grid card (Liked Songs: a heart on a cookie).
    fn lib_playlist_card(&mut self, p: &PlaylistCard, w: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = p.id.clone();
        let kind = p.kind;
        let a = w - 20.0;
        let art = if kind == PlaylistKind::Liked {
            div()
                .size(px(a))
                .flex_none()
                .rounded(rx(14.0))
                .bg(c(ACCENT).opacity(0.16))
                .flex()
                .items_center()
                .justify_center()
                .child(shape_badge("lib-liked-card", COOKIE_12, FLOWER, a * 0.6, c(ACCENT), IconName::Heart, c(ON_ACCENT), a * 0.22))
                .into_any_element()
        } else {
            cover(p.artwork.as_deref(), a, 14.0)
        };
        self.lib_card(
            format!("pc-{}", p.id),
            art,
            p.title.clone(),
            p.subtitle.clone(),
            w,
            false,
            move |this, cx| {
                let r = match kind {
                    PlaylistKind::Mix => Route::Mix(id.clone()),
                    PlaylistKind::Album => Route::Album(id.clone()),
                    _ => Route::Playlist(id.clone()),
                };
                this.go(r, cx)
            },
            cx,
        )
    }

    /// A playlist as a phone row (64 tall): the cover, the title and "Playlist · N songs".
    fn lib_playlist_row(&mut self, p: &PlaylistCard, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = p.id.clone();
        let kind = p.kind;
        let art = if kind == PlaylistKind::Liked {
            div()
                .size(px(56.0))
                .flex_none()
                .rounded(rx(12.0))
                .bg(c(ACCENT).opacity(0.16))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(IconName::Heart, 22.0, c(ACCENT)))
                .into_any_element()
        } else {
            cover(p.artwork.as_deref(), 56.0, 12.0)
        };
        let what = match kind {
            PlaylistKind::Album => "Album",
            PlaylistKind::Mix => "Mix",
            _ => "Playlist",
        };
        self.surface(format!("pr-{}", p.id), c(TEXT).opacity(0.0), c(TEXT).opacity(0.07), c(TEXT).opacity(0.12), 16.0, cx)
            .h(px(64.0))
            .w_full()
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(14.0))
            .cursor_pointer()
            .child(art)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(div().truncate().text_size(tx(15.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(p.title.clone()))
                    .child(div().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(format!("{what} · {}", plural(p.track_count, "song", "songs")))),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let r = match kind {
                    PlaylistKind::Mix => Route::Mix(id.clone()),
                    PlaylistKind::Album => Route::Album(id.clone()),
                    _ => Route::Playlist(id.clone()),
                };
                this.go(r, cx)
            }))
    }

    /// An album or release as a grid card.
    pub(super) fn lib_album_card(&mut self, al: &AlbumCard, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let id = al.id.clone();
        let sub = match al.year {
            Some(y) => format!("{} · {y}", al.artist),
            None => al.artist.clone(),
        };
        self.lib_card(format!("al-{}", al.id), cover(al.artwork.as_deref(), w - 20.0, 14.0), al.title.clone(), sub, w, false, move |this, cx| this.go(Route::Album(id.clone()), cx), cx)
            .into_any_element()
    }

    /// An artist as a grid card (a round picture).
    pub(super) fn lib_artist_card(&mut self, ar: &ArtistCard, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let id = ar.id.clone();
        let sub = ar.followers.map(|f| format!("{} followers", fmt_count(f))).unwrap_or_else(|| "Artist".into());
        self.lib_card(format!("ac-{}", ar.id), avatar(ar.avatar.as_deref(), w - 20.0), ar.name.clone(), sub, w, true, move |this, cx| this.go(Route::Artist(id.clone()), cx), cx)
            .into_any_element()
    }

    /// A section title on a page: a small shape badge, the title and a count.
    fn lib_section(&self, key: (&'static str, u64), shapes: (usize, usize), glyph: IconName, title: &str, sub: String, body: AnyElement) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(shape_badge(key, shapes.0, shapes.1, 36.0, c(TEXT).opacity(0.12), glyph, c(TEXT), 16.0))
                    .child(div().text_size(tx(19.0)).text_color(c(TEXT)).child(title.to_string()))
                    .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(sub)),
            )
            .child(body)
            .into_any_element()
    }

    pub(super) fn library_view(&mut self, tab: LibTab, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        super::tracks::set_compact_rows(lay.compact);
        let failed = super::detail::failed_of(Some(&self.state.read(cx).library));
        if let Some(e) = failed {
            let tabs = self.lib_tabs(tab, lay.compact, cx);
            let el = super::widgets::failed_state(&e, cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.reload_library(cx))));
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.list_head(lay, tab, self.lib_title(tab), tabs, String::new(), vec![]))
                .child(el)
                .into_any_element();
        }
        if let Some(el) = Self::loading_state(&self.state.read(cx).library) {
            let tabs = self.lib_tabs(tab, lay.compact, cx);
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.list_head(lay, tab, self.lib_title(tab), tabs, String::new(), vec![]))
                .child(el)
                .into_any_element();
        }
        match tab {
            LibTab::Likes => self.likes_tab(lay, window, cx),
            LibTab::History => self.history_tab(lay, window, cx),
            LibTab::Files => self.files_tab(lay, window, cx),
            LibTab::Playlists => self.playlists_tab(lay, window, cx),
            LibTab::Downloads => self.downloads_view(lay, window, cx),
        }
    }

    /// The row under a list's header: `left` (filter chips) on the left, the search field
    /// on the right (Tauri `.lib-tools`). On a phone: the chips, then the field full width.
    fn tools_row(lay: Layout, left: Option<AnyElement>, search: AnyElement) -> AnyElement {
        if lay.compact {
            return div()
                .flex_none()
                .px(px(lay.pad()))
                .pb(px(10.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .children(left)
                .child(search)
                .into_any_element();
        }
        div()
            .flex_none()
            .px(px(28.0))
            .pb(px(10.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(div().flex_1().min_w_0().children(left))
            .child(search)
            .into_any_element()
    }

    /// What a list shows when its search matches nothing.
    fn no_match(what: &str, query: &str) -> AnyElement {
        empty_state(IconName::Search, "No matches", Some(format!("Nothing in {what} matches \u{201c}{}\u{201d}.", query.trim()).into()))
    }

    /// Likes: noxx, SoundCloud and Spotify likes in one list (app.js `renderLikes`, plus
    /// Spotify), with a chip per service.
    fn likes_tab(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.search_field(ListSearch::Likes, lay.compact, window, cx);
        let st = self.state.read(cx);
        let query = st.likes_page.query.trim().to_string();
        let page = &st.likes_page;
        let likes = &page.view;
        let total: u64 = likes.iter().map(|t| t.duration_ms).sum();
        let n = likes.len();
        let any = !page.all.is_empty();
        let filter = page.filter;
        let syncing = page.spotify_loading || st.integrations.sc_syncing;
        let sc = st.account.signed_in;
        let sp = page.spotify_connected;
        let sources = page.sources(sc);
        let counts: Vec<(LikesFilter, String)> = std::iter::once((LikesFilter::All, format!("All {}", page.all.len())))
            .chain(sources.iter().map(|&s| (LikesFilter::Only(s), format!("{} {}", s.label(), page.count(s)))))
            .collect();
        let mut sub = format!("{} · {} · {}", plural(n, "track", "tracks"), fmt_total(total), crate::likes::synced_text(sc, sp));
        if syncing {
            sub.push_str(" · syncing…");
        }
        let tabs = self.lib_tabs(LibTab::Likes, lay.compact, cx);
        let mut actions = self.play_buttons("likes", ListSrc::Likes, lay.compact, cx);
        if sc || sp {
            actions.push(
                self.lib_round("likes-sync", IconName::RefreshCw, head_h(lay.compact), cx)
                    .tooltip(super::widgets::tip("Sync likes now"))
                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.sync_all_likes(cx))))
                    .into_any_element(),
            );
        }
        let chips = (sources.len() >= 2 || (sources.len() == 1 && filter != LikesFilter::All))
            .then(|| self.likes_chips(&counts, filter, !lay.compact, cx))
            .map(|row| if lay.compact { hscroll("likes-src-row", row, None) } else { row });
        let head = self.list_head(lay, LibTab::Likes, self.lib_title(LibTab::Likes), tabs, sub, actions);
        let body = if n == 0 && any && !query.is_empty() {
            empty_state(IconName::Search, "No likes match", Some(format!("Nothing in your likes matches \u{201c}{query}\u{201d}.").into()))
        } else if n == 0 && any {
            let msg = match filter {
                LikesFilter::Only(LikeSource::SoundCloud) => "No SoundCloud likes yet. Heart a SoundCloud song while signed in.",
                LikesFilter::Only(LikeSource::Spotify) => "No Spotify Liked songs yet.",
                _ => "No noxx-only likes. Hearts on YouTube songs and files, or on anything while signed out, land here.",
            };
            empty_state(IconName::Heart, "Nothing here", Some(msg.into()))
        } else if n == 0 {
            empty_state(
                IconName::Heart,
                "Songs you like show up here",
                Some("Tap the heart on any song. Connect SoundCloud or Spotify to bring your likes along.".into()),
            )
        } else {
            self.track_list(ListSrc::Likes, RowOpts { hide_fav: true, like_badges: true }, cx)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .on_scroll(self.scroll_list_from_header(cx))
                    .child(head)
                    .children(any.then(|| Self::tools_row(lay, chips, search))),
            )
            .child(body)
            .into_any_element()
    }

    /// A list's search field, made the first time the list opens. Typing narrows the list
    /// (and jumps back to its top).
    /// `full`: the field takes the row's width (phone), else 260 px.
    fn search_field(&mut self, k: ListSearch, full: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let input = match self.lib_search.get(&k) {
            Some(i) => i.clone(),
            None => {
                let i = cx.new(|cx| InputState::new(window, cx).placeholder(k.placeholder()));
                let sub = cx.subscribe_in(&i, window, move |this: &mut Self, s, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let q = s.read(cx).value().to_string();
                        this.list_scroll.0.borrow().base_handle.set_offset(point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
                        this.state.update(cx, |st, cx| st.set_list_query(k, &q, cx));
                    }
                });
                self._subs.push(sub);
                self.lib_search.insert(k, i.clone());
                i
            }
        };
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let empty = input.read(cx).value().is_empty();
        let h = 40.0;
        let clear = (!empty).then(|| {
            let input = input.clone();
            self.lib_round(&format!("{}-search-clear", k.key()), IconName::X, 28.0, cx)
                .on_click(cx.listener(move |_, _, window, cx| input.update(cx, |s, cx| s.set_value("", window, cx))))
        });
        div()
            .id(SharedString::from(format!("{}-search", k.key())))
            .key_context("NoxxInput")
            .flex_none()
            .map(|d| if full { d.w_full() } else { d.w(px(260.0)) })
            .h(px(h))
            .rounded(rx(h / 2.0))
            .bg(if focused { c(RAISED) } else { c(FIELD) })
            .shadow(vec![BoxShadow {
                color: if focused { c(ACCENT).opacity(0.55) } else { ca(SEP) },
                offset: point(gpui_kit::px(0.0), gpui_kit::px(0.0)),
                blur_radius: gpui_kit::px(0.0),
                spread_radius: px(if focused { 1.5 } else { 1.0 }),
                inset: true,
            }])
            .flex()
            .items_center()
            .pl(px(15.0))
            .pr(px(6.0))
            .gap(px(8.0))
            .child(icon(IconName::Search, 15.0, if focused { c(ACCENT) } else { c(MUTE) }))
            .child(div().flex_1().min_w_0().text_size(tx(14.0)).child(Input::new(&input).appearance(false)))
            .children(clear)
            .into_any_element()
    }

    /// The source chips (All · noxx · SoundCloud · Spotify, with counts): the accent pill
    /// slides to the picked one (≤ 200 ms).
    fn likes_chips(&mut self, options: &[(LikesFilter, String)], current: LikesFilter, wrap: bool, cx: &mut Context<Self>) -> AnyElement {
        let sel = options.iter().position(|(f, _)| *f == current).map(|i| format!("likes-src-{i}"));
        let (thumb, grp) = self.group_pill("likes-src", sel.as_deref(), c(ACCENT), 16.0, crate::motion::Path::Slide, crate::motion::FADE_MS);
        let mut row = div()
            .relative()
            .flex()
            .when(wrap, |d| d.flex_wrap())
            .items_center()
            .gap(px(6.0))
            .child(thumb);
        for (i, (f, label)) in options.iter().enumerate() {
            let on = *f == current;
            let k = format!("likes-src-{i}");
            let hovered = self.is_hover(&k);
            let probe = self.pill_probe(&grp, &k);
            let clear = c(TEXT).opacity(0.0);
            let f = *f;
            row = row.child(
                self.surface(
                    k,
                    if on { clear } else { c(TEXT).opacity(0.07) },
                    if on { clear } else { c(TEXT).opacity(0.12) },
                    if on { clear } else { c(TEXT).opacity(0.17) },
                    16.0,
                    cx,
                )
                .relative()
                .child(probe)
                .flex_none()
                .h(px(32.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .text_size(tx(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on {
                    c(ON_ACCENT)
                } else if hovered {
                    c(TEXT)
                } else {
                    c(DIM)
                })
                .cursor_pointer()
                .child(label.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.list_scroll
                        .0
                        .borrow()
                        .base_handle
                        .set_offset(point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
                    this.state.update(cx, |s, cx| s.set_likes_filter(f, cx));
                    cx.notify();
                })),
            );
        }
        row.into_any_element()
    }

    fn history_tab(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.search_field(ListSearch::History, lay.compact, window, cx);
        let query = self.state.read(cx).lib_query.history.clone();
        let shown = super::tracks::tracks_of(self.state.read(cx), &ListSrc::History).len();
        let (n, total) = self
            .lib(cx)
            .map(|l| (l.history.len(), l.history.iter().map(|t| t.duration_ms).sum::<u64>()))
            .unwrap_or((0, 0));
        let tabs = self.lib_tabs(LibTab::History, lay.compact, cx);
        let mut actions = self.play_buttons("hist", ListSrc::History, lay.compact, cx);
        let wrapped = if lay.compact {
            self.lib_round("hist-wrapped", IconName::Sparkles, head_h(true), cx)
        } else {
            self.pill("hist-wrapped", Some(IconName::Sparkles), "Wrapped", false, PILL_H, cx)
        };
        actions.push(
            wrapped
                .on_click(cx.listener(|this, _, _, cx| this.go(Route::Wrapped, cx)))
                .into_any_element(),
        );
        actions.push(
            self.lib_round("hist-clear", IconName::Trash, head_h(lay.compact), cx)
                .tooltip(super::widgets::tip("Clear history"))
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.clear_history(cx))))
                .into_any_element(),
        );
        let sub = if n == 0 {
            "Recently played".to_string()
        } else {
            format!("Recently played · {} · {}", plural(n, "song", "songs"), fmt_total(total))
        };
        let head = self.list_head(lay, LibTab::History, self.lib_title(LibTab::History), tabs, sub, actions);
        let body = if n == 0 {
            empty_state(IconName::Clock, "Nothing played yet", Some("Songs you play show up here.".into()))
        } else if shown == 0 {
            Self::no_match("your history", &query)
        } else {
            self.track_list(ListSrc::History, RowOpts::default(), cx)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .on_scroll(self.scroll_list_from_header(cx))
                    .child(head)
                    .children((n > 0).then(|| Self::tools_row(lay, None, search))),
            )
            .child(body)
            .into_any_element()
    }

    fn files_tab(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.search_field(ListSearch::Files, lay.compact, window, cx);
        let query = self.state.read(cx).lib_query.files.clone();
        let shown = super::tracks::tracks_of(self.state.read(cx), &ListSrc::Files).len();
        let (n, total) = self
            .lib(cx)
            .map(|l| (l.local_files.len(), l.local_files.iter().map(|t| t.duration_ms).sum::<u64>()))
            .unwrap_or((0, 0));
        let folder = self.state.read(cx).prefs.music_folder.clone();
        let tabs = self.lib_tabs(LibTab::Files, lay.compact, cx);
        let mut actions = self.play_buttons("files", ListSrc::Files, lay.compact, cx);
        let folder_btn = if lay.compact {
            self.lib_round("files-folder", IconName::FolderOpen, head_h(true), cx)
        } else {
            self.pill("files-folder", Some(IconName::FolderOpen), "Music folder", false, PILL_H, cx)
        };
        actions.push(
            folder_btn
                .on_click(cx.listener(|this, _, _, cx| this.pick_folder(FolderPref::Music, cx)))
                .into_any_element(),
        );
        let mut sub = plural(n, "file", "files");
        if n > 0 {
            sub = format!("{sub} · {}", fmt_total(total));
        }
        if let Some(f) = folder {
            sub = format!("{sub} · {f}");
        }
        let head = self.list_head(lay, LibTab::Files, self.lib_title(LibTab::Files), tabs, sub, actions);
        let body = if n == 0 {
            empty_state(
                IconName::FileMusic,
                "No music files yet",
                Some("Pick your music folder, or drop files onto the window.".into()),
            )
        } else if shown == 0 {
            Self::no_match("your files", &query)
        } else {
            self.track_list(ListSrc::Files, RowOpts::default(), cx)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .on_scroll(self.scroll_list_from_header(cx))
                    .child(head)
                    .children((n > 0).then(|| Self::tools_row(lay, None, search))),
            )
            .child(body)
            .into_any_element()
    }

    fn playlists_tab(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(lib) = self.lib(cx).cloned() else {
            return div().into_any_element();
        };
        let search = self.search_field(ListSearch::Playlists, lay.compact, window, cx);
        let query = self.state.read(cx).lib_query.playlists.clone();
        let words = crate::likes::query_words(&query);
        let hit = |p: &PlaylistCard| words.is_empty() || crate::likes::matches_query(&p.title, &p.subtitle, &words);
        let cw = lay.content_w();
        // Two columns on a phone.
        let gap = if lay.compact { 12.0 } else { 14.0 };
        let w = if lay.compact { card_w(cw, 2, gap) } else { card_w(cw, per_row(cw, 168.0, gap), gap).min(240.0) };
        let tabs = self.lib_tabs(LibTab::Playlists, lay.compact, cx);
        let new_btn = self
            .pill("pl-new", Some(IconName::Plus), "New playlist", true, head_h(lay.compact), cx)
            .on_click(cx.listener(|this, _, w, cx| this.run(super::Cmd::NewPlaylist(None), w, cx)));
        // A phone: Import as a round icon button beside "New playlist".
        let import_btn = if lay.compact {
            self.lib_round("pl-import", IconName::Import, 44.0, cx).tooltip(super::widgets::tip("Import"))
        } else {
            self.pill("pl-import", Some(IconName::Import), "Import", false, head_h(lay.compact), cx)
        };
        let import_btn = import_btn.on_click(cx.listener(|this, _, w, cx| this.run(super::Cmd::ImportPlaylist, w, cx)));
        let total = 1 + lib.local_playlists.len() + lib.playlists.len();
        let head = self.lib_head(
            LibTab::Playlists,
            self.lib_title(LibTab::Playlists),
            tabs,
            plural(total, "playlist", "playlists"),
            vec![new_btn.into_any_element(), import_btn.into_any_element()],
            lay.compact,
        );
        // The page pads a phone's field already.
        let tools = if lay.compact { search } else { Self::tools_row(lay, None, search) };
        let mut out: Vec<AnyElement> = vec![head, tools];
        let liked = PlaylistCard {
            id: "likes".into(),
            title: "Liked Songs".into(),
            subtitle: plural(lib.likes.len(), "song", "songs"),
            artwork: None,
            track_count: lib.likes.len(),
            kind: PlaylistKind::Liked,
            source: Source::Local,
        };
        let mut k = 0usize;
        let compact = lay.compact;
        let mut card = |this: &mut Self, p: &PlaylistCard, cx: &mut Context<Self>| {
            // A phone lists them as rows, a grid elsewhere.
            let el = if compact { this.lib_playlist_row(p, cx) } else { this.lib_playlist_card(p, w, cx) };
            k += 1;
            if k <= ENTER_MAX { enter(el, ("lib-pl", k as u64), k) } else { el.into_any_element() }
        };
        let grid = |this: &Self, items: Vec<AnyElement>| {
            if compact { div().flex().flex_col().mx(px(-8.0)).children(items).into_any_element() } else { this.grid(items, gap) }
        };
        let mut yours: Vec<AnyElement> = Vec::new();
        for p in std::iter::once(&liked).chain(&lib.local_playlists).filter(|p| hit(*p)) {
            yours.push(card(self, p, cx));
        }
        let n_yours = yours.len();
        if n_yours > 0 {
            out.push(self.lib_section(("lib-sec-yours", 0), (CLOVER_4, COOKIE_9), IconName::Library, "Your playlists", n_yours.to_string(), grid(self, yours)));
        }
        let cards: Vec<AnyElement> = lib.playlists.iter().filter(|p| hit(*p)).map(|p| card(self, p, cx)).collect();
        let n_sc = cards.len();
        if n_sc > 0 {
            out.push(self.lib_section(("lib-sec-sc", 0), (SOFT_BURST, FLOWER), IconName::Cloud, "From SoundCloud", n_sc.to_string(), grid(self, cards)));
        }
        if n_yours + n_sc == 0 {
            out.push(Self::no_match("your playlists", &query));
        }
        self.lay_page(lay, "playlists", out)
    }

    fn downloads_view(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let downloads = self.lib(cx).map(|l| l.downloads.clone()).unwrap_or_default();
        let search = self.search_field(ListSearch::Downloads, lay.compact, window, cx);
        let query = self.state.read(cx).lib_query.downloads.clone();
        let words = crate::likes::query_words(&query);
        let active = downloads
            .iter()
            .filter(|d| matches!(d.state, DownloadState::Queued | DownloadState::Running { .. }))
            .count();
        let folder = self.state.read(cx).prefs.download_folder.clone();
        let folder_btn = if lay.compact {
            self.lib_round("dl-folder", IconName::FolderOpen, head_h(true), cx)
        } else {
            self.pill("dl-folder", Some(IconName::FolderOpen), "Download folder", false, PILL_H, cx)
        };
        let folder_btn = folder_btn.on_click(cx.listener(|this, _, _, cx| this.pick_folder(FolderPref::Downloads, cx)));
        let sub = format!(
            "{} · {} running{}",
            plural(downloads.len(), "song", "songs"),
            active,
            folder.map(|f| format!(" · {f}")).unwrap_or_default()
        );
        // A phone has no rail: the Library tabs lead here too.
        let tabs = if lay.compact { self.lib_tabs(LibTab::Downloads, true, cx) } else { None };
        let head = self.lib_head(LibTab::Downloads, self.lib_title(LibTab::Downloads), tabs, sub, vec![folder_btn.into_any_element()], lay.compact);
        let mut out: Vec<AnyElement> = vec![head];
        if downloads.is_empty() {
            out.push(empty_state(
                IconName::Download,
                "No downloads yet",
                Some("Download songs from their ⋯ menu to play them offline.".into()),
            ));
            return self.lay_page(lay, "downloads", out);
        }
        out.push(if lay.compact { search } else { Self::tools_row(lay, None, search) });
        let shown: Vec<_> = downloads.iter().filter(|d| words.is_empty() || crate::likes::matches_query(&d.track.title, &d.track.artist, &words)).collect();
        if shown.is_empty() {
            out.push(Self::no_match("your downloads", &query));
            return self.lay_page(lay, "downloads", out);
        }
        let (art, art_r) = row_avatar();
        let mut rows = Vec::new();
        for (i, d) in shown.into_iter().enumerate() {
            let (status, frac, col, glyph) = match &d.state {
                DownloadState::Queued => ("Waiting".to_string(), None, c(DIM), IconName::Clock),
                DownloadState::Running { done, total } => {
                    let f = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
                    (format!("{:.0}%", f * 100.0), Some(f), c(TEXT), IconName::Download)
                }
                DownloadState::Done => ("Downloaded".to_string(), None, c(OK), IconName::CircleCheck),
                DownloadState::Failed(e) => (format!("Failed: {e}"), None, c(DANGER), IconName::TriangleAlert),
            };
            let t = d.track.clone();
            let tm = d.track.clone();
            let tm2 = d.track.clone();
            let tm3 = d.track.clone();
            // No right-click on a phone: a ⋯ button opens the track menu.
            let more = lay.compact.then(|| {
                self.surface(format!("dl-{i}-more"), c(TEXT).opacity(0.0), c(TEXT).opacity(0.1), c(TEXT).opacity(0.16), 20.0, cx)
                    .size(px(40.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(IconName::Ellipsis, 18.0, c(DIM)))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_track_menu(&tm2, None, ev.position(), cx)
                    }))
            });
            let row = self
                .surface(format!("dl-{i}"), c(TEXT).opacity(0.0), c(TEXT).opacity(0.07), c(TEXT).opacity(0.12), 16.0, cx)
                .h(px(row_h()))
                .pl(px(8.0))
                .pr(px(if lay.compact { 2.0 } else { 14.0 }))
                .flex()
                .items_center()
                .gap(px(if lay.compact { 10.0 } else { 14.0 }))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let t = t.clone();
                    this.state.update(cx, |s, cx| s.play_list(vec![t], 0, None, cx))
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_track_menu(&tm, None, ev.position, cx)),
                )
                .on_aux_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    if this.wants_aux_menu(ev) {
                        this.open_track_menu(&tm3, None, ev.position(), cx)
                    }
                }))
                .child(cover(d.track.artwork.as_deref(), art, art_r))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(div().truncate().text_size(tx(15.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(d.track.title.clone()))
                        .child(div().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(d.track.artist.clone())),
                )
                .child(
                    div()
                        .w(px(if lay.compact { 84.0 } else { 124.0 }))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(8.0))
                                .child(div().min_w_0().truncate().text_size(tx(13.0)).text_color(col).child(status))
                                .child(icon(glyph, 15.0, col)),
                        )
                        .children(frac.map(|f| {
                            div()
                                .w_full()
                                .h(px(6.0))
                                .rounded(rx(3.0))
                                .bg(c(TEXT).opacity(0.12))
                                .child(div().h_full().w(relative(f)).rounded(rx(3.0)).bg(c(ACCENT)))
                        })),
                )
                .children(more);
            rows.push(if i < ENTER_MAX { enter(row, ("lib-dl", i as u64), i + 1) } else { row.into_any_element() });
        }
        out.push(
            div()
                .flex()
                .flex_col()
                .mx(px(-8.0))
                .children(rows)
                .into_any_element(),
        );
        self.lay_page(lay, "downloads", out)
    }

    /// Ask for a folder and keep it in the settings (the backend scans it).
    pub fn pick_folder(&mut self, which: FolderPref, cx: &mut Context<Self>) {
        let rx_ = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use this folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx_.await else { return };
            let Some(p) = paths.first().map(|p| p.display().to_string()) else { return };
            let _ = this.update(cx, |this, cx| {
                this.state.update(cx, |s, cx| {
                    s.update_prefs(cx, |prefs| match which {
                        FolderPref::Music => {
                            if !prefs.local_folders.contains(&p) {
                                prefs.local_folders.push(p.clone());
                            }
                            prefs.music_folder = prefs.local_folders.first().cloned();
                        }
                        FolderPref::Downloads => prefs.download_folder = Some(p.clone()),
                    })
                });
                this.info(format!("Folder set: {p}"), cx);
            });
        })
        .detach();
    }
}

/// A phone header's caption: the count out of "12 songs · 51 min · …" (the first part
/// with a number in it, else the first part).
fn count_caption(sub: &str) -> String {
    let mut parts = sub.split(" · ").map(str::trim).filter(|p| !p.is_empty());
    let first = parts.clone().next().unwrap_or_default();
    parts.find(|p| p.chars().any(|c| c.is_ascii_digit())).unwrap_or(first).to_string()
}

#[cfg(test)]
mod tests {
    use super::count_caption;

    #[test]
    fn caption_keeps_the_count() {
        assert_eq!(count_caption("12 tracks · 51 min · Synced"), "12 tracks");
        assert_eq!(count_caption("Recently played · 3 songs · 9 min"), "3 songs");
        assert_eq!(count_caption("Recently played"), "Recently played");
        assert_eq!(count_caption(""), "");
    }
}

#[derive(Clone, Copy)]
pub enum FolderPref {
    Music,
    Downloads,
}
