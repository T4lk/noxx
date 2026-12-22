//! The floating mini player (Tauri: ui/mini.html + features/mini.js + system.rs `mini_window`).
//!
//! A second GPUI window, frameless, always on top, no taskbar entry (`WindowKind::PopUp` =
//! `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` on Windows), on a see-through background: only the
//! cover and a few floating noxx cards draw anything (translucent raised tiles, no borders),
//! with the main window's pill buttons, accent shape-badge play button and pill seek bar.
//! It reads the same `Entity<AppState>` as the main window, so no IPC.
//!
//! - opened/closed from the playbar button, the "Mini player" shortcut (in-app and
//!   system-wide), or automatically while the main window is minimized / in the tray when
//!   "Show when minimized" is on (and closed again when it comes back);
//! - resizable from every edge and corner, [`MIN_W`]×[`MIN_H`] to [`MAX_W`]×[`MAX_H`]. The
//!   layout follows the size ([`plan`]): a one-line strip when short, the cover beside
//!   the controls, or the cover above them (with the full transport) when tall, with the
//!   next song under them where there is room;
//! - its size and place are kept in `.window-state.json` under `mini` and come back on the
//!   next open while that display is connected. The first time, and whenever the Position
//!   setting changes, it goes to the top-left / top-centre / top-right of the main window's
//!   display (16 px margin), keeping its size;
//! - while the pointer is over it, the corner nearest to it shows a handle to resize from
//!   ([`nearest_corner`]);
//! - a right-click picks how the cover looks ([`MiniCover`]);
//! - drag it anywhere to move it; double-click it (or the hover "Open noxx" button) to
//!   bring noxx back and close it;
//! - the wheel changes the volume; Space plays/pauses, Left/Right seek, Up/Down change the
//!   volume, Esc closes (or cancels a scrub).
//!
//! Closing it never quits noxx (`main.rs` quits when the *main* window closes), and quitting
//! closes it ([`close`] from `on_app_quit`).

use super::cover_sprite as sprite;
use super::expressive::{COOKIE_9, SOFT_BURST};
use super::images::{self, Images};
use super::shapes;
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
const TALL_FROM: f32 = 276.0;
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
/// Gap between the cover and the cards beside it, and between stacked cards.
const GAP: f32 = 10.0;
const CARD_GAP: f32 = 6.0;
/// The narrowest a title may get before something else gives way.
const TITLE_MIN: f32 = 70.0;
/// Smallest turning cover box, beside the cards and above them.
const COVER_MIN: f32 = 72.0;
const TALL_COVER_MIN: f32 = 64.0;
/// Card heights beside the cover: title, progress (+ visualizer), a row of its own for the
/// transport (small / the playbar's), the next song.
const INFO_H: f32 = 50.0;
const SEEK_H: f32 = 22.0;
const PROG_H: f32 = SEEK_H + 8.0;
const VIZ_H: f32 = 18.0;
const ROW_H: f32 = 42.0;
const BIG_H: f32 = 54.0;
const NEXT_H: f32 = 32.0;
/// The same under the cover (tall layout).
const TALL_INFO_H: f32 = 56.0;
const TALL_SEEK_H: f32 = 24.0;
const TALL_PROG_H: f32 = TALL_SEEK_H + 12.0;
const TALL_VIZ_H: f32 = 22.0;
const TALL_TRANSPORT_H: f32 = 58.0;
/// The hover pill ("Open noxx", "Close"): two buttons of this size.
const HOVER_BTN: f32 = 28.0;
const CLUSTER_W: f32 = 2.0 * HOVER_BTN + 6.0;
const CLUSTER_H: f32 = HOVER_BTN + 4.0;
/// Volume per wheel notch / arrow key, seek per arrow key.
const VOLUME_STEP: f32 = 5.0;
const SEEK_STEP_MS: i64 = 5_000;
/// How long the volume readout stays.
const READOUT: Duration = Duration::from_millis(900);
/// Repaint interval while only the progress moves (no cover or visualizer to animate).
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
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
/// The visualizer cover's box: its shapes never reach past it.
const SHAPE_PX: f32 = 104.0;
/// The turning cover is drawn at most this often, whatever the frame-rate setting.
const COVER_EVERY: Duration = Duration::from_millis(15);
/// The corner handle: its grab area, how far the drawn mark sits from the edges and slides.
const CORNER: f32 = 24.0;
const MARK_INSET: f32 = 3.0;
const MARK_SLIDE: f32 = 5.0;
/// How far past the middle the pointer goes before the handle changes corners.
const CORNER_HOLD: f32 = 14.0;
/// The cover menu: one choice's largest width, its height, the line above.
const MENU_ITEM_W: f32 = 84.0;
const MENU_ITEM_H: f32 = 30.0;
const MENU_HEAD_H: f32 = 18.0;
/// Waves of the cookie (mini.html:110 `WAVES = 12`).
const WAVES: f32 = 12.0;
/// Visualizer level easing per 60 Hz rAF frame: up .55, down .18, idle .06 when paused or
/// when no levels came for 400 ms (mini.html:175-180).
const EASE_UP: f32 = 0.55;
const EASE_DOWN: f32 = 0.18;
const IDLE: f32 = 0.06;
const STALE: Duration = Duration::from_millis(400);
/// Visualizer bands (mini.html:153, features/mini.js:64).
const BANDS: usize = 48;
/// Art background before / without a cover (mini.html:36 `.art`, :38 `.wavy`: #2a2a2e).
const ART_BG: [u8; 4] = [0x2E, 0x2A, 0x2A, 0xFF]; // BGRA
/// The cover art is fitted in steps of this many device pixels, so resizing re-fetches it
/// only now and then (the sprites sample it at any size meanwhile).
const ART_STEP: u32 = 64;
/// The floating cards: corner radius and how opaque their raised fill is.
const CARD_RADIUS: f32 = 16.0;
const CARD_A: f32 = 0.9;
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

/// Where the transport goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Controls {
    /// Previous / play / next beside the title.
    Inline,
    /// The same, smaller, with the like button moved down to the seek bar (narrow and short).
    Compact,
    /// Previous / play / next in a card of their own (narrow).
    Row,
    /// Shuffle to repeat in a card of their own.
    Big,
}

/// Everything about a layout that depends on the window size.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Plan {
    pub shape: Shape,
    /// Side of the cover box (logical px): the strip's plain cover, or the record / wavy
    /// cover with its ring.
    pub cover: f32,
    pub controls: Controls,
    /// The like button sits with the title / transport (not at the seek bar).
    pub like: bool,
    /// Elapsed and total time beside the seek bar.
    pub times: bool,
    /// The next song has a card.
    pub next: bool,
}

/// The layout for a `w`×`h` window, with or without a visualizer and a next song.
pub fn plan(w: f32, h: f32, viz: bool, has_next: bool) -> Plan {
    let shape = layout_for(w, h);
    match shape {
        Shape::Strip => {
            // The cover gives way first, so the title keeps [`TITLE_MIN`].
            let ctl = strip_ctl(h);
            let controls_w = 3.0 * ctl + 8.0;
            let room = |like: bool| w - 48.0 - TITLE_MIN - controls_w - if like { ctl + 2.0 } else { 0.0 };
            let side = h - 12.0;
            let like = room(true) >= side;
            Plan { shape, cover: side.min(room(like)), controls: Controls::Inline, like, times: false, next: false }
        }
        Shape::Card => {
            let wide = (h - 2.0 * PAD).min(w * 0.42).clamp(BOX_PX * 0.75, BOX_PX * MAX_K);
            let column = |cover: f32| w - 2.0 * PAD - GAP - cover;
            let shrunk = |want: f32| wide.min(w - 2.0 * PAD - GAP - want).max(COVER_MIN);
            let (controls, cover) = if h >= 196.0 && column(wide) >= 220.0 {
                (Controls::Big, wide)
            } else if column(wide) >= 242.0 {
                (Controls::Inline, wide)
            } else if h >= 172.0 {
                (Controls::Row, shrunk(180.0))
            } else {
                (Controls::Compact, shrunk(190.0))
            };
            let like = controls != Controls::Compact;
            // Two 34 px labels, their gaps and padding, and at least 60 px of seek bar.
            let times = column(cover) >= 168.0 + if like { 0.0 } else { 38.0 };
            let row = match controls {
                Controls::Row => CARD_GAP + ROW_H,
                Controls::Big => CARD_GAP + BIG_H,
                _ => 0.0,
            };
            let stack = INFO_H + CARD_GAP + PROG_H + if viz { VIZ_H } else { 0.0 } + row;
            let next = has_next && stack + CARD_GAP + NEXT_H <= h - 2.0 * PAD;
            Plan { shape, cover, controls, like, times, next }
        }
        Shape::Tall => {
            let chrome = 2.0 * PAD + TALL_INFO_H + TALL_PROG_H + if viz { TALL_VIZ_H } else { 0.0 } + TALL_TRANSPORT_H + 3.0 * CARD_GAP;
            let room = h - chrome;
            // Only once the cover keeps a good size beside it.
            let next = has_next && room - CARD_GAP - NEXT_H >= (w - 48.0).min(200.0);
            let room = room - if next { CARD_GAP + NEXT_H } else { 0.0 };
            let cover = (w - 48.0).min(room).clamp(TALL_COVER_MIN, BOX_PX * MAX_K);
            Plan { shape, cover, controls: Controls::Big, like: true, times: true, next }
        }
    }
}

/// The strip's button size.
fn strip_ctl(h: f32) -> f32 {
    (h * 0.4).clamp(28.0, 34.0)
}

/// The cover style at a layout: the smallest one keeps its rounded square until a style was
/// picked.
pub fn cover_for(shape: Shape, cover: MiniCover, picked: bool) -> MiniCover {
    if shape == Shape::Strip && !picked { MiniCover::Square } else { cover }
}

/// The corner nearest to the pointer at (`x`, `y`) in a `w`×`h` window. The one shown before
/// stays until the pointer is [`CORNER_HOLD`] past the middle, so it doesn't flicker there.
pub fn nearest_corner(last: Option<Edge>, x: f32, y: f32, w: f32, h: f32) -> Edge {
    let side = |v: f32, len: f32, last: Option<i8>| -> i8 {
        let past = v - len / 2.0;
        match last {
            Some(s) if past.abs() < CORNER_HOLD.min(len / 8.0) => s,
            _ if past < 0.0 => -1,
            _ => 1,
        }
    };
    (side(x, w, last.map(|e| e.0)), side(y, h, last.map(|e| e.1)))
}

