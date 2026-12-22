//! The compact (phone) shell: a slim top bar and a bottom tab bar in place of the window
//! chrome and the side rail. See `Layout::compact`.

use super::chrome::rail_active;
use super::widgets::{Fill, Round, avatar, probe};
use crate::assets::icon;
use super::*;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;

/// The tab bar's bounds, recorded each compact frame: toasts read it to sit above the
/// mini player and the tabs (see `overlay::toasts_layer`).
pub(super) const NAV_CELL: &str = "m-nav-box";

/// The active tab's pill under the icon.
const NAV_PILL_W: f32 = 64.0;
const NAV_PILL_H: f32 = 32.0;
/// Top bar buttons: a 40 px round tap target.
const BTN: f32 = 40.0;
/// The search field in the top bar.
const FIELD_H: f32 = 42.0;

/// The bottom tabs: key (as `rail_active` names it), label, icon, route.
fn tabs() -> [(&'static str, &'static str, IconName, Route); 4] {
    [
        ("home", "Home", IconName::House, Route::Home),
        ("discover", "Discover", IconName::Compass, Route::Discover),
        ("search", "Search", IconName::Search, Route::Search),
        ("library", "Library", IconName::Library, Route::Library(LibTab::Playlists)),
    ]
}

/// The tab a page belongs to (Home for pages of none: Settings, Wrapped, Now Playing).
pub(super) fn tab_of(route: &Route) -> &'static str {
    let tab = match route {
        Route::Search => "search",
        Route::Library(_) | Route::Playlist(_) | Route::Album(_) => "library",
        // `rail_active`'s full-layout split only concerns the routes above.
        _ => rail_active(route, false),
    };
    tabs().iter().find(|t| t.0 == tab).map_or("home", |t| t.0)
}

/// The pages the tabs open: they get no back button.
pub(super) fn top_level(route: &Route) -> bool {
    matches!(route, Route::Home | Route::Discover | Route::Search | Route::Library(_))
}

/// A phone has one page for liked songs: the Library's Likes tab, with its search and filters.
pub(super) fn one_likes_page(route: Route) -> Route {
    match route {
        Route::Playlist(id) if id == "likes" => Route::Library(LibTab::Likes),
        r => r,
    }
}

/// A tab's root page.
pub(super) fn tab_route(tab: &str) -> Route {
    tabs().into_iter().find(|t| t.0 == tab).map_or(Route::Home, |t| t.3)
}

/// Pages whose hero folds into a bar under the top bar as it scrolls away (detail.rs's
/// `detail_overlay_page`): that bar carries the title, the top bar shows none.
fn folds(route: &Route) -> bool {
    matches!(route, Route::Playlist(_) | Route::Album(_) | Route::Mix(_))
}

/// The top bar's title for a page (Home shows the noxx mark instead).
fn page_title(route: &Route) -> &'static str {
    match route {
        Route::Home => "noxx",
        Route::Search => "Search",
        Route::Discover => "Discover",
        Route::Library(_) => "Library",
        Route::Playlist(id) if id == "likes" => "Liked songs",
        Route::Playlist(_) => "Playlist",
        Route::Album(_) => "Album",
        Route::Mix(_) => "Mix",
        Route::Artist(_) => "Artist",
        Route::ArtistCat(_, cat) => cat.title(),
        Route::NowPlaying => "Now playing",
        Route::Settings(_) => "Settings",
        Route::Wrapped => "Wrapped",
    }
}

/// A round 40 px top bar button: a circle `rest` tonal (0: clear) that fills while
/// pressed, the glyph `glyph` px in `fg`.
fn bar_round(glyph: f32, fg: Hsla, rest: f32) -> Round {
    Round::new(BTN, glyph).fill(Fill::wash(rest, rest + 0.06, rest + 0.12)).fg(fg)
}

