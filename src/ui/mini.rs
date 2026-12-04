//! The floating mini player (Tauri: ui/mini.html + features/mini.js + system.rs `mini_window`).
//!
//! A second GPUI window, frameless, always on top, no taskbar entry (`WindowKind::PopUp` =
//! `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` on Windows). It is one noxx card, the playbar's raised
//! tile with `TILE_R` corners, over a frosted copy of the cover, with the main window's pill
//! buttons, accent shape-badge play button and pill seek bar. It reads the same
//! `Entity<AppState>` as the main window, so no IPC.
//!
//! - opened/closed from the playbar button, the "Mini player" shortcut (in-app and
//!   system-wide), or automatically while the main window is minimized / in the tray when
//!   "Show when minimized" is on (and closed again when it comes back);
//! - resizable from every edge and corner, [`MIN_W`]×[`MIN_H`] to [`MAX_W`]×[`MAX_H`]. The
//!   layout follows the size ([`layout_for`]): a one-line strip when short, the cover beside
//!   the controls, or the cover above them (with the full transport) when tall;
//! - its size and place are kept in `.window-state.json` under `mini` and come back on the
//!   next open while that display is connected. The first time, and whenever the Position
//!   setting changes, it goes to the top-left / top-centre / top-right of the main window's
//!   display (16 px margin), keeping its size;
//! - drag the card anywhere to move it; double-click it (or the hover "Open noxx" button) to
//!   bring noxx back and close it; Space plays/pauses, Esc closes.
//!
//! Closing it never quits noxx (`main.rs` quits when the *main* window closes), and quitting
//! closes it ([`close`] from `on_app_quit`).

use super::images::{self, Images};
use super::widgets::tip;
use crate::app_state::{AppEvent, AppState};
use crate::assets::INTER_FAMILY;
use crate::model::{MiniCover, MiniPos, MiniViz, Repeat};
use crate::motion::{self, Fades};
use crate::system::window as sysw;
use crate::theme::{ACCENT, ACCENT_HOVER, ACCENT_PRESS, DIM, HIGHEST, HOVER, MUTE, ON_ACCENT, RAISED, TEXT, c, solid};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use smallvec::SmallVec;
use std::cell::Cell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Size the first time (mini.html's design base; the Tauri window was exactly this).
pub const W: f32 = 430.0;
pub const H: f32 = 144.0;
/// How small and large dragging an edge makes it.
pub const MIN_W: f32 = 300.0;
pub const MIN_H: f32 = 84.0;
pub const MAX_W: f32 = 760.0;
pub const MAX_H: f32 = 760.0;
/// Below this height the strip layout; at least this tall (and not much wider than tall)
/// the cover goes on top.
const STRIP_BELOW: f32 = 124.0;
const TALL_FROM: f32 = 260.0;
/// Distance from the display's top edge and side.
const MARGIN: f32 = 16.0;
/// Thickness of the invisible resize grips along the edges.
const GRIP: f32 = 6.0;
/// Entry in `.window-state.json`.
const LABEL: &str = "mini";
/// Card padding.
const PAD: f32 = 10.0;
/// The cover box (ring included) at scale 1: the Tauri layout's 124 px.
const BOX_PX: f32 = 124.0;
/// Largest cover scale (the worker rasterises the turning cover every frame).
const MAX_K: f32 = 2.6;
/// Tall layout: room under the cover for the title, visualizer, seek bar and transport.
const TALL_CHROME: f32 = 206.0;
/// Record: one turn every 9 s while playing (mini.html:34 `animation: spin 9s linear infinite`).
const RECORD_TURN_S: f32 = 9.0;
/// Wavy cover: the waves turn this fast while playing (rad/s, mini.html:120).
const WAVE_SPEED: f32 = 0.12;
/// Record disc / art label / hole (mini.html:33-37), at scale 1.
const DISC_PX: f32 = 92.0;
const LABEL_PX: f32 = 62.0;
const HOLE_PX: f32 = 14.0;
/// Wavy cover box and its cookie clip `cookie(48, 45, 3.2, phase)` (mini.html:38, :123).
const WAVY_PX: f32 = 96.0;
const WAVY_R: f32 = 45.0;
const WAVY_AMP: f32 = 3.2;
/// Its `drop-shadow(0 6px 14px rgba(0,0,0,.45))` (mini.html:38): σ = blur / 2.
const WAVY_SHADOW_Y: f32 = 6.0;
const WAVY_SHADOW_SIGMA: f32 = 7.0;
const WAVY_SHADOW_A: f32 = 0.45;
/// Waves of the cookie (mini.html:110 `WAVES = 12`).
const WAVES: f32 = 12.0;
/// Visualizer level easing per 60 Hz rAF frame: up .55, down .18, idle .06 when paused or
/// when no levels came for 400 ms (mini.html:175-180).
const EASE_UP: f32 = 0.55;
const EASE_DOWN: f32 = 0.18;
const IDLE: f32 = 0.06;
const STALE: Duration = Duration::from_millis(400);
/// The main window sent new levels every 33 ms (features/mini.js:47).
const LEVELS_EVERY: Duration = Duration::from_millis(33);
/// Visualizer bands (mini.html:153, features/mini.js:64).
const BANDS: usize = 48;
/// Art background before / without a cover (mini.html:36 `.art`, :38 `.wavy`: #2a2a2e).
const ART_BG: [u8; 4] = [0x2E, 0x2A, 0x2A, 0xFF]; // BGRA
/// The cover art is fitted in steps of this many device pixels, so resizing re-fetches it
/// only now and then (the sprites sample it at any size meanwhile).
const ART_STEP: u32 = 64;
/// The frosted cover behind the card: side of the blurred copy, its blur and opacity.
const FROST_N: u32 = 40;
const FROST_SIGMA: f32 = 5.0;
const FROST_A: f32 = 0.55;
/// How often the pointer is checked for the hover buttons (the card is a window-drag area,
/// where GPUI gets no mouse moves on Windows).
const HOVER_POLL: Duration = Duration::from_millis(80);
/// Disc white and its hole ring (mini.html:33-37).
const DISC: u32 = 0xF1F1F3FF;

fn col(rgba_hex: u32) -> Hsla {
    rgba(rgba_hex).into()
}

/// A corner radius with the user's corner style but without the UI scale: the mini player
/// lays itself out in window pixels so its layouts fit the size the user dragged it to.
fn rad(v: f32) -> Pixels {
    px(f32::from(crate::theme::rx(v)) / crate::theme::scale().max(0.1))
}

// ------------------------------------------------------------------ layout & geometry

/// How the card is laid out at a window size.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// One line: a small cover, the title over a thin seek bar, previous / play / next.
    Strip,
    /// The turning cover beside the title, visualizer and seek bar (the Tauri layout).
    Card,
    /// The cover on top, then the title, visualizer, seek bar and the full transport.
    Tall,
}

pub fn layout_for(w: f32, h: f32) -> Shape {
    if h < STRIP_BELOW {
        Shape::Strip
    } else if h >= TALL_FROM && h >= w * 0.8 {
        Shape::Tall
    } else {
        Shape::Card
    }
}

/// Side of the cover box (logical px) at a window size: the plain cover of the strip, or
/// the record / wavy cover with its ring.
pub fn cover_box(shape: Shape, w: f32, h: f32) -> f32 {
    match shape {
        Shape::Strip => (h - 2.0 * PAD).max(24.0),
        Shape::Card => (h - 2.0 * PAD).min(w * 0.42).clamp(BOX_PX * 0.75, BOX_PX * MAX_K),
        Shape::Tall => (w - 48.0).min(h - TALL_CHROME).clamp(BOX_PX * 0.75, BOX_PX * MAX_K),
    }
}

/// Device-pixel size the cover art is fitted at for a sprite needing `need` pixels.
pub fn art_size(need: f32) -> u32 {
    let n = need.max(1.0).ceil() as u32;
    n.div_ceil(ART_STEP).max(1) * ART_STEP
}

/// Where the window goes on a display with logical `display` bounds, at size `w`×`h`.
pub fn place(display: Bounds<Pixels>, pos: MiniPos, w: f32, h: f32) -> Bounds<Pixels> {
    let (mx, my) = (f32::from(display.origin.x), f32::from(display.origin.y));
    let mw = f32::from(display.size.width);
    let x = match pos {
        MiniPos::TopLeft => mx + MARGIN,
        MiniPos::TopCenter => mx + (mw - w) / 2.0,
        MiniPos::TopRight => mx + mw - w - MARGIN,
    };
    Bounds { origin: point(px(x), px(my + MARGIN)), size: size(px(w), px(h)) }
}

/// A size inside the limits.
pub fn clamp_size(w: f32, h: f32) -> (f32, f32) {
    (w.clamp(MIN_W, MAX_W), h.clamp(MIN_H, MAX_H))
}

/// Which edges a resize grip moves: -1 = left / top, 1 = right / bottom, 0 = neither.
pub type Edge = (i8, i8);

/// The window rectangle `(x, y, w, h)` after dragging edge `edge` of `start` by
/// (`dx`, `dy`), all in physical pixels, its size kept within `min`..`max`. The opposite
/// edges stay put.
pub fn resize_rect(start: (i32, i32, i32, i32), edge: Edge, dx: i32, dy: i32, min: (i32, i32), max: (i32, i32)) -> (i32, i32, i32, i32) {
    let axis = |pos: i32, len: i32, e: i8, d: i32, lo: i32, hi: i32| -> (i32, i32) {
        match e {
            1 => (pos, (len + d).clamp(lo, hi.max(lo))),
            -1 => {
                let l = (len - d).clamp(lo, hi.max(lo));
                (pos + len - l, l)
            }
            _ => (pos, len),
        }
    };
    let (x, w) = axis(start.0, start.2, edge.0, dx, min.0, max.0);
    let (y, h) = axis(start.1, start.3, edge.1, dy, min.1, max.1);
    (x, y, w, h)
}

fn resize_edge(e: Edge) -> ResizeEdge {
    match e {
        (-1, -1) => ResizeEdge::TopLeft,
        (0, -1) => ResizeEdge::Top,
        (1, -1) => ResizeEdge::TopRight,
        (1, 0) => ResizeEdge::Right,
        (1, 1) => ResizeEdge::BottomRight,
        (0, 1) => ResizeEdge::Bottom,
        (-1, 1) => ResizeEdge::BottomLeft,
        _ => ResizeEdge::Left,
    }
}

/// A saved mini player size that is usable (the main window's check wants 400×300).
fn sane_saved(g: &sysw::WindowGeometry) -> bool {
    g.width >= 100 && g.height >= 40 && g.x > -20_000 && g.y > -20_000 && g.x < 100_000 && g.y < 100_000
}

// ------------------------------------------------------------------ window bookkeeping

#[derive(Default)]
struct MiniGlobal {
    main: Option<AnyWindowHandle>,
    show_main: Option<Rc<dyn Fn(&mut App)>>,
    window: Option<WindowHandle<MiniPlayer>>,
    /// Opened because the main window was minimized: close it when that comes back.
    auto: bool,
    /// Keeps the size and place (debounced, like the main window).
    saver: Option<sysw::GeometrySaver>,
}

impl Global for MiniGlobal {}

fn global(cx: &mut App) -> &mut MiniGlobal {
    cx.default_global::<MiniGlobal>()
}

/// Wires the mini player to the main window: where to place it, how to bring noxx back
/// ("Open noxx"), and the "Show when minimized" behaviour. Call once the main window is open.
pub fn init(state: Entity<AppState>, main: AnyWindowHandle, show_main: impl Fn(&mut App) + 'static, cx: &mut App) {
    {
        let g = global(cx);
        g.main = Some(main);
        g.show_main = Some(Rc::new(show_main));
        g.saver = sysw::state_file().map(|f| sysw::GeometrySaver::new(f, LABEL));
    }
    // Closed some other way (Alt+F4): forget it and update the playbar button.
    cx.on_window_closed(|cx, id| {
        let g = global(cx);
        if g.window.is_some_and(|w| w.window_id() == id) {
            g.window = None;
            g.auto = false;
            refresh_main(cx);
        }
    })
    .detach();
    // "Show when minimized": the Tauri page watched `visibilitychange` (minimized or in the
    // tray). GPUI's visibility also turns Hidden when the window is merely covered, so on
    // Windows the HWND decides.
    let _ = main.update(cx, |_, window, _| {
        window
            .observe_window_visibility(move |_, window, cx| {
                let away = match sysw::hwnd_of(window) {
                    Some(h) => !sysw::is_visible(h) || sysw::is_minimized(h),
                    None => !window.is_visible(),
                };
                let state = state.clone();
                cx.defer(move |cx| main_away(state, away, cx));
            })
            .detach();
    });
}

