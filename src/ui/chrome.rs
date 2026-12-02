//! Window chrome: the top bar (wordmark, search with the source switch,
//! account chip, window buttons) and the sidebar.

use super::widgets::{avatar, cover, pop_shadow, probe, tip};
use super::{Cmd, Item, LibTab, Layout, NoxxApp, Route, SettingsTab, SliderDrag};
use std::rc::Rc;
use crate::assets::icon;
use crate::model::{PlaylistKind, RailMode, SearchPos, Source};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// Side bar widths (unscaled). Icons and normal are fixed; wide follows the drag.
pub const RAIL_ICONS_W: f32 = 64.0;
pub const RAIL_NORMAL_W: f32 = 178.0;
/// Tauri `RAIL_W.wideMin` / `wideMax` (app.js).
pub const RAIL_WIDE_MIN: f32 = 280.0;
pub const RAIL_WIDE_MAX: f32 = 380.0;

pub fn rail_wide_w(w: f32) -> f32 {
    if w.is_finite() { w.clamp(RAIL_WIDE_MIN, RAIL_WIDE_MAX) } else { 320.0 }
}

/// Where a dragged side bar edge snaps (Tauri `railModeFor` / `railPx`): under 120 px the
/// icon rail, under 240 the normal one, wider the "Your Library" rail at 280..=380.
pub fn rail_snap(w: f32) -> (RailMode, f32) {
    if w < 120.0 {
        (RailMode::Icons, RAIL_ICONS_W)
    } else if w < 240.0 {
        (RailMode::Normal, RAIL_NORMAL_W)
    } else {
        (RailMode::Wide, rail_wide_w(w).round())
    }
}

/// Side bar pages (look-noxx.js): Minimal has Home, Discover, Library (one page with
/// tabs) and Downloads; Full has every page.
pub fn rail_items(full: bool, show_local: bool) -> Vec<(&'static str, &'static str, IconName, Route)> {
    let mut v = vec![
        ("home", "Home", IconName::House, Route::Home),
        ("discover", "Discover", IconName::Compass, Route::Discover),
    ];
    if full {
        v.push(("likes", "Likes", IconName::Heart, Route::Library(LibTab::Likes)));
        v.push(("playlists", "Playlists", IconName::ListMusic, Route::Library(LibTab::Playlists)));
        v.push(("history", "History", IconName::Clock, Route::Library(LibTab::History)));
        if show_local {
            v.push(("files", "My files", IconName::FileMusic, Route::Library(LibTab::Files)));
        }
    } else {
        v.push(("library", "Library", IconName::Library, Route::Library(LibTab::Likes)));
    }
    v.push(("downloads", "Downloads", IconName::Download, Route::Library(LibTab::Downloads)));
    v
}

/// The side bar item a page lights up.
pub fn rail_active(route: &Route, full: bool) -> &'static str {
    match route {
        Route::Home => "home",
        Route::Discover | Route::Artist(_) | Route::ArtistCat(..) | Route::Mix(_) => "discover",
        Route::Library(LibTab::Downloads) => "downloads",
        Route::Library(t) if full => match t {
            LibTab::Likes => "likes",
            LibTab::History => "history",
            LibTab::Files => "files",
            _ => "playlists",
        },
        Route::Playlist(_) | Route::Album(_) if full => "playlists",
        Route::Library(_) | Route::Playlist(_) | Route::Album(_) => "library",
        Route::Settings(_) => "settings",
        _ => "",
    }
}

pub fn source_icon(s: Source) -> IconName {
    match s {
        Source::SoundCloud => IconName::Cloud,
        Source::YouTube | Source::YouTubeMusic => IconName::CirclePlay,
        Source::Local => IconName::Folder,
        Source::Spotify => IconName::Heart,
    }
}

impl NoxxApp {
    fn search_geometry(&self, lay: Layout, pos: SearchPos) -> (f32, f32) {
        let w = 414.0f32.min(lay.vw * 0.42).max(240.0);
        let x = match pos {
            SearchPos::Left => 12.0 + lay.rail_w + 8.0,
            SearchPos::Middle => (lay.vw - w) / 2.0,
            SearchPos::Right => lay.vw - w - 12.0 - 140.0 - 120.0,
        };
        (x.max(90.0), w)
    }

