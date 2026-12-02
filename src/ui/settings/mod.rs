//! Settings: the Tauri app's tabs, groups and rows (what a setting does and
//! where it lives), drawn the noxx switcher's way (how it looks and how you
//! find it): a left column with the title, a search field and the tab list,
//! and on the right the rows of the open tab, or every match while searching.
//!
//! The rows and their order live in [`catalog`]; the tab builders in `tabs.rs`,
//! `integrations.rs` and `sound.rs` only make each row's control.

mod catalog;
mod tabs;

pub use catalog::{Def, Need, def, highlight_ranges, matches, tab_defs};

use super::widgets::{Kind, page_title, scrollbar, tip, tiny};
use super::{Cmd, Layout, NoxxApp, Route, SettingsTab};
use crate::assets::icon;
use crate::integrations::DiscordField;
use crate::model::*;
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// The tabs in the Tauri app's order (app.js:1863-1874). Plugins is left out
/// (the native noxx has no plugins); Sound stands in for Tauri's floating
/// Audio panel and sits last, apart from the Tauri tabs.
pub const TABS: [(SettingsTab, &str, IconName); 10] = [
    (SettingsTab::Interface, "Interface", IconName::LayoutDashboard),
    (SettingsTab::Theme, "Theme", IconName::Palette),
    (SettingsTab::Banners, "Banners", IconName::Image),
    (SettingsTab::Tracks, "Tracks", IconName::Music2),
    (SettingsTab::Integrations, "Integrations", IconName::Plug),
    (SettingsTab::Storage, "Storage", IconName::HardDrive),
    (SettingsTab::Advanced, "Advanced", IconName::Zap),
    (SettingsTab::About, "About", IconName::Info),
    (SettingsTab::CustomThemes, "Custom themes", IconName::Brush),
    (SettingsTab::Sound, "Sound", IconName::SlidersHorizontal),
];

/// The saved name of a tab (Tauri `settingsCat` ids; "sound" is GPUI-only).
pub fn tab_id(t: SettingsTab) -> &'static str {
    match t {
        SettingsTab::Interface => "interface",
        SettingsTab::Theme => "theme",
        SettingsTab::Banners => "banners",
        SettingsTab::Tracks => "tracks",
        SettingsTab::Sound => "sound",
        SettingsTab::Integrations => "integrations",
        SettingsTab::Storage => "storage",
        SettingsTab::Advanced => "advanced",
        SettingsTab::About => "about",
        SettingsTab::CustomThemes => "custom-themes",
    }
}

/// The tab saved as `id`, Interface for anything unknown (as Tauri does).
pub fn tab_from_id(id: &str) -> SettingsTab {
    TABS.iter().map(|t| t.0).find(|t| tab_id(*t) == id).unwrap_or(SettingsTab::Interface)
}

fn tab_name(t: SettingsTab) -> &'static str {
    TABS.iter().find(|x| x.0 == t).map(|x| x.1).unwrap_or("")
}

fn tab_icon(t: SettingsTab) -> IconName {
    TABS.iter().find(|x| x.0 == t).map(|x| x.2).unwrap_or(IconName::Settings)
}

/// The tabs whose controls come from [`NoxxApp::shared_ctls`].
const SHARED: [SettingsTab; 5] = [SettingsTab::Interface, SettingsTab::Theme, SettingsTab::Banners, SettingsTab::Tracks, SettingsTab::Advanced];

pub type Get<T> = fn(&Prefs) -> T;
pub type Set<T> = fn(&mut Prefs, T);
pub type Act = Rc<dyn Fn(&mut NoxxApp, &mut Window, &mut Context<NoxxApp>)>;

/// "84%"
pub fn pct(v: f32) -> String {
    format!("{v:.0}%")
}