fn main_away(state: Entity<AppState>, away: bool, cx: &mut App) {
    let s = state.read(cx);
    let want = s.prefs.mini_on_minimize && s.player.current.is_some();
    if away {
        if want && !is_open(cx) {
            open(state, true, false, cx);
        }
    } else if is_open(cx) && global(cx).auto {
        close(cx);
    }
}

/// Repaints the main window (the playbar button shows whether the mini player is open).
fn refresh_main(cx: &mut App) {
    if let Some(main) = global(cx).main {
        let _ = main.update(cx, |_, window, _| window.refresh());
    }
}

pub fn is_open(cx: &App) -> bool {
    cx.try_global::<MiniGlobal>().is_some_and(|g| g.window.is_some())
}

/// Playbar button / "Mini player" shortcut. Deferred: it may be called from inside another
/// window's update, and opening or closing a window there re-enters GPUI.
pub fn toggle(state: &Entity<AppState>, cx: &mut App) {
    let state = state.clone();
    cx.defer(move |cx| {
        if is_open(cx) {
            close(cx)
        } else {
            open(state, false, false, cx)
        }
    });
}

/// Opens it where it was last (`snap` = at the Position setting instead, keeping the size).
fn open(state: Entity<AppState>, auto: bool, snap: bool, cx: &mut App) {
    if is_open(cx) {
        return;
    }
    let pos = state.read(cx).prefs.mini_pos;
    // On the display the main window is on (or the primary one).
    let main = global(cx).main;
    let main_display = main
        .and_then(|m| m.update(cx, |_, window, cx| window.display(cx)).ok().flatten())
        .or_else(|| cx.primary_display());
    let saved = sysw::state_file().and_then(|f| sysw::read_geometry(&f, LABEL)).filter(sane_saved);
    // Where it was, on a display that is still there.
    let restored = saved
        .filter(|_| !snap)
        .and_then(|g| sysw::initial_bounds(Some(g), cx))
        .map(|(wb, id)| (wb.get_bounds(), id));
    let (bounds, display_id) = match restored {
        Some((b, id)) => {
            let (w, h) = clamp_size(f32::from(b.size.width), f32::from(b.size.height));
            (Bounds { origin: b.origin, size: size(px(w), px(h)) }, id.or_else(|| main_display.as_ref().map(|d| d.id())))
        }
        None => {
            let (w, h) = saved.map(|g| g.to_logical()).map(|(_, _, w, h)| clamp_size(w, h)).unwrap_or((W, H));
            let b = match &main_display {
                Some(d) => place(d.bounds(), pos, w, h),
                None => Bounds::centered(None, size(px(w), px(h)), cx),
            };
            (b, main_display.as_ref().map(|d| d.id()))
        }
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("noxx mini player".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        // Like the Tauri window: shown without taking focus from what the user is doing.
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: true,
        // A Windows pop-up has no sizing frame: the view's own grips resize it there
        // (`resize_rect`). Elsewhere the platform resizes it from the same grips.
        is_resizable: !cfg!(windows),
        is_minimizable: false,
        window_min_size: Some(size(px(MIN_W), px(MIN_H))),
        display_id,
        // No window box: the view draws its own card.
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("noxx".into()),
        ..Default::default()
    };
    match cx.open_window(options, |window, cx| cx.new(|cx| MiniPlayer::new(state.clone(), pos, window, cx))) {
        Ok(h) => {
            let _ = h.update(cx, |_, window, _| {
                if let Some(hwnd) = sysw::hwnd_of(window) {
                    sysw::make_bare(hwnd);
                }
            });
            let g = global(cx);
            g.window = Some(h);
            g.auto = auto;
        }
        Err(e) => {
            log::error!("mini player: {e:#}");
            state.update(cx, |s, cx| s.toast_err(format!("Mini player: {e}"), cx));
        }
    }
    refresh_main(cx);
}

/// Closes the mini player (also on quit), keeping its size and place.
pub fn close(cx: &mut App) {
    let g = global(cx);
    g.auto = false;
    let saver = g.saver.clone();
    if let Some(h) = g.window.take() {
        let _ = h.update(cx, |_, window, _| {
            if let Some(s) = &saver {
                s.save_now(&sysw::WindowGeometry::of_window(window));
            }
            window.remove_window()
        });
    }
    refresh_main(cx);
}

/// "Open noxx": the main window comes back and the mini player goes.
fn focus_main(cx: &mut App) {
    if let Some(f) = global(cx).show_main.clone() {
        f(cx);
    }
    close(cx);
}

// ------------------------------------------------------------------ the view

/// Cover art fitted to an `n`×`n` square (None = the #2a2a2e fill).
#[derive(Clone, PartialEq, Debug)]
struct ArtKey {
    url: Option<String>,
    n: u32,
}

impl ArtKey {
    fn fill() -> Self {
        ArtKey { url: None, n: 4 }
    }
}

/// What a cover sprite is made from: the style, the art, the cover scale and the display scale.
#[derive(Clone, PartialEq, Debug)]
struct SpriteKey {
    mode: MiniCover,
    art: ArtKey,
    k: f32,
    sf: f32,
}

/// One rasterised cover frame: the record's turned label, or the wavy cover cut to its
/// cookie with its shadow. `at` is the angle (record) or wave phase (wavy) it shows.
struct Sprite {
    key: SpriteKey,
    at: f32,
    img: Arc<RenderImage>,
    /// Sprite side in device pixels.
    n: u32,
}

/// GPUI can neither rotate an image nor clip it to a path, so the turning record label and
/// the cookie-clipped wavy cover are rasterised on a worker (anti-aliased, straight-alpha
/// BGRA) from a cover-fit copy of the art, one frame ahead of the display, and drawn 1:1
/// on the device-pixel grid. While the window is resized the last sprite is drawn scaled
/// until the one for the new size is ready.
#[derive(Default)]
struct Covers {
    /// Cover-fit square art (`key.n`² BGRA) and what it was made from.
    art: Option<(ArtKey, Arc<Vec<u8>>)>,
    /// Art being prepared.
    loading: Option<ArtKey>,
    shown: Option<Sprite>,
    /// Rendered for the next frame (swapped in by the frame loop).
    next: Option<Sprite>,
    job: bool,
    /// The frosted cover behind the card, which cover it is, and the one it replaces
    /// (cross-faded, bumped `frost_gen`).
    frost: Option<Arc<RenderImage>>,
    frost_url: Option<String>,
    frost_prev: Option<Arc<RenderImage>>,
    frost_gen: u64,
    /// Replaced images: dropped from the atlas on the next render.
    old: Vec<Arc<RenderImage>>,
}

/// An edge drag in progress (Windows): the pointer and window rectangle when it started.
#[derive(Clone, Copy)]
struct ResizeDrag {
    edge: Edge,
    cursor: (i32, i32),
    rect: (i32, i32, i32, i32),
    scale: f32,
    hwnd: isize,
}

pub struct MiniPlayer {
    state: Entity<AppState>,
    focus: FocusHandle,
    images: Entity<Images>,
    /// Position setting it was opened with (a change moves it there).
    pos: MiniPos,
    /// Hover / press fills of the buttons, faded like the main window's.
    fades: Fades,
    hover: Option<SharedString>,
    pressed: Option<SharedString>,
    hover_disc: bool,
    /// Bumped on every hover change of the cover, so the play/pause hint fades each way.
    hint_gen: u64,
    /// The pointer is over the window (OS pointer, polled), for the open / close buttons.
    hover_win: bool,
    hover_win_gen: u64,
    hover_win_at: Instant,
    _hover_poll: Task<()>,
    /// The seek bar: hovered (and when that changed, for the knob), and a drag's preview.
    hover_bar: bool,
    bar_gen: u64,
    seek_drag: Option<f32>,
    bar: Rc<Cell<Bounds<Pixels>>>,
    /// Edge drag, and the rectangle waiting to be applied.
    resize: Option<ResizeDrag>,
    resize_to: Option<(i32, i32, i32, i32)>,
    resize_job: bool,
    /// Current layout, and a counter bumped when it changes (its content fades in).
    shape: Shape,
    shape_gen: u64,
    /// Cover scale (cover box / 124 px) and display scale of the last render.
    k: f32,
    sf: f32,
    /// Record angle and wave phase (radians), advanced while playing.
    spin: f32,
    phase: f32,
    /// Eased visualizer levels and their latest targets (mini.html `st.levels` / `st.target`).
    levels: [f32; BANDS],
    target: [f32; BANDS],
    /// When targets last arrived (None = never).
    last_levels: Option<Instant>,
    /// Levels still easing (keeps the frame loop alive after a pause until the idle line).
    levels_moving: bool,
    covers: Covers,
    /// Frame loop (vsync-driven, see [`MiniPlayer::tick`]).
    looping: bool,
    last_frame: Instant,
    last_vsync: Instant,
    vsync_gap: Duration,
    _subs: Vec<Subscription>,
}

impl MiniPlayer {
    fn new(state: Entity<AppState>, pos: MiniPos, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut subs = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe(&state, |this: &mut Self, state, ev: &AppEvent, cx| {
                if matches!(ev, AppEvent::PrefsChanged) && state.read(cx).prefs.mini_pos != this.pos {
                    // Tauri reopened the window at the new place; the size stays.
                    this.pos = state.read(cx).prefs.mini_pos;
                    cx.defer(move |cx| {
                        let auto = global(cx).auto;
                        close(cx);
                        open(state, auto, true, cx);
                    });
                }
            }),
        ];
        // Keep the size and place a second after the last move or resize.
        if let Some(saver) = cx.try_global::<MiniGlobal>().and_then(|g| g.saver.clone()) {
            subs.push(cx.observe_window_bounds(window, move |_, window, _| {
                saver.save_soon(sysw::WindowGeometry::of_window(window));
            }));
        }
        let handle = window.window_handle();
        let hover_poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(HOVER_POLL).await;
            let alive = handle
                .update(cx, |_, window, cx| this.update(cx, |this, cx| this.poll_hover(window, cx)).is_ok())
                .unwrap_or(false);
            if !alive {
                break;
            }
        });
        let vs = window.viewport_size();
        let shape = layout_for(f32::from(vs.width), f32::from(vs.height));
        let now = Instant::now();
        Self {
            state,
            focus,
            images: Images::new(cx),
            pos,
            fades: Fades::default(),
            hover: None,
            pressed: None,
            hover_disc: false,
            hint_gen: 0,
            hover_win: false,
            hover_win_gen: 0,
            hover_win_at: now,
            _hover_poll: hover_poll,
            hover_bar: false,
            bar_gen: 0,
            seek_drag: None,
            bar: Rc::new(Cell::new(Bounds::default())),
            resize: None,
            resize_to: None,
            resize_job: false,
            shape,
            shape_gen: 0,
            k: 1.0,
            sf: window.scale_factor().max(0.5),
            spin: 0.0,
            phase: 0.0,
            levels: [0.0; BANDS],
            target: [0.0; BANDS],
            last_levels: None,
            levels_moving: true,
            covers: Covers::default(),
            looping: false,
            last_frame: now,
            last_vsync: now,
            vsync_gap: Duration::from_micros(16_667),
            _subs: subs,
        }
    }

    /// Whether the OS pointer is over the window; repaints when that changes, and once more
    /// after the hover buttons have faded out (they then leave the layout).
    fn poll_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let vs = window.viewport_size();
        let on = sysw::cursor_in(window).is_some_and(|p| {
            let (x, y) = (f32::from(p.x), f32::from(p.y));
            x >= 0.0 && y >= 0.0 && x < f32::from(vs.width) && y < f32::from(vs.height)
        });
        if on != self.hover_win {
            self.hover_win = on;
            self.hover_win_gen += 1;
            self.hover_win_at = Instant::now();
            cx.notify();
        } else if !on && self.hover_win_gen > 0 && self.hover_win_at.elapsed() < Duration::from_millis(300) {
            cx.notify();
        }
    }

    /// The hover buttons are on screen: shown, or still fading out.
    fn hover_buttons(&self) -> bool {
        self.hover_win || (self.hover_win_gen > 0 && self.hover_win_at.elapsed() < Duration::from_millis(motion::FADE_MS + 20))
    }

    // ---------------------------------------------- buttons

    /// An element whose fill cross-fades between rest, hover and press, like the main
    /// window's surfaces. It occludes the window-drag area under it.
    fn surface(&mut self, key: &str, rest: Hsla, hover: Hsla, press: Hsla, radius: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = SharedString::from(key.to_string());
        let target = if self.pressed.as_ref() == Some(&key) {
            press
        } else if self.hover.as_ref() == Some(&key) {
            hover
        } else {
            rest
        };
        let layer = self.fades.layer(&key, target, radius);
        let (k1, k2) = (key.clone(), key.clone());
        div()
            .id(ElementId::Name(key))
            .relative()
            .flex_none()
            .rounded(rad(radius))
            .occlude()
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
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
                cx.listener(move |this, _, _, cx| {
                    this.pressed = Some(k2.clone());
                    cx.notify();
                }),
            )
            .child(layer)
    }

    /// A round icon button (the playbar's): no fill until hovered, the glyph dim until
    /// hovered; `on` = a tonal accent fill with the glyph in the accent (shuffle, repeat).
    fn btn(&mut self, key: &str, glyph: SharedString, size: f32, on: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let hovered = self.hover.as_deref() == Some(key);
        let (rest, hover, press) = if on {
            (c(ACCENT).opacity(0.16), c(ACCENT).opacity(0.22), c(ACCENT).opacity(0.3))
        } else {
            (c(TEXT).opacity(0.0), c(TEXT).opacity(0.08), c(TEXT).opacity(0.14))
        };
        let fg = if on {
            c(ACCENT)
        } else if hovered {
            c(TEXT)
        } else {
            c(DIM)
        };
        let glyph_px = (size * 0.47).round();
        self.surface(key, rest, hover, press, size / 2.0, cx)
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(svg().path(glyph).size(px(glyph_px)).flex_none().text_color(fg))
    }

    fn icon_btn(&mut self, key: &str, glyph: IconName, size: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        self.btn(key, glyph.path(), size, false, cx)
    }

    /// Play/pause: the playbar's accent shape badge (a nine-lobed cookie breathing into a
    /// soft burst), lighter on hover, deeper while pressed.
    fn play_btn(&mut self, key: &str, size: f32, cx: &mut Context<Self>) -> AnyElement {
        let playing = self.state.read(cx).player.playing;
        let k = SharedString::from(key.to_string());
        let fillc = if self.pressed.as_ref() == Some(&k) {
            c(ACCENT_PRESS)
        } else if self.hover.as_ref() == Some(&k) {
            c(ACCENT_HOVER)
        } else {
            c(ACCENT)
        };
        let glyph = if playing { IconName::Pause } else { IconName::Play };
        let badge = super::expressive::shape_badge(
            SharedString::from(format!("{key}-shape")),
            super::expressive::COOKIE_9,
            super::expressive::SOFT_BURST,
            size / crate::theme::scale().max(0.1),
            fillc,
            glyph,
            c(ON_ACCENT),
            size * 0.4 / crate::theme::scale().max(0.1),
        );
        let clear = c(ACCENT).opacity(0.0);
        self.surface(key, clear, clear, clear, size / 2.0, cx)
            .size(px(size))
            .cursor_pointer()
            .tooltip(tip(if playing { "Pause" } else { "Play" }))
            .child(badge)
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_play(cx))))
            .into_any_element()
    }

    fn like_btn(&mut self, size: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.state.read(cx);
        let liked = s.player.current.as_ref().map(|t| s.is_liked(&t.key))?;
        let glyph = if liked { SharedString::from(crate::assets::HEART_FILL) } else { IconName::Heart.path() };
        let el = self
            .btn("mini-like", glyph, size, false, cx)
            .when(liked, |d| {
                // The filled heart in the accent, like the playbar's.
                d.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(svg().path(crate::assets::HEART_FILL).size(px((size * 0.47).round())).text_color(c(ACCENT))),
                )
            })
            .tooltip(tip(if liked { "Remove from likes" } else { "Add to likes" }))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.like_current(cx))));
        Some(el.into_any_element())
    }

    fn prev_btn(&mut self, size: f32, cx: &mut Context<Self>) -> AnyElement {
        self.icon_btn("mini-prev", IconName::SkipBack, size, cx)
            .tooltip(tip("Previous"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.prev(cx))))
            .into_any_element()
    }

    fn next_btn(&mut self, size: f32, cx: &mut Context<Self>) -> AnyElement {
        self.icon_btn("mini-next", IconName::SkipForward, size, cx)
            .tooltip(tip("Next"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.next(cx))))
            .into_any_element()
    }

    /// Shuffle, previous, play, next, repeat (the playbar's transport).
    fn transport(&mut self, size: f32, play: f32, cx: &mut Context<Self>) -> AnyElement {
        let (shuffle, repeat) = {
            let p = &self.state.read(cx).player;
            (p.shuffle, p.repeat)
        };
        let shuffle_b = self
            .btn("mini-shuffle", IconName::Shuffle.path(), size, shuffle, cx)
            .tooltip(tip("Shuffle"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_shuffle(cx))));
        let repeat_b = self
            .btn(
                "mini-repeat",
                if repeat == Repeat::One { IconName::Repeat1.path() } else { IconName::Repeat.path() },
                size,
                repeat != Repeat::Off,
                cx,
            )
            .tooltip(tip("Repeat"))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.cycle_repeat(cx))));
        let prev = self.prev_btn(size, cx);
        let play = self.play_btn("mini-play", play, cx);
        let next = self.next_btn(size, cx);
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(shuffle_b)
            .child(prev)
            .child(play)
            .child(next)
            .child(repeat_b)
            .into_any_element()
    }

    /// "Open noxx" and "Close", shown while the pointer is over the window (fading in and
    /// out). `float` gives them a fill so they read over the cover.
    fn hover_cluster(&mut self, size: f32, float: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.hover_buttons() {
            return None;
        }
        let open = self
            .icon_btn("mini-open", IconName::ExternalLink, size, cx)
            .tooltip(tip("Open noxx"))
            .on_click(|_, _, cx| cx.defer(focus_main));
        let close_b = self
            .icon_btn("mini-close", IconName::X, size, cx)
            .tooltip(tip("Close mini player"))
            .on_click(|_, _, cx| cx.defer(close));
        let on = self.hover_win;
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .when(float, |d| d.p(px(3.0)).rounded(rad(size / 2.0 + 3.0)).bg(solid(RAISED).opacity(0.82)))
            .child(open)
            .child(close_b);
        Some(
            row.with_animation(("mini-hover-btns", self.hover_win_gen), motion::anim(motion::FADE_MS), move |d, t| {
                d.opacity(if on { t } else { 1.0 - t })
            })
            .into_any_element(),
        )
    }

    // ---------------------------------------------- seek bar

    fn dur_ms(&self, cx: &App) -> u64 {
        let p = &self.state.read(cx).player;
        if p.duration_ms > 0 { p.duration_ms } else { p.current.as_ref().map(|t| t.duration_ms).unwrap_or(0) }
    }

    fn seek_frac_at(&self, x: Pixels) -> Option<f32> {
        let b = self.bar.get();
        let pad = SEEK_PAD_K * f32::from(b.size.height);
        let w = f32::from(b.size.width) - 2.0 * pad;
        (w > 0.0).then(|| ((f32::from(x) - f32::from(b.origin.x) - pad) / w).clamp(0.0, 1.0))
    }

    /// The playbar's pill seek bar: the played part in the accent up to a round knob, a gap,
    /// then the rest of the track; the track thickens and the knob grows while hovered or
    /// dragged. `h` is the hit area's height, `line` the track thickness at rest.
    fn seek_bar(&mut self, h: f32, line: f32, frac: f32, cx: &mut Context<Self>) -> AnyElement {
        let (knob, dots, has) = {
            let s = self.state.read(cx);
            (s.prefs.progress_knob, s.prefs.progress_bg, s.player.current.is_some())
        };
        let shown = self.seek_drag.unwrap_or(frac).clamp(0.0, 1.0);
        let grow = self.hover_bar || self.seek_drag.is_some();
        let k = line / super::playbar::TRACK_W;
        let (fill_col, track_col) = (c(ACCENT), c(HIGHEST));
        let paint = move |t: f32| {
            canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    let w = f32::from(b.size.width);
                    let hh = f32::from(b.size.height);
                    let left = f32::from(b.left());
                    let mid = f32::from(b.top()) + hh / 2.0;
                    let pad = SEEK_PAD_K * hh;
                    let (x0, x1) = (left + pad, left + w - pad);
                    if x1 <= x0 {
                        return;
                    }
                    let x = x0 + shown * (x1 - x0);
                    let lw = (super::playbar::TRACK_W + super::playbar::TRACK_GROW * t) * k;
                    let r = if knob && has { (super::playbar::KNOB_R + super::playbar::KNOB_GROW * t) * k } else { 0.0 };
                    let from = super::playbar::rest_start(x, r, super::playbar::KNOB_GAP * k);
                    if dots && x1 - from > lw / 2.0 {
                        window.paint_quad(fill(super::playbar::pill_bounds(from.max(x0), x1, mid, lw), track_col).corner_radii(px(lw / 2.0)));
                    }
                    if x > x0 + 1.0 {
                        window.paint_quad(fill(super::playbar::pill_bounds(x0, x, mid, lw), fill_col).corner_radii(px(lw / 2.0)));
                    }
                    if r > 0.0 {
                        window.paint_quad(fill(Bounds::new(point(px(x - r), px(mid - r)), size(px(2.0 * r), px(2.0 * r))), fill_col).corner_radii(px(r)));
                    }
                },
            )
            .size_full()
        };
        let layer: AnyElement = if self.bar_gen == 0 {
            paint(0.0).into_any_element()
        } else {
            // The knob grows / shrinks over 120 ms each way.
            div()
                .size_full()
                .with_animation(("mini-seek-grow", self.bar_gen), motion::anim(120), move |d, t| d.child(paint(if grow { t } else { 1.0 - t })))
                .into_any_element()
        };
        let cell = self.bar.clone();
        div()
            .id("mini-bar")
            .relative()
            .h(px(h))
            .w_full()
            .min_w_0()
            .occlude()
            .when(has, |d| d.cursor_pointer())
            .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .child(layer)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if this.hover_bar != *h {
                    this.hover_bar = *h;
                    if this.seek_drag.is_none() {
                        this.bar_gen += 1;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if this.state.read(cx).player.current.is_none() {
                        return;
                    }
                    if let Some(f) = this.seek_frac_at(ev.position.x) {
                        this.seek_drag = Some(f);
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
    }

    /// Ends a seek drag, seeking to where it was let go.
    fn end_seek(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.seek_drag.take() else { return };
        let d = self.dur_ms(cx);
        if d > 0 {
            self.state.update(cx, |s, cx| s.seek((f as f64 * d as f64) as u64, cx));
        }
        if !self.hover_bar {
            self.bar_gen += 1;
        }
        cx.notify();
    }

    // ---------------------------------------------- resizing

    fn grip(&self, id: &'static str, edge: Edge, cx: &mut Context<Self>) -> Stateful<Div> {
        let cursor = match edge {
            (0, _) => CursorStyle::ResizeUpDown,
            (_, 0) => CursorStyle::ResizeLeftRight,
            (-1, -1) | (1, 1) => CursorStyle::ResizeUpLeftDownRight,
            _ => CursorStyle::ResizeUpRightDownLeft,
        };
        div()
            .id(id)
            .absolute()
            .occlude()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.begin_resize(edge, window, cx);
            }))
    }

    /// Invisible grips along the edges and in the corners.
    fn grips(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let g = px(GRIP);
        let corner = px(GRIP * 2.0);
        vec![
            self.grip("mini-grip-l", (-1, 0), cx).left_0().top(corner).bottom(corner).w(g).into_any_element(),
            self.grip("mini-grip-r", (1, 0), cx).right_0().top(corner).bottom(corner).w(g).into_any_element(),
            self.grip("mini-grip-t", (0, -1), cx).top_0().left(corner).right(corner).h(g).into_any_element(),
            self.grip("mini-grip-b", (0, 1), cx).bottom_0().left(corner).right(corner).h(g).into_any_element(),
            self.grip("mini-grip-tl", (-1, -1), cx).top_0().left_0().size(corner).into_any_element(),
            self.grip("mini-grip-tr", (1, -1), cx).top_0().right_0().size(corner).into_any_element(),
            self.grip("mini-grip-bl", (-1, 1), cx).bottom_0().left_0().size(corner).into_any_element(),
            self.grip("mini-grip-br", (1, 1), cx).bottom_0().right_0().size(corner).into_any_element(),
        ]
    }

    fn begin_resize(&mut self, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
        let start = sysw::hwnd_of(window).and_then(|h| Some((h, sysw::window_rect(h)?, sysw::cursor_screen()?)));
        match start {
            Some((hwnd, rect, cursor)) => {
                self.resize = Some(ResizeDrag { edge, cursor, rect, scale: window.scale_factor().max(0.5), hwnd });
                cx.notify();
            }
            // No Win32 window: the platform resizes it.
            None => window.start_window_resize(resize_edge(edge)),
        }
    }

    /// Follows the pointer: the new rectangle is applied outside this update (moving a
    /// window re-enters GPUI), the latest one only.
    fn resize_step(&mut self, cx: &mut Context<Self>) {
        let (Some(r), Some(cur)) = (self.resize, sysw::cursor_screen()) else { return };
        let s = r.scale;
        let min = ((MIN_W * s).round() as i32, (MIN_H * s).round() as i32);
        let max = ((MAX_W * s).round() as i32, (MAX_H * s).round() as i32);
        let rect = resize_rect(r.rect, r.edge, cur.0 - r.cursor.0, cur.1 - r.cursor.1, min, max);
        self.resize_to = Some(rect);
        if self.resize_job {
            return;
        }
        self.resize_job = true;
        let hwnd = r.hwnd;
        cx.spawn(async move |this, cx| {
            let rect = this
                .update(cx, |this, _| {
                    this.resize_job = false;
                    this.resize_to.take()
                })
                .ok()
                .flatten();
            if let Some(rect) = rect {
                sysw::set_window_rect(hwnd, rect);
            }
        })
        .detach();
    }

    // ---------------------------------------------- frame loop

    /// Something moves: the record / waves / ring / time while playing, or the levels still
    /// falling to the idle line after a pause. Nothing at all while the window is hidden.
    fn wants_frames(&self, window: &Window, cx: &App) -> bool {
        let visible = match sysw::hwnd_of(window) {
            Some(h) => sysw::is_visible(h) && !sysw::is_minimized(h),
            None => window.is_visible(),
        };
        let s = self.state.read(cx);
        visible && (s.player.playing || (s.prefs.mini_viz != MiniViz::Off && self.levels_moving))
    }

    /// Starts the frame loop if something moves (Tauri drew on every `requestAnimationFrame`,
    /// mini.html:167-168; here at the frame-rate setting, [`crate::motion::frame`]).
    fn ensure_loop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.looping || !self.wants_frames(window, cx) {
            return;
        }
        self.looping = true;
        let now = Instant::now();
        // The first tick after a pause must not jump.
        self.last_frame = now;
        self.last_vsync = now;
        Self::next_vsync(cx.entity().downgrade(), window);
    }

    fn next_vsync(this: WeakEntity<Self>, window: &Window) {
        window.on_next_frame(move |window, cx| {
            let Some(view) = this.upgrade() else { return };
            if view.update(cx, |v, cx| v.tick(window, cx)) {
                Self::next_vsync(this, window);
            }
        });
    }

    /// One vsync. Returns whether the loop goes on. Advances the motion only once a frame
    /// interval has passed, so a 144 Hz display still draws at the chosen rate; repaints
    /// only this window's view.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.wants_frames(window, cx) {
            self.looping = false;
            return false;
        }
        let now = Instant::now();
        self.vsync_gap = now - self.last_vsync;
        self.last_vsync = now;
        let interval = crate::motion::frame();
        let elapsed = now - self.last_frame;
        if !frame_due(elapsed, interval, self.vsync_gap) {
            return true;
        }
        self.last_frame = now;
        let dt = elapsed.as_secs_f32().min(0.25);
        let (playing, loading, viz) = {
            let s = self.state.read(cx);
            (s.player.playing, s.player.loading, s.prefs.mini_viz)
        };
        if playing {
            self.spin = (self.spin + dt * TAU / RECORD_TURN_S) % TAU;
            self.phase = (self.phase + dt * WAVE_SPEED) % TAU;
        }
        // Levels: new targets at the Tauri rate, eased every frame.
        if viz != MiniViz::Off {
            if playing && !loading && self.last_levels.is_none_or(|t| now - t >= LEVELS_EVERY) {
                let spec = self.state.read(cx).backend().spectrum();
                if spec.len() >= BANDS {
                    bands(&spec, &mut self.target);
                    self.last_levels = Some(now);
                }
            }
            let stale = !playing || self.last_levels.is_none_or(|t| now - t > STALE);
            self.levels_moving = ease_levels(&mut self.levels, &self.target, stale, dt);
        }
        // The cover frame rendered for this moment; start the one for the next.
        if let Some(next) = self.covers.next.take() {
            if let Some(old) = self.covers.shown.replace(next) {
                self.covers.old.push(old.img);
            }
        }
        if playing && self.shape != Shape::Strip {
            let ahead = interval.as_secs_f32();
            let at = match self.state.read(cx).prefs.mini_cover {
                MiniCover::Record => (self.spin + ahead * TAU / RECORD_TURN_S) % TAU,
                MiniCover::Wavy => (self.phase + ahead * WAVE_SPEED) % TAU,
            };
            self.render_cover(at, cx);
        }
        cx.notify();
        true
    }

    // ---------------------------------------------- cover art, sprites and frost

    /// Swaps in a new frosted cover (None = none), cross-fading from the current one.
    fn set_frost(&mut self, url: Option<String>, img: Option<Arc<RenderImage>>) {
        if let Some(old) = self.covers.frost_prev.take() {
            self.covers.old.push(old);
        }
        self.covers.frost_prev = self.covers.frost.take();
        self.covers.frost = img;
        self.covers.frost_url = url;
        self.covers.frost_gen += 1;
    }

    /// The art the cover is made from: `want` once prepared; meanwhile the same cover at
    /// its previous size, or the #2a2a2e fill (as the Tauri `background` shows while the
    /// image loads). Also bakes the frosted copy for the card when the cover changes.
    fn sync_art(&mut self, want: &ArtKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.covers.art.as_ref().is_some_and(|(k, _)| k == want) {
            return;
        }
        let solid_art = |n: u32| Arc::new(ART_BG.repeat((n * n) as usize));
        let Some(url) = want.url.clone() else {
            self.covers.art = Some((ArtKey::fill(), solid_art(4)));
            if self.covers.frost.is_some() {
                self.set_frost(None, None);
            }
            return;
        };
        if self.covers.loading.as_ref() != Some(want) {
            let src = images::sized(&url, want.n as f32 / self.sf);
            let res = if src.starts_with("http://") || src.starts_with("https://") {
                Resource::Uri(SharedUri::from(src))
            } else {
                std::path::PathBuf::from(src).into()
            };
            match self.images.update(cx, |c, cx| c.load(&res, window, cx)) {
                Some(Ok(img)) => {
                    let sz = img.size(0);
                    let (w, h) = (sz.width.0.max(0) as u32, sz.height.0.max(0) as u32);
                    if let Some(bytes) = img.as_bytes(0).map(|b| b.to_vec()) {
                        self.covers.loading = Some(want.clone());
                        let (key, n) = (want.clone(), want.n);
                        let need_frost = self.covers.frost_url.as_deref() != Some(url.as_str());
                        let task = cx.background_executor().spawn(async move {
                            let art = cover_fit(w, h, &bytes, n);
                            let frost = if need_frost { frost_px(w, h, &bytes) } else { None };
                            (art, frost)
                        });
                        cx.spawn(async move |this, cx| {
                            let (art, frost) = task.await;
                            let _ = this.update(cx, |this, cx| {
                                if this.covers.loading.as_ref() != Some(&key) {
                                    return;
                                }
                                this.covers.loading = None;
                                if let Some(f) = frost.and_then(super::glow::render_image) {
                                    this.set_frost(key.url.clone(), Some(f));
                                }
                                let art = art.unwrap_or_else(|| ART_BG.repeat((key.n * key.n) as usize));
                                this.covers.art = Some((key, Arc::new(art)));
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                }
                // Failed: keep the fill for this cover.
                Some(Err(_)) => {
                    self.covers.art = Some((want.clone(), solid_art(4)));
                    return;
                }
                // Still downloading: the image cache repaints the window when it lands.
                None => {}
            }
        }
        let same_cover = self.covers.art.as_ref().is_some_and(|(k, _)| k.url == want.url);
        if !same_cover && self.covers.art.as_ref().is_none_or(|(k, _)| *k != ArtKey::fill()) {
            self.covers.art = Some((ArtKey::fill(), solid_art(4)));
        }
    }

    fn sprite_key(&self, mode: MiniCover) -> Option<SpriteKey> {
        let (art, _) = self.covers.art.as_ref()?;
        Some(SpriteKey { mode, art: art.clone(), k: self.k, sf: self.sf })
    }

    /// Rasterises the cover at angle / phase `at` on a worker. While the frame loop runs the
    /// result waits in `next` for the following tick; otherwise it is shown at once.
    fn render_cover(&mut self, at: f32, cx: &mut Context<Self>) {
        let mode = self.state.read(cx).prefs.mini_cover;
        let (Some((_, art)), Some(key)) = (self.covers.art.clone(), self.sprite_key(mode)) else { return };
        if self.covers.job {
            return;
        }
        self.covers.job = true;
        let k = key.clone();
        let task = cx.background_executor().spawn(async move {
            let dev = k.k * k.sf;
            match k.mode {
                MiniCover::Record => {
                    let n = (LABEL_PX * dev).round().max(1.0) as u32;
                    (n, raster_label(&art, k.art.n, n, at))
                }
                MiniCover::Wavy => {
                    let nb = (WAVY_PX * dev).round().max(1.0) as u32;
                    raster_wavy(&art, k.art.n, nb, dev, at)
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let (n, px) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.covers.job = false;
                let Some(img) = bgra_image(n, px) else { return };
                let sprite = Sprite { key, at, img, n };
                if this.looping {
                    if let Some(old) = this.covers.next.replace(sprite) {
                        this.covers.old.push(old.img);
                    }
                } else {
                    if let Some(old) = this.covers.shown.replace(sprite) {
                        this.covers.old.push(old.img);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The turning record or wavy cover with its progress ring, `bx` across; a click plays
    /// or pauses, hovering shows the hint.
    fn turning_cover(&mut self, bx: f32, mode: MiniCover, frac: f32, playing: bool, cx: &mut Context<Self>) -> AnyElement {
        let k = self.k;
        let accent = c(ACCENT);
        let faint = c(TEXT).opacity(0.22);
        let sprite = self
            .covers
            .shown
            .as_ref()
            .filter(|s| s.key.mode == mode)
            .map(|s| (s.img.clone(), s.n, s.at, s.key.k, s.key.sf));
        // The ring's waves follow the cover frame on screen, so the two never drift apart.
        let phase = match (mode, &sprite) {
            (MiniCover::Wavy, Some((_, _, at, _, _))) => *at,
            _ => self.phase,
        };
        let line = 3.0 * k.clamp(1.0, 1.6);
        let ring = canvas(|_, _, _| (), move |b, _, window, _| {
            let ctr = b.center();
            let (x, y) = (f32::from(ctr.x), f32::from(ctr.y));
            match mode {
                // <circle r=58> rotated -90°, dots `0 7` (mini.html:26, :81).
                MiniCover::Record => paint_ring(&outline(x, y, 58.0 * k, 0.0, 0.0), frac, 7.0 * k, line, accent, faint, window),
                // cookie(62, 56.5, 3.6) with pathLength 1000, dots `0 17` (mini.html:29, :125).
                MiniCover::Wavy => {
                    let pts = outline(x, y, 56.5 * k, 3.6 * k, phase);
                    let total = path_len(&pts);
                    paint_ring(&pts, frac, total * 17.0 / 1000.0, line, accent, faint, window)
                }
            }
        })
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let sprite_el = move |box_px: f32| {
            canvas(|_, _, _| (), move |b, _, window, _| {
                let Some((img, n, _, sk, ssf)) = sprite.clone() else { return };
                let sf = window.scale_factor().max(0.5);
                let ctr = b.center();
                // Made for this size: 1:1 on the device-pixel grid (no resampling blur).
                // While resizing, the last one scaled until the new one is ready.
                let exact = (sk - k).abs() < 1e-4 && (ssf - sf).abs() < 1e-4;
                let side = n as f32 / ssf * (k / sk);
                let (ox, oy) = (f32::from(ctr.x) - side / 2.0, f32::from(ctr.y) - side / 2.0);
                let (ox, oy) = if exact { ((ox * sf).round() / sf, (oy * sf).round() / sf) } else { (ox, oy) };
                let bounds = Bounds { origin: point(px(ox), px(oy)), size: size(px(side), px(side)) };
                let _ = window.paint_image(bounds, bounds, Corners::default(), img, 0, false);
            })
            .absolute()
            .top_0()
            .left_0()
            .size(px(box_px))
        };
        let cover: AnyElement = match mode {
            // A light record turning once every 9 s with its art label, a hole in the middle
            // (mini.html:33-37). Disc and hole are round, so only the label is rotated.
            MiniCover::Record => {
                let (disc, hole) = (DISC_PX * k, HOLE_PX * k);
                div()
                    .size(px(disc))
                    .rounded_full()
                    .bg(col(DISC))
                    .shadow(vec![BoxShadow {
                        // `box-shadow: 0 6px 18px rgba(0,0,0,.45)` (mini.html:34).
                        color: hsla(0.0, 0.0, 0.0, 0.45),
                        offset: point(px(0.0), px(6.0 * k)),
                        blur_radius: px(18.0 * k),
                        spread_radius: px(0.0),
                        inset: false,
                    }])
                    .relative()
                    .child(sprite_el(disc))
                    .child(
                        // #f1f1f3 with `inset 0 0 0 4px #141416` (mini.html:37).
                        div()
                            .absolute()
                            .top(px((disc - hole) / 2.0))
                            .left(px((disc - hole) / 2.0))
                            .size(px(hole))
                            .rounded_full()
                            .bg(col(DISC))
                            .border(px(4.0 * k))
                            .border_color(rgb(0x141416)),
                    )
                    .into_any_element()
            }
            // The art cut to the turning cookie with its shape-following shadow, both baked
            // into the sprite (mini.html:38, :117-124), overflowing the box by the shadow.
            MiniCover::Wavy => div().relative().size(px(WAVY_PX * k)).child(sprite_el(WAVY_PX * k)).into_any_element(),
        };
        let play_glyph = if playing { IconName::Pause } else { IconName::Play };
        let hint_px = (34.0 * k.sqrt()).round();
        let hint = div()
            .absolute()
            .size(px(hint_px))
            .rounded_full()
            .bg(hsla(0.0, 0.0, 0.0, 0.55))
            .flex()
            .items_center()
            .justify_center()
            .child(svg().path(play_glyph.path()).size(px((hint_px * 0.47).round())).text_color(gpui_kit::white()));
        let (hover_disc, hint_gen) = (self.hover_disc, self.hint_gen);
        div()
            .id("mini-disc")
            .relative()
            .size(px(bx))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .cursor_pointer()
            .tooltip(tip("Play / pause"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if *h != this.hover_disc {
                    this.hint_gen += 1;
                }
                this.hover_disc = *h;
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_play(cx))))
            .child(ring)
            .child(cover)
            .when(hint_gen > 0, |d| {
                // `transition: opacity .15s` both ways (mini.html:44-47).
                d.child(hint.with_animation(("mini-hint", hint_gen), motion::anim(150), move |d, t| d.opacity(if hover_disc { t } else { 1.0 - t })))
            })
            .into_any_element()
    }
}

/// The strip's plain cover: rounded like the playbar's, the quiet note tile without art.
fn flat_cover(art: Option<&str>, side: f32) -> AnyElement {
    let r = 14.0_f32.min(side / 3.0);
    let ph = move || {
        div()
            .size(px(side))
            .flex_none()
            .rounded(rad(r))
            .bg(c(HOVER))
            .flex()
            .items_center()
            .justify_center()
            .child(svg().path(IconName::Music.path()).size(px((side * 0.36).round())).text_color(c(MUTE)))
            .into_any_element()
    };
    match art {
        Some(s) => img(super::widgets::image_source(&images::sized(s, side)))
            .size(px(side))
            .flex_none()
            .rounded(rad(r))
            .object_fit(ObjectFit::Cover)
            .with_loading(ph)
            .with_fallback(ph)
            .into_any_element(),
        None => ph(),
    }
}

/// Title over artist, truncated.
fn meta(title: String, artist: String, size: f32, center: bool) -> Div {
    let line = |d: Div| if center { d.flex().justify_center() } else { d };
    div()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(line(div().max_w_full()).child(div().truncate().text_size(px(size)).line_height(px(size * 1.3)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(title)))
        .child(line(div().max_w_full()).child(div().truncate().text_size(px(size * 0.84)).text_color(c(DIM)).child(artist)))
}

fn time_label(ms: u64, show: bool) -> Div {
    div()
        .flex_none()
        .min_w(px(34.0))
        .flex()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(FontWeight::LIGHT)
        .text_color(c(DIM))
        .child(if show { fmt_time(ms) } else { "-:--".to_string() })
}

/// The seek bar's end padding (room for the grown knob) as a share of its hit height.
const SEEK_PAD_K: f32 = 9.0 / 28.0;

impl Render for MiniPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.images.update(cx, |c, cx| c.begin_frame(window, cx));
        for old in self.covers.old.drain(..) {
            let _ = window.drop_image(old);
        }
        let vs = window.viewport_size();
        let (vw, vh) = (f32::from(vs.width), f32::from(vs.height));
        let shape = layout_for(vw, vh);
        if shape != self.shape {
            self.shape = shape;
            self.shape_gen += 1;
        }
        let sf = window.scale_factor().max(0.5);
        self.sf = sf;
        let bx = cover_box(shape, vw, vh);
        self.k = bx / BOX_PX;
        let (playing, now_ms, dur_ms, title, artist, art, has, cover_mode, viz) = {
            let s = self.state.read(cx);
            let p = &s.player;
            let (title, artist, art) = match &p.current {
                Some(t) => (t.title.clone(), t.artist.clone(), t.artwork.clone()),
                None => ("Nothing playing".to_string(), "noxx".to_string(), None),
            };
            (p.playing, p.position_now(), self.dur_ms(cx), title, artist, art, p.current.is_some(), s.prefs.mini_cover, s.prefs.mini_viz)
        };
        let frac = if dur_ms > 0 { (now_ms as f32 / dur_ms as f32).clamp(0.0, 1.0) } else { 0.0 };
        let shown_ms = self.seek_drag.map(|f| (f * dur_ms as f32) as u64).unwrap_or(now_ms);

        // ---------------------------------------------- art, frost and the cover sprite
        let want = ArtKey { url: art.clone(), n: art_size(WAVY_PX * self.k * sf) };
        self.sync_art(&want, window, cx);
        if shape != Shape::Strip {
            let at_now = match cover_mode {
                MiniCover::Record => self.spin,
                MiniCover::Wavy => self.phase,
            };
            let stale = match (&self.covers.shown, self.sprite_key(cover_mode)) {
                (Some(s), Some(k)) => s.key != k || (!self.looping && s.at != at_now),
                (None, Some(_)) => true,
                _ => false,
            };
            if stale {
                // A new cover / style / size, or a still frame: render it now, shown when done.
                self.covers.next = None;
                let looping = std::mem::replace(&mut self.looping, false);
                self.render_cover(at_now, cx);
                self.looping = looping;
            }
        }

        // ---------------------------------------------- visualizer
        let lv = self.levels;
        let accent = c(ACCENT);
        let viz_el = |h: f32| -> Option<AnyElement> {
            (viz != MiniViz::Off).then(|| {
                canvas(|_, _, _| (), move |b, _, window, _| paint_viz(b, viz, &lv, frac, accent, window))
                    .flex_1()
                    .min_w_0()
                    .h(px(h))
                    .into_any_element()
            })
        };

        // ---------------------------------------------- the layouts
        let content: AnyElement = match shape {
            Shape::Strip => {
                let ctl = (vh * 0.42).clamp(30.0, 36.0);
                let play = self.play_btn("mini-play", ctl + 4.0, cx);
                let prev = self.prev_btn(ctl, cx);
                let next = self.next_btn(ctl, cx);
                let like = if vw >= 360.0 { self.like_btn(ctl, cx) } else { None };
                let hover = self.hover_cluster(ctl - 4.0, false, cx);
                let seek = self.seek_bar(16.0, 4.0, frac, cx);
                div()
                    .size_full()
                    .p(px(PAD))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(flat_cover(art.as_deref(), bx))
                    .child(div().min_w_0().flex_1().flex().flex_col().gap(px(2.0)).child(meta(title, artist, 13.5, false)).child(seek))
                    .child(div().flex().flex_none().items_center().gap(px(2.0)).child(prev).child(play).child(next).children(like).children(hover))
                    .into_any_element()
            }
            Shape::Card => {
                // Tall enough: the playbar's transport gets its own row.
                let big = vh >= 196.0 && vw - bx >= 250.0;
                let ctl = 30.0;
                let cover = self.turning_cover(bx, cover_mode, frac, playing, cx);
                let like = self.like_btn(ctl, cx);
                let (prev, next) = if big { (None, None) } else { (Some(self.prev_btn(ctl, cx)), Some(self.next_btn(ctl, cx))) };
                let hover = self.hover_cluster(ctl, false, cx);
                let seek = self.seek_bar(18.0, 5.0, frac, cx);
                let transport = big.then(|| self.transport(34.0, 44.0, cx));
                let title_size = if big { 16.0 } else { 14.5 };
                let row_a = div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(meta(title, artist, title_size, false).mr(px(4.0)))
                    .children(like)
                    .children(prev)
                    .children(next)
                    .children(hover);
                let row_b = div()
                    .h(px(22.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(time_label(shown_ms, has))
                    .child(viz_el(18.0).unwrap_or_else(|| div().flex_1().into_any_element()))
                    .child(time_label(dur_ms, has));
                div()
                    .size_full()
                    .p(px(PAD))
                    .pr(px(PAD + 4.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(cover)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(if big { 10.0 } else { 4.0 }))
                            .child(row_a)
                            .child(row_b)
                            .child(seek)
                            .children(transport),
                    )
                    .into_any_element()
            }
            Shape::Tall => {
                let cover = self.turning_cover(bx, cover_mode, frac, playing, cx);
                let like = self.like_btn(34.0, cx);
                let like_room = like.is_some();
                let seek = self.seek_bar(22.0, 6.0, frac, cx);
                let transport = self.transport(38.0, 50.0, cx);
                let title_row = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .when(like_room, |d| d.child(div().size(px(34.0)).flex_none()))
                    .child(meta(title, artist, 17.0, true))
                    .children(like);
                div()
                    .size_full()
                    .px(px(18.0))
                    .pt(px(16.0))
                    .pb(px(14.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_between()
                    .child(div().flex_1().min_h_0().w_full().flex().items_center().justify_center().child(cover))
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(title_row)
                            .children(viz_el(20.0).map(|v| div().w_full().h(px(22.0)).flex().items_center().child(v)))
                            .child(div().w_full().flex().items_center().gap(px(8.0)).child(time_label(shown_ms, has)).child(seek).child(time_label(dur_ms, has)))
                            .child(div().mt(px(2.0)).child(transport)),
                    )
                    .into_any_element()
            }
        };
        // A new layout fades in.
        let content: AnyElement = if self.shape_gen == 0 {
            content
        } else {
            div()
                .size_full()
                .child(content)
                .with_animation(("mini-shape", self.shape_gen), motion::anim(motion::FADE_MS), |d, t| d.opacity(t))
                .into_any_element()
        };
        let floating = if shape == Shape::Tall { self.hover_cluster(30.0, true, cx) } else { None };

        // ---------------------------------------------- the card
        let radius = rad(super::expressive::TILE_R);
        let frost: Vec<AnyElement> = {
            let a = FROST_A;
            let layer = |img_: Arc<RenderImage>| img(img_).absolute().top_0().left_0().size_full().rounded(radius).object_fit(ObjectFit::Fill);
            let fgen = self.covers.frost_gen;
            let mut v = Vec::new();
            if fgen <= 1 {
                v.extend(self.covers.frost.clone().map(|f| layer(f).opacity(a).into_any_element()));
            } else {
                if let Some(p) = self.covers.frost_prev.clone() {
                    v.push(layer(p).with_animation(("mini-frost-out", fgen), motion::anim(motion::FADE_MS), move |d, t| d.opacity(a * (1.0 - t))).into_any_element());
                }
                if let Some(f) = self.covers.frost.clone() {
                    v.push(layer(f).with_animation(("mini-frost-in", fgen), motion::anim(motion::FADE_MS), move |d, t| d.opacity(a * t)).into_any_element());
                }
            }
            v
        };
        // The card is a window-drag area under the controls; a double-click brings noxx back.
        let drag = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, cx| {
                if ev.click_count >= 2 {
                    cx.stop_propagation();
                    cx.defer(focus_main);
                } else {
                    // Windows moves through the Drag area above; X11 / Wayland need this.
                    window.start_window_move();
                }
            });
        // A drag (seek or edge) follows the pointer anywhere, also off the window.
        let tracking = (self.resize.is_some() || self.seek_drag.is_some()).then(|| {
            let view = cx.entity().downgrade();
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    let view = view.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let _ = view.update(cx, |this, cx| {
                            // A release outside the window never reaches us: a move with the
                            // button up ends the drag.
                            if ev.pressed_button != Some(MouseButton::Left) {
                                this.resize = None;
                                this.end_seek(cx);
                            } else if this.resize.is_some() {
                                this.resize_step(cx);
                            } else if this.seek_drag.is_some() {
                                if let Some(f) = this.seek_frac_at(ev.position.x) {
                                    this.seek_drag = Some(f);
                                    cx.notify();
                                }
                            }
                        });
                    });
                },
            )
            .absolute()
            .size_0()
        });
        let grips = self.grips(cx);

        self.ensure_loop(window, cx);

        div()
            .image_cache(self.images.clone())
            .id("mini-root")
            .track_focus(&self.focus)
            .key_context("NoxxMini")
            .relative()
            .size_full()
            .rounded(radius)
            .bg(solid(RAISED))
            .font_family(INTER_FAMILY)
            .text_color(c(TEXT))
            .text_size(px(13.0))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
            .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if this.pressed.take().is_some() {
                    cx.notify();
                }
                if this.resize.take().is_some() {
                    cx.notify();
                }
                this.end_seek(cx);
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
                "space" => {
                    this.state.update(cx, |s, cx| s.toggle_play(cx));
                    cx.stop_propagation();
                }
                "escape" => cx.defer(close),
                _ => {}
            }))
            .children(frost)
            .child(drag)
            .child(content)
            .children(floating.map(|f| div().absolute().top(px(10.0)).right(px(10.0)).child(f)))
            .children(tracking)
            .children(grips)
    }
}

/// Blurred, slightly saturated square of the cover for the card's frost (BGRA).
fn frost_px(w: u32, h: u32, bgra: &[u8]) -> Option<super::glow::Px> {
    let sq = cover_fit(w, h, bgra, FROST_N)?;
    let img = image::RgbaImage::from_raw(FROST_N, FROST_N, sq)?;
    let blurred = image::imageops::fast_blur(&img, FROST_SIGMA);
    Some(super::glow::saturate_px((FROST_N, FROST_N, blurred.into_raw()), 1.25))
}

/// "m:ss".
pub fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

// ------------------------------------------------------------------ frame pacing & levels

/// Whether a vsync `elapsed` after the last drawn frame should draw the next one at
/// `interval`: due once less than half a vsync early, so a 60 fps rate on a 60 Hz display
/// draws every vsync and on a 144 Hz display every second one (even pacing, no beat).
fn frame_due(elapsed: Duration, interval: Duration, vsync_gap: Duration) -> bool {
    let half = (vsync_gap / 2).clamp(Duration::from_millis(1), Duration::from_millis(8));
    elapsed + half >= interval
}

/// The 48 bands from the engine's 64 bins: `freq[floor(i/48 · floor(64·.75))]`, as bytes
/// (`getByteFrequencyData` / 255) (features/mini.js:63-65, mini.html:205).
fn bands(spec: &[f32], out: &mut [f32; BANDS]) {
    let used = ((spec.len() as f32) * 0.75).floor() as usize;
    for (i, o) in out.iter_mut().enumerate() {
        let v = spec.get(i * used / BANDS).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        *o = (v * 255.0).floor() / 255.0;
    }
}

/// mini.html:175-180: every band eases toward its target (or the .06 idle line when stale),
/// .55 of the way up / .18 down per 60 Hz frame; scaled for other frame lengths so the motion
/// is the same at any rate. Returns whether any band is still visibly moving.
fn ease_levels(levels: &mut [f32; BANDS], target: &[f32; BANDS], stale: bool, dt: f32) -> bool {
    let frames = (dt * 60.0).max(0.0);
    let k = |rate: f32| 1.0 - (1.0 - rate).powf(frames);
    let (up, down) = (k(EASE_UP), k(EASE_DOWN));
    let mut moving = false;
    for (l, t) in levels.iter_mut().zip(target) {
        let goal = if stale { IDLE } else { *t };
        *l += (goal - *l) * if goal > *l { up } else { down };
        if (goal - *l).abs() > 0.002 {
            moving = true;
        }
    }
    moving || !stale
}

// ------------------------------------------------------------------ ring

/// A closed outline starting at the top and going clockwise: a circle (`amp` 0) or the
/// 12-wave cookie of mini.html (`r + amp·cos(12·(a − phase))`).
pub fn outline(cx: f32, cy: f32, r: f32, amp: f32, phase: f32) -> Vec<(f32, f32)> {
    const N: usize = 192;
    (0..=N)
        .map(|i| {
            let a = -PI / 2.0 + (i as f32 / N as f32) * TAU;
            let rr = r + amp * (WAVES * (a - phase)).cos();
            (cx + rr * a.cos(), cy + rr * a.sin())
        })
        .collect()
}

fn path_len(pts: &[(f32, f32)]) -> f32 {
    pts.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum()
}

/// Where `stroke-dasharray: 0 <spacing>` puts its round dots along a path of `total` length:
/// at 0, spacing, 2·spacing… up to the end (the browser draws a zero dash that lands on
/// the end too).
fn dot_positions(total: f32, spacing: f32) -> Vec<f32> {
    if total <= 0.0 || spacing <= 0.0 {
        return Vec::new();
    }
    let n = (total / spacing + 1e-4).floor() as usize;
    (0..=n).map(|k| k as f32 * spacing).filter(|d| *d <= total + 1e-3).collect()
}

/// The point `dist` along the polyline.
fn point_at(pts: &[(f32, f32)], dist: f32) -> (f32, f32) {
    let mut walked = 0.0;
    for w in pts.windows(2) {
        let l = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
        if walked + l >= dist {
            let t = if l > 0.0 { (dist - walked) / l } else { 0.0 };
            return (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
        }
        walked += l;
    }
    pts[pts.len() - 1]
}

fn round_dot(x: f32, y: f32, d: f32, color: Hsla, window: &mut Window) {
    let b = Bounds { origin: point(px(x - d / 2.0), px(y - d / 2.0)), size: size(px(d), px(d)) };
    window.paint_quad(fill(b, color).corner_radii(px(d / 2.0)));
}

fn stroke(width: f32) -> PathBuilder {
    PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    }))
}

/// The dotted ring (`--faint` dots) with the `line` thick accent arc over the played part
/// (mini.html:26-27: 2.4 px dots, 3 px arc at scale 1). The arc's round cap shows as a dot
/// at the top even at 0 (Tauri's `max(.01, p)` dash / zero-length dash do the same).
fn paint_ring(pts: &[(f32, f32)], frac: f32, spacing: f32, line: f32, accent: Hsla, faint: Hsla, window: &mut Window) {
    let total = path_len(pts);
    if total <= 0.0 {
        return;
    }
    for d in dot_positions(total, spacing) {
        let (x, y) = point_at(pts, d);
        round_dot(x, y, line * 0.8, faint, window);
    }
    let goal = total * frac.clamp(0.0, 1.0);
    let mut end = pts[0];
    if goal > 0.0 {
        let mut b = stroke(line);
        b.move_to(point(px(pts[0].0), px(pts[0].1)));
        let mut walked = 0.0f32;
        for w in pts.windows(2) {
            let l = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
            if walked + l >= goal {
                let t = if l > 0.0 { (goal - walked) / l } else { 0.0 };
                end = (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
                b.line_to(point(px(end.0), px(end.1)));
                break;
            }
            walked += l;
            end = w[1];
            b.line_to(point(px(end.0), px(end.1)));
        }
        if let Ok(path) = b.build() {
            window.paint_path(path, accent);
        }
    }
    // Round caps (the tessellator's caps may be square).
    round_dot(pts[0].0, pts[0].1, line, accent, window);
    round_dot(end.0, end.1, line, accent, window);
}

// ------------------------------------------------------------------ visualizer

/// The Wave style's polyline: 48 points spread over the full width, alternately above and
/// below the middle by the band level (mini.html:190-193). Never clamped: the played /
/// unplayed split is a clip ([`wave_clips`]).
fn wave_points(x0: f32, y0: f32, w: f32, h: f32, levels: &[f32]) -> Vec<(f32, f32)> {
    let n = levels.len();
    levels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let x = x0 + i as f32 / (n.max(2) - 1) as f32 * w;
            let a = l * (h / 2.0 - 1.0) * if i % 2 == 1 { -1.0 } else { 1.0 };
            (x, y0 + h / 2.0 + a)
        })
        .collect()
}

/// The two clip rectangles the wave is stroked through: `[0, p]` lit, `[p, 1]` dim
/// (mini.html:188-189), as (x from, x to, lit).
fn wave_clips(x0: f32, w: f32, frac: f32) -> [(f32, f32, bool); 2] {
    let split = x0 + w * frac.clamp(0.0, 1.0);
    [(x0, split, true), (split, x0 + w, false)]
}

/// mini.html's visualizer styles (mini.html:181-213) over the eased levels.
fn paint_viz(b: Bounds<Pixels>, style: MiniViz, levels: &[f32; BANDS], frac: f32, accent: Hsla, window: &mut Window) {
    let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let level = |i: usize| levels[i.min(BANDS - 1)].clamp(0.0, 1.0);
    let dim = hsla(0.0, 0.0, 1.0, 0.28);
    match style {
        MiniViz::Off => {}
        MiniViz::Bars => {
            let bw = w / BANDS as f32;
            for i in 0..BANDS {
                let bh = (level(i) * h).max(2.0);
                let color = if i as f32 / BANDS as f32 <= frac { accent } else { dim };
                let r = Bounds {
                    origin: point(px(x0 + i as f32 * bw + bw * 0.18), px(y0 + (h - bh) / 2.0)),
                    size: size(px(bw * 0.64), px(bh)),
                };
                window.paint_quad(fill(r, color).corner_radii(px(1.5)));
            }
        }
        MiniViz::Wave => {
            let pts = wave_points(x0, y0, w, h, levels);
            for (from, to, lit) in wave_clips(x0, w, frac) {
                if to - from <= 0.0 {
                    continue;
                }
                // A smooth curve through the band peaks (each point is a control point,
                // the curve passes the midpoints between them), not a saw-tooth.
                let mut p = stroke(1.8);
                p.move_to(point(px(pts[0].0), px(pts[0].1)));
                for w in pts.windows(2).skip(1) {
                    let mid = ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0);
                    p.curve_to(point(px(mid.0), px(mid.1)), point(px(w[0].0), px(w[0].1)));
                }
                let last = pts[pts.len() - 1];
                p.line_to(point(px(last.0), px(last.1)));
                let Ok(path) = p.build() else { continue };
                // Generous vertically: the round joins may poke past the canvas like Tauri's
                // `rect(from·W, 0, …, H)` clip would cut them; keep that exact rectangle.
                let mask = ContentMask { bounds: Bounds { origin: point(px(from), px(y0)), size: size(px(to - from), px(h)) } };
                window.with_content_mask(Some(mask), |window| window.paint_path(path, if lit { accent } else { dim }));
            }
        }
        MiniViz::Dots => {
            // Round 3 px dots on whole pixels (fractional rows shimmered as they lit).
            let cols = (w / 5.0).floor().max(1.0) as usize;
            let rows = 4usize;
            let rh = (h / rows as f32).floor().max(3.0);
            let top = y0 + ((h - rh * rows as f32) / 2.0).floor();
            let left = x0 + ((w - cols as f32 * 5.0 + 2.0) / 2.0).floor();
            for cidx in 0..cols {
                let v = level(cidx * BANDS / cols);
                let on = (v * rows as f32).round() as usize;
                for r in 0..rows {
                    let color = if r < on {
                        if cidx as f32 / cols as f32 <= frac { accent } else { hsla(0.0, 0.0, 1.0, 0.55) }
                    } else {
                        hsla(0.0, 0.0, 1.0, 0.12)
                    };
                    let cy = top + (rows - 1 - r) as f32 * rh + ((rh - 3.0) / 2.0).floor();
                    let q = Bounds { origin: point(px(left + cidx as f32 * 5.0), px(cy)), size: size(px(3.0), px(3.0)) };
                    window.paint_quad(fill(q, color).corner_radii(px(1.5)));
                }
            }
        }
    }
}