    pub(super) fn top_bar(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pos = self.state.read(cx).prefs.search_pos;
        let maxed = window.is_maximized();
        let mut controls = div().flex().flex_none().gap(px(2.0));
        for (key, area, glyph, gsize, close) in [
            ("win-min", WindowControlArea::Min, IconName::Minus, 16.0, false),
            (
                "win-max",
                WindowControlArea::Max,
                if maxed { IconName::Copy } else { IconName::Square },
                if maxed { 13.0 } else { 12.0 },
                false,
            ),
            ("win-close", WindowControlArea::Close, IconName::X, 16.0, true),
        ] {
            let hovered = self.is_hover(key);
            let fg = if hovered {
                if close { c(0xFFFFFF) } else { c(TEXT) }
            } else {
                c(DIM)
            };
            let mut b = self
                .surface(
                    key,
                    c(GROUND).opacity(0.0),
                    if close { c(CLOSE_HOVER) } else { c(HOVER) },
                    if close { c(0xC50F1F) } else { c(HIGHEST) },
                    8.0,
                    cx,
                )
                .w(px(34.0))
                .h(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(area)
                // Keep the drag area behind it out of the hit test (and its double-click).
                .occlude()
                .child(icon(glyph, gsize, fg));
            // Windows: the press arrives as WM_NCLBUTTONDOWN on HTMIN/MAX/CLOSE, and GPUI
            // only arms the native button when no handler stops the event; stopping it
            // here made the three buttons do nothing.
            if !cfg!(windows) {
                b = b.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            }
            // `window_control_area` is native only on Windows; elsewhere the
            // buttons act themselves.
            if !cfg!(windows) {
                b = b.on_click(cx.listener(move |_, _, window, cx| match key {
                    "win-min" => window.minimize_window(),
                    "win-max" => window.zoom_window(),
                    _ => cx.quit(),
                }));
            }
            controls = controls.child(b);
        }

        let (sx, sw) = self.search_geometry(lay, pos);
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let query_empty = self.search.read(cx).value().is_empty();
        let src = self.state.read(cx).search_source;
        let chip_key = "src-chip";
        let chip_cell = self.cell(chip_key);
        let chip_hover = self.is_hover(chip_key);
        let chip = self
            .surface(chip_key, c(FIELD).opacity(0.0), c(HOVER), c(HIGHEST), 8.0, cx)
            .h(px(26.0))
            .px(px(8.0))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .child(probe(&chip_cell))
            .child(icon(source_icon(src), 14.0, if chip_hover { c(TEXT) } else { c(DIM) }))
            .child(
                div()
                    .text_size(tx(13.0))
                    .text_color(if chip_hover { c(TEXT) } else { c(DIM) })
                    .child(src.label()),
            )
            .child(icon(IconName::ChevronDown, 12.0, c(MUTE)))
            .on_click(cx.listener(move |this, _, _, cx| {
                let b = chip_cell.get();
                let cur = this.state.read(cx).search_source;
                let items = Source::SEARCHABLE
                    .iter()
                    .map(|s| Item::act(s.label(), Some(source_icon(*s)), Cmd::SetSource(*s)).checked(*s == cur))
                    .collect();
                this.open_menu(point(b.left(), b.bottom() + gpui_kit::px(8.0)), items, 200.0, cx);
            }));
        let clear = (!query_empty).then(|| {
            self.icon_btn("search-clear", IconName::X, 22.0, 13.0, false, cx)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.search.update(cx, |s, cx| s.set_value("", window, cx));
                    this.focus_search(window, cx);
                }))
        });
        let search = div()
            .id("search-box")
            .key_context("NoxxInput")
            .occlude()
            .absolute()
            .left(px(sx))
            .top(px((TOPBAR_H - 36.0) / 2.0))
            .w(px(sw))
            .h(px(36.0))
            .rounded(rx(11.0))
            .bg(if focused { c(RAISED) } else { c(FIELD) })
            .when(focused, |d| {
                d.shadow(vec![BoxShadow {
                    color: c(ACCENT).opacity(0.4),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(1.0),
                    inset: true,
                }])
            })
            .flex()
            .items_center()
            .pl(px(13.0))
            .pr(px(5.0))
            .gap(px(9.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(icon(IconName::Search, 15.0, if focused { c(TEXT) } else { c(MUTE) }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(tx(14.5))
                    .child(Input::new(&self.search).appearance(false)),
            )
            .children(clear)
            .child(chip);

        // Account chip.
        let acct = self.state.read(cx).account.clone();
        let acct_key = "account";
        let acct_cell = self.cell(acct_key);
        let label = if !acct.signed_in {
            Some("Connect")
        } else if acct.expired {
            Some("Reconnect")
        } else {
            None
        };
        let account = self
            .surface(acct_key, c(FIELD), c(RAISED), c(HOVER), 17.0, cx)
            .occlude()
            .h(px(34.0))
            .p(px(3.0))
            .when(label.is_some(), |d| d.pr(px(12.0)))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .child(probe(&acct_cell))
            .child(match (&acct.avatar, acct.signed_in) {
                (Some(a), true) => avatar(Some(a.as_str()), 28.0),
                _ => div()
                    .size(px(28.0))
                    .rounded_full()
                    .bg(c(HIGHEST))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(IconName::Cloud, 15.0, c(TEXT)))
                    .into_any_element(),
            })
            .children(label.map(|l| {
                div()
                    .text_size(tx(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if acct.expired { c(DANGER) } else { c(TEXT) })
                    .child(l)
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                let (signed, expired) = {
                    let a = &this.state.read(cx).account;
                    (a.signed_in, a.expired)
                };
                // "Connect" and "Reconnect" both mean: sign in again.
                if !signed || expired {
                    this.open_modal(super::ModalKind::SignIn, window, cx);
                } else {
                    let b = acct_cell.get();
                    let name = this.state.read(cx).account.name.clone().unwrap_or_default();
                    let mut items = Vec::new();
                    if !name.trim().is_empty() {
                        items.push(Item::Head(name.into()));
                    }
                    items.extend([
                        Item::act("Your likes", Some(IconName::Heart), Cmd::Go(Route::Library(LibTab::Likes))),
                        Item::act(
                            "Integrations",
                            Some(IconName::Plug),
                            Cmd::Go(Route::Settings(SettingsTab::Integrations)),
                        ),
                        Item::Sep,
                        Item::act("Disconnect", Some(IconName::LogOut), Cmd::SignOut),
                    ]);
                    this.open_menu(
                        point(b.right() - gpui_kit::px(220.0), b.bottom() + gpui_kit::px(6.0)),
                        items,
                        220.0,
                        cx,
                    );
                }
            }));

        // Full layout: back / forward next to the wordmark (look-noxx.js; Minimal hides
        // `.nav-history`).
        let history = super::glow::full_layout(&self.state.read(cx).prefs).then(|| {
            let (can_back, can_fwd) = (!self.back.is_empty(), !self.fwd.is_empty());
            let back = self
                .icon_btn("nav-back", IconName::ChevronLeft, 30.0, 17.0, false, cx)
                .occlude()
                .when(!can_back, |d| d.opacity(0.4))
                .tooltip(tip("Back"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)));
            let fwd = self
                .icon_btn("nav-fwd", IconName::ChevronRight, 30.0, 17.0, false, cx)
                .occlude()
                .when(!can_fwd, |d| d.opacity(0.4))
                .tooltip(tip("Forward"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| this.go_forward(cx)));
            div().flex().flex_none().items_center().gap(px(2.0)).ml(px(14.0)).child(back).child(fwd)
        });

        div()
            .id("topbar")
            .h(px(TOPBAR_H))
            .flex_none()
            .w_full()
            .relative()
            .flex()
            .items_center()
            .pl(px(22.0))
            .pr(px(12.0))
            .window_control_area(WindowControlArea::Drag)
            // Windows: the drag area is HTCAPTION, so the OS moves the window, toggles
            // maximize on a double-click, offers Aero Snap and shows the system menu on a
            // right-click. Handling the double-click here as well made it maximize twice
            // and never restore (GPUI's `zoom_window` only maximizes on Windows).
            .when(!cfg!(windows), |d| {
                d.on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
                    if ev.click_count >= 2 {
                        window.zoom_window();
                    } else {
                        window.start_window_move();
                    }
                })
            })
            .on_mouse_down(MouseButton::Right, |ev: &MouseDownEvent, window, _| {
                window.show_window_menu(ev.position);
            })
            .child(
                div()
                    .text_size(tx(18.0))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_color(c(TEXT))
                    .child("noxx"),
            )
            .children(history)
            .child(div().flex_1())
            .child(div().flex().items_center().gap(px(14.0)).child(account).child(controls))
            .child(search)
    }

    /// Recent searches under the empty, focused search box.
    pub(super) fn search_popup(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.search_open || self.menu.is_some() || self.modal.is_some() {
            return None;
        }
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let st = self.state.read(cx);
        if !focused || !st.prefs.search_history || st.recent_searches.is_empty() {
            return None;
        }
        let recent = st.recent_searches.clone();
        let (sx, sw) = self.search_geometry(lay, st.prefs.search_pos);
        let mut rows = Vec::new();
        for (i, q) in recent.iter().enumerate() {
            let key = format!("recent-{i}");
            let q2 = q.clone();
            rows.push(
                self.surface(key, c(POP).opacity(0.0), c(HIGHEST), c(BRIGHT), 9.0, cx)
                    .h(px(34.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .child(icon(IconName::Clock, 15.0, c(DIM)))
                    .child(div().flex_1().truncate().text_size(tx(13.5)).child(q.clone()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::Search(q2.clone()), w, cx)))
                    .into_any_element(),
            );
        }
        let clear = self
            .surface("recent-clear", c(POP).opacity(0.0), c(HIGHEST), c(BRIGHT), 7.0, cx)
            .px(px(8.0))
            .py(px(3.0))
            .cursor_pointer()
            .text_size(tx(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c(DIM))
            .child("Clear")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::ClearRecent, w, cx)));
        Some(
            div()
                .id("recent")
                .absolute()
                .left(px(sx))
                .top(px(TOPBAR_H - 6.0))
                .w(px(sw))
                .p(px(6.0))
                .rounded(rx(12.0))
                .bg(c(POP))
                .shadow(pop_shadow())
                .occlude()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(4.0))
                        .child(
                            div()
                                .text_size(tx(12.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(DIM))
                                .child("Recent searches"),
                        )
                        .child(clear),
                )
                .children(rows)
                .with_animation("recent-in", crate::motion::anim(crate::motion::MENU_MS), |d, t| d.opacity(t))
                .into_any_element(),
        )
    }

    /// The sidebar: Home, Discover, Library, Downloads … Settings at the bottom.
    pub(super) fn rail(&mut self, lay: Layout, cx: &mut Context<Self>) -> AnyElement {
        let icons = lay.icons;
        let (full, show_local) = {
            let p = &self.state.read(cx).prefs;
            (super::glow::full_layout(p), p.show_local)
        };
        let active = rail_active(&self.route, full);
        let mut col = div().flex().flex_col().gap(px(3.0)).pt(px(8.0));
        for (key, label, glyph, route) in rail_items(full, show_local) {
            col = col.child(self.rail_item(key, label, glyph, route, active == key, icons, cx));
        }
        let rail_cell = self.cell("rail-box");
        // The selection pill slides between items (Tauri / riff nav indicator:
        // stretch over both, then settle), under every item including Settings.
        let sel = (!active.is_empty()).then(|| format!("rail-{active}"));
        let pill = self.group_pill("rail", sel.as_deref(), c(RAISED), 10.0, crate::motion::Path::Stretch, 200);
        let rail = div()
            .w(px(lay.rail_w))
            .flex_none()
            .h_full()
            .relative()
            .flex()
            .flex_col()
            // Full: the side bar is a glass card like the others (look-noxx.css
            // `:not(.nx-min) body.docked .rail`); Minimal: it sits on the ground.
            .when(full, |d| d.bg(c(PANEL)).rounded(rx(CARD_R)).px(px(8.0)).pb(px(8.0)))
            .child(probe(&rail_cell))
            .child(pill)
            .child(col);
        // Resize edge (Tauri `sidebar-resize-edge`): 10 px over the rail's right edge and the
        // gap, a 2 px accent line on hover; drag to resize, double-click for Your Library.
        // Under 860 px the rail is forced to icons, so there is nothing to drag.
        let edge = (lay.vw >= 860.0).then(|| {
            let dragging = self.drag.as_ref().is_some_and(|d| d.key.as_ref() == "rail-span");
            div()
                .id("rail-edge")
                .group("rail-edge")
                .absolute()
                .top_0()
                .bottom_0()
                .right(px(-8.0))
                .w(px(10.0))
                .occlude()
                .cursor(CursorStyle::ResizeLeftRight)
                .flex()
                .justify_center()
                .child(
                    div()
                        .w(px(2.0))
                        .h_full()
                        .when(dragging, |d| d.bg(c(ACCENT).opacity(0.6)))
                        .group_hover("rail-edge", |d| d.bg(c(ACCENT).opacity(0.6))),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            this.end_drag(cx);
                            this.toggle_rail_wide(cx);
                        } else {
                            this.begin_rail_drag(rail_cell.get(), ev.position, window, cx);
                        }
                    }),
                )
        });
        let mut rail = rail.children(edge);
        if self.state.read(cx).prefs.rail == RailMode::Wide && !icons {
            rail = rail.child(self.rail_library(cx));
        } else {
            rail = rail.child(div().flex_1());
        }
        rail.child(self.rail_item(
            "settings",
            "Settings",
            IconName::Settings,
            Route::Settings(SettingsTab::Interface),
            active == "settings",
            icons,
            cx,
        ))
        .into_any_element()
    }

    /// Double-click on the side bar edge: Your Library <-> the normal rail (Tauri
    /// `toggleRailWide`).
    fn toggle_rail_wide(&mut self, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            s.update_prefs(cx, |p| {
                p.rail = if p.rail == RailMode::Wide { RailMode::Normal } else { RailMode::Wide };
            })
        });
    }

    /// Starts dragging the side bar edge. The width follows the pointer live (prefs in
    /// memory only) and is saved once on release.
    fn begin_rail_drag(&mut self, rail: Bounds<Pixels>, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let k = crate::theme::scale();
        // The drag maps the pointer across a span from the rail's left edge to the window's
        // right edge onto 0..span (unscaled px): the value is the rail width under the pointer.
        let span_w = (f32::from(window.viewport_size().width) - f32::from(rail.left())).max(1.0);
        self.cell("rail-span").set(Bounds { origin: rail.origin, size: size(gpui_kit::px(span_w), rail.size.height) });
        let set = |this: &mut NoxxApp, w: f32, cx: &mut Context<NoxxApp>| {
            let (mode, px_w) = rail_snap(w);
            this.state.update(cx, |s, cx| {
                if s.prefs.rail != mode || (mode == RailMode::Wide && s.prefs.rail_wide_width != px_w) {
                    s.prefs.rail = mode;
                    if mode == RailMode::Wide {
                        s.prefs.rail_wide_width = px_w;
                    }
                    cx.notify();
                }
            });
        };
        let d = SliderDrag {
            key: "rail-span".into(),
            lo: 0.0,
            hi: span_w / k,
            step: 0.0,
            vertical: false,
            live: Rc::new(set),
            commit: Some(Rc::new(move |this: &mut NoxxApp, w: f32, cx: &mut Context<NoxxApp>| {
                set(this, w, cx);
                // Save (and tell the rest of the app) once.
                this.state.update(cx, |s, cx| s.update_prefs(cx, |_| {}));
            })),
            last: f32::from(pos.x - rail.left()) / k,
        };
        // Unlike a slider, a press alone must not move it: wait for the pointer to move.
        self.drag = Some(d);
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn rail_item(
        &mut self,
        key: &str,
        label: &'static str,
        glyph: IconName,
        route: Route,
        active: bool,
        icons: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let k = format!("rail-{key}");
        let hovered = self.is_hover(&k);
        let fg = if active || hovered { c(TEXT) } else { c(DIM) };
        let probe = self.pill_probe(&k);
        // The active fill is the rail's sliding pill; the item stays clear.
        let clear = c(GROUND).opacity(0.0);
        let mut b = self
            .surface(
                k,
                clear,
                if active { clear } else { c(HOVER) },
                c(HIGHEST),
                10.0,
                cx,
            )
            .child(probe)
            .h(px(42.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                // Settings remembers its tab.
                let r = match (route.clone(), &this.route) {
                    (Route::Settings(_), Route::Settings(t)) => Route::Settings(*t),
                    (Route::Settings(_), _) => Route::Settings(this.settings_tab),
                    (r, _) => r,
                };
                this.go(r, cx);
            }));
        if icons {
            b = b.w(px(42.0)).justify_center().tooltip(tip(label));
        } else {
            b = b.w_full().px(px(12.0));
        }
        b = b.child(icon(glyph, 18.0, fg));
        if !icons {
            b = b.child(
                div()
                    .text_size(tx(15.0))
                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .text_color(fg)
                    .child(label),
            );
        }
        b.into_any_element()
    }

    /// Wide sidebar: "Your Library" (Liked Songs first, then playlists).
    fn rail_library(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(lib) = self.lib(cx) else {
            return div().flex_1().into_any_element();
        };
        let likes_n = lib.likes.len();
        let mut lists: Vec<(String, String, Option<String>, PlaylistKind)> =
            vec![("likes".into(), "Liked Songs".into(), None, PlaylistKind::Liked)];
        lists.extend(
            lib.local_playlists
                .iter()
                .chain(lib.playlists.iter())
                .map(|p| (p.id.clone(), p.title.clone(), p.artwork.clone(), p.kind)),
        );
        let mut col = div()
            .id("rail-lib")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .mt(px(10.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(ca(SEP))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(6.0))
                    .text_size(tx(14.0))
                    .font_weight(FontWeight::BOLD)
                    .child("Your Library"),
            );
        for (i, (id, title, art, kind)) in lists.into_iter().enumerate() {
            let key = format!("rl-{i}");
            let sub = match kind {
                PlaylistKind::Liked => format!("Playlist · {likes_n} songs"),
                PlaylistKind::Local => "Playlist · By you".into(),
                _ => "Playlist · SoundCloud".into(),
            };
            let art_el = if kind == PlaylistKind::Liked {
                super::home::liked_art(40.0, 8.0)
            } else {
                cover(art.as_deref(), 40.0, 8.0)
            };
            col = col.child(
                self.surface(key, c(GROUND).opacity(0.0), c(HOVER), c(HIGHEST), 10.0, cx)
                    .p(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .child(art_el)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(tx(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title),
                            )
                            .child(div().truncate().text_size(tx(11.5)).text_color(c(DIM)).child(sub)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.go(Route::Playlist(id.clone()), cx))),
            );
        }
        col.into_any_element()
    }
}

