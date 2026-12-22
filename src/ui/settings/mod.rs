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

use super::expressive::{CLOVER_4, CLOVER_8, COOKIE_9, COOKIE_12, FLOWER, PUFFY_SQUARE, SOFT_BURST, SUNNY, TILE_R, shape_badge};
use super::widgets::{Fill, Kind, Round, page_title, scrollbar, tip};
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

/// The tabs with rows on this platform.
fn shown_tabs() -> impl Iterator<Item = &'static (SettingsTab, &'static str, IconName)> {
    TABS.iter().filter(|t| tab_defs(t.0).next().is_some())
}

/// The badge shapes the tiles take turns with (Material 3 Expressive).
const SHAPES: [usize; 8] = [COOKIE_9, FLOWER, CLOVER_4, SUNNY, COOKIE_12, CLOVER_8, PUFFY_SQUARE, SOFT_BURST];

/// A small stable hash: picks a row's shapes, keys its badge.
fn seed(s: &str) -> u64 {
    s.bytes().fold(5381u64, |h, b| h.wrapping_mul(33) ^ u64::from(b))
}

/// Two shapes for `s` to turn between.
fn shapes_for(s: &str) -> (usize, usize) {
    let i = (seed(s) % SHAPES.len() as u64) as usize;
    (SHAPES[i], SHAPES[(i + 3) % SHAPES.len()])
}

/// A group's glyph (its header badge, and its rows' unless they have their own).
fn group_icon(group: &str) -> IconName {
    match group {
        "Size and text" => IconName::Type,
        "Layout" => IconName::LayoutDashboard,
        "Search" => IconName::Search,
        "Player bar" => IconName::PanelBottom,
        "Now playing panel" => IconName::Disc3,
        "Full-screen karaoke" | "Lyrics" => IconName::MicVocal,
        "Mini player" => IconName::PictureInPicture2,
        "Motion" => IconName::Wind,
        "Performance" => IconName::Zap,
        "Colours" => IconName::Palette,
        "Background" | "Banners" => IconName::Image,
        "Glass" => IconName::Droplet,
        "Now playing glow" => IconName::Sun,
        "Playback" => IconName::CirclePlay,
        "Recommendations" => IconName::Sparkles,
        "Home and Discover" => IconName::House,
        "Devices" => IconName::Headphones,
        "SoundCloud" => IconName::Cloud,
        "Discord" => IconName::Radio,
        "YouTube" => IconName::Tv,
        "Spotify account" => IconName::User,
        "Import playlists" => IconName::Import,
        "Library" => IconName::Library,
        "Liked songs offline" => IconName::Heart,
        "Song cache" => IconName::HardDrive,
        "Folders" => IconName::Folder,
        "Tools" => IconName::Wrench,
        "System" => IconName::Monitor,
        "About" => IconName::Info,
        "Updates" => IconName::RefreshCw,
        "Custom themes" => IconName::Brush,
        "Enhancer" => IconName::WandSparkles,
        "Speed and pitch" => IconName::Gauge,
        "Audio effects" => IconName::AudioWaveform,
        "Equalizer" => IconName::SlidersVertical,
        "Sleep" => IconName::Moon,
        "Presets" => IconName::Layers,
        "Output" => IconName::Volume2,
        _ => IconName::Settings,
    }
}

