//! The main window: one root view (`NoxxApp`) with its views split across
//! `impl NoxxApp` blocks in the files of this module (the switcher's layout).
//! The model lives in the `AppState` entity; views read it and call its
//! methods, never the backend directly.

pub mod actions;
mod artist_cat;
mod ambient;
mod chrome;
mod cover_sprite;
mod covers;
mod detail;
pub mod expressive;
mod discover;
pub mod glow;
mod home;
mod import_dialog;
pub mod images;
mod integrations;
mod library;
mod mobile;
mod lyrics_view;
pub mod mini;
mod nowplaying;
mod overlay;
mod playbar;
mod right;
mod search;
mod shapes;
pub mod settings;
mod sound;
mod touch;
mod tracks;
pub mod tray_popup;
pub mod widgets;
mod wrapped;

use crate::app_state::{AppEvent, AppState, PageKey, ToastKind};
use crate::assets::INTER_FAMILY;
use crate::model::*;
use crate::motion::{self, Fades};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use overlay::{Item, Menu, Modal, ModalKind, Toast};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub type BoundsCell = Rc<Cell<Bounds<Pixels>>>;

/// Where a page's scrolls were (`NoxxApp::page_scroll`, `list_scroll`).
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct PageScroll {
    page: Point<Pixels>,
    list: Point<Pixels>,
}

/// A bottom tab's history while another tab is open.
struct TabStack {
    route: Route,
    back: Vec<(Route, PageScroll)>,
    fwd: Vec<(Route, PageScroll)>,
    scroll: PageScroll,
}

/// A scroll being put back (see `NoxxApp::keep_restoring`).
struct Restore {
    to: PageScroll,
    until: Instant,
    /// The page has been laid out once since the scroll was set.
    laid: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibTab {
    Likes,
    Playlists,
    History,
    Downloads,
    Files,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsTab {
    Interface,
    Theme,
    Banners,
    Tracks,
    Sound,
    Integrations,
    Storage,
    Advanced,
    About,
    CustomThemes,
}

/// Where the main panel is.
#[derive(Clone, PartialEq, Debug)]
pub enum Route {
    Home,
    Search,
    Discover,
    Library(LibTab),
    /// A playlist page ("likes" = Liked Songs).
    Playlist(String),
    Album(String),
    Mix(String),
    Artist(String),
    /// One category of an artist page (Show all).
    ArtistCat(String, ArtCat),
    NowPlaying,
    Settings(SettingsTab),
    /// noxx Wrapped (the period is picked on the page).
    Wrapped,
}

/// The categories an artist page can open in full.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArtCat {
    Popular,
    Tracks,
    Albums,
    Singles,
    Playlists,
    Related,
}

/// What the right panel shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RightMode {
    /// Cover, title and "Up next".
    NowPlaying,
    Lyrics,
    /// The whole queue, reorderable.
    Queue,
}

/// Which list a track row belongs to (a click plays that list from the row).
#[derive(Clone, PartialEq, Debug)]
pub enum ListSrc {
    Likes,
    History,
    Files,
    Search,
    Trending,
    Page(PageKey),
    ArtistPopular(String),
    /// Every upload of an artist (loads more as you scroll).
    ArtistTracks(String),
    JumpBack,
    /// The top songs of a Wrapped.
    Wrapped(WrapPeriod, u32),
}

/// A held slider (settings, volume, seek, EQ).
#[derive(Clone)]
pub struct SliderDrag {
    pub key: SharedString,
    pub lo: f32,
    pub hi: f32,
    pub step: f32,
    pub vertical: bool,
    pub live: Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)>,
    pub commit: Option<Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)>>,
    pub last: f32,
}

/// A menu command.
#[derive(Clone)]
pub enum Cmd {
    PlayNext(TrackRow),
    AddToQueue(TrackRow),
    ToggleLike(TrackRow),
    AddToPlaylist { id: String, name: String, track: TrackRow },
    NewPlaylist(Option<TrackRow>),
    StartRadio(TrackRow),
    GoArtist(TrackRow),
    GoAlbum(TrackRow),
    Download(TrackRow),
    CopyLink(TrackRow),
    BlockSong(TrackRow),
    BlockArtist(String),
    PlayUpcoming(usize),
    RemoveUpcoming(usize),
    SetSource(Source),
    Go(Route),
    Prefs(Rc<dyn Fn(&mut Prefs)>),
    Sleep(Option<u32>),
    SleepEnd,
    ImportPlaylist,
    /// The import dialog with a source picked (SpotifyLikes starts at once).
    ImportFrom(crate::imports::ImportSource),
    /// "Import into" in the import dialog (None: a new playlist).
    ImportTarget(Option<(String, String)>),
    OpenOnSoundCloud(String),
    SignOut,
    Search(String),
    ClearRecent,
    ShowShortcuts,
    EditLyricsOffset(i64),
    RenamePlaylist(String, String),
    DeletePlaylist(String, String),
    RemoveFromPlaylist(String, String),
    DownloadAll(Vec<TrackRow>),
}

pub struct NoxxApp {
    pub(crate) state: Entity<AppState>,
    focus: FocusHandle,
    route: Route,
    /// History, each page with where it was scrolled (restored on back / forward).
    back: Vec<(Route, PageScroll)>,
    fwd: Vec<(Route, PageScroll)>,
    /// Phone: the bottom tab whose history `route`, `back` and `fwd` are, and the other
    /// tabs' histories (a tab reopens where it was left).
    nav_tab: &'static str,
    tab_stacks: HashMap<&'static str, TabStack>,
    /// A scroll position being put back on a page that may not be tall enough yet in
    /// its first frame (see [`NoxxApp::keep_restoring`]).
    restore: Option<Restore>,
    view_gen: u64,
    /// The page's enter animation: bumped with `view_gen`, except where the page shows
    /// at once (phone: Now Playing in and out, which moves itself).
    page_gen: u64,
    /// The page's enter animation rises 4 px (off for a phone's tab switch: fade only).
    page_rise: bool,
    hover: Option<SharedString>,
    pressed: Option<SharedString>,
    /// Touch: a press shown from the finger's landing stays at least until then, so a
    /// quick tap still flashes (see [`touch::touch_press`]).
    press_until: Option<Instant>,
    /// Touch: where and when the last press was shown (nested surfaces: the innermost
    /// takes it).
    press_touch: Option<(Point<Pixels>, Instant)>,
    fades: Fades,
    /// Sliding selection pills (segmented controls, chips, panel tabs).
    pills: motion::Pills,
    /// Switch knobs and other scalar transitions.
    tweens: motion::Tweens,
    /// The side bar's width easing between its modes (noxx-switcher's rail motion).
    rail_tw: Option<motion::Tween>,
    /// Icon mode and rail mode last frame: a change animates the width.
    rail_prev: Option<(bool, RailMode)>,
    /// The width the side bar is heading to (its contents lay out at it).
    rail_to: f32,
    /// Bumped on a rail mode change (the labels fade back in).
    rail_gen: u64,
    /// The right panel's width, eased on a reset; a drag follows at once.
    right_tw: Option<motion::Tween>,
    /// Animate the right panel's next width change (double-click reset).
    right_arm: bool,
    /// Bumped when the right panel swaps content (lyrics / up next / queue).
    right_gen: u64,
    /// Bumped on a settings tab switch (the pane fades, the page does not).
    settings_gen: u64,
    /// "Up next" fold state last drawn: (folded, when it changed, generation).
    next_fold: Option<(bool, Instant, u64)>,
    search: Entity<InputState>,
    modal_input: Entity<InputState>,
    /// The sound panel's preset name field.
    preset_input: Entity<InputState>,
    /// The import dialog's link field.
    import_input: Entity<InputState>,
    /// The Likes page's search field (made the first time Likes opens).
    /// The Library search fields, made the first time their list opens.
    lib_search: std::collections::HashMap<crate::likes::ListSearch, Entity<InputState>>,
    sound_panel: sound::SoundPanel,
    import_dialog: import_dialog::ImportDialog,
    search_open: bool,
    /// What the search field last searched for as it was typed.
    search_seen: String,
    menu: Option<Menu>,
    menu_seq: u64,
    modal: Option<Modal>,
    modal_seq: u64,
    toasts: Vec<Toast>,
    sign_card: Option<overlay::SignCard>,
    toast_seq: u64,
    list_scroll: UniformListScrollHandle,
    page_scroll: ScrollHandle,
    right_scroll: ScrollHandle,
    lyrics_scroll: ScrollHandle,
    /// The full-screen lyrics scroll on their own (the page below renders too).
    tv_lyrics_scroll: ScrollHandle,
    right: RightMode,
    tv: bool,
    tv_fullscreened: bool,
    cells: HashMap<SharedString, BoundsCell>,
    drag: Option<SliderDrag>,
    seek_preview: Option<f32>,
    seek_hover: Option<f32>,
    glow: glow::Glow,
    /// Bounded cache for every remote / file image in the window.
    images: Entity<images::Images>,
    look_key: u64,
    lyrics_hold: Option<Instant>,
    rebinding: Option<Shortcut>,
    last_frame: Instant,
    /// The last settings tab (the sidebar's Settings reopens it).
    pub(crate) settings_tab: SettingsTab,
    /// Settings search, row flash and the inline fields (settings/mod.rs).
    pub(crate) settings_ui: settings::SettingsUi,
    /// My Wave coverflow: the card in the middle.
    pub(crate) wave_focus: usize,
    /// Trackpad swipe on My Wave: how far (in cards) the flow is dragged past
    /// the focused card; settles back to 0 once the swipe stops.
    pub(crate) wave_drag: f32,
    pub(crate) wave_wheel_at: Instant,
    /// Mouse wheel on My Wave: notches not yet turned into a card step (high-resolution
    /// wheels send fractions of a notch).
    pub(crate) wave_wheel_acc: f32,
    /// The Wrapped page: period, story (wrapped.rs).
    pub(crate) wrap: wrapped::WrapUi,
    /// Shaped covers, visualizers and their frame clock (covers.rs).
    fx: covers::CoverFx,
    /// Glow orbs, the karaoke visualizer and lyric line motion (ambient.rs).
    amb: ambient::Ambient,
    _subs: Vec<Subscription>,
}