// ------------------------------------------------------------------ cover rasterising

fn bgra_image(n: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let buf = image::RgbaImage::from_raw(n, n, bgra)?;
    let frames: SmallVec<[image::Frame; 1]> = SmallVec::from_elem(image::Frame::new(buf), 1);
    Some(Arc::new(RenderImage::new(frames)))
}

/// `background: center / cover` into an `n`×`n` square: the middle square of the image,
/// resampled once (channel order kept).
fn cover_fit(w: u32, h: u32, bgra: &[u8], n: u32) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || n == 0 || bgra.len() < (w * h * 4) as usize {
        return None;
    }
    let img = image::RgbaImage::from_raw(w, h, bgra[..(w * h * 4) as usize].to_vec())?;
    let s = w.min(h);
    let sq = image::imageops::crop_imm(&img, (w - s) / 2, (h - s) / 2, s, s).to_image();
    Some(image::imageops::resize(&sq, n, n, image::imageops::FilterType::CatmullRom).into_raw())
}

/// Bilinear sample of an `n`×`n` BGRA image at pixel-space (x, y) (pixel centres at +.5).
fn sample(img: &[u8], n: u32, x: f32, y: f32) -> [f32; 4] {
    let max = n as f32 - 1.0;
    let (fx, fy) = ((x - 0.5).clamp(0.0, max), (y - 0.5).clamp(0.0, max));
    let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
    let (x1, y1) = ((x0 + 1).min(n - 1), (y0 + 1).min(n - 1));
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let px = |x: u32, y: u32, c: usize| img[((y * n + x) * 4) as usize + c] as f32;
    let mut out = [0.0; 4];
    for (c, o) in out.iter_mut().enumerate() {
        let top = px(x0, y0, c) * (1.0 - tx) + px(x1, y0, c) * tx;
        let bot = px(x0, y1, c) * (1.0 - tx) + px(x1, y1, c) * tx;
        *o = top * (1.0 - ty) + bot * ty;
    }
    out
}