/// The grab area `(x, y, side)` of a corner's handle. It lies under the buttons, the seek bar
/// and the cover, so where they meet the controls win.
pub fn corner_area(e: Edge, w: f32, h: f32) -> (f32, f32, f32) {
    (if e.0 < 0 { 0.0 } else { w - CORNER }, if e.1 < 0 { 0.0 } else { h - CORNER }, CORNER)
}

/// The cover menu in a `w`×`h` window: the width of one choice, and the whole panel's
/// `(x, y, w, h)`.
pub fn menu_at(w: f32, h: f32) -> (f32, (f32, f32, f32, f32)) {
    let n = MiniCover::ALL.len() as f32;
    let item = ((w - 24.0 - 8.0) / n).min(MENU_ITEM_W);
    let (pw, ph) = (item * n + 8.0, MENU_HEAD_H + MENU_ITEM_H + 12.0);
    (item, ((w - pw) / 2.0, (h - ph) / 2.0, pw, ph))
}

/// How fast the cover turns (0..1) `dt` seconds later: it gets going and runs down smoothly.
fn coast(speed: f32, on: bool, dt: f32) -> f32 {
    let goal = if on { 1.0 } else { 0.0 };
    let v = speed + (goal - speed) * (1.0 - (-dt * if on { 8.0 } else { 5.0 }).exp());
    if (v - goal).abs() < 0.02 { goal } else { v }
}

/// What decides whether the mini player asks for frames.
#[derive(Clone, Copy, Debug)]
struct Moving {
    /// On screen, not minimized.
    shown: bool,
    playing: bool,
    /// Reduced motion or performance mode.
    still: bool,
    strip: bool,
    cover: MiniCover,
    viz: bool,
    /// The cover's speed ([`coast`]).
    speed: f32,
    levels_moving: bool,
}

/// Something drawn moves: the cover (also while it runs down after a pause), the badge, the
/// visualizer until it is flat. Nothing while hidden, paused or, for the cover, held still.
fn frames_wanted(m: Moving) -> bool {
    if !m.shown {
        return false;
    }
    let turning = !m.still && m.cover != MiniCover::Square && (m.playing || m.speed > 0.0);
    let badge = !m.still && !m.strip && m.playing;
    let hears = (m.viz && !m.strip) || (m.cover == MiniCover::Shapes && !m.still);
    turning || badge || (hears && (m.playing || m.levels_moving))
}

/// The visualizer cover's outline ([`shapes::K`] radii, 1 at most): `e` of the way from shape
/// `a` to `b`, turned by `turn`, its edge pushed out by the levels, bass at the top and the
/// same on both sides. `None` = held still.
fn music_shape(a: &[f32], b: &[f32], e: f32, turn: f32, levels: Option<&[f32; BANDS]>) -> Vec<f32> {
    let bass = levels.map_or(0.0, |l| l[..8].iter().sum::<f32>() / 8.0);
    let around = |l: &[f32; BANDS], i: usize| {
        let near = &l[i.saturating_sub(3)..(i + 4).min(BANDS)];
        near.iter().sum::<f32>() / near.len() as f32
    };
    (0..shapes::K)
        .map(|k| {
            let at = -PI + TAU * k as f32 / shapes::K as f32;
            let r = shapes::radius_at(a, b, e, at - turn);
            let push = match levels {
                None => 0.92,
                Some(l) => {
                    let from_top = (at + PI / 2.0).rem_euclid(TAU);
                    let band = from_top.min(TAU - from_top) / PI * (BANDS - 1) as f32;
                    let (i, t) = (band as usize, band.fract());
                    let level = around(l, i.min(BANDS - 1)) * (1.0 - t) + around(l, (i + 1).min(BANDS - 1)) * t;
                    0.82 + 0.08 * bass + 0.1 * level
                }
            };
            (r * push).clamp(0.0, 1.0)
        })
        .collect()
}

/// Where the hover pill floats, `(x, y)`: over the cover (strip, card) or in the top-right
/// corner (tall). It never takes room from the layout, so nothing moves under the pointer.
pub fn cluster_at(p: &Plan, w: f32, h: f32) -> (f32, f32) {
    match p.shape {
        Shape::Strip => (8.0 + (p.cover - CLUSTER_W) / 2.0, (h - CLUSTER_H) / 2.0),
        Shape::Card => (PAD, PAD),
        Shape::Tall => (w - PAD - CLUSTER_W, PAD),
    }
}

/// The volume change for one wheel event: [`VOLUME_STEP`] per notch, up = louder.
/// `per_notch` = how many "lines" the platform reports for a notch.
pub fn wheel_volume(delta: ScrollDelta, per_notch: Option<f32>) -> f32 {
    let pick = |x: f32, y: f32| if x.abs() > y.abs() { x } else { y };
    match delta {
        ScrollDelta::Lines(l) => {
            let v = pick(l.x, l.y);
            match per_notch.filter(|p| *p > 0.0) {
                Some(p) => v / p * VOLUME_STEP,
                None if v == 0.0 => 0.0,
                None => v.signum() * VOLUME_STEP,
            }
        }
        // Trackpads: about 20 px a notch.
        ScrollDelta::Pixels(p) => pick(f32::from(p.x), f32::from(p.y)) / 20.0 * VOLUME_STEP,
    }
}