/// A row's glyph: its own where one says more than its group's.
fn row_icon(d: &Def) -> IconName {
    use IconName as I;
    match d.id {
        "ui-scale" => I::ZoomIn,
        "radius" => I::SquareRoundCorner,
        "ui-alpha" | "nx-glass" | "ui-alpha-auto" | "smooth-presets" => I::Layers,
        "text-alpha" | "viz-op" | "bg-op" | "ban-op" => I::Eye,
        "rail" => I::PanelLeft,
        "docked" | "tray" | "autostart" | "autostart-tray" => I::AppWindow,
        "show-local" | "music" => I::Folder,
        "no-hand" => I::MousePointer,
        "search-engine" | "ly-online" => I::Globe,
        "search-hist" | "resume" | "jump" => I::Clock,
        "search-artists" => I::MicVocal,
        "albums" | "album-ver" | "cover-bg-k" => I::Disc3,
        "m3-cover" | "cover-morph" | "cover-shape" | "shapes-move" => I::Shapes,
        "bar-wave" | "tvk-viz" | "tvk-viz-ly" | "wave" => I::AudioLines,
        "wavy" | "viz-sens" | "ly-ease" => I::Activity,
        "knob" => I::CircleDot,
        "pbg" => I::Ruler,
        "np-tint" | "th-accent" | "th-hue" => I::Palette,
        "np-next" => I::ListEnd,
        "np-artist" | "spotify" => I::User,
        "np-credits" | "app" => I::Info,
        "frame-rate" | "ly-speed" | "speed" | "speed-pitch" => I::Gauge,
        "reduce" => I::Hand,
        "th-mode" => I::SunMoon,
        "th-style" => I::SwatchBook,
        "th-int" => I::Contrast,
        "th-bright" | "nx-glow" | "home-amb" | "np-glow" | "np-glow-k" => I::Sun,
        "th-hl" => I::Sparkles,
        "mesh-follow" | "mesh-cover" | "mesh-config" | "ban-fade" | "ly-tight" | "xfade" => I::Blend,
        "bg-blur" | "nx-blur" | "ban-blur" => I::Droplet,
        "nx-dim" => I::Moon,
        "clip-fx" => I::Frame,
        "ban-fit" => I::Expand,
        "autoplay" => I::CirclePlay,
        "sources" => I::Radio,
        "blocked" => I::Ban,
        "ly-scroll" => I::ListMusic,
        "ly-style" => I::Brush,
        "ly-tr" | "ly-lang" | "ly-auto" => I::Languages,
        "awake" => I::Power,
        "media-keys" | "keys" => I::Keyboard,
        "multi" => I::Copy,
        "diag" => I::Activity,
        "logs" => I::FileText,
        "dl-folder" | "offline" => I::Download,
        "normalize" | "gain" => I::Volume2,
        "pitch" => I::Music2,
        "tone-low" | "tone-mid" | "tone-high" => I::SlidersHorizontal,
        "sleep" => I::Timer,
        "sound-reset" => I::RotateCcw,
        "out-device" => I::Headphones,
        "open-panel" => I::SlidersHorizontal,
        _ => group_icon(d.group),
    }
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
    /// A switch row's state (its tile shows the switch top-right).
    pub on: Option<bool>,
}