/// The record's art label turned clockwise by `angle` (CSS `rotate`), cut to its circle
/// with an anti-aliased edge (`border-radius: 50%`), from `na`² art. `n`² straight-alpha BGRA.
fn raster_label(art: &[u8], na: u32, n: u32, angle: f32) -> Vec<u8> {
    let mut out = vec![0u8; (n * n * 4) as usize];
    let c = n as f32 / 2.0;
    let r = na as f32 / n.max(1) as f32;
    let (sin, cos) = angle.sin_cos();
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let cov = (c - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            // Inverse rotation: where this pixel came from in the upright art.
            let (sx, sy) = (c + cos * dx + sin * dy, c - sin * dx + cos * dy);
            let s = sample(art, na, sx * r, sy * r);
            let i = ((y * n + x) * 4) as usize;
            out[i] = s[0].round() as u8;
            out[i + 1] = s[1].round() as u8;
            out[i + 2] = s[2].round() as u8;
            out[i + 3] = (s[3] * cov).round() as u8;
        }
    }
    out
}

/// Standard normal CDF (Abramowitz & Stegun 7.1.26 erf, |error| < 1.5e-7).
fn phi(x: f32) -> f32 {
    let z = x / std::f32::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z.abs());
    let y = 1.0 - (((((1.061_405_4 * t - 1.453_152_0) * t) + 1.421_413_7) * t - 0.284_496_74) * t + 0.254_829_6) * t * (-z * z).exp();
    0.5 * (1.0 + if z >= 0.0 { y } else { -y })
}