/// Whether the cover turned far enough from angle `from` to `to` to be worth drawing again:
/// its edge moved by about a third of a device pixel (the wavy cover turns very slowly).
fn cover_moved(mode: MiniCover, from: f32, to: f32, dev: f32) -> bool {
    let r = match mode {
        MiniCover::Square => return false,
        MiniCover::Record => LABEL_PX / 2.0,
        MiniCover::Wavy => WAVY_R,
        // Its clock counts drawn frames.
        MiniCover::Shapes => return from != to,
    };
    let d = (to - from).rem_euclid(TAU);
    d.min(TAU - d) * r * dev >= 0.35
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
    /// An open on its way (windows open async): counts as open; dropping it cancels.
    opening: Option<Task<()>>,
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
    cx.try_global::<MiniGlobal>().is_some_and(|g| g.window.is_some() || g.opening.is_some())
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
    // A phone has one window; a keyboard's shortcut must not ask for a second.
    if cfg!(target_os = "android") || is_open(cx) {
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
    let open = cx.open_window(options, {
        let state = state.clone();
        move |window, cx| cx.new(|cx| MiniPlayer::new(state, pos, window, cx))
    });
    let task = cx.spawn(async move |cx| {
        let opened = open.await;
        cx.update(|cx| {
            global(cx).opening = None;
            match opened {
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
        });
    });
    global(cx).opening = Some(task);
}

/// Closes the mini player (also on quit), keeping its size and place.
pub fn close(cx: &mut App) {
    let g = global(cx);
    g.auto = false;
    g.opening = None;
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
    /// The art at the visualizer cover's size, and what it was made from.
    shaped: Option<(ArtKey, u32, Arc<sprite::Art>)>,
    shown: Option<Sprite>,
    /// Rendered for the next frame (swapped in by the frame loop).
    next: Option<Sprite>,
    job: bool,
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
    /// The corner with the handle and the one it left, which fades out.
    corner: Option<Edge>,
    corner_old: Option<Edge>,
    corner_gen: u64,
    /// The cover menu is open; it stays on screen until its fade is over.
    menu: bool,
    menu_gen: u64,
    menu_shown: bool,
    menu_timer: Task<()>,
    /// The menu's highlighted choice and the one it slides from.
    pick: (usize, usize),
    pick_gen: u64,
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
    plan: Plan,
    shape_gen: u64,
    /// The song on screen, and counters that replay the fades: a new song, play/pause, a
    /// like, the line under the title changing to a readout and back.
    track: Option<SharedString>,
    track_gen: u64,
    playing: bool,
    play_gen: u64,
    liked: bool,
    like_gen: u64,
    readout: u8,
    readout_gen: u64,
    /// The volume readout is showing, until its timer ends.
    volume_shown: bool,
    volume_timer: Task<()>,
    /// Turn of the play badge (0..1), advanced while playing.
    badge: f32,
    /// Cover scale (cover box / 124 px) and display scale of the last render.
    k: f32,
    sf: f32,
    /// Record angle and wave phase (radians), advanced while playing.
    spin: f32,
    phase: f32,
    /// How fast the cover turns: 1 while playing, running down to 0 after a pause.
    speed: f32,
    /// The cover style on screen, and a counter that replays its fade.
    cover: MiniCover,
    cover_gen: u64,
    /// The visualizer cover: its shapes, and the frame it is at.
    morph: shapes::BarMorph,
    picker: shapes::Picker,
    beat: f32,
    last_cover: Instant,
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
        let plan = plan(f32::from(vs.width), f32::from(vs.height), true, false);
        let now = Instant::now();
        let (track, playing, liked, cover) = {
            let s = state.read(cx);
            let cover = cover_for(plan.shape, s.prefs.mini_cover, s.prefs.mini_cover_picked);
            let t = s.player.current.as_ref();
            (t.map(|t| SharedString::from(t.key.clone())), s.player.playing, t.is_some_and(|t| s.is_liked(&t.key)), cover)
        };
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
            corner: None,
            corner_old: None,
            corner_gen: 0,
            menu: false,
            menu_gen: 0,
            menu_shown: false,
            menu_timer: Task::ready(()),
            pick: (0, 0),
            pick_gen: 0,
            _hover_poll: hover_poll,
            hover_bar: false,
            bar_gen: 0,
            seek_drag: None,
            bar: Rc::new(Cell::new(Bounds::default())),
            resize: None,
            resize_to: None,
            resize_job: false,
            plan,
            shape_gen: 0,
            track,
            track_gen: 0,
            playing,
            play_gen: 0,
            liked,
            like_gen: 0,
            readout: 0,
            readout_gen: 0,
            volume_shown: false,
            volume_timer: Task::ready(()),
            badge: 0.0,
            k: 1.0,
            sf: window.scale_factor().max(0.5),
            spin: 0.0,
            phase: 0.0,
            speed: if playing { 1.0 } else { 0.0 },
            cover,
            cover_gen: 0,
            morph: shapes::BarMorph::new(),
            picker: shapes::Picker::new(now.elapsed().as_nanos() as u64 ^ std::process::id() as u64),
            beat: 0.0,
            last_cover: now,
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
        let (w, h) = (f32::from(vs.width), f32::from(vs.height));
        let at = sysw::cursor_in(window).map(|p| (f32::from(p.x), f32::from(p.y))).filter(|(x, y)| *x >= 0.0 && *y >= 0.0 && *x < w && *y < h);
        let on = at.is_some();
        // The corner being dragged keeps its handle, also when the pointer runs ahead.
        let corner = match self.resize.map(|r| r.edge) {
            Some(e) => Some(e).filter(|e| e.0 != 0 && e.1 != 0),
            None if self.menu => None,
            None => at.map(|(x, y)| nearest_corner(self.corner, x, y, w, h)),
        };
        if corner != self.corner {
            self.corner_old = std::mem::replace(&mut self.corner, corner);
            self.corner_gen += 1;
            cx.notify();
        }
        if on != self.hover_win {
            self.hover_win = on;
            self.hover_win_gen += 1;
            self.hover_win_at = Instant::now();
            if !on {
                self.close_menu(cx);
                // No element gets a "left" event when the pointer leaves the window.
                self.hover = None;
                if std::mem::take(&mut self.hover_disc) {
                    self.hint_gen += 1;
                }
                if std::mem::take(&mut self.hover_bar) && self.seek_drag.is_none() {
                    self.bar_gen += 1;
                }
            }
            cx.notify();
        } else if !on && self.hover_win_gen > 0 && self.hover_win_at.elapsed() < Duration::from_millis(300) {
            cx.notify();
        }
    }

    /// The hover buttons are on screen: shown, or still fading out.
    fn hover_buttons(&self) -> bool {
        self.hover_win || (self.hover_win_gen > 0 && self.hover_win_at.elapsed() < Duration::from_millis(motion::FADE_MS + 20))
    }

    // ---------------------------------------------- the cover menu

    fn toggle_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu {
            return self.close_menu(cx);
        }
        let now = MiniCover::ALL.iter().position(|(v, _)| *v == self.cover).unwrap_or(0);
        self.pick = (now, now);
        self.pick_gen = 0;
        self.menu = true;
        self.menu_shown = true;
        self.menu_gen += 1;
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if !self.menu {
            return;
        }
        self.menu = false;
        self.menu_gen += 1;
        self.menu_timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(motion::MENU_MS + 20)).await;
            let _ = this.update(cx, |this, cx| {
                this.menu_shown = this.menu;
                cx.notify();
            });
        });
        cx.notify();
    }

    fn pick_cover(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.pick.1 != i {
            self.pick = (self.pick.1, i);
            self.pick_gen += 1;
        }
        let v = MiniCover::ALL[i].0;
        self.state.update(cx, |s, cx| s.update_prefs(cx, |p| (p.mini_cover, p.mini_cover_picked) = (v, true)));
        cx.notify();
    }

    /// The choices over the mini player; a click beside them closes it.
    fn cover_menu(&mut self, w: f32, h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.menu_shown {
            return None;
        }
        let open = self.menu;
        let (item, (x, y, pw, ph)) = menu_at(w, h);
        let (from, to) = self.pick;
        let left = move |i: usize| 4.0 + i as f32 * item;
        let thumb = div().absolute().top_0().h(px(MENU_ITEM_H)).w(px(item)).rounded(rad(MENU_ITEM_H / 2.0)).bg(c(ACCENT));
        let thumb: AnyElement = if self.pick_gen == 0 {
            thumb.left(px(left(to))).into_any_element()
        } else {
            thumb
                .with_animation(("mini-menu-thumb", self.pick_gen), motion::anim(motion::FADE_MS), move |d, t| d.left(px(left(from) + (left(to) - left(from)) * t)))
                .into_any_element()
        };
        let clear = c(TEXT).opacity(0.0);
        let mut row = div().relative().flex().px(px(4.0)).child(thumb);
        for (i, (_, label)) in MiniCover::ALL.iter().enumerate() {
            let on = i == to;
            let hover = if on { clear } else { c(TEXT).opacity(0.08) };
            let press = if on { clear } else { c(TEXT).opacity(0.14) };
            row = row.child(
                self.surface(&format!("mini-cover-{i}"), clear, hover, press, MENU_ITEM_H / 2.0, cx)
                    .w(px(item))
                    .h(px(MENU_ITEM_H))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if on { c(ON_ACCENT) } else { c(TEXT) })
                    .child(*label)
                    .when(open, |d| d.on_click(cx.listener(move |this, _, _, cx| this.pick_cover(i, cx)))),
            );
        }
        let panel = div()
            .id("mini-menu")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(pw))
            .h(px(ph))
            .py(px(6.0))
            .rounded(rad(CARD_RADIUS))
            .bg(solid(RAISED))
            .flex()
            .flex_col()
            .occlude()
            .child(div().h(px(MENU_HEAD_H)).px(px(12.0)).text_size(px(11.0)).text_color(c(DIM)).child("Cover"))
            .child(row);
        let under = div().id("mini-menu-under").absolute().top_0().left_0().size_full().when(open, |d| {
            d.occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_menu(cx);
                }),
            )
        });
        Some(
            under
                .child(panel)
                .with_animation(("mini-menu-fade", self.menu_gen), motion::anim(motion::MENU_MS), move |d, t| d.opacity(if open { t } else { 1.0 - t }))
                .into_any_element(),
        )
    }

    // ---------------------------------------------- the corner handle

    /// The mark in corner `e`: a short arc along the rounded corner, light on dark so it reads
    /// over any cover.
    fn corner_mark(&self, e: Edge, on: bool) -> AnyElement {
        let r = f32::from(rad(CARD_RADIUS)).clamp(6.0, CORNER - 2.0 * MARK_INSET - 2.0);
        let (line, under) = (c(TEXT), solid(RAISED));
        let mark = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                let far = |v: f32, len: f32, s: i8| if s < 0 { v + MARK_INSET + r } else { v + len - MARK_INSET - r };
                let x = far(f32::from(b.origin.x), CORNER, e.0);
                let y = far(f32::from(b.origin.y), CORNER, e.1);
                let mid = (e.1 as f32).atan2(e.0 as f32);
                for (width, color) in [(5.5, under), (2.5, line)] {
                    let mut p = stroke(width);
                    for i in 0..=12 {
                        let a = mid + (i as f32 / 12.0 - 0.5) * PI / 2.0;
                        let at = point(px(x + r * a.cos()), px(y + r * a.sin()));
                        if i == 0 { p.move_to(at) } else { p.line_to(at) }
                    }
                    if let Ok(path) = p.build() {
                        window.paint_path(path, color);
                    }
                }
            },
        )
        .size_full();
        div()
            .absolute()
            .size(px(CORNER))
            .child(mark)
            .with_animation((if on { "mini-corner-in" } else { "mini-corner-out" }, self.corner_gen), motion::anim(motion::FADE_MS), move |d, t| {
                let t = if on { t } else { 1.0 - t };
                let inset = px(MARK_SLIDE * (1.0 - t));
                let d = if e.0 < 0 { d.left(inset) } else { d.right(inset) };
                let d = if e.1 < 0 { d.top(inset) } else { d.bottom(inset) };
                d.opacity(t)
            })
            .into_any_element()
    }

    fn corner_marks(&self) -> Vec<AnyElement> {
        let mut v = Vec::new();
        v.extend(self.corner_old.map(|e| self.corner_mark(e, false)));
        v.extend(self.corner.map(|e| self.corner_mark(e, true)));
        v
    }

    fn corner_grip(&self, w: f32, h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.corner?;
        let (x, y, side) = corner_area(e, w, h);
        Some(self.grip("mini-corner", e, cx).left(px(x)).top(px(y)).size(px(side)).into_any_element())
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
    /// soft burst), lighter on hover, deeper while pressed. It turns with the frame loop (not
    /// an endless animation of its own), so a paused mini player draws nothing.
    fn play_btn(&mut self, size: f32, cx: &mut Context<Self>) -> AnyElement {
        const KEY: &str = "mini-play";
        let playing = self.playing;
        let fillc = if self.pressed.as_deref() == Some(KEY) {
            c(ACCENT_PRESS)
        } else if self.hover.as_deref() == Some(KEY) {
            c(ACCENT_HOVER)
        } else {
            c(ACCENT)
        };
        let glyph = if playing { IconName::Pause } else { IconName::Play };
        let at = if motion::shapes_move() { self.badge } else { 0.0 };
        let shape = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                let r = f32::from(b.size.width) / 2.0;
                let e = shapes::ease(0.5 - 0.5 * (at * TAU * 2.0).cos());
                let (a, z) = (&shapes::PROFILES[COOKIE_9], &shapes::PROFILES[SOFT_BURST]);
                let pts = shapes::outline(a, z, e, f32::from(b.origin.x) + r, f32::from(b.origin.y) + r, r, at * TAU, 120);
                let mut p = PathBuilder::fill();
                for (i, (x, y)) in pts.iter().enumerate() {
                    if i == 0 {
                        p.move_to(point(px(*x), px(*y)));
                    } else {
                        p.line_to(point(px(*x), px(*y)));
                    }
                }
                p.close();
                if let Ok(path) = p.build() {
                    window.paint_path(path, fillc);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let icon = svg().path(glyph.path()).size(px(size * 0.4)).flex_none().text_color(c(ON_ACCENT));
        let icon = fade_in(div().child(icon), "mini-play-glyph", self.play_gen);
        let clear = c(ACCENT).opacity(0.0);
        self.surface(KEY, clear, clear, clear, size / 2.0, cx)
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip(tip(if playing { "Pause (Space)" } else { "Play (Space)" }))
            .child(shape)
            .child(icon)
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_play(cx))))
            .into_any_element()
    }

    fn like_btn(&mut self, size: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.track.as_ref()?;
        let (liked, gen_) = (self.liked, self.like_gen);
        let filled = || {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(svg().path(crate::assets::HEART_FILL).size(px((size * 0.47).round())).text_color(c(ACCENT)))
        };
        let el = self
            .icon_btn("mini-like", IconName::Heart, size, cx)
            // The filled heart in the accent, like the playbar's, fading in and out.
            .when(liked && gen_ == 0, |d| d.child(filled()))
            .when(gen_ > 0, |d| {
                d.child(filled().with_animation(("mini-liked", gen_), motion::anim(motion::COLOR_MS), move |d, t| d.opacity(if liked { t } else { 1.0 - t })))
            })
            .tooltip(tip(if liked { "Remove from likes" } else { "Add to likes" }))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.like_current(cx))));
        Some(el.into_any_element())
    }

    /// Previous / next: dimmed with nothing to skip.
    fn skip_btn(&mut self, next: bool, size: f32, cx: &mut Context<Self>) -> AnyElement {
        let (key, glyph, label) = if next { ("mini-next", IconName::SkipForward, "Next") } else { ("mini-prev", IconName::SkipBack, "Previous") };
        let has = self.track.is_some();
        self.icon_btn(key, glyph, size, cx)
            .when(!has, |d| d.opacity(0.4))
            .tooltip(tip(label))
            .on_click(cx.listener(move |this, _, _, cx| this.state.update(cx, |s, cx| if next { s.next(cx) } else { s.prev(cx) })))
            .into_any_element()
    }

    /// Previous, play, next.
    fn skips(&mut self, size: f32, cx: &mut Context<Self>) -> Div {
        let prev = self.skip_btn(false, size, cx);
        let play = self.play_btn(size + 4.0, cx);
        let next = self.skip_btn(true, size, cx);
        div().flex().flex_none().items_center().gap(px(1.0)).child(prev).child(play).child(next)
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
        let prev = self.skip_btn(false, size, cx);
        let play = self.play_btn(play, cx);
        let next = self.skip_btn(true, size, cx);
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

    /// "Open noxx" and "Close" in a floating pill, shown while the pointer is over the
    /// window (fading in and out).
    fn hover_cluster(&mut self, at: (f32, f32), cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.hover_buttons() {
            return None;
        }
        let open = self
            .icon_btn("mini-open", IconName::ExternalLink, HOVER_BTN, cx)
            .tooltip(tip("Open noxx"))
            .on_click(|_, _, cx| cx.defer(focus_main));
        let close_b = self
            .icon_btn("mini-close", IconName::X, HOVER_BTN, cx)
            .tooltip(tip("Close mini player (Esc)"))
            .on_click(|_, _, cx| cx.defer(close));
        let on = self.hover_win;
        let row = div()
            .absolute()
            .left(px(at.0))
            .top(px(at.1))
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(rad(CLUSTER_H / 2.0))
            .bg(solid(RAISED))
            .child(open)
            .child(close_b);
        Some(
            row.with_animation(("mini-hover-btns", self.hover_win_gen), motion::anim(motion::FADE_MS), move |d, t| {
                d.opacity(if on { t } else { 1.0 - t })
            })
            .into_any_element(),
        )
    }

    /// The next song, to play now with a click.
    fn next_card(&mut self, title: String, cx: &mut Context<Self>) -> AnyElement {
        let bg = solid(RAISED).opacity(CARD_A);
        let line = div()
            .relative()
            .min_w_0()
            .flex_1()
            .truncate()
            .text_size(px(11.5))
            .text_color(c(DIM))
            .child(title);
        let row = div()
            .size_full()
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(svg().path(IconName::ListMusic.path()).size(px(14.0)).flex_none().text_color(c(MUTE)))
            .child(line);
        self.surface("mini-next-up", bg, solid(HOVER), solid(HIGHEST), CARD_RADIUS, cx)
            .w_full()
            .h(px(NEXT_H))
            .cursor_pointer()
            .tooltip(tip("Play next song now"))
            .child(fade_in(row.absolute().top_0().left_0(), "mini-next-song", self.track_gen))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.play_upcoming(0, cx))))
            .into_any_element()
    }

    /// Title over artist (or the readout), truncated, the full text on hover.
    fn meta(&self, title: &str, sub: &str, size: f32, center: bool) -> AnyElement {
        let line = |d: Div| if center { d.flex().justify_center() } else { d };
        let full = SharedString::from(format!("{title}\n{sub}"));
        let title = div()
            .min_w_0()
            .truncate()
            .text_size(px(size))
            .line_height(px(size * 1.3))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(TEXT))
            .child(one_line(title));
        let sub = div().min_w_0().truncate().text_size(px(size * 0.84)).line_height(px(size * 1.1)).text_color(c(DIM)).child(one_line(sub));
        let body = div()
            .id("mini-meta")
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .tooltip(tip(full))
            .child(line(div().max_w_full()).child(title))
            .child(fade_in(line(div().max_w_full()).child(sub), "mini-sub", self.readout_gen));
        div().min_w_0().flex_1().child(fade_in(div().w_full().child(body), "mini-title", self.track_gen)).into_any_element()
    }

    // ---------------------------------------------- volume

    fn change_volume(&mut self, by: f32, cx: &mut Context<Self>) {
        if by == 0.0 {
            return;
        }
        self.state.update(cx, |s, cx| s.set_volume(s.player.volume + by, cx));
        self.volume_shown = true;
        self.volume_timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(READOUT).await;
            let _ = this.update(cx, |this, cx| {
                this.volume_shown = false;
                cx.notify();
            });
        });
        cx.notify();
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
        let has = self.dur_ms(cx) > 0;
        let (knob, dots) = {
            let s = self.state.read(cx);
            (s.prefs.progress_knob, s.prefs.progress_bg)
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
                    if this.dur_ms(cx) == 0 {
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

    /// Whether something drawn moves ([`frames_wanted`]). A strip with a still cover only has
    /// the seek bar, which is repainted a few times a second instead.
    fn wants_frames(&self, window: &Window, cx: &App) -> bool {
        let s = self.state.read(cx);
        let p = &s.prefs;
        frames_wanted(Moving {
            shown: shown_on_screen(window),
            playing: s.player.playing,
            still: p.reduce_motion || p.perf_mode,
            strip: self.plan.shape == Shape::Strip,
            cover: self.cover,
            viz: p.mini_viz != MiniViz::Off,
            speed: self.speed,
            levels_moving: self.levels_moving,
        })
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
            // The last frame, where everything came to rest.
            cx.notify();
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
        let (playing, loading, viz, still) = {
            let s = self.state.read(cx);
            (s.player.playing, s.player.loading, s.prefs.mini_viz, s.prefs.reduce_motion || s.prefs.perf_mode)
        };
        self.speed = if still { 0.0 } else { coast(self.speed, playing, dt) };
        self.spin = turned(self.spin, self.speed, dt, TAU / RECORD_TURN_S);
        self.phase = turned(self.phase, self.speed, dt, WAVE_SPEED);
        let shaped = self.cover == MiniCover::Shapes && !still;
        if shaped {
            self.morph.advance(dt * 1000.0 * self.speed, &mut self.picker);
        }
        if playing && !still {
            if motion::shapes_move() {
                self.badge = (self.badge + dt * 1000.0 / motion::scaled(16_000) as f32).fract();
            }
        }
        // Levels: new targets and a step toward them every frame.
        if viz != MiniViz::Off || shaped {
            if playing && !loading {
                let levels = self.state.read(cx).backend().levels();
                if levels.len() == BANDS {
                    self.target.copy_from_slice(&levels);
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
        if self.cover != MiniCover::Square && !still && now - self.last_cover >= COVER_EVERY && (self.speed > 0.0 || (shaped && self.levels_moving)) {
            self.last_cover = now;
            let ahead = interval.max(COVER_EVERY).as_secs_f32();
            let mode = self.cover;
            self.beat = (self.beat + 1.0) % 1e6;
            let at = match mode {
                MiniCover::Record => turned(self.spin, self.speed, ahead, TAU / RECORD_TURN_S),
                MiniCover::Wavy => turned(self.phase, self.speed, ahead, WAVE_SPEED),
                MiniCover::Square | MiniCover::Shapes => self.beat,
            };
            let dev = self.k * self.sf;
            if self.covers.shown.as_ref().is_none_or(|s| cover_moved(mode, s.at, at, dev)) {
                self.render_cover(at, cx);
            }
        }
        cx.notify();
        true
    }

    // ---------------------------------------------- cover art, sprites and frost

    /// The art the cover is made from: `want` once prepared; meanwhile the same cover at
    /// its previous size, or the #2a2a2e fill (as the Tauri `background` shows while the
    /// image loads).
    fn sync_art(&mut self, want: &ArtKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.covers.art.as_ref().is_some_and(|(k, _)| k == want) {
            return;
        }
        let solid_art = |n: u32| Arc::new(ART_BG.repeat((n * n) as usize));
        let Some(url) = want.url.clone() else {
            self.covers.art = Some((ArtKey::fill(), solid_art(4)));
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
                        let task = cx.background_executor().spawn(async move { cover_fit(w, h, &bytes, n) });
                        cx.spawn(async move |this, cx| {
                            let art = task.await;
                            let _ = this.update(cx, |this, cx| {
                                if this.covers.loading.as_ref() != Some(&key) {
                                    return;
                                }
                                this.covers.loading = None;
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
        let mode = self.cover;
        let (Some((_, art)), Some(key)) = (self.covers.art.clone(), self.sprite_key(mode)) else { return };
        if self.covers.job {
            return;
        }
        self.covers.job = true;
        let k = key.clone();
        let still = {
            let p = &self.state.read(cx).prefs;
            p.reduce_motion || p.perf_mode
        };
        let (a, b) = self.morph.profiles();
        let outline = if mode == MiniCover::Shapes { music_shape(a, b, self.morph.e(), self.phase, (!still).then_some(&self.levels)) } else { Vec::new() };
        let shaped = self.covers.shaped.clone();
        let task = cx.background_executor().spawn(async move {
            let dev = k.k * k.sf;
            let (n, px) = match k.mode {
                MiniCover::Square => return (0, Vec::new(), shaped),
                MiniCover::Shapes => {
                    let n = (SHAPE_PX * dev).round().max(1.0) as u32;
                    let ready = shaped.filter(|(a, side, _)| *a == k.art && *side == n);
                    let ready = ready.or_else(|| Some((k.art.clone(), n, Arc::new(sprite::Art::from_bgra(k.art.n, k.art.n, &art, n)?))));
                    let px = raster_shape(ready.as_ref().map(|r| &*r.2), n, dev, &outline);
                    return (n, px, ready);
                }
                MiniCover::Record => {
                    let n = (LABEL_PX * dev).round().max(1.0) as u32;
                    (n, raster_label(&art, k.art.n, n, at))
                }
                MiniCover::Wavy => {
                    let nb = (WAVY_PX * dev).round().max(1.0) as u32;
                    raster_wavy(&art, k.art.n, nb, dev, at)
                }
            };
            (n, px, shaped)
        });
        cx.spawn(async move |this, cx| {
            let (n, px, shaped) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.covers.job = false;
                this.covers.shaped = shaped;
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
    /// or pauses, hovering shows the hint. In the strip (`bare`) it is part of the drag area,
    /// under the hover pill. The rounded square has no ring.
    fn turning_cover(&mut self, bx: f32, mode: MiniCover, frac: f32, art: Option<&str>, bare: bool, cx: &mut Context<Self>) -> AnyElement {
        let has_art = art.is_some();
        let k = self.k;
        let playing = self.playing;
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
                MiniCover::Square => {}
                MiniCover::Record | MiniCover::Shapes => paint_ring(&outline(x, y, 58.0 * k, 0.0, 0.0), frac, 7.0 * k, line, accent, faint, window),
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
            MiniCover::Square => flat_cover(art, bx),
            // The art in the app's shapes, their edge moving with the music.
            MiniCover::Shapes => div()
                .relative()
                .size(px(SHAPE_PX * k))
                .flex()
                .items_center()
                .justify_center()
                .child(sprite_el(SHAPE_PX * k))
                .when(!has_art, |d| d.child(svg().path(IconName::Music.path()).size(px((SHAPE_PX * k * 0.36).round())).text_color(c(MUTE))))
                .into_any_element(),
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
            MiniCover::Wavy => div()
                .relative()
                .size(px(WAVY_PX * k))
                .flex()
                .items_center()
                .justify_center()
                .child(sprite_el(WAVY_PX * k))
                // No cover: the note, as on the strip's tile.
                .when(!has_art, |d| d.child(svg().path(IconName::Music.path()).size(px((WAVY_PX * k * 0.36).round())).text_color(c(MUTE))))
                .into_any_element(),
        };
        if bare {
            return div().relative().size(px(bx)).flex_none().flex().items_center().justify_center().child(ring).child(cover).into_any_element();
        }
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
            .tooltip(tip("Play / pause (Space)"))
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

/// A floating card: the raised tile, translucent, rounded, no border.
fn card() -> Div {
    div().rounded(rad(CARD_RADIUS)).bg(solid(RAISED).opacity(CARD_A))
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

/// Text kept on one line (titles from the web may carry line breaks).
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

/// `el` fading in each time `gen_` changes (not at 0: nothing changed yet).
fn fade_in(el: Div, id: &'static str, gen_: u64) -> AnyElement {
    if gen_ == 0 {
        return el.into_any_element();
    }
    el.with_animation((id, gen_), motion::anim(motion::FADE_MS), |d, t| d.opacity(t)).into_any_element()
}

/// Visible and not minimized.
fn shown_on_screen(window: &Window) -> bool {
    match sysw::hwnd_of(window) {
        Some(h) => sysw::is_visible(h) && !sysw::is_minimized(h),
        None => window.is_visible(),
    }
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
        let (playing, now_ms, dur_ms, title, artist, art, track, liked, (cover_pref, picked), viz, volume, next, still) = {
            let s = self.state.read(cx);
            let p = &s.player;
            let (title, artist, art) = match &p.current {
                Some(t) => (t.title.clone(), t.artist.clone(), t.artwork.clone()),
                None => ("Nothing playing".to_string(), "noxx".to_string(), None),
            };
            let track = p.current.as_ref().map(|t| SharedString::from(t.key.clone()));
            let liked = p.current.as_ref().is_some_and(|t| s.is_liked(&t.key));
            let next = track.is_some().then(|| p.upcoming(1).into_iter().next()).flatten();
            let next = next.map(|t| format!("Next: {} - {}", one_line(&t.title), one_line(&t.artist)));
            (p.playing, p.position_now(), self.dur_ms(cx), title, artist, art, track, liked, (s.prefs.mini_cover, s.prefs.mini_cover_picked), s.prefs.mini_viz, p.volume, next, s.prefs.reduce_motion || s.prefs.perf_mode)
        };
        // What changed since the last frame replays its fade.
        if track != self.track {
            self.track = track;
            self.track_gen += 1;
            self.liked = liked;
            self.like_gen = 0;
            // A scrub of the previous song must not seek this one.
            self.seek_drag = None;
        }
        if playing != self.playing {
            self.playing = playing;
            self.play_gen += 1;
        }
        if liked != self.liked {
            self.liked = liked;
            self.like_gen += 1;
        }
        let has = self.track.is_some();
        let plan = plan(vw, vh, viz != MiniViz::Off, next.is_some());
        let shape = plan.shape;
        if (shape, plan.controls, plan.next) != (self.plan.shape, self.plan.controls, self.plan.next) {
            self.shape_gen += 1;
        }
        self.plan = plan;
        let cover_mode = cover_for(shape, cover_pref, picked);
        if cover_mode != self.cover {
            self.cover = cover_mode;
            self.cover_gen += 1;
            self.covers.next = None;
            let to = MiniCover::ALL.iter().position(|(v, _)| *v == cover_mode).unwrap_or(0);
            if self.menu && self.pick.1 != to {
                self.pick = (self.pick.1, to);
                self.pick_gen += 1;
            }
        }
        let art_gen = self.track_gen + self.cover_gen;
        let sf = window.scale_factor().max(0.5);
        self.sf = sf;
        let bx = plan.cover;
        self.k = bx / BOX_PX;
        let frac = if dur_ms > 0 { (now_ms as f32 / dur_ms as f32).clamp(0.0, 1.0) } else { 0.0 };
        let frac = self.seek_drag.unwrap_or(frac);
        let shown_ms = self.seek_drag.map(|f| (f * dur_ms as f32) as u64).unwrap_or(now_ms);
        // The line under the title doubles as the volume and (without time labels) scrub readout.
        let scrubbing = has && !plan.times && (self.seek_drag.is_some() || self.hover_bar);
        let (readout, sub) = if self.volume_shown {
            (1, if volume < 0.5 { "Muted".to_string() } else { format!("Volume {volume:.0}%") })
        } else if scrubbing {
            (2, format!("{} / {}", fmt_time(shown_ms), fmt_time(dur_ms)))
        } else {
            (0, artist)
        };
        if readout != self.readout {
            self.readout = readout;
            self.readout_gen += 1;
        }

        // ---------------------------------------------- art and the cover sprite
        if still {
            // Held still: one frame of the plain shape.
            self.beat = -1.0;
        }
        if cover_mode != MiniCover::Square {
            let side = if cover_mode == MiniCover::Shapes { SHAPE_PX } else { WAVY_PX };
            let want = ArtKey { url: art.clone(), n: art_size(side * self.k * sf) };
            self.sync_art(&want, window, cx);
            let at_now = match cover_mode {
                MiniCover::Square | MiniCover::Shapes => self.beat,
                MiniCover::Record => self.spin,
                MiniCover::Wavy => self.phase,
            };
            let stale = match (&self.covers.shown, self.sprite_key(cover_mode)) {
                (Some(s), Some(k)) => s.key != k || ((still || !self.looping) && s.at != at_now),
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
        let flow = self.phase;
        let accent = c(ACCENT);
        let viz_el = |row: f32| -> Option<Div> {
            (viz != MiniViz::Off).then(|| {
                let wave = canvas(|_, _, _| (), move |b, _, window, _| paint_viz(b, viz, &lv, flow, frac, accent, window))
                    .flex_1()
                    .min_w_0()
                    .h(px(row - 2.0));
                div().w_full().h(px(row)).flex().items_center().child(wave)
            })
        };
        // Times (when they fit), seek bar, and the like button when it has no other place.
        let time_row = |seek: AnyElement, like: Option<AnyElement>| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .when(plan.times, |d| d.child(time_label(shown_ms, has)))
                .child(seek)
                .when(plan.times, |d| d.child(time_label(dur_ms, dur_ms > 0)))
                .children(like)
        };

        // ---------------------------------------------- the layouts
        let content: AnyElement = match shape {
            Shape::Strip => {
                let ctl = strip_ctl(vh);
                let skips = self.skips(ctl, cx).gap(px(2.0));
                let like = if plan.like { self.like_btn(ctl, cx) } else { None };
                let seek = self.seek_bar(SEEK_H, 4.0, frac, cx);
                let cover = self.turning_cover(bx, cover_mode, frac, art.as_deref(), true, cx);
                let cover = fade_in(div().child(cover), "mini-flat-cover", art_gen);
                div()
                    .size_full()
                    .py(px(6.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_none().size(px(bx)).child(cover))
                    .child(
                        card()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pl(px(12.0))
                            .pr(px(6.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().min_w_0().flex_1().flex().flex_col().gap(px(1.0)).child(self.meta(&title, &sub, 13.5, false)).child(seek))
                            .child(div().flex().flex_none().items_center().gap(px(2.0)).child(skips).children(like)),
                    )
                    .into_any_element()
            }
            Shape::Card => {
                let cover = self.turning_cover(bx, cover_mode, frac, art.as_deref(), false, cx);
                let cover = fade_in(div().child(cover), "mini-cover-art", art_gen);
                let compact = plan.controls == Controls::Compact;
                let like = self.like_btn(30.0, cx);
                let (info_like, seek_like) = if compact { (None, like) } else { (like, None) };
                let inline = match plan.controls {
                    Controls::Inline => Some(self.skips(30.0, cx)),
                    Controls::Compact => Some(self.skips(28.0, cx)),
                    Controls::Row | Controls::Big => None,
                };
                let row = match plan.controls {
                    Controls::Row => Some(card().h(px(ROW_H)).flex().items_center().justify_center().child(self.skips(30.0, cx).gap(px(8.0)))),
                    Controls::Big => Some(card().h(px(BIG_H)).flex().items_center().justify_center().child(self.transport(32.0, 42.0, cx))),
                    Controls::Inline | Controls::Compact => None,
                };
                let seek = self.seek_bar(SEEK_H, 4.0, frac, cx);
                let next_card = next.filter(|_| plan.next).map(|t| self.next_card(t, cx));
                let title_size = if plan.controls == Controls::Big { 16.0 } else { 14.5 };
                let info = card()
                    .h(px(INFO_H))
                    .pl(px(12.0))
                    .pr(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(div().flex_1().min_w_0().flex().mr(px(4.0)).child(self.meta(&title, &sub, title_size, false)))
                    .children(inline)
                    .children(info_like);
                let progress = card()
                    .h(px(PROG_H + if viz != MiniViz::Off { VIZ_H } else { 0.0 }))
                    .px(px(12.0))
                    .py(px(4.0))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .children(viz_el(VIZ_H))
                    .child(time_row(seek, seek_like));
                div()
                    .size_full()
                    .p(px(PAD))
                    .flex()
                    .items_center()
                    .gap(px(GAP))
                    .child(div().flex_none().size(px(bx)).child(cover))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(CARD_GAP))
                            .child(info)
                            .child(progress)
                            .children(row)
                            .children(next_card),
                    )
                    .into_any_element()
            }
            Shape::Tall => {
                let cover = self.turning_cover(bx, cover_mode, frac, art.as_deref(), false, cx);
                let cover = fade_in(div().child(cover), "mini-cover-art", art_gen);
                let like = self.like_btn(32.0, cx);
                let like_room = like.is_some();
                let seek = self.seek_bar(TALL_SEEK_H, 5.0, frac, cx);
                let transport = self.transport(36.0, 46.0, cx);
                let next_card = next.filter(|_| plan.next).map(|t| self.next_card(t, cx));
                let info = card()
                    .w_full()
                    .h(px(TALL_INFO_H))
                    .p(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .when(like_room, |d| d.child(div().size(px(32.0)).flex_none()))
                    .child(self.meta(&title, &sub, 16.0, true))
                    .children(like);
                let progress = card()
                    .w_full()
                    .h(px(TALL_PROG_H + if viz != MiniViz::Off { TALL_VIZ_H } else { 0.0 }))
                    .px(px(12.0))
                    .py(px(6.0))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.0))
                    .children(viz_el(TALL_VIZ_H - 2.0))
                    .child(time_row(seek, None));
                div()
                    .size_full()
                    .p(px(PAD))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(CARD_GAP))
                    .child(div().flex_1().min_h_0().w_full().flex().items_center().justify_center().child(div().flex_none().size(px(bx)).child(cover)))
                    .child(info)
                    .child(progress)
                    .child(card().w_full().h(px(TALL_TRANSPORT_H)).flex().items_center().justify_center().child(transport))
                    .children(next_card)
                    .into_any_element()
            }
        };
        // Opening and a new layout fade in.
        let fresh = self.shape_gen == 0;
        let content = div()
            .size_full()
            .child(content)
            .with_animation(("mini-shape", self.shape_gen), motion::anim(motion::FADE_MS), move |d, t| d.opacity(if fresh { t } else { 0.4 + 0.6 * t }));
        let floating = self.hover_cluster(cluster_at(&plan, vw, vh), cx);

        // The whole window is a drag area under the controls; a double-click brings noxx back.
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
        // Window-wide pointer events. Element listeners would miss a release or a wheel turn
        // over a button, the seek bar or a grip: they occlude everything under them.
        let view = cx.entity().downgrade();
        let pointer = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                // A right-click anywhere opens the cover menu, instead of Windows' own menu.
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && ev.button == MouseButton::Right {
                        cx.stop_propagation();
                        let _ = v.update(cx, |this, cx| this.toggle_menu(cx));
                    }
                });
                window.on_mouse_event(|ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && ev.button == MouseButton::Right {
                        cx.stop_propagation();
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || ev.button != MouseButton::Left {
                        return;
                    }
                    let _ = v.update(cx, |this, cx| {
                        if this.pressed.take().is_some() | this.resize.take().is_some() {
                            cx.notify();
                        }
                        this.end_seek(cx);
                    });
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &ScrollEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    let horizontal = matches!(ev.delta, ScrollDelta::Lines(l) if l.x.abs() > l.y.abs());
                    let by = wheel_volume(ev.delta, sysw::wheel_lines_per_notch(horizontal));
                    let _ = v.update(cx, |this, cx| this.change_volume(by, cx));
                });
                // A drag (seek or edge) follows the pointer anywhere, also off the window.
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let _ = v.update(cx, |this, cx| {
                        if this.resize.is_none() && this.seek_drag.is_none() {
                            return;
                        }
                        // A move with the button up: the release got lost, end the drag.
                        if ev.pressed_button != Some(MouseButton::Left) {
                            this.resize = None;
                            this.end_seek(cx);
                        } else if this.resize.is_some() {
                            this.resize_step(cx);
                        } else if let Some(f) = this.seek_frac_at(ev.position.x) {
                            this.seek_drag = Some(f);
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .size_0();
        let grips = self.grips(cx);
        let (corner, marks) = (self.corner_grip(vw, vh, cx), self.corner_marks());
        let menu = self.cover_menu(vw, vh, cx);

        self.ensure_loop(window, cx);
        // Without a frame loop only the progress moves: a few repaints a second do.
        if playing && !self.looping && shown_on_screen(window) {
            motion::request_tick_in(PROGRESS_EVERY, window, cx);
        }

        div()
            .image_cache(self.images.clone())
            .id("mini-root")
            .track_focus(&self.focus)
            .key_context("NoxxMini")
            .relative()
            .size_full()
            .font_family(INTER_FAMILY)
            .text_color(c(TEXT))
            .text_size(px(13.0))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.modifiers.modified() {
                    return;
                }
                match ev.keystroke.key.as_str() {
                    "space" if !ev.is_held => this.state.update(cx, |s, cx| s.toggle_play(cx)),
                    "space" => {}
                    "left" => this.state.update(cx, |s, cx| s.seek_by(-SEEK_STEP_MS, cx)),
                    "right" => this.state.update(cx, |s, cx| s.seek_by(SEEK_STEP_MS, cx)),
                    "up" => this.change_volume(VOLUME_STEP, cx),
                    "down" => this.change_volume(-VOLUME_STEP, cx),
                    "escape" if this.seek_drag.take().is_some() => {
                        this.bar_gen += 1;
                        cx.notify();
                    }
                    "escape" if this.menu => this.close_menu(cx),
                    "escape" => cx.defer(close),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(drag)
            .children(corner)
            .child(content)
            .children(floating)
            .children(marks)
            .children(menu)
            .child(pointer)
            .children(grips)
    }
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

/// How many bars or dot columns of at least `pitch` px fit in `w`, the whole-pixel step
/// between them and the space left on each side.
fn columns(w: f32, pitch: f32) -> (usize, f32, f32) {
    let n = ((w / pitch) as usize).clamp(1, BANDS);
    let step = (w / n as f32).floor().max(1.0);
    (n, step, ((w - step * n as f32) / 2.0).floor())
}

/// The loudest band under column `i` of `n`.
fn column_level(levels: &[f32], i: usize, n: usize) -> f32 {
    let (a, b) = (i * levels.len() / n, (i + 1) * levels.len() / n);
    levels[a..b.max(a + 1)].iter().copied().fold(0.0, f32::max).clamp(0.0, 1.0)
}

/// Material 3's wavy progress line, a little smaller: line width, wave length, and the gap
/// between the played wave and the straight track.
const WAVE_LINE: f32 = 3.0;
const WAVE_LEN: f32 = 28.0;
const WAVE_GAP: f32 = 4.0;

/// How high the wave is (px either way) in a row of `h`: the whole wave swells with the
/// music, the bass most, and lies flat when nothing plays.
fn wave_height(levels: &[f32; BANDS], h: f32) -> f32 {
    let mean = |l: &[f32]| l.iter().sum::<f32>() / l.len() as f32;
    let loud = 0.6 * mean(&levels[..12]) + 0.4 * mean(levels);
    ((loud - IDLE) / 0.55).clamp(0.0, 1.0) * ((h - WAVE_LINE) / 2.0 - 0.5).max(0.0)
}

/// The played part: an even wave from `x0` to `x1` around `cy`, moving with `phase`.
fn wave_points(x0: f32, x1: f32, cy: f32, height: f32, phase: f32) -> Vec<(f32, f32)> {
    let w = (x1 - x0).max(0.0);
    // It grows out of a straight line at the start of a song.
    let height = height * (w / WAVE_LEN).min(1.0);
    let n = (w / 1.5).ceil().max(1.0) as usize;
    (0..=n)
        .map(|i| {
            let x = w * i as f32 / n as f32;
            // `phase` starts over at a full turn: a whole multiple of it doesn't jump. About
            // one wave length a second, as Material does.
            (x0 + x, cy + height * (TAU * x / WAVE_LEN - 4.0 * WAVES * phase).sin())
        })
        .collect()
}

/// Where the played wave and the straight track run, `(from, to)` as the middles of their
/// round ends; no track once there is no room for it.
fn wave_parts(x0: f32, w: f32, frac: f32) -> ((f32, f32), Option<(f32, f32)>) {
    let cap = WAVE_LINE / 2.0;
    let (a, b) = (x0 + cap, (x0 + w - cap).max(x0 + cap));
    let head = a + (b - a) * frac.clamp(0.0, 1.0);
    let track = head + WAVE_LINE + WAVE_GAP;
    ((a, head), (track <= b).then_some((track, b)))
}

/// mini.html's visualizer styles (mini.html:181-213) over the eased levels.
fn paint_viz(b: Bounds<Pixels>, style: MiniViz, levels: &[f32; BANDS], phase: f32, frac: f32, accent: Hsla, window: &mut Window) {
    let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let dim = c(crate::theme::TEXT).opacity(0.34);
    match style {
        MiniViz::Off => {}
        MiniViz::Bars => {
            let (n, step, side) = columns(w, 5.0);
            let bw = (step * 0.6).round().max(2.0);
            for i in 0..n {
                let bh = (column_level(levels, i, n) * h).max(2.0);
                let color = if i as f32 / n as f32 <= frac { accent } else { dim };
                let r = Bounds { origin: point(px(x0 + side + i as f32 * step), px(y0 + (h - bh) / 2.0)), size: size(px(bw), px(bh)) };
                window.paint_quad(fill(r, color).corner_radii(px(bw / 2.0)));
            }
        }
        MiniViz::Wave => {
            let cy = y0 + h / 2.0;
            let mut line = |pts: &[(f32, f32)], color: Hsla| {
                let mut p = stroke(WAVE_LINE);
                p.move_to(point(px(pts[0].0), px(pts[0].1)));
                for q in &pts[1..] {
                    p.line_to(point(px(q.0), px(q.1)));
                }
                if let Ok(path) = p.build() {
                    window.paint_path(path, color);
                }
            };
            let ((from, head), track) = wave_parts(x0, w, frac);
            if let Some((a, b)) = track {
                line(&[(a, cy), (b.max(a + 0.01), cy)], dim);
            }
            line(&wave_points(from, head.max(from + 0.01), cy, wave_height(levels, h), phase), accent);
            // Material's stop mark at the end of the track.
            if let Some((_, b)) = track {
                round_dot(b, cy, WAVE_LINE, accent, window);
            }
        }
        MiniViz::Dots => {
            // Round 3 px dots on whole pixels (fractional rows shimmered as they lit).
            let (cols, step, side) = columns(w, 5.0);
            let rows = 4usize;
            let rh = (h / rows as f32).floor().max(3.0);
            let top = y0 + ((h - rh * rows as f32) / 2.0).floor();
            for col in 0..cols {
                let v = column_level(levels, col, cols) * rows as f32;
                let (color, full) = if col as f32 / cols as f32 <= frac { (accent, 1.0) } else { (hsla(0.0, 0.0, 1.0, 1.0), 0.55) };
                for r in 0..rows {
                    // The top dot fades with the level instead of blinking on and off.
                    let on = (v - r as f32).clamp(0.0, 1.0);
                    let cy = top + (rows - 1 - r) as f32 * rh + ((rh - 3.0) / 2.0).floor();
                    let q = Bounds { origin: point(px(x0 + side + col as f32 * step), px(cy)), size: size(px(3.0), px(3.0)) };
                    window.paint_quad(fill(q, hsla(0.0, 0.0, 1.0, 0.12)).corner_radii(px(1.5)));
                    if on > 0.02 {
                        window.paint_quad(fill(q, color.opacity(on * full)).corner_radii(px(1.5)));
                    }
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

/// `angle` after `dt` seconds at `speed` (0..1) of `rate` rad/s.
fn turned(angle: f32, speed: f32, dt: f32, rate: f32) -> f32 {
    (angle + dt * speed * rate) % TAU
}

/// The visualizer cover: the art cut to `outline` ([`music_shape`]), `n` pixels across, with
/// the renderer of the main player's shaped covers.
fn raster_shape(art: Option<&sprite::Art>, n: u32, dev: f32, outline: &[f32]) -> Vec<u8> {
    let side = n as f32 / dev.max(1e-3);
    let scene = sprite::Scene {
        side: n,
        scale: dev,
        a: outline,
        b: outline,
        e: 0.0,
        rot: 0.0,
        cx: side / 2.0,
        cy: side / 2.0,
        radius: side / 2.0,
        points: shapes::K / 2,
        fill: sprite::Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
        shadow: None,
        art_d: side,
        ring: None,
    };
    sprite::render(&scene, art).map(|r| r.2).unwrap_or_else(|| vec![0; (n * n * 4) as usize])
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
        ART_BG, ART_STEP, BANDS, BIG_H, BOX_PX, CARD_GAP, CLUSTER_H, CLUSTER_W, COVER_MIN, Controls, GAP, GRIP, H, HOVER_BTN, IDLE,
        INFO_H, LABEL_PX, MAX_H, MAX_K, MAX_W, MIN_H, MIN_W, MiniCover, MiniPos, NEXT_H, PAD, PROG_H, Plan, ROW_H, SEEK_H, Shape,
        TALL_COVER_MIN, TALL_INFO_H, TALL_PROG_H, TALL_TRANSPORT_H, TALL_VIZ_H, TITLE_MIN, VIZ_H, VOLUME_STEP, W, WAVES, WAVY_PAD,
        WAVY_PX, WAVY_R, WAVY_SHADOW_A, WAVY_SHADOW_Y, art_size, clamp_size, column_level, columns, cluster_at, cookie_cover, cookie_shadow,
        cover_fit, cover_moved, dot_positions, ease_levels, fmt_time, frame_due, layout_for, one_line, outline, path_len, place, plan,
        raster_label, raster_wavy, resize_rect, strip_ctl, wave_height, wave_parts, wave_points, wheel_volume,
        WAVE_GAP, WAVE_LEN, WAVE_LINE,
        Moving, coast, corner_area, cover_for, frames_wanted, menu_at, music_shape, nearest_corner, raster_shape, turned,
    };
    use gpui_kit::{Bounds, ScrollDelta, point, px, size};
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
        let p = plan(W, H, true, true);
        assert_eq!(p, Plan { shape: Shape::Card, cover: 124.0, controls: Controls::Inline, like: true, times: true, next: false });
        // Short: the strip, whatever the width.
        assert_eq!(layout_for(MIN_W, MIN_H), Shape::Strip);
        assert_eq!(layout_for(MAX_W, 110.0), Shape::Strip);
        // Tall and not much wider than tall: cover on top; wide and tall: still beside.
        assert_eq!(layout_for(340.0, 420.0), Shape::Tall);
        assert_eq!(layout_for(700.0, 300.0), Shape::Card);
        // The cover grows with the window, within its scale limits.
        let big = plan(700.0, 300.0, true, true);
        assert!(big.cover > 124.0 && big.cover <= BOX_PX * MAX_K);
        assert_eq!((big.controls, big.next), (Controls::Big, true));
        // Narrow: the transport gets its own row, or shrinks with the like moved down.
        assert_eq!(plan(300.0, 144.0, true, true).controls, Controls::Compact);
        assert_eq!(plan(300.0, 220.0, true, true).controls, Controls::Row);
        // The next song shows where there is room, never without one.
        assert!(plan(500.0, 180.0, true, true).next && !plan(500.0, 180.0, true, false).next);
        assert!(plan(420.0, 700.0, true, true).next);
    }

    /// Every size the window can take, in small steps.
    fn sizes() -> impl Iterator<Item = (f32, f32, bool, bool)> {
        let steps = |lo: f32, hi: f32| (0..=((hi - lo) as u32)).step_by(2).map(move |d| lo + d as f32);
        steps(MIN_W, MAX_W).flat_map(move |w| {
            steps(MIN_H, MAX_H).flat_map(move |h| [(w, h, true, true), (w, h, false, true), (w, h, true, false), (w, h, false, false)])
        })
    }

    #[test]
    fn nothing_overflows_at_any_size() {
        for (w, h, viz, has_next) in sizes() {
            let p = plan(w, h, viz, has_next);
            let at = format!("{w}x{h} viz {viz} next {has_next}: {p:?}");
            match p.shape {
                Shape::Strip => {
                    let ctl = strip_ctl(h);
                    assert!(ctl >= 28.0, "{at}");
                    let controls = 3.0 * ctl + 8.0 + if p.like { ctl + 2.0 } else { 0.0 };
                    // Window padding, cover, gap, then the card: padding, title, gap, buttons.
                    let title = w - 16.0 - p.cover - 8.0 - 18.0 - 6.0 - controls;
                    assert!(title >= TITLE_MIN - 0.01, "title {title} at {at}");
                    assert!(p.cover >= 72.0 - 0.01 && p.cover <= h - 12.0, "cover at {at}");
                    // Title, artist and seek bar fit the card's height.
                    assert!(13.5 * 1.3 + 13.5 * 1.1 + 2.0 + 1.0 + SEEK_H <= h - 12.0, "{at}");
                }
                Shape::Card => {
                    let column = w - 2.0 * PAD - GAP - p.cover;
                    assert!(p.cover >= COVER_MIN && p.cover <= h - 2.0 * PAD && p.cover <= BOX_PX * MAX_K, "cover at {at}");
                    let like = if p.like { 32.0 } else { 0.0 };
                    let info = 18.0 + TITLE_MIN + 4.0 + 2.0 + like
                        + match p.controls {
                            Controls::Inline => 96.0,
                            Controls::Compact => 90.0,
                            Controls::Row | Controls::Big => 0.0,
                        };
                    let row = match p.controls {
                        Controls::Row => 108.0,
                        // Five buttons and four 8 px gaps.
                        Controls::Big => 4.0 * 32.0 + 42.0 + 32.0,
                        _ => 0.0,
                    };
                    let seek = column - 24.0 - if p.times { 84.0 } else { 0.0 } - if p.like { 0.0 } else { 38.0 };
                    assert!(info <= column && row <= column, "column {column} at {at}");
                    assert!(seek >= 60.0, "seek {seek} at {at}");
                    let cards = INFO_H + CARD_GAP + PROG_H + if viz { VIZ_H } else { 0.0 }
                        + match p.controls {
                            Controls::Row => CARD_GAP + ROW_H,
                            Controls::Big => CARD_GAP + BIG_H,
                            _ => 0.0,
                        }
                        + if p.next { CARD_GAP + NEXT_H } else { 0.0 };
                    assert!(cards <= h - 2.0 * PAD, "cards {cards} at {at}");
                }
                Shape::Tall => {
                    let cards = TALL_INFO_H + TALL_PROG_H + if viz { TALL_VIZ_H } else { 0.0 } + TALL_TRANSPORT_H
                        + if p.next { NEXT_H + CARD_GAP } else { 0.0 } + 3.0 * CARD_GAP;
                    assert!(p.cover >= TALL_COVER_MIN && p.cover + cards <= h - 2.0 * PAD, "height at {at}");
                    assert!(p.cover <= w - 48.0 && p.cover <= BOX_PX * MAX_K, "width at {at}");
                    // The hover pill stays above the title card.
                    assert!(cluster_at(&p, w, h).1 + CLUSTER_H <= h - PAD - cards, "pill at {at}");
                }
            }
            // The hover pill stays inside the window, clear of the resize grips, and (beside
            // the cards) over the cover only, so it never hides a control.
            let (x, y) = cluster_at(&p, w, h);
            assert!(HOVER_BTN >= 28.0);
            assert!(x >= GRIP && y >= GRIP && x + CLUSTER_W <= w - GRIP && y + CLUSTER_H <= h - GRIP, "pill at {at}");
            match p.shape {
                Shape::Strip => assert!(x + CLUSTER_W <= 8.0 + p.cover, "{at}"),
                Shape::Card => assert!(x + CLUSTER_W <= PAD + p.cover, "{at}"),
                Shape::Tall => {}
            }
        }
    }

    #[test]
    fn the_nearest_corner_gets_the_handle() {
        let (w, h) = (430.0, 144.0);
        for (at, e) in [((5.0, 5.0), (-1, -1)), ((425.0, 5.0), (1, -1)), ((5.0, 140.0), (-1, 1)), ((425.0, 140.0), (1, 1))] {
            assert_eq!(nearest_corner(None, at.0, at.1, w, h), e);
            // From any other corner too.
            assert_eq!(nearest_corner(Some((-e.0, -e.1)), at.0, at.1, w, h), e);
        }
        // Around the middle the last one stays, a bit further the other takes over.
        assert_eq!(nearest_corner(Some((-1, -1)), w / 2.0 + 5.0, h / 2.0 + 5.0, w, h), (-1, -1));
        assert_eq!(nearest_corner(Some((1, 1)), w / 2.0 + 5.0, h / 2.0 - 5.0, w, h), (1, 1));
        assert_eq!(nearest_corner(Some((-1, -1)), w / 2.0 + 20.0, h / 2.0 + 5.0, w, h), (1, -1));
        // The smallest size still reaches all four.
        for e in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let (x, y, s) = corner_area(e, MIN_W, MIN_H);
            assert_eq!(nearest_corner(Some((-e.0, -e.1)), x + s / 2.0, y + s / 2.0, MIN_W, MIN_H), e);
        }
    }

    #[test]
    fn corner_handles_stay_clear_of_the_controls() {
        type R = (f32, f32, f32, f32);
        let meet = |a: R, b: R| a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3;
        for (w, h, viz, has_next) in sizes() {
            let p = plan(w, h, viz, has_next);
            let (cx, cy) = cluster_at(&p, w, h);
            let mut controls: Vec<R> = vec![(cx + 2.0, cy + 2.0, CLUSTER_W - 4.0, HOVER_BTN)];
            match p.shape {
                Shape::Strip => {
                    let ctl = strip_ctl(h);
                    let row = 3.0 * ctl + 8.0 + if p.like { ctl + 2.0 } else { 0.0 };
                    controls.push((w - 14.0 - row, (h - ctl) / 2.0, row, ctl));
                    controls.push((16.0 + p.cover, h / 2.0, w - 36.0 - p.cover - row, SEEK_H + 4.0));
                }
                // Everything lies inside the cards, which keep the window's padding.
                _ => controls.push((PAD, PAD, w - 2.0 * PAD, h - 2.0 * PAD)),
            }
            for e in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let (x, y, s) = corner_area(e, w, h);
                assert!((20.0..=24.0).contains(&s) && x >= 0.0 && y >= 0.0 && x + s <= w && y + s <= h);
                if p.shape == Shape::Strip {
                    assert!(controls.iter().all(|c| !meet((x, y, s, s), *c)), "{w}x{h} {e:?}");
                }
                // Where controls come near (they win), the outer band is always the handle's.
                let band = PAD - 0.01;
                let (bx, by) = (if e.0 < 0 { 0.0 } else { w - band }, if e.1 < 0 { 0.0 } else { h - band });
                assert!(controls.iter().all(|c| !meet((bx, y, band, s), *c) && !meet((x, by, s, band), *c)), "{w}x{h} {e:?}");
            }
            let (item, (x, y, mw, mh)) = menu_at(w, h);
            assert!(item >= 60.0 && x >= 8.0 && y >= 8.0 && x + mw <= w - 8.0 && y + mh <= h - 8.0, "menu at {w}x{h}");
        }
    }

    #[test]
    fn covers_change_only_when_picked() {
        assert_eq!(cover_for(Shape::Strip, MiniCover::Record, false), MiniCover::Square);
        assert_eq!(cover_for(Shape::Card, MiniCover::Record, false), MiniCover::Record);
        assert_eq!(cover_for(Shape::Tall, MiniCover::Wavy, false), MiniCover::Wavy);
        for s in [Shape::Strip, Shape::Card, Shape::Tall] {
            assert_eq!(cover_for(s, MiniCover::Shapes, true), MiniCover::Shapes);
        }
    }

    #[test]
    fn the_record_runs_down_and_carries_on() {
        let rate = TAU / 9.0;
        let run = |mut a: f32, mut v: f32, on: bool, secs: f32| {
            for _ in 0..(secs * 60.0) as u32 {
                v = coast(v, on, 1.0 / 60.0);
                a = turned(a, v, 1.0 / 60.0, rate);
            }
            (a, v)
        };
        let (a, v) = run(0.0, 1.0, true, 2.0);
        assert!(v == 1.0 && (a - 2.0 * rate).abs() < 0.01);
        // A pause: still moving a moment later, then at rest for good.
        assert!(coast(v, false, 1.0 / 60.0) > 0.8);
        let (b, v) = run(a, v, false, 2.0);
        assert!(v == 0.0 && b > a && b - a < rate * 0.4);
        assert_eq!(run(b, v, false, 5.0), (b, 0.0));
        // Playing again goes on from there; a seek is no part of the angle.
        let first = turned(b, coast(v, true, 1.0 / 60.0), 1.0 / 60.0, rate);
        assert!(first > b && first - b < rate / 60.0);
    }

    #[test]
    fn no_frames_while_paused_or_hidden() {
        let m = Moving { shown: true, playing: true, still: false, strip: true, cover: MiniCover::Record, viz: true, speed: 1.0, levels_moving: true };
        for (cover, _) in MiniCover::ALL {
            for strip in [true, false] {
                let m = Moving { cover, strip, ..m };
                assert!(!frames_wanted(Moving { shown: false, ..m }), "{cover:?} hidden");
                assert!(!frames_wanted(Moving { playing: false, speed: 0.0, levels_moving: false, ..m }), "{cover:?} paused");
                assert!(!frames_wanted(Moving { still: true, viz: false, ..m }), "{cover:?} held still");
                assert_eq!(frames_wanted(m), !(strip && cover == MiniCover::Square), "{cover:?}");
            }
        }
        // It runs down first.
        assert!(frames_wanted(Moving { playing: false, speed: 0.5, levels_moving: false, ..m }));
    }

    #[test]
    fn the_shape_moves_with_the_music_and_stays_in_its_box() {
        let (a, b) = (&crate::ui::shapes::PROFILES[0], &crate::ui::shapes::PROFILES[4]);
        let size = |l: Option<&[f32; BANDS]>| music_shape(a, b, 0.5, 0.7, l).iter().sum::<f32>();
        assert!(size(Some(&[1.0; BANDS])) > size(None) && size(None) > size(Some(&[0.0; BANDS])));
        let loud = music_shape(a, b, 0.0, 1.0, Some(&[1.0; BANDS]));
        assert!(loud.len() == crate::ui::shapes::K && loud.iter().all(|r| (0.0..=1.0).contains(r)));
        // The art fills the shape, and the corners stay see-through.
        let art = crate::ui::cover_sprite::Art::from_bgra(4, 4, &ART_BG.repeat(16), 64).unwrap();
        let img = raster_shape(Some(&art), 64, 1.0, &loud);
        let at = |x: usize, y: usize| img[(y * 64 + x) * 4 + 3];
        assert_eq!((at(32, 32), at(0, 0), at(63, 0), at(0, 63), at(63, 63)), (255, 0, 0, 0, 0));
    }

    #[test]
    fn breakpoints_do_not_make_the_cover_jump() {
        // Across widths the side-by-side and strip covers change smoothly.
        for h in [84.0, 110.0, 123.0, 124.0, 150.0, 171.0] {
            let mut last: Option<Plan> = None;
            let mut w = MIN_W;
            while w <= MAX_W {
                let p = plan(w, h, true, true);
                if let Some(l) = last {
                    assert!((p.cover - l.cover).abs() <= 1.01, "{w}x{h}: {} -> {}", l.cover, p.cover);
                }
                last = Some(p);
                w += 1.0;
            }
        }
    }

    #[test]
    fn wheel_steps_the_volume() {
        let lines = |x: f32, y: f32| ScrollDelta::Lines(point(x, y));
        // Windows reports 3 lines a notch by default: one notch is one step either way.
        assert_eq!(wheel_volume(lines(0.0, 3.0), Some(3.0)), VOLUME_STEP);
        assert_eq!(wheel_volume(lines(0.0, -3.0), Some(3.0)), -VOLUME_STEP);
        // Shift+wheel arrives sideways; page-scroll settings give one step.
        assert_eq!(wheel_volume(lines(3.0, 0.0), Some(3.0)), VOLUME_STEP);
        assert_eq!(wheel_volume(lines(0.0, 1.0), None), VOLUME_STEP);
        assert_eq!(wheel_volume(lines(0.0, 0.0), None), 0.0);
        assert_eq!(wheel_volume(ScrollDelta::Pixels(point(px(0.0), px(-20.0))), None), -VOLUME_STEP);
    }

    #[test]
    fn the_cover_is_redrawn_only_when_it_moved() {
        // The wavy cover creeps: one 60 fps frame of it moves less than a third of a pixel.
        assert!(!cover_moved(MiniCover::Wavy, 0.0, 0.12 / 60.0, 1.0));
        assert!(cover_moved(MiniCover::Wavy, 0.0, 0.12 / 15.0, 1.0));
        // The record at 2x moves enough every frame, also across the wrap.
        assert!(cover_moved(MiniCover::Record, TAU - 0.005, 0.007, 2.0));
        assert!(!cover_moved(MiniCover::Record, 1.0, 1.0, 2.0));
    }

    #[test]
    fn titles_stay_on_one_line() {
        assert_eq!(one_line("a\r\nb 夜に駆ける"), "a  b 夜に駆ける");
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
    fn columns_fill_the_width_and_miss_no_band() {
        for w in [40.0, 130.0, 244.0, 245.5, 700.0] {
            let (n, step, side) = columns(w, 5.0);
            assert!(n >= 1 && side >= 0.0 && side + step * n as f32 <= w + 0.01, "{w}");
            assert!(w - step * n as f32 <= n as f32, "{w}");
            for b in 0..BANDS {
                let mut lv = [0.0; BANDS];
                lv[b] = 1.0;
                assert!((0..n).any(|i| column_level(&lv, i, n) == 1.0), "band {b} at {w}");
            }
        }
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
    fn the_wave_is_even_and_joins_a_straight_track() {
        let pts = wave_points(10.0, 210.0, 9.0, 6.0, 0.3);
        assert!((pts[0].0 - 10.0).abs() < 1e-3 && (pts[pts.len() - 1].0 - 210.0).abs() < 1e-3);
        assert!(pts.windows(2).all(|w| w[1].0 > w[0].0 && w[1].0 - w[0].0 <= 1.51));
        // Every wave along the line is as high as the next.
        for from in [10.0, 80.0, 150.0] {
            let part = pts.iter().filter(|p| p.0 >= from && p.0 <= from + WAVE_LEN + 2.0);
            let (lo, hi) = part.fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.1), h.max(p.1)));
            assert!((3.0..3.2).contains(&lo) && (14.8..=15.001).contains(&hi), "{lo} {hi}");
        }
        // It runs on without a jump where the phase starts over.
        for (a, b) in pts.iter().zip(wave_points(10.0, 210.0, 9.0, 6.0, 0.3 + TAU)) {
            assert!((a.1 - b.1).abs() < 0.01);
        }
        // Played, gap, track; inside the row at every point of the song.
        for f in [0.0, 0.01, 0.5, 0.97, 0.99, 1.0] {
            let ((a, head), track) = wave_parts(10.0, 200.0, f);
            assert!(a >= 11.5 - 1e-3 && head >= a && head <= 208.5 + 1e-3, "{f}");
            if let Some((t, end)) = track {
                assert!((t - head - WAVE_LINE - WAVE_GAP).abs() < 1e-3 && end <= 208.5 + 1e-3 && t <= end, "{f}");
            }
        }
        assert!(wave_parts(10.0, 200.0, 1.0).1.is_none() && wave_parts(10.0, 200.0, 0.0).1.is_some());
    }

    #[test]
    fn the_wave_swells_with_the_music_and_rests_flat() {
        for h in [16.0, 20.0] {
            assert_eq!(wave_height(&[IDLE; BANDS], h), 0.0);
            let (calm, loud) = (wave_height(&[0.4; BANDS], h), wave_height(&[1.0; BANDS], h));
            assert!(calm > 2.0 && loud > calm + 1.5);
            // The line's own width stays inside the row.
            assert!(loud + WAVE_LINE / 2.0 <= h / 2.0);
        }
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