#[cfg(test)]
mod rail_tests {
    use super::{RAIL_ICONS_W, RAIL_NORMAL_W, RAIL_WIDE_MAX, RAIL_WIDE_MIN, RailMode, rail_snap, rail_wide_w};

    #[test]
    fn rail_edge_snaps_like_tauri() {
        assert_eq!(rail_snap(40.0), (RailMode::Icons, RAIL_ICONS_W));
        assert_eq!(rail_snap(119.0), (RailMode::Icons, RAIL_ICONS_W));
        assert_eq!(rail_snap(120.0), (RailMode::Normal, RAIL_NORMAL_W));
        assert_eq!(rail_snap(239.0), (RailMode::Normal, RAIL_NORMAL_W));
        assert_eq!(rail_snap(240.0), (RailMode::Wide, RAIL_WIDE_MIN));
        assert_eq!(rail_snap(333.4), (RailMode::Wide, 333.0));
        assert_eq!(rail_snap(900.0), (RailMode::Wide, RAIL_WIDE_MAX));
        assert_eq!(rail_wide_w(f32::NAN), 320.0);
    }

    #[test]
    fn full_layout_puts_every_page_in_the_side_bar() {
        use super::{LibTab, Route, rail_active, rail_items};
        let keys = |full, local| rail_items(full, local).into_iter().map(|i| i.0).collect::<Vec<_>>();
        assert_eq!(keys(false, true), ["home", "discover", "library", "downloads"]);
        assert_eq!(keys(true, true), ["home", "discover", "likes", "playlists", "history", "files", "downloads"]);
        assert!(!keys(true, false).contains(&"files"));
        assert_eq!(rail_active(&Route::Library(LibTab::History), false), "library");
        assert_eq!(rail_active(&Route::Library(LibTab::History), true), "history");
        assert_eq!(rail_active(&Route::Playlist("x".into()), true), "playlists");
        assert_eq!(rail_active(&Route::Playlist("x".into()), false), "library");
        assert_eq!(rail_active(&Route::Library(LibTab::Downloads), true), "downloads");
        // Every active key is an item (or Settings) in its layout.
        for full in [false, true] {
            for r in [Route::Home, Route::Discover, Route::Library(LibTab::Likes), Route::Library(LibTab::Playlists), Route::Library(LibTab::Files)] {
                let a = rail_active(&r, full);
                assert!(keys(full, true).contains(&a), "{a} {full}");
            }
        }
    }

    #[test]
    fn old_prefs_files_get_the_wide_width() {
        let mut v = serde_json::to_value(crate::model::Prefs::default()).unwrap();
        v.as_object_mut().unwrap().remove("rail_wide_width");
        let p: crate::model::Prefs = serde_json::from_value(v).unwrap();
        assert_eq!(p.rail_wide_width, 320.0);
    }
}