/// Logical margin around the 96 px wavy box for its shadow (offset 6 + 3.5σ).
const WAVY_PAD: f32 = WAVY_SHADOW_Y + 3.5 * WAVY_SHADOW_SIGMA;

/// Coverage (0..1) of the cookie `WAVY_R + WAVY_AMP·cos(12(a − phase))` at logical offset
/// (lx, ly) from its centre, anti-aliased over one device pixel (`sf` px per logical px)
/// using the outline's true distance (radial gap over the slope).
fn cookie_cover(lx: f32, ly: f32, phase: f32, sf: f32) -> f32 {
    let d = (lx * lx + ly * ly).sqrt();
    if d < WAVY_R - WAVY_AMP - 1.0 {
        return 1.0;
    }
    if d > WAVY_R + WAVY_AMP + 1.0 {
        return 0.0;
    }
    let a = ly.atan2(lx);
    let k = WAVES * (a - phase);
    let r = WAVY_R + WAVY_AMP * k.cos();
    let dr = -WAVES * WAVY_AMP * k.sin();
    let sdf = (r - d) / (1.0 + (dr / d.max(1e-3)).powi(2)).sqrt();
    (sdf * sf + 0.5).clamp(0.0, 1.0)
}

/// Alpha of the wavy cover's `drop-shadow(0 6px 14px rgba(0,0,0,.45))` at logical offset
/// (lx, ly) from the cover's centre. A Gaussian blur of a near-circular shape is, to well
/// under a pixel, the normal CDF of the distance to its outline, with the 12 waves damped
/// by the blur's response at their wavelength, exp(−(σ·12/r)²/2).
fn cookie_shadow(lx: f32, ly: f32, phase: f32) -> f32 {
    let s = WAVY_SHADOW_SIGMA;
    let amp = WAVY_AMP * (-(s * WAVES / WAVY_R).powi(2) / 2.0).exp();
    let (x, y) = (lx, ly - WAVY_SHADOW_Y);
    let d = (x * x + y * y).sqrt();
    if d > WAVY_R + amp + 4.0 * s {
        return 0.0;
    }
    if d < WAVY_R - amp - 4.0 * s {
        return WAVY_SHADOW_A;
    }
    let r = WAVY_R + amp * (WAVES * (y.atan2(x) - phase)).cos();
    WAVY_SHADOW_A * phi((r - d) / s)
}