/// A row's control, made by a tab builder for one catalog row.
pub struct Ctl {
    pub el: Option<AnyElement>,
    /// The control sits under the text (sliders, chip lists, wide controls).
    pub below: bool,
    /// Replaces the catalog description (live status, counts, file names).
    pub desc: Option<String>,
    /// Printed at the end of the title line (a slider's value).
    pub value: Option<String>,
    /// Shown under the row (lists, pickers).
    pub extra: Option<AnyElement>,
    /// A picture before the text (accounts).
    pub lead: Option<AnyElement>,
    /// The description is a warning (expired sign-in).
    pub warn: bool,
    /// Clicking the row's text does this (switch rows flip their switch).
    pub click: Option<Act>,
}

impl Ctl {
    pub fn right(el: impl IntoElement) -> Self {
        Ctl { el: Some(el.into_any_element()), below: false, desc: None, value: None, extra: None, lead: None, warn: false, click: None }
    }
    pub fn under(el: impl IntoElement) -> Self {
        Ctl { below: true, ..Ctl::right(el) }
    }
    /// Text only.
    pub fn text() -> Self {
        Ctl { el: None, ..Ctl::right(div()) }
    }
    pub fn desc(mut self, d: impl Into<String>) -> Self {
        self.desc = Some(d.into());
        self
    }
    pub fn value(mut self, v: impl Into<String>) -> Self {
        self.value = Some(v.into());
        self
    }
    pub fn extra(mut self, e: impl IntoElement) -> Self {
        self.extra = Some(e.into_any_element());
        self
    }
    pub fn lead(mut self, e: impl IntoElement) -> Self {
        self.lead = Some(e.into_any_element());
        self
    }
    pub fn warn(mut self, w: bool) -> Self {
        self.warn = w;
        self
    }
}

pub type Ctls = HashMap<&'static str, Ctl>;

/// Settings page state that is not a pref.
#[derive(Default)]
pub struct SettingsUi {
    search: Option<Entity<InputState>>,
    pub(crate) query: String,
    /// The row to flash (opened from a search result or a link).
    flash: Option<&'static str>,
    flash_gen: u64,
    /// Scroll the flashing row into view once it is laid out.
    scroll_to: Rc<Cell<bool>>,
    /// A slider that applies on release: its value while held.
    pub(crate) pending: Option<(SharedString, f32)>,
    /// Inline text fields (Discord status lines).
    pub(crate) texts: Vec<(DiscordField, Entity<InputState>)>,
    /// The translation language picker: open, and its filter field.
    pub(crate) lang_open: bool,
    pub(crate) lang_search: Option<Entity<InputState>>,
    pub(crate) lang_query: String,
    pub(crate) subs: Vec<Subscription>,
    /// Whether each conditional row was shown last frame, and how many times
    /// it has appeared (its fade-in key).
    shown: HashMap<&'static str, bool>,
    appear: HashMap<&'static str, u64>,
}