impl Ctl {
    pub fn right(el: impl IntoElement) -> Self {
        Ctl { el: Some(el.into_any_element()), below: false, desc: None, value: None, extra: None, lead: None, warn: false, click: None, on: None }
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
    pub(in crate::ui) search: Option<Entity<InputState>>,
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

    /// A Material switch with a 4 px hit pad, an accessible switch role and
    /// its state.
    pub fn switch_el(&mut self, key: &str, on: bool, act: Act, cx: &mut Context<Self>) -> AnyElement {
        let t = self.toggle(key, on);
        let hk = SharedString::from(format!("{key}-sw"));
        div()
            .id(hk.clone())
            .role(Role::Switch)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .cursor_pointer()
            .p(px(4.0))
            .m(px(-4.0))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                if *h {
                    this.hover = Some(hk.clone());
                } else if this.hover.as_ref() == Some(&hk) {
                    this.hover = None;
                }
                cx.notify();
            }))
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
        Ctl { click: Some(act), on: Some(on), ..Ctl::right(el) }.value(if on { "On" } else { "Off" })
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
            // A phone: the end labels a step larger.
            div()
                .flex()
                .justify_between()
                .text_size(tx(if super::frame_layout().compact { 12.5 } else { 11.5 }))
                .text_color(c(MUTE_TEXT))
                .child(a.to_string())
                .child(b.to_string())
        }));
        Ctl::under(el).value(fmt(v))
    }

    /// A segmented row (a few short options, as pill chips).
    pub fn seg<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        options: &[(T, &'static str)],
        get: Get<T>,
        set: Set<T>,
        cx: &mut Context<Self>,
    ) -> Ctl {
        let cur = get(&self.state.read(cx).prefs);
        let label = options.iter().find(|o| o.0 == cur).map(|o| o.1).unwrap_or("");
        Ctl::right(self.segmented(key, options, cur, move |this, v, _, cx| this.set_prefs(cx, |p| set(p, v)), cx)).value(label)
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
        Ctl::right(self.dropdown(key, label.clone(), choices, width, cx)).value(label)
    }

    /// A row with one button.
    pub fn btn(&mut self, key: &str, label: &str, on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> Ctl {
        let b = self
            .button(key.to_string(), None, Some(label.to_string().into()), Kind::OnRaised, 36.0, cx)
            .on_click(cx.listener(move |this, _, w, cx| on(this, w, cx)));
        Ctl::right(b)
    }

    /// A pill text field: accent ring while focused, danger ring when the
    /// value is not valid.
    pub fn text_field(&self, input: &Entity<InputState>, width: f32, invalid: bool, window: &Window, cx: &App) -> AnyElement {
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        div()
            .key_context("NoxxInput")
            .w(px(width))
            .h(px(36.0))
            .px(px(16.0))
            .rounded(rx(18.0))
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
            // (the tab fills cross-fade; the page stays put).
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
    pub(in crate::ui) fn ensure_settings_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        // A tab with nothing on this platform (Advanced on Android) opens Interface.
        let tab = if tab_defs(tab).next().is_some() { tab } else { SettingsTab::Interface };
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
        let compact = lay.compact;
        // Two tiles to a line where each still gets 280 px.
        let pairs = !compact && lay.main_w - if narrow { 40.0 } else { NAV_TILE * 2.0 + NAV_GAP + 90.0 } >= 2.0 * 280.0 + 12.0;

        // ---- the tiles: the open tab, or every tab with a match
        let want: Vec<SettingsTab> = if searching { shown_tabs().map(|t| t.0).collect() } else { vec![tab] };
        let mut body: Vec<AnyElement> = Vec::new();
        let mut hits: Vec<(SettingsTab, usize)> = Vec::new();
        let mut shared: Option<Ctls> = None;
        for t in want {
            let name = tab_name(t);
            let defs: Vec<&'static Def> = tab_defs(t).filter(|d| matches(&q, name, d)).collect();
            if defs.is_empty() {
                continue;
            }
            // Interface, Theme, Banners, Tracks and Advanced share one set of
            // controls (rows moved between them by task), made once a frame.
            let (groups, n) = if SHARED.contains(&t) {
                if shared.is_none() {
                    shared = Some(self.shared_ctls(window, cx));
                }
                let mut ctls = shared.take().unwrap_or_default();
                let g = self.draw_groups(t, &defs, &mut ctls, &q, searching, pairs, compact, cx);
                shared = Some(ctls);
                g
            } else {
                let mut ctls = self.tab_ctls(t, lay, window, cx);
                self.draw_groups(t, &defs, &mut ctls, &q, searching, pairs, compact, cx)
            };
            if groups.is_empty() {
                continue;
            }
            hits.push((t, n));
            let (a, b) = shapes_for(name);
            let head = if searching {
                // A result group: its heading opens the tab.
                let key = format!("sres-{}", tab_id(t));
                let hovered = self.is_hover(&key);
                self.surface(key, c(TEXT).opacity(0.0), c(HOVER), c(HIGHEST), 24.0, cx)
                    .pl(px(6.0))
                    .pr(px(16.0))
                    .py(px(6.0))
                    .ml(px(-6.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, w, cx| this.open_setting(t, None, w, cx)))
                    .child(shape_badge(("set-res-b", seed(name)), a, b, 36.0, c(ACCENT), tab_icon(t), c(ON_ACCENT), 16.0))
                    .child(div().text_size(tx(18.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(name))
                    .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(count_label(n)))
                    .child(icon(IconName::ChevronRight, 15.0, if hovered { c(TEXT) } else { c(MUTE) }))
                    .into_any_element()
            } else {
                let (badge, glyph, size) = if compact { (44.0, 20.0, 22.0) } else { (60.0, 26.0, 28.0) };
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(shape_badge(("set-tab-b", seed(name)), a, b, badge, c(ACCENT), tab_icon(t), c(ON_ACCENT), glyph))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(div().text_size(tx(size)).line_height(tx(size + 6.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(name))
                            .child(div().text_size(tx(13.5)).text_color(c(DIM)).child(count_label(n))),
                    )
                    .into_any_element()
            };
            // A phone's chip row already names the open tab: no heading over it.
            let head = (searching || !compact).then_some(head);
            body.push(
                div()
                    .max_w(px(MAX_W))
                    .pb(px(if searching { 18.0 } else { 8.0 }))
                    .flex()
                    .flex_col()
                    .gap(px(if compact { 20.0 } else { 24.0 }))
                    .children(head)
                    .children(groups)
                    .into_any_element(),
            );
        }
        if hits.is_empty() {
            body.push(
                div()
                    .max_w(px(MAX_W))
                    .pt(px(60.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(shape_badge("set-none-b", CLOVER_4, COOKIE_9, 64.0, c(HIGHEST), IconName::Search, c(DIM), 26.0))
                    .child(div().text_size(tx(17.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child("No settings match"))
                    .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(format!("Nothing about “{}”.", q.trim())))
                    .into_any_element(),
            );
        }

        // ---- the left column: title, search, the category tiles
        let search = self.settings_search_field(window, cx);
        // Square-ish tiles in two columns: the open one filled with the accent
        // (its fill cross-fades); while searching, each tab with matches shows
        // how many and the rest fade back.
        let (tw, th) = if narrow { (56.0, 52.0) } else { (NAV_TILE, NAV_TILE - 8.0) };
        let mut nav = div().flex().flex_wrap().gap(px(NAV_GAP)).when(!narrow, |d| d.w(px(NAV_TILE * 2.0 + NAV_GAP + 2.0)));
        // (Compact draws a chip row instead: `settings_chips`.)
        for &(t, label, glyph) in shown_tabs().filter(|_| !compact) {
            let k = format!("set-tab-{}", tab_id(t));
            let on = t == tab && !searching;
            let count = hits.iter().find(|h| h.0 == t).map(|h| h.1).filter(|_| searching);
            let hovered = self.is_hover(&k);
            let (rest, hover, press) = if on { (c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS)) } else { (c(RAISED), c(HOVER), c(HIGHEST)) };
            let (glyph_c, label_c) = if on { (c(ON_ACCENT), c(ON_ACCENT)) } else { (c(TEXT), if hovered { c(TEXT) } else { c(DIM) }) };
            let mut b = self
                .surface(k, rest, hover, press, if narrow { 18.0 } else { 22.0 }, cx)
                .w(px(tw))
                .h(px(th))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .cursor_pointer()
                .opacity(if searching && count.is_none() { 0.4 } else { 1.0 })
                .child(icon(glyph, if narrow { 20.0 } else { 24.0 }, glyph_c))
                .on_click(cx.listener(move |this, _, w, cx| this.open_setting(t, None, w, cx)));
            if narrow {
                b = b.tooltip(tip(label));
            } else {
                b = b.child(
                    div()
                        .px(px(6.0))
                        .text_center()
                        .text_size(tx(12.5))
                        .line_height(tx(15.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(label_c)
                        .child(label),
                );
            }
            if let Some(n) = count {
                b = b.child(
                    div()
                        .absolute()
                        .top(px(6.0))
                        .right(px(6.0))
                        .min_w(px(20.0))
                        .h(px(20.0))
                        .px(px(6.0))
                        .rounded(rx(10.0))
                        .bg(c(ACCENT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(tx(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(ON_ACCENT))
                        .child(n.to_string()),
                );
            }
            nav = nav.child(b);
        }

        let epoch = (self.view_gen << 20) ^ (self.settings_gen << 1) ^ u64::from(searching);
        let title = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(shape_badge("set-title-b", COOKIE_12, SUNNY, 44.0, c(ACCENT), IconName::Settings, c(ON_ACCENT), 20.0))
            .child(page_title("Settings"));
        let nav = if compact { self.settings_chips(tab, searching, &hits, cx) } else { nav.into_any_element() };
        // The phone's top bar already says Settings.
        let title = (!compact).then_some(title);
        let side = div().flex_none().flex().flex_col().gap(px(if compact { 12.0 } else { 16.0 })).children(title).child(search).child(nav);
        let pane = div()
            .flex()
            .flex_col()
            .gap(px(32.0))
            .children(body)
            .with_animation(("set-pane", epoch), motion::anim(motion::PAGE_MS * 2), |d, t| d.opacity(t).mt(px(10.0 * (1.0 - t))));
        // Narrow: the title, search and tiles scroll away with the page.
        let (side, top) = if narrow { (None, Some(side.pb(px(if compact { 16.0 } else { 28.0 })))) } else { (Some(side), None) };
        let scroller = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .child(
                div()
                    .id("settings")
                    .size_full()
                    .overflow_y_scroll().restrict_scroll_to_axis()
                    .track_scroll(&self.page_scroll)
                    .px(px(if compact { lay.pad() } else if narrow { 20.0 } else { 28.0 }))
                    .pt(px(if compact { 16.0 } else if narrow { 18.0 } else { 28.0 }))
                    .pb(px(48.0))
                    .children(top)
                    .child(pane),
            )
            .child(scrollbar(&self.page_scroll));
        let side = side.map(|s| {
            div()
                .id("set-side")
                .flex_none()
                .w(px(NAV_TILE * 2.0 + NAV_GAP + 34.0))
                .h_full()
                .overflow_y_scroll().restrict_scroll_to_axis()
                .pl(px(20.0))
                .pr(px(12.0))
                .pt(px(24.0))
                .pb(px(24.0))
                .child(s)
        });
        div().size_full().flex().children(side).child(scroller).into_any_element()
    }

    /// Compact: the tabs as one row of labelled chips that scrolls sideways
    /// (the open one filled with the accent; while searching, the match count).
    fn settings_chips(&mut self, tab: SettingsTab, searching: bool, hits: &[(SettingsTab, usize)], cx: &mut Context<Self>) -> AnyElement {
        let mut row = div().flex().flex_none().gap(px(8.0));
        for &(t, label, glyph) in shown_tabs() {
            let on = t == tab && !searching;
            let count = hits.iter().find(|h| h.0 == t).map(|h| h.1).filter(|_| searching);
            let (rest, hover, press) = if on { (c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS)) } else { (c(RAISED), c(HOVER), c(HIGHEST)) };
            let fg = if on { c(ON_ACCENT) } else { c(TEXT) };
            row = row.child(
                self.surface(format!("set-chip-{}", tab_id(t)), rest, hover, press, 20.0, cx)
                    .h(px(40.0))
                    .flex_none()
                    .pl(px(14.0))
                    .pr(px(16.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .opacity(if searching && count.is_none() { 0.4 } else { 1.0 })
                    .child(icon(glyph, 17.0, fg))
                    .child(div().text_size(tx(13.5)).font_weight(FontWeight::MEDIUM).text_color(fg).child(label))
                    .children(count.map(|n| {
                        div()
                            .min_w(px(20.0))
                            .h(px(20.0))
                            .px(px(6.0))
                            .rounded(rx(10.0))
                            .bg(c(ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(tx(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ON_ACCENT))
                            .child(n.to_string())
                    }))
                    .on_click(cx.listener(move |this, _, w, cx| this.open_setting(t, None, w, cx))),
            );
        }
        let shown: Vec<SettingsTab> = shown_tabs().map(|t| t.0).collect();
        let open = shown.iter().position(|&t| t == tab).map(|i| (i, shown.len()));
        super::widgets::hscroll("set-chips", COMPACT_PAD, row, open)
    }

    fn settings_search_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(input) = self.settings_ui.search.clone() else { return div().into_any_element() };
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let clear = (!self.settings_ui.query.is_empty()).then(|| {
            self.round_btn("set-search-clear", IconName::X, Round::new(30.0, 14.0).fill(Fill::quiet()), cx)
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
            .h(px(44.0))
            .rounded(rx(22.0))
            .bg(if focused { c(HIGHEST) } else { c(RAISED) })
            .when(focused, |d| {
                d.shadow(vec![BoxShadow {
                    color: c(ACCENT).opacity(0.5),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(1.5),
                    inset: true,
                }])
            })
            .flex()
            .items_center()
            .pl(px(16.0))
            .pr(px(7.0))
            .gap(px(10.0))
            .child(icon(IconName::Search, 16.0, if focused { c(TEXT) } else { c(DIM) }))
            .child(div().flex_1().min_w_0().text_size(tx(14.0)).child(Input::new(&input).appearance(false)))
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

    /// Draws `defs` (already filtered) as groups of tiles, in table order: a
    /// shape-badged header, then the tiles (two to a line where they fit, wide
    /// ones on their own; one to a line when `pairs` is off). Also returns how
    /// many rows it drew.
    fn draw_groups(
        &mut self,
        tab: SettingsTab,
        defs: &[&'static Def],
        ctls: &mut Ctls,
        q: &str,
        searching: bool,
        pairs: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, usize) {
        let prefs = self.state.read(cx).prefs.clone();
        let mut out = Vec::new();
        let mut count = 0;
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
                // A tile that just appeared rises in (≤ 200 ms).
                let was = self.settings_ui.shown.insert(d.id, true);
                if d.need != Need::None && was == Some(false) {
                    *self.settings_ui.appear.entry(d.id).or_default() += 1;
                }
                let (tile, wide) = self.draw_row(tab, d, ctl, !on, q, searching, compact, cx);
                let n = self.settings_ui.appear.get(d.id).copied().unwrap_or(0);
                let cell = div()
                    .flex()
                    .flex_col()
                    .when(wide || !pairs, |el| el.w_full())
                    .when(!wide && pairs, |el| el.flex_grow(1.0).flex_basis(relative(0.4)).max_w(relative(0.5)))
                    .child(tile);
                rows.push(if n > 0 {
                    cell.with_animation(SharedString::from(format!("appear-{}-{n}", d.id)), motion::anim(motion::FADE_MS), |el, t| {
                        el.opacity(t).mt(px(8.0 * (1.0 - t)))
                    })
                    .into_any_element()
                } else {
                    cell.into_any_element()
                });
            }
            if rows.is_empty() {
                continue;
            }
            count += rows.len();
            let (a, b) = shapes_for(group);
            let head = (!group.is_empty()).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(shape_badge(("set-grp-b", seed(group)), a, b, 38.0, c(ACCENT).opacity(0.2), group_icon(group), c(ACCENT), 17.0))
                    .child(div().text_size(tx(17.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(group))
            });
            out.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .children(head)
                    .child(div().flex().flex_wrap().gap(px(12.0)).children(rows))
                    .into_any_element(),
            );
        }
        (out, count)
    }

    /// One row as an option tile (radius 24 on RAISED): a shape badge, the
    /// title, the current value in dim text, what it does, and the control.
    /// Switches sit top-right and the whole tile flips them; sliders, chip
    /// lists and rows with lists under them take the full width (`true`).
    /// Compact (phone): controls go under the text and scroll sideways when
    /// wider than the tile.
    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &mut self,
        tab: SettingsTab,
        d: &'static Def,
        ctl: Ctl,
        off: bool,
        q: &str,
        searching: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> (AnyElement, bool) {
        let acc = c(ACCENT);
        let mark = |text: &str| {
            let ranges = highlight_ranges(text, q);
            StyledText::new(text.to_string()).with_highlights(ranges.into_iter().map(|r| {
                (r, HighlightStyle { background_color: Some(acc.opacity(0.28)), ..Default::default() })
            }))
        };
        let wide = ctl.below || ctl.extra.is_some() || ctl.lead.is_some();
        let switch = ctl.on.is_some() && !wide;
        let desc = ctl.desc.clone().unwrap_or_else(|| d.desc.to_string());

        // ---- badge: filled with the accent while a switch is on
        let (a, b) = shapes_for(d.id);
        let (fill, glyph_c) = match ctl.on {
            Some(true) => (c(ACCENT), c(ON_ACCENT)),
            Some(false) => (c(HIGHEST), c(DIM)),
            None => (c(HIGHEST), c(ACCENT)),
        };
        let badge = match ctl.lead {
            Some(lead) => div().size(px(40.0)).flex_none().flex().items_center().justify_center().child(lead).into_any_element(),
            None => shape_badge(("set-row-b", seed(d.id)), a, b, 40.0, fill, row_icon(d), glyph_c, 18.0),
        };

        // ---- text: title, value, description, a link to a related row
        let title = div().text_size(tx(15.0)).line_height(tx(20.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(mark(d.title));
        let value_line = |v: String| {
            div()
                .text_size(tx(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if ctl.on == Some(true) { c(ACCENT) } else { c(DIM) })
                .child(v)
        };
        // A phone: the description a step larger and brighter, readable at arm's length.
        let (desc_size, desc_line, desc_c) = if compact { (13.5, 19.0, c(DIM)) } else { (12.5, 18.0, c(MUTE)) };
        let desc_el = (!desc.is_empty()).then(|| {
            div()
                .text_size(tx(desc_size))
                .line_height(tx(desc_line))
                .text_color(if ctl.warn { c(WARN) } else { desc_c })
                .child(mark(&desc))
        });
        let see = d.see.filter(|_| !searching).and_then(|id| def(id).map(|t| (id, t)));
        let see_el = see.map(|(id, target)| {
            let key = format!("see-{}", d.id);
            let hovered = self.is_hover(&key);
            let k2 = SharedString::from(key.clone());
            let to = target.tab;
            div()
                .id(SharedString::from(key))
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(tx(desc_size))
                .font_weight(FontWeight::MEDIUM)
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
                .child(icon(IconName::ChevronRight, 12.0, if hovered { c(TEXT) } else { c(ACCENT) }))
        });

        // Clicking the text opens a search result in its tab, or does the
        // row's own action (a switch tile flips anywhere on it).
        let mut click: Option<Act> = if searching {
            Some(Rc::new(move |this: &mut NoxxApp, w: &mut Window, cx: &mut Context<NoxxApp>| this.open_setting(tab, Some(d.id), w, cx)))
        } else {
            ctl.click.clone()
        };

        // A control keeps its press to itself (a click on a chip must not
        // also click the tile under it).
        let guard = |e: AnyElement| div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(e);
        // Compact: a control wider than the tile scrolls sideways instead of
        // spilling out (vertical swipes still scroll the page).
        let fit = |e: AnyElement, part: &str| -> AnyElement {
            if compact {
                div()
                    .id(SharedString::from(format!("sfit-{part}-{}", d.id)))
                    .w_full()
                    .flex()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    // At least the tile's width: a slider has no width of its own.
                    .child(div().flex_1().flex().flex_col().child(e))
                    .into_any_element()
            } else {
                e
            }
        };
        let mut kids: Vec<AnyElement> = Vec::new();
        if switch {
            kids.push(div().flex().items_start().justify_between().child(badge).children(ctl.el.map(guard)).into_any_element());
            kids.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(title)
                    .children(ctl.value.clone().map(value_line))
                    .children(desc_el)
                    .children(see_el)
                    .into_any_element(),
            );
        } else if !wide {
            kids.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(badge)
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.0)).child(title).children(ctl.value.clone().map(value_line)))
                    .into_any_element(),
            );
            kids.extend(desc_el.map(|e| e.into_any_element()));
            kids.extend(see_el.map(|e| e.into_any_element()));
            if let Some(el) = ctl.el {
                // Controls sit at the foot, so a pair of tiles lines them up.
                kids.push(div().flex_1().into_any_element());
                kids.push(guard(fit(el, "foot")).flex().flex_wrap().items_center().gap(px(8.0)).into_any_element());
            }
        } else {
            let value_chip = ctl.value.clone().map(|v| {
                div()
                    .flex_none()
                    .h(px(30.0))
                    .px(px(14.0))
                    .rounded(rx(15.0))
                    .bg(c(HIGHEST))
                    .flex()
                    .items_center()
                    .text_size(tx(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(TEXT))
                    .child(v)
            });
            let (right, under) = if ctl.below || compact { (None, ctl.el) } else { (ctl.el, None) };
            // Only the text takes the click here: lists and pickers sit under it.
            let text = div()
                .id(SharedString::from(format!("stext-{}", d.id)))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(title)
                .children(desc_el)
                .children(see_el)
                .when_some(click.take(), |el, act| el.cursor_pointer().on_click(cx.listener(move |this, _, w, cx| act(this, w, cx))));
            kids.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(badge)
                    .child(text)
                    .children(value_chip)
                    .children(right.map(|e| guard(e).flex_none()))
                    .into_any_element(),
            );
            if let Some(el) = under {
                kids.push(guard(fit(el, "under")).pt(px(4.0)).into_any_element());
            }
            kids.extend(ctl.extra);
        }

        let flashing = !searching && self.settings_ui.flash == Some(d.id) && self.settings_tab == tab;
        if flashing {
            let flag = self.settings_ui.scroll_to.clone();
            let handle = self.page_scroll.clone();
            kids.push(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded(rx(TILE_R))
                    .bg(acc)
                    .with_animation(
                        SharedString::from(format!("flash-{}-{}", d.id, self.settings_ui.flash_gen)),
                        motion::anim(200),
                        |el, t| el.opacity(0.16 * (1.0 - t * 0.5)),
                    )
                    .into_any_element(),
            );
            // Once laid out, bring the tile into view.
            kids.push(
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
                .size_full()
                .into_any_element(),
            );
        }
        if off {
            // In search results: greyed out, no input, until the parent is on
            // (Tauri `is-disabled`); on the tab such tiles are hidden instead.
            kids.push(
                div()
                    .id(SharedString::from(format!("off-{}", d.id)))
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .tooltip(tip(d.need.hint()))
                    .into_any_element(),
            );
        }

        let key = format!("srow-{}", d.id);
        let tile = match click {
            Some(act) => self
                .surface(key, c(RAISED), c(HOVER), c(HIGHEST), TILE_R, cx)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, w, cx| act(this, w, cx))),
            None => div().id(SharedString::from(key)).relative().rounded(rx(TILE_R)).bg(c(RAISED)),
        };
        let tile = tile
            .flex_1()
            .p(px(if compact { 16.0 } else { 18.0 }))
            .flex()
            .flex_col()
            .gap(px(if switch { 14.0 } else { 12.0 }))
            .when(off, |d| d.opacity(0.4))
            .children(kids);
        (tile.into_any_element(), wide)
    }
}

/// "1 setting" / "12 settings".
fn count_label(n: usize) -> String {
    format!("{n} {}", if n == 1 { "setting" } else { "settings" })
}

/// The content column's width, and the category tiles of the left column.
const MAX_W: f32 = 920.0;
const NAV_TILE: f32 = 96.0;
const NAV_GAP: f32 = 8.0;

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