impl NoxxApp {
    /// The compact top bar, under the status bar's room: back (on pages below the tabs),
    /// the page's title (the noxx mark on Home), and on the tabs' roots the account and
    /// Settings. On Search it holds the search field. It lifts (a raised fill and a
    /// hairline) once the page is scrolled.
    pub(super) fn compact_top_bar(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let route = self.route.clone();
        let root = top_level(&route);
        // Without history (deep link, start route) back goes to the page's tab root.
        let back = (!root).then(|| {
            self.round_btn("m-back", IconName::ChevronLeft, bar_round(22.0, c(TEXT), 0.0), cx)
                .on_click(cx.listener(|this, _, _, cx| this.go_up(cx)))
        });
        let has_back = back.is_some();
        // Scrolled: the bar lifts off the page (a raised fill and a hairline fade in).
        let y = self.scrolled_y();
        let lifted = y > 1.0;
        let fill = self.fades.layer("m-top-fill", c(RAISED).opacity(if lifted { 1.0 } else { 0.0 }), 0.0);
        let line = self.fades.layer("m-top-line", ca(SEP).opacity(if lifted { 1.0 } else { 0.0 }), 0.0);
        let mut bar = div()
            .id("m-top")
            .h(px(COMPACT_TOPBAR_H))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(4.0))
            .pl(px(if has_back { 6.0 } else { lay.pad() }))
            .pr(px(6.0))
            .children(back);
        // The status bar's strip above lifts with the bar.
        let lift = |bar: Stateful<Div>| {
            div()
                .relative()
                .flex_none()
                .flex()
                .flex_col()
                .pt(px(lay.inset_top))
                .child(fill)
                .child(div().absolute().bottom_0().left_0().w_full().h(gpui_kit::px(1.0)).child(line))
                .child(bar)
                .into_any_element()
        };

        if route == Route::Search {
            return lift(bar.pr(px(lay.pad())).child(self.m_search_field(window, cx)));
        }

        // How much of the title shows (detail pages: see below).
        let mut shown = 1.0;
        let title = if route == Route::Home {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(crate::assets::mark(20.0, c(TEXT)))
                .child(
                    div()
                        .text_size(tx(20.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(TEXT))
                        .child("noxx"),
                )
        } else {
            // A detail page's hero holds its title: an artist's name comes up here as the
            // hero's title passes under the bar; the pages that fold their hero into a
            // bar of their own leave it to that bar.
            let (text, o): (SharedString, f32) = match &route {
                _ if folds(&route) => ("".into(), 0.0),
                Route::Artist(id) => {
                    let st = self.state.read(cx);
                    let name = match st.artists.get(id) {
                        Some(crate::app_state::Load::Ready(a)) => a.artist.name.clone(),
                        _ => String::new(),
                    };
                    // The hero tile (where it was last drawn): its title sits under the
                    // picture (tile padding 20, gap 16).
                    let k = scale();
                    let hero = self.cell("detail-hero").get();
                    let title_top = f32::from(hero.top()) / k + 20.0 + super::detail::art_for(lay) + 16.0;
                    let under = lay.inset_top + COMPACT_TOPBAR_H - title_top;
                    let o = if hero.size.height > gpui_kit::px(0.0) { (under / 56.0).clamp(0.0, 1.0) } else { 0.0 };
                    (name.into(), o)
                }
                _ => (page_title(&route).into(), 1.0),
            };
            shown = o;
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(tx(20.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT))
                .child(text)
        };
        bar = bar.child(title.with_animation(
            SharedString::from(format!("m-title-{}", self.view_gen)),
            crate::motion::anim(crate::motion::FADE_MS),
            move |d, t| d.opacity(t * shown),
        ));
        // The account and Settings live on the tabs' roots; a page below has its own ⋯.
        if root {
            bar = bar.child(self.m_account(cx));
            bar = bar.child(self.round_btn("m-settings", IconName::Settings, bar_round(20.0, c(DIM), 0.08), cx).on_click(cx.listener(|this, _, _, cx| {
                let tab = this.settings_tab;
                this.go(Route::Settings(tab), cx)
            })));
        }
        lift(bar)
    }