/// Runs `f` with a field's text whenever it changed, however it did. The field's own `Change`
/// event leaves out words a phone keyboard is still composing and text set by code (the ✕).
pub(in crate::ui) fn on_text(
    input: &Entity<InputState>,
    cx: &mut Context<NoxxApp>,
    f: impl Fn(&mut NoxxApp, String, &mut Context<NoxxApp>) + 'static,
) -> gpui_kit::Subscription {
    let mut seen = input.read(cx).value();
    cx.observe(input, move |this, s, cx| {
        let now = s.read(cx).value();
        if now != seen {
            seen = now.clone();
            f(this, now.to_string(), cx);
        }
    })
}

impl NoxxApp {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("What do you want to play?"));
        let modal_input = cx.new(|cx| InputState::new(window, cx));
        let preset_input = cx.new(|cx| InputState::new(window, cx));
        let import_input = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            // The mesh float parks while the window is in the background (glow.rs).
            cx.observe_window_activation(window, |_, _, cx| cx.notify()),
            cx.subscribe(&state, |this: &mut Self, _, ev: &AppEvent, cx| match ev {
                AppEvent::Toast(t, k) => this.toast(t.clone(), *k, cx),
                AppEvent::PrefsChanged => cx.notify(),
                AppEvent::TrackChanged => {
                    this.lyrics_hold = None;
                    cx.notify();
                }
                AppEvent::SignIn => this.sign_in_changed(cx),
                AppEvent::OpenSettings => this.go(Route::Settings(this.settings_tab), cx),
            }),
            cx.subscribe_in(&search, window, |this: &mut Self, s, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => {
                    let q = s.read(cx).value().to_string();
                    this.run_search(q, window, cx);
                }
                InputEvent::Change => {
                    let q = s.read(cx).value().to_string();
                    this.search_open = q.is_empty();
                    this.search_typed(q, cx);
                }
                InputEvent::Focus => {
                    this.search_open = s.read(cx).value().is_empty();
                    cx.notify();
                }
                InputEvent::Blur => {
                    // Let a click on a recent search land first.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(150)).await;
                        let _ = this.update(cx, |this, cx| {
                            this.search_open = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }),
            cx.subscribe_in(&modal_input, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.confirm_modal(window, cx);
                }
            }),
            cx.subscribe_in(&preset_input, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.finish_naming(window, cx);
                }
            }),
            cx.subscribe_in(&import_input, window, |this: &mut Self, s, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.submit_import(window, cx),
                InputEvent::Change => {
                    this.import_dialog.text = s.read(cx).value().to_string();
                    cx.notify();
                }
                _ => {}
            }),
            // A phone keyboard reports a word only once it is finished: follow it as it is typed.
            cx.observe(&search, |this: &mut Self, s, cx| {
                if s.read(cx).value().is_empty() {
                    // Emptied (the ✕ says nothing): the same words may be typed again.
                    this.search_seen.clear();
                } else if s.read(cx).is_composing() {
                    let q = s.read(cx).value().to_string();
                    this.search_open = q.is_empty();
                    this.search_typed(q, cx);
                }
            }),
            cx.observe(&import_input, |this: &mut Self, s, cx| {
                if s.read(cx).is_composing() {
                    this.import_dialog.text = s.read(cx).value().to_string();
                    cx.notify();
                }
            }),
        ];
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut me = NoxxApp {
            state,
            focus,
            route: Route::Home,
            back: Vec::new(),
            fwd: Vec::new(),
            nav_tab: "home",
            tab_stacks: HashMap::new(),
            restore: None,
            view_gen: 0,
            page_gen: 0,
            page_rise: true,
            hover: None,
            pressed: None,
            press_until: None,
            press_touch: None,
            fades: Fades::default(),
            pills: Default::default(),
            tweens: Default::default(),
            rail_tw: None,
            rail_prev: None,
            rail_to: 0.0,
            rail_gen: 0,
            right_tw: None,
            right_arm: false,
            right_gen: 0,
            settings_gen: 0,
            next_fold: None,
            search,
            modal_input,
            preset_input,
            import_input,
            sound_panel: Default::default(),
            import_dialog: Default::default(),
            search_open: false,
            search_seen: String::new(),
            menu: None,
            menu_seq: 0,
            modal: None,
            modal_seq: 0,
            toasts: Vec::new(),
            sign_card: None,
            toast_seq: 0,
            list_scroll: UniformListScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            right_scroll: ScrollHandle::new(),
            lyrics_scroll: ScrollHandle::new(),
            tv_lyrics_scroll: ScrollHandle::new(),
            right: RightMode::NowPlaying,
            tv: false,
            tv_fullscreened: false,
            cells: HashMap::new(),
            drag: None,
            seek_preview: None,
            seek_hover: None,
            glow: glow::Glow::default(),
            images: images::Images::new(cx),
            look_key: 0,
            lyrics_hold: None,
            rebinding: None,
            last_frame: Instant::now(),
            fx: covers::CoverFx::default(),
            wrap: Default::default(),
            amb: ambient::Ambient::default(),
            settings_tab: SettingsTab::Interface,
            settings_ui: Default::default(),
            wave_focus: 0,
            wave_drag: 0.0,
            wave_wheel_at: Instant::now(),
            wave_wheel_acc: 0.0,
            lib_search: Default::default(),
            _subs: subs,
        };
        let prefs = me.state.read(cx).prefs.clone();
        me.settings_tab = settings::tab_from_id(&prefs.settings_tab);
        actions::bind_keys(&prefs, cx);
        me
    }

    /// Debug builds: `NOXX_DEMO=play,search:daft punk,settings:theme,setsearch:glow …`
    /// and `NOXX_DEMO_PREFS={"accent":…}` (merged over the settings)
    /// opens screens at start for screenshots (like the switcher's
    /// `NOXX_SWITCHER_DEMO`). Items run in order.
    pub fn apply_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cfg!(debug_assertions) {
            return;
        }
        // `NOXX_DEMO_PREFS={"accent":…}`: settings merged over the current ones.
        if let Ok(json) = std::env::var("NOXX_DEMO_PREFS") {
            let mut v = serde_json::to_value(&self.state.read(cx).prefs).unwrap_or_default();
            fn merge(a: &mut serde_json::Value, b: serde_json::Value) {
                match (a, b) {
                    (serde_json::Value::Object(a), serde_json::Value::Object(b)) => {
                        for (k, v) in b {
                            merge(a.entry(k).or_insert(serde_json::Value::Null), v);
                        }
                    }
                    (a, b) => *a = b,
                }
            }
            if let Ok(add) = serde_json::from_str(&json) {
                merge(&mut v, add);
            }
            match serde_json::from_value::<crate::model::Prefs>(v) {
                Ok(p) => self.state.update(cx, |s, cx| s.update_prefs(cx, |cur| *cur = p)),
                Err(e) => log::warn!("NOXX_DEMO_PREFS: {e}"),
            }
        }
        let Ok(spec) = std::env::var("NOXX_DEMO") else { return };
        for item in spec.split(',').map(str::trim) {
            let (k, arg) = item.split_once(':').unwrap_or((item, ""));
            match k {
                "play" => {
                    // Wait for the demo library, then play the likes.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(300)).await;
                        let _ = this.update(cx, |this, cx| {
                            let likes = this.state.read(cx).likes().to_vec();
                            this.state.update(cx, |s, cx| s.play_list(likes, 3, None, cx));
                        });
                    })
                    .detach();
                }
                "search" => self.run_search(arg.to_string(), window, cx),
                "source" => {
                    let src = match arg {
                        "youtube" => Source::YouTube,
                        "ytmusic" => Source::YouTubeMusic,
                        _ => Source::SoundCloud,
                    };
                    self.state.update(cx, |s, cx| s.set_search_source(src, cx));
                }
                "home" => self.go(Route::Home, cx),
                "discover" => self.go(Route::Discover, cx),
                "wave" => self.wave_focus = arg.parse().unwrap_or(0),
                "likes" => self.go(Route::Library(LibTab::Likes), cx),
                "playlists" => self.go(Route::Library(LibTab::Playlists), cx),
                "history" => self.go(Route::Library(LibTab::History), cx),
                "files" => self.go(Route::Library(LibTab::Files), cx),
                "downloads" => self.go(Route::Library(LibTab::Downloads), cx),
                "playlist" => self.go(Route::Playlist(arg.to_string()), cx),
                "album" => self.go(Route::Album(arg.to_string()), cx),
                "artist" => self.go(Route::Artist(arg.to_string()), cx),
                "np" => self.go(Route::NowPlaying, cx),
                // `scroll:600` (a page), `lscroll:600` (a track list): scrolled down that
                // far once it has filled in.
                "scroll" | "lscroll" => {
                    let y = -arg.parse::<f32>().unwrap_or(0.0) * scale();
                    let to = point(gpui_kit::px(0.0), gpui_kit::px(y));
                    let to = if k == "scroll" { PageScroll { page: to, ..Default::default() } } else { PageScroll { list: to, ..Default::default() } };
                    self.restore = Some(Restore { to, until: Instant::now() + Duration::from_secs(10), laid: false });
                }
                // `wrapped:week`, `wrapped:year/story`, `wrapped:all/story3`.
                "wrapped" => {
                    let (period, story) = arg.split_once('/').unwrap_or((arg, ""));
                    self.wrap.period = wrapped::period_of(period);
                    self.go(Route::Wrapped, cx);
                    if let Some(n) = story.strip_prefix("story") {
                        self.wrap.story = Some(n.parse().unwrap_or(0));
                    }
                }
                "lyrics" => self.set_right(RightMode::Lyrics, cx),
                "queue" => self.set_right(RightMode::Queue, cx),
                "tv" => self.set_tv(true, window, cx),
                "sound" => {
                    let tab = sound::TABS.iter().find(|t| t.1.to_lowercase().starts_with(&arg.to_lowercase())).map(|t| t.0);
                    self.open_sound_panel(tab.filter(|_| !arg.is_empty()), cx)
                }
                "settings" => {
                    let tab = settings::TABS
                        .iter()
                        .find(|t| t.1.to_lowercase().starts_with(&arg.to_lowercase()))
                        .map(|t| t.0)
                        .unwrap_or(SettingsTab::Interface);
                    self.go(Route::Settings(tab), cx)
                }
                "setsearch" => {
                    self.go(Route::Settings(SettingsTab::Interface), cx);
                    self.ensure_settings_inputs(window, cx);
                    if let Some(s) = self.settings_ui.search.clone() {
                        s.update(cx, |s, cx| s.set_value(arg.to_string(), window, cx));
                    }
                    self.settings_ui.query = arg.to_string();
                }
                "modal" => match arg {
                    "import" => self.open_import(None, window, cx),
                    "shortcuts" => self.open_modal(ModalKind::Shortcuts, window, cx),
                    _ => self.open_modal(ModalKind::CreatePlaylist(None), window, cx),
                },
                other => log::warn!("NOXX_DEMO: unknown item {other}"),
            }
        }
    }

    // ------------------------------------------------------------ navigation

    pub fn go(&mut self, route: Route, cx: &mut Context<Self>) {
        let route = if frame_layout().compact { mobile::one_likes_page(route) } else { route };
        if route == self.route {
            return;
        }
        // Phone: a tab's page opens in its own tab (its history comes back with it).
        if frame_layout().compact && mobile::top_level(&route) {
            let tab = mobile::tab_of(&route);
            if tab != self.nav_tab {
                self.switch_tab(tab, Some(route), cx);
                return;
            }
        }
        let leaving = self.scroll_now();
        let old = std::mem::replace(&mut self.route, route);
        self.back.push((old, leaving));
        if self.back.len() > 100 {
            self.back.remove(0);
        }
        self.fwd.clear();
        self.entered(None, cx);
    }

    /// Shows `route` in place of the current page, leaving no way back to it (a page
    /// opened without history going up to its tab).
    fn replace(&mut self, route: Route, cx: &mut Context<Self>) {
        self.route = route;
        self.fwd.clear();
        self.entered(None, cx);
    }

    /// Opens `NOXX_START_ROUTE`'s page, if set (see [`start_route`]).
    pub fn open_start_route(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = start_route() {
            self.nav_tab = mobile::tab_of(&r);
            // A demo's `scroll:` (set just before) is for this page.
            let demo_scroll = self.restore.take();
            self.go(r, cx);
            self.back.clear();
            self.restore = demo_scroll.or(self.restore.take());
        }
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some((r, s)) = self.back.pop() {
            let leaving = self.scroll_now();
            let cur = std::mem::replace(&mut self.route, r);
            self.fwd.push((cur, leaving));
            self.entered(Some(s), cx);
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some((r, s)) = self.fwd.pop() {
            let leaving = self.scroll_now();
            let cur = std::mem::replace(&mut self.route, r);
            self.back.push((cur, leaving));
            self.entered(Some(s), cx);
        }
    }

    /// Phone: up from a page (the top bar's back, the system Back): back through its
    /// tab's history, or without one (a deep link) to the tab's root.
    pub(super) fn go_up(&mut self, cx: &mut Context<Self>) {
        if self.back.is_empty() {
            self.replace(mobile::tab_route(self.nav_tab), cx);
        } else {
            self.go_back(cx);
        }
    }

    /// Phone: switches to the bottom tab `tab`, which comes back as it was left (its
    /// page, history and scroll), or at its root; `want` then opens on top of it.
    /// Now Playing is not part of a tab: it closes first.
    pub(super) fn switch_tab(&mut self, tab: &'static str, want: Option<Route>, cx: &mut Context<Self>) {
        let (route, scroll) = match self.route {
            Route::NowPlaying if !self.back.is_empty() => self.back.pop().unwrap_or((Route::Home, PageScroll::default())),
            _ => (self.route.clone(), self.scroll_now()),
        };
        let left = TabStack { route, back: std::mem::take(&mut self.back), fwd: std::mem::take(&mut self.fwd), scroll };
        self.tab_stacks.insert(self.nav_tab, left);
        self.nav_tab = tab;
        let restore = match self.tab_stacks.remove(tab) {
            Some(s) => {
                self.route = s.route;
                self.back = s.back;
                self.fwd = s.fwd;
                Some(s.scroll)
            }
            None => {
                self.route = mobile::tab_route(tab);
                None
            }
        };
        self.page_rise = false;
        self.entered(restore, cx);
        if let Some(r) = want.filter(|r| *r != self.route) {
            self.go(r, cx);
        }
        self.page_rise = true;
    }

    /// Where the page's two scrolls (`page_scroll`, `list_scroll`) are.
    fn scroll_now(&self) -> PageScroll {
        PageScroll { page: self.page_scroll.offset(), list: self.list_scroll.0.borrow().base_handle.offset() }
    }

    fn set_scroll(&self, s: PageScroll) {
        self.page_scroll.set_offset(s.page);
        self.list_scroll.0.borrow().base_handle.set_offset(s.list);
    }

    /// How far the current page is scrolled down (UI px): whichever of its scrolls moved
    /// (a page leaves the other one at 0).
    pub(super) fn scrolled_y(&self) -> f32 {
        let s = self.scroll_now();
        (-f32::from(s.page.y)).max(-f32::from(s.list.y)).max(0.0) / scale()
    }

    /// A page was entered: put its scroll back (`restore`, from history) or at the top,
    /// replay the page animation, load data. Opening Now Playing leaves the scrolls alone
    /// (it has its own), so the page under it is as it was.
    fn entered(&mut self, restore: Option<PageScroll>, cx: &mut Context<Self>) {
        self.view_gen += 1;
        let np = self.route == Route::NowPlaying;
        // Phone: Now Playing animates itself in and out; the page it closes back to just
        // shows.
        let closed_np = restore.is_some() && self.fwd.last().is_some_and(|f| f.0 == Route::NowPlaying);
        if !(frame_layout().compact && (np || closed_np)) {
            self.page_gen += 1;
        }
        self.menu = None;
        self.restore = None;
        if !np {
            let s = restore.unwrap_or_default();
            self.set_scroll(s);
            if s != PageScroll::default() {
                self.restore = Some(Restore { to: s, until: Instant::now() + Duration::from_millis(600), laid: false });
            }
        }
        let route = self.route.clone();
        self.state.update(cx, |s, cx| s.retry_failed(cx));
        self.state.update(cx, |s, cx| match &route {
            Route::Playlist(id) if id != "likes" => s.ensure_page(&PageKey::Playlist(id.clone()), cx),
            Route::Album(id) => s.ensure_page(&PageKey::Album(id.clone()), cx),
            Route::Mix(id) => s.ensure_page(&PageKey::Mix(id.clone()), cx),
            Route::Artist(id) | Route::ArtistCat(id, _) => s.ensure_artist(id, cx),
            Route::Library(LibTab::Likes) | Route::Playlist(_) => s.likes_opened(cx),
            Route::Wrapped => s.load_wrapped(self.wrap.period, self.wrap.back, cx),
            // Its listening numbers move on while noxx stays open.
            Route::Home => {
                s.load_wrapped(WrapPeriod::Week, 0, cx);
                s.load_wrapped(WrapPeriod::Week, 1, cx);
            }
            _ => {}
        });
        cx.notify();
    }

    /// A restored scroll is clamped to the page's height in each layout: a page that
    /// was not tall enough in its first frame (still filling in) gets it again, until it
    /// sticks or 600 ms pass. A scroll by the user ends it.
    fn keep_restoring(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.restore else { return };
        if !r.laid {
            r.laid = true;
            motion::request_tick(window, cx);
            return;
        }
        let (to, until) = (r.to, r.until);
        if self.scroll_now() == to || Instant::now() >= until {
            self.restore = None;
            return;
        }
        self.set_scroll(to);
        motion::request_tick(window, cx);
    }

    /// Touch: the finger moved the page (or a long press took it): no button is held.
    pub(super) fn touch_moved(&mut self, cx: &mut Context<Self>) {
        self.restore = None;
        self.press_until = None;
        if self.pressed.take().is_some() {
            cx.notify();
        }
    }

    fn run_search(&mut self, q: String, window: &mut Window, cx: &mut Context<Self>) {
        let q = q.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.search_open = false;
        self.search_seen = q.clone();
        self.search
            .update(cx, |s, cx| s.set_value(q.clone(), window, cx));
        self.state.update(cx, |s, cx| s.search(&q, cx));
        if self.route != Route::Search {
            self.go(Route::Search, cx);
        }
        cx.notify();
    }

    /// Typing searches after a pause (380 ms, 2+ characters).
    fn search_typed(&mut self, q: String, cx: &mut Context<Self>) {
        cx.notify();
        // Finishing a word reports the same text again.
        if self.search_seen == q {
            return;
        }
        self.search_seen = q.clone();
        if q.trim().chars().count() < 2 {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(380)).await;
            let _ = this.update(cx, |this, cx| {
                let now = this.search.read(cx).value().to_string();
                if now == q {
                    this.state.update(cx, |s, cx| s.search(&q, cx));
                    if this.route != Route::Search {
                        this.go(Route::Search, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Compact: the field lives on the Search page's top bar.
        if self.layout(window, cx).compact && self.route != Route::Search {
            self.go(Route::Search, cx);
        }
        let h = self.search.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        self.search_open = self.search.read(cx).value().is_empty();
        cx.notify();
    }

    // ------------------------------------------------------------ toasts

    pub fn toast(&mut self, text: impl Into<SharedString>, kind: ToastKind, cx: &mut Context<Self>) {
        let text: SharedString = text.into();
        // Identical text restarts its timer instead of stacking.
        self.toasts.retain(|t| t.text != text);
        self.toast_seq += 1;
        let id = self.toast_seq;
        self.toasts.push(Toast {
            id,
            text,
            kind,
            leaving: false,
        });
        // At most 3 showing: the oldest fade out (newest at the bottom).
        let showing: Vec<u64> = self.toasts.iter().filter(|t| !t.leaving).map(|t| t.id).collect();
        for &old in showing.iter().take(showing.len().saturating_sub(3)) {
            if let Some(t) = self.toasts.iter_mut().find(|t| t.id == old) {
                t.leaving = true;
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(motion::FADE_MS + 20)).await;
                let _ = this.update(cx, |this, cx| {
                    this.toasts.retain(|t| t.id != old);
                    cx.notify();
                });
            })
            .detach();
        }
        let life = if kind == ToastKind::Error { 5000 } else { 3000 };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(life)).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(t) = this.toasts.iter_mut().find(|t| t.id == id) {
                    t.leaving = true;
                    cx.notify();
                }
            });
            cx.background_executor()
                .timer(Duration::from_millis(motion::FADE_MS + 20))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.toasts.retain(|t| t.id != id);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn info(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast(text, ToastKind::Info, cx);
    }

    // ------------------------------------------------------------ commands

    pub fn run(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let st = self.state.clone();
        match cmd {
            Cmd::PlayNext(t) => st.update(cx, |s, cx| s.add_to_queue(t, true, cx)),
            Cmd::AddToQueue(t) => st.update(cx, |s, cx| s.add_to_queue(t, false, cx)),
            Cmd::ToggleLike(t) => st.update(cx, |s, cx| s.toggle_like(&t, cx)),
            Cmd::AddToPlaylist { id, name, track } => {
                st.update(cx, |s, cx| s.add_to_playlist(&id, &name, &track, cx))
            }
            Cmd::NewPlaylist(t) => self.open_modal(ModalKind::CreatePlaylist(t), window, cx),
            Cmd::ImportPlaylist => self.open_import(None, window, cx),
            Cmd::ImportFrom(src) => self.open_import(Some(src), window, cx),
            Cmd::ImportTarget(t) => {
                self.import_dialog.target = t;
                cx.notify();
            }
            Cmd::StartRadio(t) => st.update(cx, |s, cx| s.start_radio(t, cx)),
            Cmd::GoArtist(t) => {
                // SoundCloud uploaders open by id; YouTube channels, local files and the
                // rest open the SoundCloud profile of that name.
                let named = !t.artist.trim().is_empty() && !t.artist.to_lowercase().starts_with("unknown");
                match t.artist_id.filter(|id| t.source == Source::SoundCloud && id.bytes().all(|b| b.is_ascii_digit())) {
                    Some(id) => self.go(Route::Artist(id), cx),
                    None if named => self.go(Route::Artist(format!("name:{}", t.artist)), cx),
                    None => self.info(format!("No artist page for {}", t.artist), cx),
                }
            }
            Cmd::GoAlbum(t) => {
                let id = format!("album:{}", t.key.split(':').next_back().unwrap_or("0"));
                self.go(Route::Album(id), cx);
            }
            Cmd::Download(t) => st.update(cx, |s, cx| s.download(vec![t], cx)),
            Cmd::CopyLink(t) => match t.url {
                Some(u) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(u));
                    self.info("Link copied", cx);
                }
                None => self.info("This song has no link", cx),
            },
            Cmd::BlockSong(t) => st.update(cx, |s, cx| {
                s.block(
                    Blocked::Song {
                        key: t.key.clone(),
                        title: t.title.clone(),
                        artist: t.artist.clone(),
                    },
                    cx,
                )
            }),
            Cmd::BlockArtist(name) => st.update(cx, |s, cx| s.block(Blocked::Artist { name }, cx)),
            Cmd::PlayUpcoming(ix) => st.update(cx, |s, cx| s.play_upcoming(ix, cx)),
            Cmd::RemoveUpcoming(ix) => st.update(cx, |s, cx| s.remove_upcoming(ix, cx)),
            Cmd::SetSource(src) => st.update(cx, |s, cx| s.set_search_source(src, cx)),
            Cmd::Go(r) => self.go(r, cx),
            Cmd::Prefs(f) => st.update(cx, |s, cx| s.update_prefs(cx, |p| f(p))),
            Cmd::Sleep(None) => st.update(cx, |s, cx| s.set_sleep(None, cx)),
            Cmd::Sleep(Some(min)) => st.update(cx, |s, cx| {
                s.set_sleep(
                    Some(crate::app_state::Sleep::At(
                        Instant::now() + Duration::from_secs(min as u64 * 60),
                    )),
                    cx,
                )
            }),
            Cmd::SleepEnd => st.update(cx, |s, cx| s.set_sleep(Some(crate::app_state::Sleep::EndOfTrack), cx)),
            Cmd::OpenOnSoundCloud(url) => {
                if let Err(e) = crate::system::dialogs::open_url(&url) {
                    st.update(cx, |s, cx| s.toast_err(format!("Couldn't open the browser: {e}"), cx));
                }
            }
            Cmd::SignOut => st.update(cx, |s, cx| s.sign_out(cx)),
            Cmd::Search(q) => self.run_search(q, window, cx),
            Cmd::ClearRecent => st.update(cx, |s, cx| s.clear_recent_searches(cx)),
            Cmd::ShowShortcuts => self.open_modal(ModalKind::Shortcuts, window, cx),
            Cmd::RenamePlaylist(id, name) => self.open_modal(ModalKind::RenamePlaylist(id, name), window, cx),
            Cmd::DeletePlaylist(id, name) => self.open_modal(ModalKind::DeletePlaylist(id, name), window, cx),
            Cmd::RemoveFromPlaylist(id, key) => st.update(cx, |s, cx| s.remove_from_playlist(&id, &key, cx)),
            Cmd::DownloadAll(list) => st.update(cx, |s, cx| s.download(list, cx)),
            Cmd::EditLyricsOffset(d) => {
                let key = st.read(cx).player.current.as_ref().map(|t| t.key.clone());
                st.update(cx, |s, cx| s.update_prefs(cx, |p| p.nudge_lyrics_offset(key.as_deref(), d)));
            }
        }
        cx.notify();
    }

    /// "Add to playlist" targets for `t`: the user's playlists, then "New playlist…".
    pub fn playlist_items(&self, t: &TrackRow, cx: &App) -> Vec<Item> {
        use gpui_kit::assets::IconName as I;
        let st = self.state.read(cx);
        let mut playlists: Vec<Item> = st
            .library
            .ready()
            .map(|l| {
                l.local_playlists
                    .iter()
                    .map(|p| {
                        Item::act(
                            p.title.clone(),
                            None,
                            Cmd::AddToPlaylist {
                                id: p.id.clone(),
                                name: p.title.clone(),
                                track: t.clone(),
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !playlists.is_empty() {
            playlists.push(Item::Sep);
        }
        playlists.push(Item::act("New playlist…", Some(I::Plus), Cmd::NewPlaylist(Some(t.clone()))));
        playlists
    }

    /// The track menu (app.js:888-902).
    pub fn track_menu_items(&self, t: &TrackRow, upcoming: Option<usize>, cx: &App) -> Vec<Item> {
        use gpui_kit::assets::IconName as I;
        let st = self.state.read(cx);
        let liked = st.is_liked(&t.key);
        let playlists = self.playlist_items(t, cx);
        let mut items = Vec::new();
        if let Some(ix) = upcoming {
            items.push(Item::act("Play now", Some(I::Play), Cmd::PlayUpcoming(ix)));
        }
        items.extend([
            Item::act("Play next", Some(I::ListPlus), Cmd::PlayNext(t.clone())),
            Item::act("Add to queue", Some(I::ListEnd), Cmd::AddToQueue(t.clone())),
            Item::act(
                if liked { "Remove from likes" } else { "Add to likes" },
                Some(I::Heart),
                Cmd::ToggleLike(t.clone()),
            ),
            Item::sub("Add to playlist", Some(I::ListMusic), playlists),
        ]);
        if let Some(ix) = upcoming {
            items.push(Item::act("Remove from queue", Some(I::X), Cmd::RemoveUpcoming(ix)));
        }
        items.extend([
            Item::Sep,
            Item::act("Start radio", Some(I::Radio), Cmd::StartRadio(t.clone())),
            Item::act("Go to artist", Some(I::User), Cmd::GoArtist(t.clone())),
        ]);
        if t.album.is_some() {
            items.push(Item::act("Go to album", Some(I::Disc3), Cmd::GoAlbum(t.clone())));
        }
        if t.source != Source::Local {
            items.push(Item::act("Download", Some(I::Download), Cmd::Download(t.clone())));
        }
        items.extend([
            Item::Sep,
            Item::act("Don't play this song", Some(I::Ban), Cmd::BlockSong(t.clone())),
            Item::act(
                format!("Don't play {}", t.artist),
                Some(I::Ban),
                Cmd::BlockArtist(t.artist.clone()),
            ),
            Item::Sep,
            Item::act("Copy link", Some(I::Link), Cmd::CopyLink(t.clone())),
        ]);
        // Also the way to like a song there when SoundCloud won't take it from noxx.
        if let Some(url) = t.url.clone().filter(|u| t.source == Source::SoundCloud && u.starts_with("https://soundcloud.com/")) {
            items.push(Item::act("Open on SoundCloud", Some(I::ExternalLink), Cmd::OpenOnSoundCloud(url)));
        }
        items
    }

    pub fn open_track_menu(
        &mut self,
        t: &TrackRow,
        upcoming: Option<usize>,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let items = self.track_menu_items(t, upcoming, cx);
        self.open_menu(pos, items, 230.0, cx);
    }

    pub fn open_menu(&mut self, pos: Point<Pixels>, items: Vec<Item>, width: f32, cx: &mut Context<Self>) {
        self.menu_seq += 1;
        self.menu = Some(Menu::new(pos, items, self.menu_seq, width));
        cx.notify();
    }

    pub fn cell(&mut self, key: &str) -> BoundsCell {
        self.cells
            .entry(SharedString::from(key.to_string()))
            .or_default()
            .clone()
    }

    // ------------------------------------------------------------ hover/press

    pub fn is_hover(&self, key: &str) -> bool {
        self.hover.as_deref() == Some(key)
    }

    pub fn is_pressed(&self, key: &str) -> bool {
        self.pressed.as_deref() == Some(key)
    }

    /// The pointer let go: the pressed fill lifts, after the touch press's minimum
    /// showing time if a quick tap is still inside it.
    fn release_press(&mut self, cx: &mut Context<Self>) {
        let left = self.press_until.take().map(|t| t.saturating_duration_since(Instant::now())).unwrap_or_default();
        if left.is_zero() {
            if self.pressed.take().is_some() {
                cx.notify();
            }
            return;
        }
        let key = self.pressed.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(left).await;
            let _ = this.update(cx, |this, cx| {
                if this.pressed == key && this.pressed.take().is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// An element whose fill cross-fades between rest, hover and press (the
    /// switcher's `surface`). The fill layer is already its first child.
    pub fn surface(
        &mut self,
        key: impl Into<SharedString>,
        rest: Hsla,
        hover: Hsla,
        press: Hsla,
        radius: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key: SharedString = key.into();
        let target = if self.is_pressed(&key) {
            press
        } else if self.is_hover(&key) {
            hover
        } else {
            rest
        };
        let layer = self.fades.layer(&key, target, radius);
        let k1 = key.clone();
        let k2 = key.clone();
        div()
            .id(ElementId::Name(key.clone()))
            .relative()
            .rounded(rx(radius))
            .on_hover(cx.listener(move |this, h: &bool, _w, cx| {
                if *h {
                    if this.hover.as_ref() != Some(&k1) {
                        this.hover = Some(k1.clone());
                        cx.notify();
                    }
                } else if this.hover.as_ref() == Some(&k1) {
                    this.hover = None;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _w, cx| {
                    this.pressed = Some(k2.clone());
                    cx.notify();
                }),
            )
            .child(layer)
            // Touch: a tap's down and up both come on release, so show the press as the
            // finger lands.
            .when(frame_layout().compact, |d| d.child(touch::touch_press(key, cx)))
    }

    // ------------------------------------------------------------ sliders

    fn slider_to(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(d) = self.drag.clone() else { return };
        let Some(cell) = self.cells.get(&d.key) else {
            return;
        };
        let b = cell.get();
        let frac = if d.vertical {
            let h = f32::from(b.size.height).max(1.0);
            1.0 - ((f32::from(pos.y) - f32::from(b.top())) / h)
        } else {
            let w = f32::from(b.size.width).max(1.0);
            (f32::from(pos.x) - f32::from(b.left())) / w
        }
        .clamp(0.0, 1.0);
        let mut v = d.lo + frac * (d.hi - d.lo);
        if d.step > 0.0 {
            v = (v / d.step).round() * d.step;
        }
        v = v.clamp(d.lo.min(d.hi), d.hi.max(d.lo));
        if let Some(dd) = &mut self.drag {
            dd.last = v;
        }
        (d.live)(self, v, cx);
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.drag.take() {
            if let Some(c) = &d.commit {
                c(self, d.last, cx);
            }
            cx.notify();
        }
    }

    pub fn begin_drag(&mut self, d: SliderDrag, pos: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag = Some(d);
        self.slider_to(pos, cx);
    }

    // ------------------------------------------------------------ look

    /// Push the prefs (and the album colour in Auto mode) into the theme.
    fn sync_look(&mut self, cx: &mut Context<Self>) {
        let st = self.state.read(cx);
        let p = &st.prefs;
        let auto = p.theme_mode == ThemeMode::Auto;
        // Card opacity applies whenever something is behind the cards.
        let see_through = glow::backdrop(p, self.glow.image.is_some(), self.glow.bg.is_some()).see_through;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        (
            p.theme_mode as u8,
            p.accent,
            p.intensity as u32,
            p.brightness as u32,
            &p.palette_style,
            p.ui_scale as u32,
            p.font_scale as u32,
            p.radius as u32,
            p.noxx_glass as u32,
            see_through,
            self.glow.auto.map(|a| (a.accent, a.light, a.intensity as u32)),
        )
            .hash(&mut h);
        p.reduce_motion.hash(&mut h);
        ((p.motion_speed * 100.0) as u32, p.shapes_move).hash(&mut h);
        let key = h.finish();
        if key == self.look_key {
            return;
        }
        self.look_key = key;
        let (accent, light, intensity, brightness) = match (auto, self.glow.auto) {
            (true, Some(a)) => (a.accent, a.light, a.intensity, a.brightness),
            (true, None) => (p.accent, false, 0.0, p.brightness),
            _ => (p.accent, p.theme_mode == ThemeMode::Light, p.intensity, p.brightness),
        };
        let overrides = crate::palette::overrides(accent, light, intensity, brightness, &p.palette_style);
        crate::theme::apply(&Appearance {
            theme: "noxx",
            accent: 0xE2E2E8,
            scale: p.ui_scale / 100.0,
            font: p.font_scale / 100.0,
            radius: p.radius / 16.0,
            density: Density::Comfortable,
            see_through,
            glass: p.noxx_glass / 100.0,
            overrides: &overrides,
        });
        motion::set_style(if p.reduce_motion { "off" } else { "smooth" });
        motion::set_speed(p.motion_speed);
        motion::set_shapes(p.shapes_move);
        let reduce = p.reduce_motion;
        cx.set_reduce_motion(reduce);
    }

    /// Escape: close the top-most thing.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rebinding.take().is_some() {
        } else if self.menu.is_some() {
            self.close_menu(cx);
        } else if self.modal.is_some() {
            self.close_modal(window, cx);
        } else if self.import_dialog.open {
            self.close_import(window, cx);
        } else if self.sound_panel.naming.is_some() {
            self.sound_panel.naming = None;
            window.focus(&self.focus, cx);
        } else if self.sound_panel.open && !self.sound_panel.closing {
            self.close_sound_panel(cx);
        } else if self.wrap.story.is_some() {
            self.wrap.story = None;
        } else if self.tv {
            self.set_tv(false, window, cx);
        } else if self.search.read(cx).focus_handle(cx).is_focused(window) {
            window.focus(&self.focus, cx);
            self.search_open = false;
        } else if self.route == Route::NowPlaying {
            // Phone: the sheet slides away first (and goes Home without history).
            if self.layout(window, cx).compact {
                self.np_close(cx);
            } else {
                self.go_back(cx);
            }
        } else if self.layout(window, cx).compact {
            // Android's Back arrives as escape: back through the tab's pages, then to its
            // root, then to Home, then the app goes to the background (finishing the
            // activity would stop the music).
            if self.route == Route::Home {
                crate::system::back::to_background();
            } else if !mobile::top_level(&self.route) {
                self.go_up(cx);
            } else if self.nav_tab != "home" {
                self.switch_tab("home", None, cx);
            } else {
                self.go(Route::Home, cx);
            }
        }
        cx.notify();
    }

    pub fn set_tv(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tv == on {
            return;
        }
        self.tv = on;
        self.view_gen += 1;
        if on {
            if let Some(t) = self.state.read(cx).player.current.clone() {
                self.state.update(cx, |s, cx| s.ensure_lyrics(&t, cx));
            }
            if !window.is_fullscreen() {
                window.toggle_fullscreen();
                self.tv_fullscreened = true;
            }
        } else if self.tv_fullscreened {
            self.tv_fullscreened = false;
            if window.is_fullscreen() {
                window.toggle_fullscreen();
            }
        }
        cx.notify();
    }

    pub fn set_right(&mut self, mode: RightMode, cx: &mut Context<Self>) {
        let next = if self.right == mode {
            RightMode::NowPlaying
        } else {
            mode
        };
        if next != self.right {
            self.right_gen += 1;
        }
        self.right = next;
        if self.right == RightMode::Lyrics
            && let Some(t) = self.state.read(cx).player.current.clone()
        {
            self.state.update(cx, |s, cx| s.ensure_lyrics(&t, cx));
        }
        cx.notify();
    }

    /// Layout numbers for this frame, in unscaled units.
    fn layout(&self, window: &Window, cx: &App) -> Layout {
        let k = crate::theme::scale();
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width) / k, f32::from(vp.height) / k);
        let st = self.state.read(cx);
        if compact_mode(vw) {
            // Phone: one full-width page between the top bar and the mini player + tabs,
            // inside the system bars.
            let (inset_top, inset_bottom) = crate::system::insets();
            return Layout {
                vw,
                vh,
                rail_w: 0.0,
                icons: true,
                right_w: 0.0,
                main_w: vw,
                // Now Playing is the full player, with its own header: no top bar or mini
                // player.
                body_h: vh - inset_top - inset_bottom - COMPACT_NAV_H
                    - if self.route == Route::NowPlaying { 0.0 } else { COMPACT_TOPBAR_H + COMPACT_NOW_H },
                compact: true,
                inset_top,
                inset_bottom,
            };
        }
        let icons = st.prefs.rail == RailMode::Icons || vw < 860.0;
        let rail_w = if icons {
            chrome::RAIL_ICONS_W
        } else if st.prefs.rail == RailMode::Wide {
            chrome::rail_wide_w(st.prefs.rail_wide_width)
        } else {
            chrome::RAIL_NORMAL_W
        };
        let right_w = if vw * k >= RIGHT_MIN_WINDOW && self.route != Route::NowPlaying {
            // The dragged width, but never squeezing the main panel under 420 px.
            let room = vw - 12.0 - rail_w - 8.0 - 10.0 - 12.0 - 420.0;
            right_width(st.prefs.right_width, room)
        } else {
            0.0
        };
        let main_w = vw - 12.0 - rail_w - 8.0 - if right_w > 0.0 { right_w + 10.0 } else { 0.0 } - 12.0;
        Layout {
            vw,
            vh,
            rail_w,
            icons,
            right_w,
            main_w: main_w.max(300.0),
            body_h: vh - TOPBAR_H - NOW_H - 12.0 - 10.0,
            compact: false,
            inset_top: 0.0,
            inset_bottom: 0.0,
        }
    }

    /// A side panel's edge is being dragged or its width is still easing.
    pub(super) fn side_resizing(&self) -> bool {
        let now = Instant::now();
        self.drag.as_ref().is_some_and(|d| matches!(d.key.as_ref(), "rail-span" | "right-span"))
            || self.rail_tw.is_some_and(|t| t.at(now).1)
            || self.right_tw.is_some_and(|t| t.at(now).1)
    }

    /// Eases the side bar's width when it changes mode (icons / normal / Your Library,
    /// by the edge drag, a double-click, a setting or the window narrowing), like
    /// noxx-switcher's rail. A drag within Your Library follows the pointer at once.
    /// The main panel gives or takes the difference, so nothing jumps.
    fn rail_motion(&mut self, mut lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> Layout {
        let now = Instant::now();
        let target = lay.rail_w;
        let mode = (lay.icons, self.state.read(cx).prefs.rail);
        let changed = self.rail_prev.is_some_and(|p| p != mode);
        self.rail_prev = Some(mode);
        self.rail_to = target;
        let tw = self.rail_tw.get_or_insert_with(|| motion::Tween::settled(target));
        if changed {
            tw.retarget(target, motion::ui_ms(motion::RAIL_MS), now);
            self.rail_gen = self.rail_gen.wrapping_add(1);
        } else if tw.target() != target {
            if tw.at(now).1 {
                tw.retarget(target, motion::ui_ms(motion::RAIL_MS), now);
            } else {
                *tw = motion::Tween::settled(target);
            }
        }
        let (w, moving) = tw.at(now);
        if moving {
            motion::request_tick(window, cx);
        }
        lay.main_w = (lay.main_w + target - w).max(300.0);
        lay.rail_w = w;

        // The right panel: a drag of its edge follows the pointer; a double-click reset
        // (`right_arm`) or the panel appearing/leaving eases like the side bar.
        let rt = lay.right_w;
        let rtw = self.right_tw.get_or_insert_with(|| motion::Tween::settled(rt));
        if rtw.target() != rt {
            if self.right_arm || rtw.at(now).1 {
                rtw.retarget(rt, motion::ui_ms(motion::RAIL_MS), now);
            } else {
                *rtw = motion::Tween::settled(rt);
            }
        }
        let (rw, rmoving) = rtw.at(now);
        if rmoving {
            motion::request_tick(window, cx);
        } else {
            self.right_arm = false;
        }
        if rt > 0.0 && rw > 0.0 {
            lay.main_w = (lay.main_w + rt - rw).max(300.0);
            lay.right_w = rw;
        }
        lay
    }
}

/// The right panel's width: the saved one within its range and the room left.
pub fn right_width(saved: f32, room: f32) -> f32 {
    let w = if saved.is_finite() { saved } else { RIGHT_W };
    w.clamp(RIGHT_MIN_W, RIGHT_MAX_W).min(room.max(RIGHT_MIN_W)).round()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Layout {
    pub vw: f32,
    pub vh: f32,
    pub rail_w: f32,
    pub icons: bool,
    pub right_w: f32,
    /// Main panel width.
    pub main_w: f32,
    /// Height of the panels between the top bar and the playbar.
    pub body_h: f32,
    /// Phone layout: no rail or right panel, a bottom tab bar and a mini player.
    pub compact: bool,
    /// System bars (status bar, gesture/nav bar) the compact layout keeps clear of.
    pub inset_top: f32,
    pub inset_bottom: f32,
}

impl Layout {
    /// Page side padding (16 compact, 28 otherwise).
    pub fn pad(&self) -> f32 {
        if self.compact { COMPACT_PAD } else { PAGE_PAD }
    }

    /// How far a page's sideways rows run past its padding: to the screen's edges on a
    /// phone (see [`widgets::shelf`]).
    pub fn bleed(&self) -> f32 {
        if self.compact { self.pad() } else { 0.0 }
    }

    /// Inner width of the main panel's content (`pad` each side).
    pub fn content_w(&self) -> f32 {
        self.main_w - 2.0 * self.pad()
    }
}

/// `NOXX_START_ROUTE` (home, discover, search, library, likes, history, downloads, nowplaying,
/// settings, wrapped, or playlist:/album:/mix:/artist:<id>): the page noxx opens on, for checking a page's layout without clicking
/// there (screenshots of the compact layout from a desktop).
fn start_route() -> Option<Route> {
    let r = std::env::var("NOXX_START_ROUTE").ok()?;
    if let Some((kind, id)) = r.split_once(':') {
        let id = id.to_string();
        return match kind {
            "playlist" => Some(Route::Playlist(id)),
            "album" => Some(Route::Album(id)),
            "mix" => Some(Route::Mix(id)),
            "artist" => Some(Route::Artist(id)),
            _ => None,
        };
    }
    Some(match r.as_str() {
        "home" => Route::Home,
        "discover" => Route::Discover,
        "search" => Route::Search,
        "library" => Route::Library(LibTab::Playlists),
        "likes" => Route::Library(LibTab::Likes),
        "history" => Route::Library(LibTab::History),
        "downloads" => Route::Library(LibTab::Downloads),
        "nowplaying" => Route::NowPlaying,
        "settings" => Route::Settings(SettingsTab::Interface),
        "wrapped" => Route::Wrapped,
        _ => return None,
    })
}

thread_local! {
    /// The main window's layout this frame (see [`frame_layout`]).
    static FRAME_LAYOUT: Cell<Option<Layout>> = const { Cell::new(None) };
}

/// The main window's [`Layout`] this frame, set at the top of its render: for the parts
/// built without one passed in (the rows a virtualized list builds later in the frame,
/// page helpers, overlays). Before the first frame, the desktop defaults.
pub fn frame_layout() -> Layout {
    FRAME_LAYOUT.get().unwrap_or_default()
}

/// Whether a window `vw` logical px wide uses the compact (phone) layout.
/// `NOXX_COMPACT=1` forces it, for working on it from a desktop.
fn compact_mode(vw: f32) -> bool {
    static FORCED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| std::env::var("NOXX_COMPACT").is_ok_and(|v| v == "1")) || vw < COMPACT_MAX_W
}

impl Render for NoxxApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dt = self.last_frame.elapsed().as_secs_f32();
        self.last_frame = Instant::now();
        // Pill groups are claimed afresh each frame (see `motion::Pills`).
        self.pills.new_frame();
        self.images.update(cx, |c, cx| c.begin_frame(window, cx));
        self.sync_glow(window, cx);
        self.sync_look(cx);
        {
            let p = &self.state.read(cx).prefs;
            motion::set_perf(p.perf_mode);
            motion::set_frame_rate(p.frame_rate, window.refresh_interval(cx));
        }
        images::set_device_scale(scale() * window.scale_factor());
        {
            let st = self.state.read(cx);
            let backend = st.backend();
            self.fx.begin(dt, st.player.playing && !st.player.loading, &st.prefs, || backend.spectrum());
        }
        self.ambient_begin(window);
        let lay = self.layout(window, cx);
        let lay = if lay.compact { lay } else { self.rail_motion(lay, window, cx) };
        FRAME_LAYOUT.set(Some(lay));
        crate::theme::set_compact(lay.compact);
        self.keep_restoring(window, cx);
        let view = lay;

        let main: AnyElement = match self.route.clone() {
            Route::Home => self.home_view(view, window, cx),
            Route::Search => self.search_view(view, window, cx),
            Route::Discover => self.discover_view(view, window, cx),
            Route::Library(tab) => self.library_view(tab, view, window, cx),
            Route::Playlist(id) => self.playlist_view(&id, view, window, cx),
            Route::Album(id) => self.page_view(PageKey::Album(id), view, window, cx),
            Route::Mix(id) => self.page_view(PageKey::Mix(id), view, window, cx),
            Route::Artist(id) => self.artist_view(&id, view, window, cx),
            Route::ArtistCat(id, cat) => self.artist_cat_view(&id, cat, view, cx),
            Route::NowPlaying => self.nowplaying_view(view, dt, window, cx),
            Route::Settings(tab) => self.settings_view(tab, view, window, cx),
            Route::Wrapped => self.wrapped_view(view, window, cx),
        };
        let epoch = self.page_gen;
        let rise = if self.page_rise { 4.0 } else { 0.0 };
        // Phone: edge to edge. The page's surface fills the window behind the status bar,
        // the top bar, the mini player, the tabs and the gesture area, which all sit on it
        // with no fill of their own; the page itself is padded clear of them. Now Playing
        // pads itself, so its glow and banner run under the system bars too.
        let main = if lay.compact {
            let np = self.route == Route::NowPlaying;
            let (top, bottom) = if np {
                (0.0, 0.0)
            } else {
                (lay.inset_top + COMPACT_TOPBAR_H, COMPACT_NOW_H + COMPACT_NAV_H + lay.inset_bottom)
            };
            div()
                .id("main")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(c(PANEL))
                .flex()
                .flex_col()
                .pt(px(top))
                .pb(px(bottom))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .relative()
                        .overflow_hidden()
                        .child(
                            div()
                                .size_full()
                                .relative()
                                .child(main)
                                .with_animation(("page", epoch), motion::anim(motion::PAGE_MS), move |d, t| {
                                    d.opacity(t).mt(px(rise * (1.0 - t)))
                                }),
                        )
                        // No edge fades: PANEL can be see-through, and a PANEL fade over
                        // the PANEL surface drew a darker strip under the top bar.
                )
                .into_any_element()
        } else {
            div()
                .id("main")
                .w(px(lay.main_w))
                .h_full()
                .flex_none()
                .relative()
                .rounded(rx(CARD_R))
                .bg(c(PANEL))
                .overflow_hidden()
                .child(main)
                .with_animation(("page", epoch), motion::anim(motion::PAGE_MS), |d, t| {
                    d.opacity(t).mt(px(4.0 * (1.0 - t)))
                })
                .into_any_element()
        };

        let mut body = div().flex_1().min_h_0().flex();
        // Compact: `main` is laid under the bars; `body` is the room between them.
        let mut compact_main = None;
        body = if lay.compact {
            compact_main = Some(main);
            body
        } else {
            body.pl(px(12.0))
                .pr(px(12.0))
                .pb(px(10.0))
                .child(self.rail(lay, cx))
                .child(div().w(px(8.0)).flex_none())
                .child(main)
        };
        if lay.right_w > 0.0 {
            body = body
                .child(div().w(px(10.0)).flex_none())
                .child(self.right_panel(lay, dt, window, cx));
        }

        let backdrop = self.backdrop_layer(lay, window, cx);
        let dragging = self.drag.is_some();
        let hand = !self.state.read(cx).prefs.no_hand_cursor;
        let _ = hand;

        let root = div()
            .image_cache(self.images.clone())
            .id("root")
            .track_focus(&self.focus)
            .key_context("Noxx")
            .size_full()
            .relative()
            .bg(c(GROUND))
            .font_family(INTER_FAMILY)
            .text_color(c(TEXT))
            .text_size(tx(14.0))
            .flex()
            .flex_col()
            // A slider drag follows the pointer wherever it is: `on_mouse_move` only
            // fires over an uncovered part of the root, so a drag inside a popover
            // (the sound panel's EQ) never moved. While dragging, listen window-wide.
            .when(self.drag.is_some(), |d| {
                let view = cx.entity().downgrade();
                d.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
                            let view = view.clone();
                            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                                if phase != DispatchPhase::Capture {
                                    return;
                                }
                                let _ = view.update(cx, |this, cx| {
                                    // A release outside the window never reaches us: a
                                    // move with the button up ends the drag.
                                    if ev.pressed_button != Some(MouseButton::Left) {
                                        this.end_drag(cx);
                                    } else if this.drag.is_some() {
                                        this.slider_to(ev.position, cx);
                                    }
                                });
                            });
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, _, cx| {
                this.release_press(cx);
                this.end_drag(cx);
            }))
            .when(lay.compact, |d| d.child(touch::touch_moves(cx)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.go_back(cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| this.go_forward(cx)),
            )
            .when(dragging, |d| d.cursor_pointer())
            .capture_key_down(cx.listener(Self::on_key_capture))
            .children(backdrop)
            .children(compact_main)
            .map(|d| {
                if lay.compact {
                    // The status bar and the top bar: clear, on the page's own surface.
                    if self.route == Route::NowPlaying {
                        d.child(div().h(px(lay.inset_top)).flex_none())
                    } else {
                        d.child(self.compact_top_bar(lay, window, cx))
                    }
                } else {
                    d.child(self.top_bar(lay, window, cx).into_any_element())
                }
            })
            .child(body)
            .map(|d| {
                if !lay.compact {
                    return d.child(self.playbar(lay, window, cx));
                }
                // Phone: the mini player, the tabs and the gesture area, clear on the
                // page's surface, which deepens a little towards the bottom edge.
                let np = self.route == Route::NowPlaying;
                let mini = (!np).then(|| self.playbar(lay, window, cx));
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(c(GROUND).opacity(0.0), 0.0),
                            linear_color_stop(c(GROUND).opacity(if np { 0.35 } else { 0.55 }), 1.0),
                        ))
                        .children(mini)
                        .child(self.bottom_nav(lay, cx))
                        .child(div().h(px(lay.inset_bottom)).flex_none()),
                )
            })
            .children(self.search_popup(lay, window, cx))
            .children(self.toasts_layer(cx))
            .children(self.tv_layer(lay, dt, window, cx))
            .children(self.sound_layer(window, cx))
            .children(self.import_layer(window, cx))
            .children(self.menu_layer(window, cx))
            .children(self.modal_layer(window, cx))
            .map(|d| actions::on_actions(d, cx));
        self.schedule_fx(window, cx);
        root
    }
}

impl NoxxApp {
    /// Keys that are not actions: rebinding a shortcut captures the next combo.
    fn on_key_capture(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sc) = self.rebinding else { return };
        let ks = &ev.keystroke;
        if matches!(ks.key.as_str(), "shift" | "control" | "alt" | "platform" | "function") {
            return;
        }
        cx.stop_propagation();
        if ks.key == "escape" {
            self.rebinding = None;
            cx.notify();
            return;
        }
        let combo = if ks.key == "backspace" {
            None
        } else {
            Some(actions::combo_of(ks))
        };
        self.rebinding = None;
        self.state.update(cx, |s, cx| {
            s.update_prefs(cx, |p| {
                if let Some(c) = &combo {
                    // A combo moves from any other action to this one.
                    for v in p.keys.values_mut() {
                        v.retain(|k| k != c);
                    }
                }
                p.keys.insert(sc, combo.into_iter().collect());
            })
        });
        let prefs = self.state.read(cx).prefs.clone();
        actions::bind_keys(&prefs, cx);
        let _ = window;
        cx.notify();
    }

    /// Library state helpers for views.
    pub fn lib<'a>(&self, cx: &'a App) -> Option<&'a LibrarySnapshot> {
        self.state.read(cx).library.ready()
    }
}