/// The wavy cover at wave phase `phase`: the art (`na`² BGRA) over the 96 px box drawn
/// `nb` device px across (`sf` device px per box px), cut to the cookie, over its shape
/// shadow, on a transparent square with room for the shadow. Returns (side, straight-alpha BGRA).
fn raster_wavy(art: &[u8], na: u32, nb: u32, sf: f32, phase: f32) -> (u32, Vec<u8>) {
    let pad = (WAVY_PAD * sf).ceil() as u32;
    let n = nb + 2 * pad;
    let r = na as f32 / nb.max(1) as f32;
    let c = n as f32 / 2.0;
    let mut out = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let (lx, ly) = ((x as f32 + 0.5 - c) / sf, (y as f32 + 0.5 - c) / sf);
            // The clip only shows what the 96 px box paints.
            let inside = x >= pad && x < pad + nb && y >= pad && y < pad + nb;
            let cov = if inside { cookie_cover(lx, ly, phase, sf) } else { 0.0 };
            let sh = if cov < 1.0 { cookie_shadow(lx, ly, phase) } else { 0.0 };
            let a = cov + sh * (1.0 - cov);
            if a <= 0.0 {
                continue;
            }
            let i = ((y * n + x) * 4) as usize;
            if cov > 0.0 {
                let s = sample(art, na, (x - pad) as f32 * r + 0.5 * r, (y - pad) as f32 * r + 0.5 * r);
                // Art over black shadow, un-premultiplied.
                let k = cov / a;
                out[i] = (s[0] * k).round() as u8;
                out[i + 1] = (s[1] * k).round() as u8;
                out[i + 2] = (s[2] * k).round() as u8;
            }
            out[i + 3] = (a * 255.0).round() as u8;
        }
    }
    (n, out)
}