impl NoxxApp {
    pub fn set_prefs(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Prefs)) {
        self.state.update(cx, |s, cx| s.update_prefs(cx, f));
    }

    // ------------------------------------------------------------ controls

    /// The switcher's `sw`: a 38×22 switch with a 4 px hit pad, an accessible
    /// switch role and its state.
    pub fn switch_el(&mut self, key: &str, on: bool, act: Act, cx: &mut Context<Self>) -> AnyElement {
        let t = self.toggle(key, on);
        div()
            .id(SharedString::from(format!("{key}-sw")))
            .role(Role::Switch)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .cursor_pointer()
            .p(px(4.0))
            .m(px(-4.0))
            .on_click(cx.listener(move |this, _, w, cx| {
                cx.stop_propagation();
                act(this, w, cx)
            }))
            .child(t)
            .into_any_element()
    }

    /// A switch row bound to a pref.
    pub fn sw(&mut self, key: &str, get: Get<bool>, set: Set<bool>, cx: &mut Context<Self>) -> Ctl {
        let on = get(&self.state.read(cx).prefs);
        let act: Act = Rc::new(move |this, _, cx| this.set_prefs(cx, |p| set(p, !on)));
        self.sw_act(key, on, act, cx)
    }

    /// A switch row with its own action.
    pub fn sw_act(&mut self, key: &str, on: bool, act: Act, cx: &mut Context<Self>) -> Ctl {
        let el = self.switch_el(key, on, act.clone(), cx);
        Ctl { click: Some(act), ..Ctl::right(el) }
    }

    /// A slider row: the value on the title line, the slider and its end
    /// labels under the text. `release` applies the value when the slider is
    /// let go (scale, font size: resizing under the pointer would move the
    /// slider away from it), as the switcher's `slider_commit` does.
    #[allow(clippy::too_many_arguments)]
    pub fn slide(
        &mut self,
        key: &'static str,
        range: (f32, f32, f32),
        reset: f32,
        ends: Option<(&str, &str)>,
        get: Get<f32>,
        set: Set<f32>,
        fmt: fn(f32) -> String,
        release: bool,
        cx: &mut Context<Self>,
    ) -> Ctl {
        let saved = get(&self.state.read(cx).prefs);
        let held = self.settings_ui.pending.as_ref().filter(|(k, _)| k == key).map(|(_, v)| *v);
        let v = held.unwrap_or(saved);
        let (lo, hi, step) = range;
        let slider = if release {
            let k = SharedString::from(key);
            let live: Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)> = Rc::new(move |this, v, cx| {
                this.settings_ui.pending = Some((k.clone(), v));
                cx.notify();
            });
            let commit: Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)> = Rc::new(move |this, v, cx| {
                this.settings_ui.pending = None;
                this.set_prefs(cx, |p| set(p, v));
            });
            self.slider_with(key, v, lo, hi, step, Some(reset), None, live, Some(commit), cx)
        } else {
            self.slider(key, v, lo, hi, step, Some(reset), None, move |this, v, cx| this.set_prefs(cx, |p| set(p, v)), cx)
        };
        let el = div().flex().flex_col().gap(px(4.0)).child(slider).children(ends.map(|(a, b)| {
            div()
                .flex()
                .justify_between()
                .text_size(tx(11.5))
                .text_color(c(MUTE))
                .child(a.to_string())
                .child(b.to_string())
        }));
        Ctl::under(el).value(fmt(v))
    }

    /// A segmented row (≤4 short options).
    pub fn seg<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        options: &[(T, &'static str)],
        get: Get<T>,
        set: Set<T>,
        cx: &mut Context<Self>,
    ) -> Ctl {
        let cur = get(&self.state.read(cx).prefs);
        Ctl::right(self.segmented(key, options, cur, move |this, v, _, cx| this.set_prefs(cx, |p| set(p, v)), cx))
    }

    /// A dropdown row bound to a pref: the switcher's dropdown, a menu with
    /// the current choice checked.
    pub fn pick<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        options: &[(T, &'static str)],
        get: Get<T>,
        set: Set<T>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Ctl {
        let cur = get(&self.state.read(cx).prefs);
        let label = options.iter().find(|o| o.0 == cur).map(|o| o.1).unwrap_or(options[0].1).to_string();
        let choices = options
            .iter()
            .map(|(v, l)| {
                let v = *v;
                (l.to_string(), Cmd::Prefs(Rc::new(move |p: &mut Prefs| set(p, v))))
            })
            .collect();
        Ctl::right(self.dropdown(key, label, choices, width, cx))
    }

    /// A row with one button.
    pub fn btn(&mut self, key: &str, label: &str, on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> Ctl {
        let b = self
            .button(key.to_string(), None, Some(label.to_string().into()), Kind::OnRaised, 32.0, cx)
            .on_click(cx.listener(move |this, _, w, cx| on(this, w, cx)));
        Ctl::right(b)
    }

    /// The switcher's `text_field`: 34 px, accent ring while focused, danger
    /// ring when the value is not valid.
    pub fn text_field(&self, input: &Entity<InputState>, width: f32, invalid: bool, window: &Window, cx: &App) -> AnyElement {
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        div()
            .key_context("NoxxInput")
            .w(px(width))
            .h(px(34.0))
            .px(px(10.0))
            .rounded(rx(9.0))
            .bg(if focused { c(HIGHEST) } else { c(HOVER) })
            .when(focused || invalid, |d| {
                d.shadow(vec![BoxShadow {
                    color: if invalid { c(DANGER) } else { c(ACCENT).opacity(0.5) },
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(1.0),
                    inset: true,
                }])
            })
            .flex()
            .items_center()
            .text_size(tx(13.0))
            .child(Input::new(input).appearance(false))
            .into_any_element()
    }

    // ------------------------------------------------------------ navigation

    pub fn set_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.settings_tab = tab;
        if matches!(tab, SettingsTab::Storage | SettingsTab::Integrations | SettingsTab::Sound) {
            self.state.update(cx, |s, cx| s.refresh_sys(cx));
        }
        if tab == SettingsTab::Integrations {
            self.state.update(cx, |s, cx| s.refresh_integrations(true, cx));
        }
        if matches!(self.route, Route::Settings(_)) {
            // Switching tabs is not a history step, and only the pane fades
            // (the tab pill slides; the page stays put).
            self.route = Route::Settings(tab);
            self.settings_gen += 1;
            self.page_scroll.set_offset(point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
        } else {
            self.go(Route::Settings(tab), cx);
        }
        cx.notify();
    }

    /// The switcher's `open_settings_tab`: leaves the search, shows `tab` and
    /// flashes the row `id` there (scrolled into view).
    pub fn open_setting(&mut self, tab: SettingsTab, id: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_ui.query.is_empty() {
            self.settings_ui.query.clear();
            if let Some(s) = self.settings_ui.search.clone() {
                s.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
        self.settings_ui.flash = id;
        self.settings_ui.flash_gen += 1;
        self.settings_ui.scroll_to.set(id.is_some());
        // Searching shows every tab, so reopening the current one still swaps.
        self.settings_gen += 1;
        self.set_settings_tab(tab, cx);
    }

    /// Settings search and the other text fields, made once a window exists.
    fn ensure_settings_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_ui.search.is_some() {
            return;
        }
        let s = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let sub = cx.subscribe_in(&s, window, |this: &mut Self, s, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                let q = s.read(cx).value().to_string();
                if q != this.settings_ui.query {
                    this.settings_ui.query = q;
                    this.page_scroll.set_offset(point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
                    cx.notify();
                }
            }
        });
        self.settings_ui.subs.push(sub);
        self.settings_ui.search = Some(s);
    }

    // ------------------------------------------------------------ page

    pub(in crate::ui) fn settings_view(&mut self, tab: SettingsTab, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.settings_tab = tab;
        // Remember the tab across restarts (Tauri `settingsCat`). Sound is the
        // player bar's Audio panel, not a place to come back to.
        if tab != SettingsTab::Sound && self.state.read(cx).prefs.settings_tab != tab_id(tab) {
            let st = self.state.clone();
            cx.defer(move |cx| st.update(cx, |s, cx| s.update_prefs(cx, |p| p.settings_tab = tab_id(tab).to_string())));
        }
        self.ensure_settings_inputs(window, cx);
        let q = self.settings_ui.query.clone();
        let searching = !q.trim().is_empty();
        if !self.state.read(cx).sys.loaded {
            let st = self.state.clone();
            cx.defer(move |cx| st.update(cx, |s, cx| s.refresh_sys(cx)));
        }
        if (searching || tab == SettingsTab::Integrations) && !self.state.read(cx).integrations.loaded {
            let st = self.state.clone();
            cx.defer(move |cx| st.update(cx, |s, cx| s.refresh_integrations(true, cx)));
        }
        let narrow = lay.main_w < 700.0;

        // ---- the rows: the open tab, or every tab with a match
        let want: Vec<SettingsTab> = if searching { TABS.iter().map(|t| t.0).collect() } else { vec![tab] };
        let mut body: Vec<AnyElement> = Vec::new();
        let mut hits: Vec<SettingsTab> = Vec::new();
        let mut shared: Option<Ctls> = None;
        for t in want {
            let name = tab_name(t);
            let defs: Vec<&'static Def> = tab_defs(t).filter(|d| matches(&q, name, d)).collect();
            if defs.is_empty() {
                continue;
            }
            // Interface, Theme, Banners, Tracks and Advanced share one set of
            // controls (rows moved between them by task), made once a frame.
            let groups = if SHARED.contains(&t) {
                if shared.is_none() {
                    shared = Some(self.shared_ctls(window, cx));
                }
                let mut ctls = shared.take().unwrap_or_default();
                let g = self.draw_groups(t, &defs, &mut ctls, &q, searching, cx);
                shared = Some(ctls);
                g
            } else {
                let mut ctls = self.tab_ctls(t, lay, window, cx);
                self.draw_groups(t, &defs, &mut ctls, &q, searching, cx)
            };
            if groups.is_empty() {
                continue;
            }
            hits.push(t);
            let head = if searching {
                // A result group: its heading opens the tab.
                let key = format!("sres-{}", tab_id(t));
                let hovered = self.is_hover(&key);
                self.surface(key, c(PANEL).opacity(0.0), c(HOVER), c(HIGHEST), 8.0, cx)
                    .px(px(8.0))
                    .py(px(4.0))
                    .ml(px(-8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, w, cx| this.open_setting(t, None, w, cx)))
                    .child(icon(tab_icon(t), 15.0, if hovered { c(ACCENT) } else { c(DIM) }))
                    .child(div().text_size(tx(15.0)).font_weight(FontWeight::BOLD).text_color(c(TEXT)).child(name))
                    .child(icon(IconName::ChevronRight, 13.0, c(MUTE)))
                    .into_any_element()
            } else {
                div()
                    .text_size(tx(22.0))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_color(c(TEXT))
                    .child(name)
                    .into_any_element()
            };
            body.push(
                div()
                    .max_w(px(820.0))
                    .pb(px(if searching { 18.0 } else { 8.0 }))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(head)
                    .children(groups)
                    .into_any_element(),
            );
        }
        if hits.is_empty() {
            body.push(
                div()
                    .max_w(px(820.0))
                    .pt(px(60.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::Search, 22.0, c(DIM)))
                    .child(div().text_size(tx(14.0)).font_weight(FontWeight::BOLD).child("No settings match"))
                    .child(div().text_size(tx(12.5)).text_color(c(DIM)).child(format!("Nothing about “{}”.", q.trim())))
                    .into_any_element(),
            );
        }

        // ---- the left column: title, search, tabs
        let search = self.settings_search_field(window, cx);
        // One selection pill slides between the tabs (like the side bar); it
        // fades out while searching, when no tab is open.
        let sel = (!searching).then(|| format!("set-tab-{}", tab_id(tab)));
        let path = if narrow { motion::Path::Slide } else { motion::Path::Stretch };
        let pill = self.group_pill("set-tabs", sel.as_deref(), c(RAISED), 10.0, path, 200);
        let mut nav = div().relative().flex().gap(px(2.0)).when(!narrow, |d| d.flex_col()).when(narrow, |d| d.flex_wrap()).child(pill);
        for (i, (t, label, glyph)) in TABS.into_iter().enumerate() {
            let k = format!("set-tab-{}", tab_id(t));
            let on = t == tab && !searching;
            let hit = searching && hits.contains(&t);
            let hovered = self.is_hover(&k);
            let fg = if on || hovered { c(TEXT) } else { c(DIM) };
            let probe = self.pill_probe(&k);
            let clear = c(PANEL).opacity(0.0);
            // Sound is not a Tauri tab (it is the Audio panel): set it apart.
            if t == SettingsTab::Sound && !narrow && i > 0 {
                nav = nav.child(div().h(px(1.0)).mx(px(12.0)).my(px(6.0)).bg(ca(SEP)));
            }
            let mut b = self
                .surface(k, clear, if on { clear } else { c(HOVER) }, c(HIGHEST), 10.0, cx)
                .child(probe)
                .h(px(38.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .cursor_pointer()
                .opacity(if searching && !hit { 0.4 } else { 1.0 })
                .child(icon(glyph, 17.0, if on { c(TEXT) } else { fg }))
                .on_click(cx.listener(move |this, _, w, cx| this.open_setting(t, None, w, cx)));
            if narrow {
                b = b.w(px(38.0)).justify_center().tooltip(tip(label));
            } else {
                b = b.px(px(12.0)).child(
                    div()
                        .flex_1()
                        .text_size(tx(14.0))
                        .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                        .text_color(fg)
                        .child(label),
                );
                if hit {
                    b = b.child(div().size(px(6.0)).rounded_full().bg(c(ACCENT)));
                }
            }
            nav = nav.child(b);
        }

        let epoch = (self.view_gen << 20) ^ (self.settings_gen << 1) ^ u64::from(searching);
        let pane = div()
            .flex()
            .flex_col()
            .gap(px(26.0))
            .children(body)
            .with_animation(("set-pane", epoch), motion::anim(motion::FADE_MS), |d, t| d.opacity(t).mt(px(4.0 * (1.0 - t))));
        let scroller = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .child(
                div()
                    .id("settings")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.page_scroll)
                    .px(px(if narrow { 20.0 } else { 28.0 }))
                    .pt(px(if narrow { 12.0 } else { 26.0 }))
                    .pb(px(48.0))
                    .child(pane),
            )
            .child(scrollbar(&self.page_scroll));
        let side = div()
            .flex_none()
            .flex()
            .flex_col()
            .when(!narrow, |d| d.w(px(214.0)).h_full().pl(px(20.0)).pr(px(4.0)).pt(px(24.0)))
            .when(narrow, |d| d.px(px(20.0)).pt(px(18.0)))
            .gap(px(12.0))
            .child(div().px(px(4.0)).child(page_title("Settings")))
            .child(search)
            .child(nav);
        div()
            .size_full()
            .flex()
            .when(narrow, |d| d.flex_col())
            .child(side)
            .child(scroller)
            .into_any_element()
    }

    fn settings_search_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(input) = self.settings_ui.search.clone() else { return div().into_any_element() };
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let clear = (!self.settings_ui.query.is_empty()).then(|| {
            self.icon_btn("set-search-clear", IconName::X, 22.0, 13.0, false, cx)
                .tooltip(tip("Clear"))
                .on_click(cx.listener(|this, _, w, cx| {
                    if let Some(s) = this.settings_ui.search.clone() {
                        s.update(cx, |s, cx| s.set_value("", w, cx));
                    }
                    this.settings_ui.query.clear();
                    cx.notify();
                }))
        });
        div()
            .id("set-search")
            .key_context("NoxxInput")
            .h(px(36.0))
            .rounded(rx(10.0))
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
            .pl(px(10.0))
            .pr(px(5.0))
            .gap(px(8.0))
            .child(icon(IconName::Search, 14.0, if focused { c(TEXT) } else { c(MUTE) }))
            .child(div().flex_1().min_w_0().text_size(tx(13.0)).child(Input::new(&input).appearance(false)))
            .children(clear)
            .into_any_element()
    }

    /// The controls of the pref tabs (Interface, Theme, Banners, Tracks,
    /// Advanced), by row id.
    fn shared_ctls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Ctls {
        let mut m = self.interface_ctls(cx);
        m.extend(self.theme_ctls(cx));
        m.extend(self.banners_ctls(cx));
        m.extend(self.tracks_ctls(window, cx));
        m.extend(self.advanced_ctls(cx));
        m
    }

    /// The controls of one of the other tabs, by row id.
    fn tab_ctls(&mut self, tab: SettingsTab, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> Ctls {
        match tab {
            SettingsTab::Interface | SettingsTab::Theme | SettingsTab::Banners | SettingsTab::Tracks | SettingsTab::Advanced => self.shared_ctls(window, cx),
            SettingsTab::Sound => self.sound_ctls(lay, cx),
            SettingsTab::Integrations => self.integrations_ctls(window, cx),
            SettingsTab::Storage => self.storage_ctls(cx),
            SettingsTab::About => self.about_ctls(cx),
            SettingsTab::CustomThemes => self.custom_themes_ctls(cx),
        }
    }

    /// Draws `defs` (already filtered) as group cards, in table order.
    fn draw_groups(
        &mut self,
        tab: SettingsTab,
        defs: &[&'static Def],
        ctls: &mut Ctls,
        q: &str,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let prefs = self.state.read(cx).prefs.clone();
        let mut out = Vec::new();
        let mut i = 0;
        while i < defs.len() {
            let group = defs[i].group;
            let mut rows: Vec<AnyElement> = Vec::new();
            while i < defs.len() && defs[i].group == group {
                let d = defs[i];
                i += 1;
                let Some(ctl) = ctls.remove(d.id) else { continue };
                let on = d.need.on(&prefs);
                if !on && !searching {
                    // Only shown while what it changes is in use.
                    self.settings_ui.shown.insert(d.id, false);
                    continue;
                }
                // A row that just appeared fades in (≤ 200 ms).
                let was = self.settings_ui.shown.insert(d.id, true);
                if d.need != Need::None && was == Some(false) {
                    *self.settings_ui.appear.entry(d.id).or_default() += 1;
                }
                let row = self.draw_row(tab, d, ctl, !on, q, searching, cx);
                let n = self.settings_ui.appear.get(d.id).copied().unwrap_or(0);
                rows.push(if n > 0 {
                    div()
                        .child(row)
                        .with_animation(SharedString::from(format!("appear-{}-{n}", d.id)), motion::anim(motion::FADE_MS), |el, t| {
                            el.opacity(t).mt(px(-6.0 * (1.0 - t)))
                        })
                        .into_any_element()
                } else {
                    row
                });
            }
            if rows.is_empty() {
                continue;
            }
            let n = rows.len();
            let mut card = div().rounded(rx(12.0)).bg(c(RAISED)).flex().flex_col();
            for (k, r) in rows.into_iter().enumerate() {
                card = card.child(div().when(k + 1 < n, |d| d.border_b_1().border_color(ca(SEP))).child(r));
            }
            out.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .when(!group.is_empty(), |d| d.child(div().px(px(2.0)).child(tiny(group))))
                    .child(card)
                    .into_any_element(),
            );
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(&mut self, tab: SettingsTab, d: &'static Def, ctl: Ctl, off: bool, q: &str, searching: bool, cx: &mut Context<Self>) -> AnyElement {
        let acc = c(ACCENT);
        let mark = |text: &str| {
            let ranges = highlight_ranges(text, q);
            StyledText::new(text.to_string()).with_highlights(ranges.into_iter().map(|r| {
                (r, HighlightStyle { background_color: Some(acc.opacity(0.28)), ..Default::default() })
            }))
        };
        let desc = ctl.desc.clone().unwrap_or_else(|| d.desc.to_string());
        let title_line = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(div().text_size(tx(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(TEXT)).child(mark(d.title)))
            .children(ctl.value.clone().map(|v| div().flex_none().text_size(tx(13.0)).text_color(c(DIM)).child(v)));
        let see = d.see.filter(|_| !searching).and_then(|id| def(id).map(|t| (id, t)));
        let mut text = div()
            .id(SharedString::from(format!("srow-{}", d.id)))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(title_line)
            .when(!desc.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(tx(12.5))
                        .line_height(tx(18.0))
                        .text_color(if ctl.warn { c(WARN) } else { c(DIM) })
                        .child(mark(&desc)),
                )
            });
        if let Some((id, target)) = see {
            let key = format!("see-{}", d.id);
            let hovered = self.is_hover(&key);
            let k2 = SharedString::from(key.clone());
            let to = target.tab;
            text = text.child(
                div()
                    .id(SharedString::from(key))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(tx(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if hovered { c(TEXT) } else { c(ACCENT) })
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        if *h {
                            this.hover = Some(k2.clone());
                        } else if this.hover.as_ref() == Some(&k2) {
                            this.hover = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.open_setting(to, Some(id), w, cx)
                    }))
                    .child(format!("Go to {} › {}", tab_name(to), target.title))
                    .child(icon(IconName::ChevronRight, 12.0, if hovered { c(TEXT) } else { c(ACCENT) })),
            );
        }
        if searching {
            // A search result: the text opens the row in its tab.
            text = text.cursor_pointer().on_click(cx.listener(move |this, _, w, cx| this.open_setting(tab, Some(d.id), w, cx)));
        } else if let Some(act) = ctl.click.clone() {
            text = text.cursor_pointer().on_click(cx.listener(move |this, _, w, cx| act(this, w, cx)));
        }
        let body = if ctl.below {
            div().flex().flex_col().gap(px(10.0)).child(text).children(ctl.el)
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(16.0))
                .children(ctl.lead)
                .child(text)
                .children(ctl.el.map(|e| div().flex_none().child(e)))
        };
        let flashing = !searching && self.settings_ui.flash == Some(d.id) && self.settings_tab == tab;
        let mut row = div()
            .relative()
            .px(px(16.0))
            .py(px(13.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(body)
            .children(ctl.extra);
        if flashing {
            let flag = self.settings_ui.scroll_to.clone();
            let handle = self.page_scroll.clone();
            row = row.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded(rx(12.0))
                    .bg(acc)
                    .with_animation(
                        SharedString::from(format!("flash-{}-{}", d.id, self.settings_ui.flash_gen)),
                        motion::anim(200),
                        |el, t| el.opacity(0.16 * (1.0 - t * 0.5)),
                    ),
            );
            // Once laid out, bring the row into view.
            row = row.child(
                canvas(
                    move |b, window, _| {
                        if !flag.get() {
                            return;
                        }
                        flag.set(false);
                        let view = handle.bounds();
                        let off = handle.offset();
                        let margin = gpui_kit::px(40.0 * scale());
                        if b.top() < view.top() + margin || b.bottom() > view.bottom() {
                            let max = handle.max_offset().y;
                            let y = (off.y - (b.top() - view.top() - margin)).clamp(-max, gpui_kit::px(0.0));
                            handle.set_offset(point(off.x, y));
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }
        if off {
            // In search results: greyed out, no input, until the parent is on
            // (Tauri `is-disabled`); on the tab such rows are hidden instead.
            row = row.opacity(0.4).child(
                div()
                    .id(SharedString::from(format!("off-{}", d.id)))
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .tooltip(tip(d.need.hint())),
            );
        }
        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's `test` macro would shadow the std one.
    use super::{SettingsTab, TABS, tab_from_id, tab_id};

    #[test]
    fn tab_ids_round_trip() {
        for (t, _, _) in TABS {
            assert_eq!(tab_from_id(tab_id(t)), t);
        }
        assert_eq!(tab_from_id(""), SettingsTab::Interface);
        assert_eq!(tab_from_id("plugins"), SettingsTab::Interface);
        assert_eq!(tab_id(SettingsTab::CustomThemes), "custom-themes");
    }
}
