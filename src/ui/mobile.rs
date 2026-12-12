//! The compact (phone) shell: a slim top bar and a bottom tab bar in place of the window
//! chrome and the side rail. See `Layout::compact`.

use super::chrome::rail_active;
use super::widgets::{avatar, probe};
use crate::assets::icon;
use super::*;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;

/// The tab bar's bounds, recorded each compact frame: toasts read it to sit above the
/// mini player and the tabs (see `overlay::toasts_layer`).
pub(super) const NAV_CELL: &str = "m-nav-box";

/// The active tab's pill under the icon.
const NAV_PILL_W: f32 = 60.0;
const NAV_PILL_H: f32 = 30.0;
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

/// The tab a page belongs to.
fn active_tab(route: &Route, full: bool) -> &'static str {
    match (route, rail_active(route, full)) {
        (Route::Search, _) => "search",
        (Route::Library(_) | Route::Playlist(_) | Route::Album(_), _) => "library",
        (_, a) => a,
    }
}

/// The pages the tabs open: they get no back button.
fn top_level(route: &Route) -> bool {
    matches!(route, Route::Home | Route::Discover | Route::Search | Route::Library(_))
}

/// Where a page's back button goes when there is no history (a deep link or start
/// route): its tab's root, else Home.
fn tab_root(route: &Route, full: bool) -> Route {
    let tab = active_tab(route, full);
    tabs().into_iter().find(|t| t.0 == tab).map_or(Route::Home, |t| t.3)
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

impl NoxxApp {
    /// A round 40 px top bar button: a clear circle that fills while pressed.
    fn m_btn(&mut self, key: &str, glyph: IconName, size: f32, fg: Hsla, cx: &mut Context<Self>) -> Stateful<Div> {
        self.m_btn_fill(key, glyph, size, fg, 0.0, cx)
    }

    /// `m_btn` on a tonal circle (`rest` opacity of TEXT), for the bar's standing buttons.
    fn m_btn_fill(&mut self, key: &str, glyph: IconName, size: f32, fg: Hsla, rest: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        self.surface(key.to_string(), c(TEXT).opacity(rest), c(TEXT).opacity(rest + 0.06), c(TEXT).opacity(rest + 0.12), BTN / 2.0, cx)
            .size(px(BTN))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon(glyph, size, fg))
    }

    /// The compact top bar: back (on pages below the tabs), the page's title (the noxx
    /// mark on Home), the account and Settings. On Search it holds the search field.
    pub(super) fn compact_top_bar(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let route = self.route.clone();
        // Without history (deep link, start route) back goes to the page's tab root.
        let back = (!top_level(&route)).then(|| {
            self.m_btn("m-back", IconName::ChevronLeft, 22.0, c(TEXT), cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.back.is_empty() {
                        let full = super::glow::full_layout(&this.state.read(cx).prefs);
                        this.go(tab_root(&this.route, full), cx);
                    } else {
                        this.go_back(cx);
                    }
                }))
        });
        let has_back = back.is_some();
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

        if route == Route::Search {
            return bar
                .pr(px(lay.pad()))
                .child(self.m_search_field(window, cx))
                .into_any_element();
        }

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
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(tx(20.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT))
                .child(page_title(&route))
        };
        bar = bar.child(title.with_animation(
            SharedString::from(format!("m-title-{}", self.view_gen)),
            crate::motion::anim(crate::motion::FADE_MS),
            |d, t| d.opacity(t),
        ));
        if top_level(&route) {
            bar = bar.child(self.m_account(cx));
        }
        if !matches!(route, Route::Settings(_)) {
            bar = bar.child(self.m_btn_fill("m-settings", IconName::Settings, 20.0, c(DIM), 0.08, cx).on_click(cx.listener(|this, _, _, cx| {
                let tab = this.settings_tab;
                this.go(Route::Settings(tab), cx)
            })));
        }
        bar.into_any_element()
    }

    /// The search field: the same input as the desktop top bar, full width.
    fn m_search_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let empty = self.search.read(cx).value().is_empty();
        let clear = (!empty).then(|| {
            self.m_btn("m-search-clear", IconName::X, 16.0, c(DIM), cx)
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
            .child(icon(IconName::Search, 17.0, if focused { c(ACCENT) } else { c(MUTE) }))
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
        let body = self
            .surface("m-account", rest, rest.opacity(rest.a + 0.06), rest.opacity(rest.a + 0.12), BTN / 2.0, cx)
            .size(px(BTN))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(probe(&cell));
        let body = match photo {
            // The photo covers the state layer: dim it while pressed instead.
            Some(face) => body.child(face).when(pressed, |d| {
                d.child(div().absolute().inset_0().rounded_full().bg(gpui::black().opacity(0.25)))
            }),
            None => body.child(icon(glyph, 18.0, fg)),
        };
        body
            .on_click(cx.listener(move |this, _, window, cx| {
                let (signed, expired, name) = {
                    let a = &this.state.read(cx).account;
                    (a.signed_in, a.expired, a.name.clone().unwrap_or_default())
                };
                if !signed || expired {
                    this.open_modal(ModalKind::SignIn, window, cx);
                    return;
                }
                let mut items = Vec::new();
                if !name.trim().is_empty() {
                    items.push(Item::Head(name.into()));
                }
                items.extend([
                    Item::act("Your likes", Some(IconName::Heart), Cmd::Go(Route::Library(LibTab::Likes))),
                    Item::act("Your Wrapped", Some(IconName::Sparkles), Cmd::Go(Route::Wrapped)),
                    Item::act("Integrations", Some(IconName::Plug), Cmd::Go(Route::Settings(SettingsTab::Integrations))),
                    Item::Sep,
                    Item::act("Disconnect", Some(IconName::LogOut), Cmd::SignOut),
                ]);
                let b = cell.get();
                this.open_menu(point(b.right() - gpui_kit::px(220.0), b.bottom()), items, 220.0, cx);
            }))
            .into_any_element()
    }

    /// The bottom tab bar: an accent pill slides to the picked tab's icon. Tapping the
    /// tab you are on scrolls its page back to the top (Search: focuses the field).
    pub(super) fn bottom_nav(&mut self, _lay: Layout, cx: &mut Context<Self>) -> AnyElement {
        let full = super::glow::full_layout(&self.state.read(cx).prefs);
        let active = active_tab(&self.route, full);
        let sel = tabs().iter().any(|t| t.0 == active).then(|| format!("m-tab-{active}"));
        let (pill, grp) = self.group_pill("m-nav", sel.as_deref(), c(ACCENT), NAV_PILL_H / 2.0, crate::motion::Path::Slide, 220);
        let nav_cell = self.cell(NAV_CELL);
        let mut row = div()
            .id("m-nav")
            .relative()
            .h(px(COMPACT_NAV_H))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .bg(c(GROUND))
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
                .child(icon(glyph, 20.0, if on { c(ON_ACCENT) } else { c(DIM) }));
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let full = super::glow::full_layout(&this.state.read(cx).prefs);
                        if active_tab(&this.route, full) == key && top_level(&this.route) {
                            this.page_scroll.set_offset(point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
                            cx.notify();
                        } else {
                            this.go(route.clone(), cx);
                        }
                        if key == "search" {
                            this.focus_search(window, cx);
                        }
                    }))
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
}