#[cfg(test)]
mod tests {
    use super::{
        ART_BG, ART_STEP, BANDS, H, IDLE, LABEL_PX, MAX_H, MAX_W, MIN_H, MIN_W, MiniPos, Shape, W, WAVES, WAVY_PAD, WAVY_PX, WAVY_R,
        WAVY_SHADOW_A, WAVY_SHADOW_Y, art_size, bands, clamp_size, cookie_cover, cookie_shadow, cover_box, cover_fit, dot_positions,
        ease_levels, fmt_time, frame_due, layout_for, outline, path_len, place, raster_label, raster_wavy, resize_rect, wave_clips,
        wave_points,
    };
    use gpui_kit::{Bounds, point, px, size};
    use std::f32::consts::{PI, TAU};
    use std::time::{Duration, Instant};

    #[test]
    fn placement_matches_tauri() {
        let d = Bounds { origin: point(px(0.0), px(0.0)), size: size(px(1920.0), px(1080.0)) };
        let at = |p| {
            let b = place(d, p, W, H);
            (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height))
        };
        assert_eq!(at(MiniPos::TopLeft), (16.0, 16.0, W, H));
        assert_eq!(at(MiniPos::TopCenter), ((1920.0 - W) / 2.0, 16.0, W, H));
        assert_eq!(at(MiniPos::TopRight), (1920.0 - W - 16.0, 16.0, W, H));
        // A second display to the left, lower down.
        let d2 = Bounds { origin: point(px(-1280.0), px(200.0)), size: size(px(1280.0), px(1024.0)) };
        let b = place(d2, MiniPos::TopRight, W, H);
        assert_eq!((f32::from(b.origin.x), f32::from(b.origin.y)), (-W - 16.0, 216.0));
        // A resized window keeps its size there.
        let b = place(d, MiniPos::TopRight, 320.0, 400.0);
        assert_eq!((f32::from(b.origin.x), f32::from(b.size.width), f32::from(b.size.height)), (1920.0 - 320.0 - 16.0, 320.0, 400.0));
    }

    #[test]
    fn edges_resize_within_limits() {
        let r = (100, 100, 430, 144);
        let (min, max) = ((300, 84), (760, 760));
        // Right / bottom grow, the top-left corner stays.
        assert_eq!(resize_rect(r, (1, 1), 50, 30, min, max), (100, 100, 480, 174));
        // Left / top: the right / bottom edges stay where they were.
        assert_eq!(resize_rect(r, (-1, -1), -40, -20, min, max), (60, 80, 470, 164));
        assert_eq!(resize_rect(r, (-1, 0), 100, 999, min, max), (200, 100, 330, 144));
        // Clamped: too small / too large, and the anchored edge does not move.
        assert_eq!(resize_rect(r, (-1, -1), 400, 400, min, max), (230, 160, 300, 84));
        assert_eq!(resize_rect(r, (1, 1), 2000, 2000, min, max), (100, 100, 760, 760));
        // An edge grip moves one axis only.
        assert_eq!(resize_rect(r, (0, 1), 70, 10, min, max), (100, 100, 430, 154));
        assert_eq!(clamp_size(10.0, 10_000.0), (MIN_W, MAX_H));
        assert_eq!(clamp_size(10_000.0, 10.0), (MAX_W, MIN_H));
    }

    #[test]
    fn layout_follows_the_size() {
        // The Tauri size is the side-by-side card with the cover at scale 1.
        assert_eq!(layout_for(W, H), Shape::Card);
        assert_eq!(cover_box(Shape::Card, W, H), 124.0);
        // Short: the strip, whatever the width.
        assert_eq!(layout_for(MIN_W, MIN_H), Shape::Strip);
        assert_eq!(layout_for(MAX_W, 110.0), Shape::Strip);
        // Tall and not much wider than tall: cover on top; wide and tall: still beside.
        assert_eq!(layout_for(340.0, 420.0), Shape::Tall);
        assert_eq!(layout_for(700.0, 300.0), Shape::Card);
        // The cover grows with the window, within its scale limits.
        let big = cover_box(Shape::Card, 700.0, 300.0);
        assert!(big > 124.0 && big <= 124.0 * 2.6);
        assert!(cover_box(Shape::Tall, 340.0, 420.0) <= 340.0 - 48.0);
        assert!(cover_box(Shape::Tall, MAX_W, MAX_H) <= 124.0 * 2.6);
    }

    #[test]
    fn art_is_fitted_in_steps() {
        assert_eq!(art_size(1.0), ART_STEP);
        assert_eq!(art_size(144.0), 3 * ART_STEP);
        assert_eq!(art_size(192.0), 3 * ART_STEP);
        assert_eq!(art_size(193.0), 4 * ART_STEP);
    }

    #[test]
    fn time_format() {
        assert_eq!(fmt_time(0), "0:00");
        assert_eq!(fmt_time(61_999), "1:01");
        assert_eq!(fmt_time(3_600_000), "60:00");
    }

    #[test]
    fn outline_starts_at_top_and_closes() {
        let c = outline(62.0, 62.0, 58.0, 0.0, 0.0);
        assert!((c[0].0 - 62.0).abs() < 1e-3 && (c[0].1 - 4.0).abs() < 1e-3);
        let last = c[c.len() - 1];
        assert!((last.0 - c[0].0).abs() < 1e-3 && (last.1 - c[0].1).abs() < 1e-3);
        // Clockwise on screen: a quarter in, it is at the right.
        let q = c[c.len() / 4];
        assert!(q.0 > 110.0);
        // The cookie stays within r ± amp.
        for (x, y) in outline(62.0, 62.0, 56.5, 3.6, 0.7) {
            let r = ((x - 62.0).powi(2) + (y - 62.0).powi(2)).sqrt();
            assert!((52.8..=60.2).contains(&r), "{r}");
        }
    }

    #[test]
    fn ring_dots_match_the_dasharrays() {
        // Circle r58, `0 7`: 2π·58 = 364.4 → dots at 0, 7, … 364 (53).
        let total = path_len(&outline(62.0, 62.0, 58.0, 0.0, 0.0));
        assert!((total - TAU * 58.0).abs() < 0.1);
        assert_eq!(dot_positions(total, 7.0).len(), 53);
        // Cookie with pathLength 1000, `0 17`: 0, 17, … 986 (59).
        let t = 400.0;
        assert_eq!(dot_positions(t, t * 17.0 / 1000.0).len(), 59);
    }

    #[test]
    fn easing_matches_tauri_at_60hz() {
        let mut l = [0.0; BANDS];
        let mut t = [0.0; BANDS];
        t[0] = 1.0;
        l[1] = 1.0;
        ease_levels(&mut l, &t, false, 1.0 / 60.0);
        assert!((l[0] - 0.55).abs() < 1e-5, "up .55: {}", l[0]);
        assert!((l[1] - 0.82).abs() < 1e-5, "down .18: {}", l[1]);
        // Two 30 Hz frames' worth in one go lands where two 60 Hz frames would.
        let (mut a, mut b) = ([0.0; BANDS], [0.0; BANDS]);
        ease_levels(&mut a, &t, false, 1.0 / 60.0);
        ease_levels(&mut a, &t, false, 1.0 / 60.0);
        ease_levels(&mut b, &t, false, 2.0 / 60.0);
        assert!((a[0] - b[0]).abs() < 1e-5);
        // Stale: everything falls to the .06 idle line, then the loop may stop.
        let mut l = [0.8; BANDS];
        let mut moving = true;
        for _ in 0..200 {
            moving = ease_levels(&mut l, &t, true, 1.0 / 60.0);
        }
        assert!(!moving);
        assert!(l.iter().all(|v| (v - IDLE).abs() < 0.003));
    }

    #[test]
    fn bands_use_the_lower_three_quarters() {
        let spec: Vec<f32> = (0..64).map(|i| i as f32 / 64.0).collect();
        let mut out = [0.0; BANDS];
        bands(&spec, &mut out);
        // use = floor(64·.75) = 48 → band i = bin i, quantised to bytes.
        assert_eq!(out[0], 0.0);
        assert!((out[47] - (47.0f32 / 64.0 * 255.0).floor() / 255.0).abs() < 1e-6);
    }

    #[test]
    fn frames_are_paced_by_the_setting() {
        let ms = |v: f32| Duration::from_secs_f32(v / 1000.0);
        let iv = ms(16.667);
        // 60 Hz display: every vsync.
        assert!(frame_due(ms(16.6), iv, ms(16.67)));
        // 144 Hz display at 60 fps: every second vsync (13.9 ms), not the first (6.9 ms).
        assert!(!frame_due(ms(6.94), iv, ms(6.94)));
        assert!(frame_due(ms(13.9), iv, ms(6.94)));
        // 30 fps on 60 Hz: every second vsync.
        let iv30 = ms(33.333);
        assert!(!frame_due(ms(16.7), iv30, ms(16.67)));
        assert!(frame_due(ms(33.3), iv30, ms(16.67)));
    }

    #[test]
    fn wave_is_clipped_not_clamped() {
        let lv = [0.5; BANDS];
        let pts = wave_points(10.0, 0.0, 200.0, 18.0, &lv);
        assert_eq!(pts.len(), BANDS);
        // Evenly spread over the whole width, strictly increasing: no column at the split.
        assert_eq!(pts[0].0, 10.0);
        assert!((pts[BANDS - 1].0 - 210.0).abs() < 1e-3);
        assert!(pts.windows(2).all(|w| w[1].0 > w[0].0));
        // Alternating around the middle by level·(H/2 − 1).
        assert!((pts[0].1 - (9.0 + 0.5 * 8.0)).abs() < 1e-4);
        assert!((pts[1].1 - (9.0 - 0.5 * 8.0)).abs() < 1e-4);
        // Two clip rectangles that tile the width at the progress.
        let [(a0, a1, lit), (b0, b1, dim)] = wave_clips(10.0, 200.0, 0.25);
        assert!(lit && !dim);
        assert_eq!((a0, a1, b0, b1), (10.0, 60.0, 60.0, 210.0));
    }

    #[test]
    fn label_turns_and_is_round() {
        // Left half red, right half blue (BGRA), 64 px.
        let n = 64u32;
        let mut art = vec![0u8; (n * n * 4) as usize];
        for y in 0..n {
            for x in 0..n {
                let i = ((y * n + x) * 4) as usize;
                art[i..i + 4].copy_from_slice(if x < n / 2 { &[0, 0, 255, 255] } else { &[255, 0, 0, 255] });
            }
        }
        let px = |img: &[u8], x: u32, y: u32| -> [u8; 4] {
            let i = ((y * n + x) * 4) as usize;
            [img[i], img[i + 1], img[i + 2], img[i + 3]]
        };
        let still = raster_label(&art, n, n, 0.0);
        assert_eq!(px(&still, 10, 32), [0, 0, 255, 255]);
        assert_eq!(px(&still, 0, 0)[3], 0, "corners are cut");
        // A quarter turn clockwise: the left (red) half is now on top.
        let quarter = raster_label(&art, n, n, PI / 2.0);
        assert_eq!(px(&quarter, 32, 10), [0, 0, 255, 255]);
        assert_eq!(px(&quarter, 32, 54), [255, 0, 0, 255]);
        // The rim is anti-aliased: some pixel there is partly covered.
        assert!(still.chunks(4).any(|p| p[3] > 20 && p[3] < 235));
        // From art of another size (the window was resized): same picture, scaled.
        let big = raster_label(&art, n, 2 * n, PI / 2.0);
        let pxb = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * 2 * n + x) * 4) as usize;
            [big[i], big[i + 1], big[i + 2], big[i + 3]]
        };
        assert_eq!(pxb(64, 20), [0, 0, 255, 255]);
        assert_eq!(pxb(64, 108), [255, 0, 0, 255]);
    }

    #[test]
    fn wavy_cover_follows_its_cookie() {
        let sf = 1.5;
        let na = (WAVY_PX * sf).round() as u32;
        let art = ART_BG.repeat((na * na) as usize);
        let (n, img) = raster_wavy(&art, na, na, sf, 0.0);
        assert_eq!(n, na + 2 * (WAVY_PAD * sf).ceil() as u32);
        let alpha = |lx: f32, ly: f32| {
            let c = n as f32 / 2.0;
            let (x, y) = ((c + lx * sf) as u32, (c + ly * sf) as u32);
            img[((y * n + x) * 4 + 3) as usize]
        };
        // Centre opaque; well outside, only shadow below and nothing far above.
        assert_eq!(alpha(0.0, 0.0), 255);
        assert_eq!(alpha(0.0, -(WAVY_PX / 2.0 + WAVY_PAD - 1.0)), 0);
        let below = alpha(0.0, 52.0);
        assert!(below > 0 && below < 255, "shadow under the cover: {below}");
        // Phase 0 puts a crest (r = 48.2) to the right and a trough (41.8) half a wave on:
        // at r = 46.5 the crest is covered and the trough is not (only its shadow).
        assert_eq!(cookie_cover(46.5, 0.0, 0.0, sf), 1.0);
        let t = PI / WAVES;
        assert_eq!(cookie_cover(46.5 * t.cos(), 46.5 * t.sin(), 0.0, sf), 0.0);
        // Turning the phase by half a wave swaps them.
        assert_eq!(cookie_cover(46.5, 0.0, t, sf), 0.0);
        // The edge is anti-aliased.
        assert!((1..=254).any(|a| img.chunks(4).any(|p| p[3] == a)));
        // Art smaller than the box (resized before the bigger art is ready): it is scaled
        // over the whole box, and the sprite has the box's size.
        let small = ART_BG.repeat(64 * 64);
        let (n2, img2) = raster_wavy(&small, 64, na, sf, 0.0);
        assert_eq!(n2, n);
        assert_eq!(img2[((n2 / 2 * n2 + n2 / 2) * 4) as usize..][..4], ART_BG);
        // Shadow: about 0.45·Φ(0) = .225 on the shifted outline, ~.45 deep inside.
        assert!((cookie_shadow(0.0, WAVY_R + WAVY_SHADOW_Y, 0.0) - 0.225).abs() < 0.03);
        assert!((cookie_shadow(0.0, 0.0, 0.0) - WAVY_SHADOW_A).abs() < 1e-3);
    }

    #[test]
    fn cover_fit_crops_the_middle() {
        // 4×2: left square white-ish, right square: middle crop is columns 1..3.
        let mut px = Vec::new();
        for _y in 0..2 {
            for x in 0..4u8 {
                px.extend_from_slice(&[x * 60, x * 60, x * 60, 255]);
            }
        }
        let out = cover_fit(4, 2, &px, 2).unwrap();
        assert_eq!(out.len(), 16);
        // Left output pixel from column 1, right from column 2.
        assert!(out[0] >= 40 && out[0] <= 80, "{}", out[0]);
        assert!(out[4] >= 100 && out[4] <= 140, "{}", out[4]);
    }

    #[test]
    fn rasterising_is_cheap() {
        // Worker cost per frame at 2x (debug builds are slow; only a sanity bound).
        let sf = 2.0;
        let na = (WAVY_PX * sf) as u32;
        let art = ART_BG.repeat((na * na) as usize);
        let t = Instant::now();
        let _ = raster_wavy(&art, na, na, sf, 0.3);
        let nl = (LABEL_PX * sf) as u32;
        let _ = raster_label(&ART_BG.repeat((nl * nl) as usize), nl, nl, 0.3);
        eprintln!("wavy + label at 2x: {:?}", t.elapsed());
        assert!(t.elapsed() < Duration::from_millis(if cfg!(debug_assertions) { 400 } else { 20 }));
    }
}