    /// The search field: the same input as the desktop top bar, full width.
    fn m_search_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let empty = self.search.read(cx).value().is_empty();
        let clear = (!empty).then(|| {
            self.round_btn("m-search-clear", IconName::X, bar_round(16.0, c(DIM), 0.0), cx)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.search.update(cx, |s, cx| s.set_value("", window, cx));
                    this.focus_search(window, cx);
                }))
        });
        div()
            .id("m-search")
            .key_context("NoxxInput")
            .flex_1()
            .min_w_0()
            .h(px(FIELD_H))
            .rounded(rx(FIELD_H / 2.0))
            .bg(if focused { c(RAISED) } else { c(FIELD) })
            .shadow(vec![BoxShadow {
                color: if focused { c(ACCENT).opacity(0.55) } else { ca(SEP) },
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(if focused { 1.5 } else { 1.0 }),
                inset: true,
            }])
            .flex()
            .items_center()
            .pl(px(16.0))
            .pr(px(1.0))
            .gap(px(10.0))
            .on_click(cx.listener(|this, _, window, cx| this.focus_search(window, cx)))
            .child(icon(IconName::Search, 17.0, if focused { c(ACCENT) } else { c(MUTE_TEXT) }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(tx(15.0))
                    .child(Input::new(&self.search).appearance(false)),
            )
            .children(clear)
            .into_any_element()
    }

    /// The account: the avatar (or a Connect badge); tapping opens its menu or sign-in.
    fn m_account(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let acct = self.state.read(cx).account.clone();
        let cell = self.cell("m-account");
        // A full 40 px face: the avatar, or a tonal circle (danger when expired) whose
        // fill is the surface's own, so it shows the press state.
        let photo = acct.avatar.as_deref().filter(|_| acct.signed_in && !acct.expired).map(|a| avatar(Some(a), BTN));
        let pressed = self.is_pressed("m-account");
        let (rest, glyph, fg) = if acct.expired {
            (c(DANGER), IconName::User, c(ON_ACCENT))
        } else {
            (c(TEXT).opacity(0.08), if acct.signed_in { IconName::User } else { IconName::Cloud }, c(DIM))
        };
        let fill = Fill { rest, hover: rest.opacity(rest.a + 0.06), press: rest.opacity(rest.a + 0.12) };
        let body = self.round_surface("m-account", Round::new(BTN, 18.0).fill(fill), cx).child(probe(&cell));
        let body = match photo {
            // The photo covers the state layer: dim it while pressed instead.
            Some(face) => body.child(face).when(pressed, |d| {
                d.child(div().absolute().inset_0().rounded_full().bg(gpui::black().opacity(0.25)))
            }),
            None => body.child(icon(glyph, 18.0, fg)),
        };
        body
            .on_click(cx.listener(move |this, _, window, cx| this.account_tapped(cell.get(), 0.0, window, cx)))
            .into_any_element()
    }

    /// The bottom tab bar: an accent pill slides to the picked tab's icon. Tapping the
    /// tab you are on scrolls its page back to the top (Search: focuses the field).
    pub(super) fn bottom_nav(&mut self, _lay: Layout, cx: &mut Context<Self>) -> AnyElement {
        // Each tab keeps its own history: the lit tab is the one whose history is open.
        let active = if top_level(&self.route) { tab_of(&self.route) } else { self.nav_tab };
        let sel = format!("m-tab-{active}");
        let (pill, grp) = self.group_pill("m-nav", Some(&sel), c(ACCENT), NAV_PILL_H / 2.0, crate::motion::Path::Slide, 220);
        let nav_cell = self.cell(NAV_CELL);
        let mut row = div()
            .id("m-nav")
            .relative()
            .h(px(COMPACT_NAV_H))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .child(probe(&nav_cell))
            .child(pill);
        for (key, label, glyph, route) in tabs() {
            let on = key == active;
            let id = format!("m-tab-{key}");
            let probe = self.pill_probe(&grp, &id);
            // The picked icon sits on the sliding pill; a tap shows a state layer on it.
            let (rest, press) = if on {
                (c(ON_ACCENT).opacity(0.0), c(ON_ACCENT).opacity(0.14))
            } else {
                (c(TEXT).opacity(0.0), c(TEXT).opacity(0.1))
            };
            let target = self
                .surface(id.clone(), rest, rest, press, NAV_PILL_H / 2.0, cx)
                .w(px(NAV_PILL_W))
                .h(px(NAV_PILL_H))
                .flex()
                .items_center()
                .justify_center()
                .child(probe)
                .child(icon(glyph, 20.0, if on { c(ON_ACCENT) } else { c(TEXT).opacity(0.72) }));
            row = row.child(
                div()
                    .id(SharedString::from(format!("m-tab-hit-{key}")))
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.tab_tapped(key, &route, window, cx)))
                    .child(target)
                    .child(
                        div()
                            .text_size(tx(12.0))
                            .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                            .text_color(if on { c(TEXT) } else { c(DIM) })
                            .child(label),
                    ),
            );
        }
        row.into_any_element()
    }

    /// A bottom tab tapped: another tab opens as it was left; the open one closes Now
    /// Playing, goes up to its root, or on its root scrolls back to the top (Search:
    /// focuses the field).
    fn tab_tapped(&mut self, key: &'static str, root: &Route, window: &mut Window, cx: &mut Context<Self>) {
        if key != self.nav_tab {
            self.switch_tab(key, None, cx);
        } else if self.route == Route::NowPlaying {
            self.go_up(cx);
        } else if top_level(&self.route) {
            self.set_scroll(Default::default());
            cx.notify();
        } else {
            self.go(root.clone(), cx);
        }
        if key == "search" {
            self.focus_search(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LibTab, Route, one_likes_page};

    #[test]
    fn a_phone_has_one_liked_songs_page() {
        let likes = Route::Library(LibTab::Likes);
        assert!(one_likes_page(Route::Playlist("likes".into())) == likes);
        assert!(one_likes_page(likes.clone()) == likes);
        let other = Route::Playlist("p1".into());
        assert!(one_likes_page(other.clone()) == other);
    }
}
