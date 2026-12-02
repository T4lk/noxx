//! The floating mini player (Tauri: ui/mini.html + features/mini.js + system.rs `mini_window`).
//!
//! A second GPUI window, 430x144, frameless, always on top, no taskbar entry
//! (`WindowKind::PopUp` = `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` on Windows), on a see-through
//! background with its own cards. It reads the same `Entity<AppState>` as the main window,
//! so no IPC: play/pause, previous/next, like and seek call `AppState` directly.
//!
//! Rules kept from the Tauri app:
//! - opened/closed from the playbar button, the "Mini player" shortcut (in-app and
//!   system-wide), or automatically while the main window is minimized / in the tray when
//!   "Show when minimized" is on (and closed again when it comes back);
//! - the main window stays as it is (it does not hide);
//! - it opens at the top-left / top-centre / top-right of the main window's display
//!   (16 px margin) every time; its place is not saved (the Tauri window-state plugin
//!   skipped "mini"). Changing the Position setting while it is open moves it there;
//! - drag the title card or the time card to move it; double-click the title card (or the
//!   hover "Open noxx" button) brings noxx back and closes it; Space plays/pauses, Esc closes.
//!
//! Closing it never quits noxx (`main.rs` quits when the *main* window closes), and quitting
//! closes it ([`close`] from `on_app_quit`).

use super::images::{self, Images};
use super::widgets::{image_source, tip};
use crate::app_state::{AppEvent, AppState};
use crate::assets::INTER_FAMILY;
use crate::model::{MiniCover, MiniPos, MiniViz};
use crate::theme::{ACCENT, c};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cell::Cell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Window size (mini.html's design base; the Tauri window was exactly this).
pub const W: f32 = 430.0;
pub const H: f32 = 144.0;
/// Distance from the display's top edge and side.
const MARGIN: f32 = 16.0;
/// Record: one turn every 9 s while playing.
const RECORD_TURN_S: f32 = 9.0;
/// Wavy cover: the waves turn this fast while playing (rad/s).
const WAVE_SPEED: f32 = 0.12;
/// Repaint rate while playing (ring, time, record).
const TICK: Duration = Duration::from_millis(33);

// mini.html colours (only the accent follows the theme there too).
const CARD: u32 = 0x161619F0;
const EDGE: u32 = 0xFFFFFF12;
const FG: u32 = 0xF3F3F5FF;
const DIM: u32 = 0x9A9AA2FF;
const FAINT: u32 = 0xFFFFFF38;
const LIKED: u32 = 0xFF5C7AFF;
const DISC: u32 = 0xF1F1F3FF;

fn col(rgba_hex: u32) -> Hsla {
    rgba(rgba_hex).into()
}

// ------------------------------------------------------------------ window bookkeeping

#[derive(Default)]
struct MiniGlobal {
    main: Option<AnyWindowHandle>,
    show_main: Option<Rc<dyn Fn(&mut App)>>,
    window: Option<WindowHandle<MiniPlayer>>,
    /// Opened because the main window was minimized: close it when that comes back.
    auto: bool,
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
                let away = match crate::system::window::hwnd_of(window) {
                    Some(h) => !crate::system::window::is_visible(h) || crate::system::window::is_minimized(h),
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
            open(state, true, cx);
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
            open(state, false, cx)
        }
    });
}

/// Where the window goes on a display with logical `display` bounds.
pub fn place(display: Bounds<Pixels>, pos: MiniPos) -> Bounds<Pixels> {
    let (mx, my) = (f32::from(display.origin.x), f32::from(display.origin.y));
    let mw = f32::from(display.size.width);
    let x = match pos {
        MiniPos::TopLeft => mx + MARGIN,
        MiniPos::TopCenter => mx + (mw - W) / 2.0,
        MiniPos::TopRight => mx + mw - W - MARGIN,
    };
    Bounds { origin: point(px(x), px(my + MARGIN)), size: size(px(W), px(H)) }
}

fn open(state: Entity<AppState>, auto: bool, cx: &mut App) {
    if is_open(cx) {
        return;
    }
    let pos = state.read(cx).prefs.mini_pos;
    // On the display the main window is on (or the primary one).
    let main = global(cx).main;
    let display = main
        .and_then(|m| m.update(cx, |_, window, cx| window.display(cx)).ok().flatten())
        .or_else(|| cx.primary_display());
    let bounds = match &display {
        Some(d) => place(d.bounds(), pos),
        None => Bounds::centered(None, size(px(W), px(H)), cx),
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
        is_resizable: false,
        is_minimizable: false,
        display_id: display.as_ref().map(|d| d.id()),
        // No window box: the view draws its own cards.
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("noxx".into()),
        ..Default::default()
    };
    match cx.open_window(options, |window, cx| cx.new(|cx| MiniPlayer::new(state.clone(), pos, window, cx))) {
        Ok(h) => {
            let _ = h.update(cx, |_, window, _| {
                if let Some(hwnd) = crate::system::window::hwnd_of(window) {
                    crate::system::window::make_bare(hwnd);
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

/// Closes the mini player (also on quit).
pub fn close(cx: &mut App) {
    let g = global(cx);
    g.auto = false;
    if let Some(h) = g.window.take() {
        let _ = h.update(cx, |_, window, _| window.remove_window());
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

pub struct MiniPlayer {
    state: Entity<AppState>,
    focus: FocusHandle,
    images: Entity<Images>,
    /// Position setting it was opened with (a change moves it).
    pos: MiniPos,
    hover_disc: bool,
    hover_info: bool,
    hover_bar: bool,
    /// Bumped when the cover is hovered, so the play/pause hint fades in each time.
    hint_gen: u64,
    /// Record angle and wave phase (radians), advanced while playing.
    spin: f32,
    phase: f32,
    last: Instant,
    bar: Rc<Cell<Bounds<Pixels>>>,
    _subs: Vec<Subscription>,
}

impl MiniPlayer {
    fn new(state: Entity<AppState>, pos: MiniPos, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let subs = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe(&state, |this: &mut Self, state, ev: &AppEvent, cx| {
                if matches!(ev, AppEvent::PrefsChanged) && state.read(cx).prefs.mini_pos != this.pos {
                    // Tauri reopened the window at the new place.
                    this.pos = state.read(cx).prefs.mini_pos;
                    cx.defer(move |cx| {
                        let auto = global(cx).auto;
                        close(cx);
                        open(state, auto, cx);
                    });
                }
            }),
        ];
        // Ring, time and record move smoothly while playing; when paused the state
        // observer repaints on change.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let alive = this.update(cx, |this, cx| {
                if this.state.read(cx).player.playing {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();
        Self {
            state,
            focus,
            images: Images::new(cx),
            pos,
            hover_disc: false,
            hover_info: false,
            hover_bar: false,
            hint_gen: 0,
            spin: 0.0,
            phase: 0.0,
            last: Instant::now(),
            bar: Rc::new(Cell::new(Bounds::default())),
            _subs: subs,
        }
    }

    fn ctrl_btn(id: &'static str, glyph: IconName, color: Hsla, hint: &'static str) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(28.0))
            .flex_none()
            .rounded(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(col(0xFFFFFF1A)))
            .occlude()
            .tooltip(tip(hint))
            .child(svg().path(glyph.path()).size(px(15.0)).flex_none().text_color(color))
    }

    /// The title card and the time card move the window; a double-click on the title card
    /// brings noxx back.
    fn drag_area(el: Div, dblclick: bool) -> Div {
        el.window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
                if dblclick && ev.click_count >= 2 {
                    cx.stop_propagation();
                    cx.defer(focus_main);
                } else {
                    // Windows moves through the Drag area above; X11 / Wayland need this.
                    window.start_window_move();
                }
            })
    }
}

impl Render for MiniPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.images.update(cx, |c, cx| c.begin_frame(window, cx));
        let s = self.state.read(cx);
        let p = &s.player;
        let playing = p.playing;
        let now_ms = p.position_now();
        let dur_ms = if p.duration_ms > 0 { p.duration_ms } else { p.current.as_ref().map(|t| t.duration_ms).unwrap_or(0) };
        let frac = if dur_ms > 0 { (now_ms as f32 / dur_ms as f32).clamp(0.0, 1.0) } else { 0.0 };
        let (title, artist, art) = match &p.current {
            Some(t) => (t.title.clone(), t.artist.clone(), t.artwork.clone()),
            None => ("Nothing playing".to_string(), "noxx".to_string(), None),
        };
        let liked = p.current.as_ref().is_some_and(|t| s.is_liked(&t.key));
        let cover_mode = s.prefs.mini_cover;
        let viz = s.prefs.mini_viz;
        let accent = c(ACCENT);

        let dt = self.last.elapsed().as_secs_f32().min(0.5);
        self.last = Instant::now();
        if playing {
            self.spin = (self.spin + dt * TAU / RECORD_TURN_S) % TAU;
            self.phase = (self.phase + dt * WAVE_SPEED) % TAU;
        }
        let (spin, phase, hint_gen) = (self.spin, self.phase, self.hint_gen);

        // ---------------------------------------------- cover: record or wavy, with the ring
        let ring = canvas(|_, _, _| (), move |b, _, window, _| {
            let ctr = b.center();
            let pts = match cover_mode {
                MiniCover::Record => outline(f32::from(ctr.x), f32::from(ctr.y), 58.0, 0.0, 0.0),
                MiniCover::Wavy => outline(f32::from(ctr.x), f32::from(ctr.y), 56.5, 3.6, phase),
            };
            paint_ring(&pts, frac, accent, window);
        })
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let art_img = |size: f32| -> AnyElement {
            match &art {
                Some(a) => img(image_source(&images::sized(a, size)))
                    .size(px(size))
                    .flex_none()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(move || div().size(px(size)).rounded_full().bg(rgb(0x2A2A2E)).into_any_element())
                    .into_any_element(),
                None => div().size(px(size)).flex_none().rounded_full().bg(rgb(0x2A2A2E)).into_any_element(),
            }
        };
        let shadow = vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.45),
            offset: point(px(0.0), px(6.0)),
            blur_radius: px(18.0),
            spread_radius: px(0.0),
            inset: false,
        }];
        let cover: AnyElement = match cover_mode {
            // A light record turning once every 9 s, the cover as its label, a hole in the middle.
            // GPUI can't rotate an image, so the turn shows in the grooves' sheen.
            MiniCover::Record => div()
                .size(px(92.0))
                .rounded_full()
                .bg(col(DISC))
                .shadow(shadow)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    canvas(|_, _, _| (), move |b, _, window, _| paint_grooves(b, spin, window))
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                )
                .child(art_img(62.0))
                .child(
                    div()
                        .absolute()
                        .top(px(39.0))
                        .left(px(39.0))
                        .size(px(14.0))
                        .rounded_full()
                        .bg(col(DISC))
                        .border(px(4.0))
                        .border_color(rgb(0x141416)),
                )
                .into_any_element(),
            // TODO(shaped cover): clip this to the 12-wave "cookie" (r 45 ± 3.2, turning with
            // `phase`) once the main window's shaped-cover work lands; a round cover until then
            // (the ring around it is already wavy).
            MiniCover::Wavy => div().rounded_full().shadow(shadow).child(art_img(96.0)).into_any_element(),
        };
        let play_glyph = if playing { IconName::Pause } else { IconName::Play };
        let hint = div()
            .absolute()
            .size(px(34.0))
            .rounded_full()
            .bg(hsla(0.0, 0.0, 0.0, 0.55))
            .flex()
            .items_center()
            .justify_center()
            .child(svg().path(play_glyph.path()).size(px(16.0)).text_color(gpui_kit::white()));
        let disc_box = div()
            .id("mini-disc")
            .relative()
            .size(px(124.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip(tip("Play / pause"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if *h && !this.hover_disc {
                    this.hint_gen += 1;
                }
                this.hover_disc = *h;
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.toggle_play(cx))))
            .child(ring)
            .child(cover)
            .when(self.hover_disc, |d| {
                // mini.html: opacity .15 s.
                d.child(hint.with_animation(("mini-hint", hint_gen), crate::motion::anim(150), |d, t| d.opacity(t)))
            });

        // ---------------------------------------------- title card
        let card = |d: Div| d.bg(col(CARD)).border_1().border_color(col(EDGE)).rounded(px(11.0));
        let meta = Self::drag_area(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(col(FG))
                        .pr(px(4.0))
                        .truncate()
                        .child(title),
                )
                .child(div().mt(px(4.0)).text_size(px(11.5)).text_color(col(DIM)).truncate().child(artist)),
            true,
        );
        let state = self.state.clone();
        let mut ctrls = div()
            .flex()
            .items_center()
            .gap(px(1.0))
            .flex_none()
            .child(
                Self::ctrl_btn("mini-like", IconName::Heart, if liked { col(LIKED) } else { col(FG) }, if liked { "Remove from likes" } else { "Like" })
                    .on_click({
                        let state = state.clone();
                        move |_, _, cx| state.update(cx, |s, cx| s.like_current(cx))
                    }),
            )
            .child(Self::ctrl_btn("mini-prev", IconName::SkipBack, col(FG), "Previous").on_click({
                let state = state.clone();
                move |_, _, cx| state.update(cx, |s, cx| s.prev(cx))
            }))
            .child(Self::ctrl_btn("mini-next", IconName::SkipForward, col(FG), "Next").on_click({
                let state = state.clone();
                move |_, _, cx| state.update(cx, |s, cx| s.next(cx))
            }));
        if self.hover_info {
            ctrls = ctrls
                .child(Self::ctrl_btn("mini-open", IconName::ExternalLink, col(FG), "Open noxx").on_click(|_, _, cx| cx.defer(focus_main)))
                .child(Self::ctrl_btn("mini-close", IconName::X, col(FG), "Close mini player").on_click(|_, _, cx| cx.defer(close)));
        }
        let info = card(div())
            .id("mini-info")
            .min_h(px(52.0))
            .pt(px(10.0))
            .pb(px(9.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hover_info = *h;
                cx.notify();
            }))
            .child(meta)
            .child(ctrls);

        // ---------------------------------------------- time | visualizer | length
        // The live spectrum (bins 0..47 of the engine's 128-point FFT, as Tauri); paused or
        // loading draws the Tauri idle line (level .06), lit left of the progress.
        let lv = levels(&self.state, cx);
        let viz_el: AnyElement = if viz == MiniViz::Off {
            div().flex_1().into_any_element()
        } else {
            canvas(|_, _, _| (), move |b, _, window, _| paint_viz(b, viz, lv.as_deref(), frac, accent, window))
                .flex_1()
                .min_w_0()
                .h(px(18.0))
                .into_any_element()
        };
        let viz_card = Self::drag_area(
            card(div())
                .h(px(34.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(px(11.5))
                .text_color(col(FG))
                .child(div().flex_none().child(fmt_time(now_ms)))
                .child(viz_el)
                .child(div().flex_none().child(fmt_time(dur_ms))),
            false,
        );

        // ---------------------------------------------- seek bar
        let bar_h = if self.hover_bar { 5.0 } else { 3.0 };
        let cell = self.bar.clone();
        let bar = div()
            .id("mini-bar")
            .relative()
            .w_full()
            .h(px(bar_h))
            .rounded(px(2.0))
            .bg(col(0xFFFFFF24))
            .overflow_hidden()
            .cursor_pointer()
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hover_bar = *h;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let b = this.bar.get();
                    let w = f32::from(b.size.width);
                    if w <= 0.0 {
                        return;
                    }
                    let f = ((f32::from(ev.position.x) - f32::from(b.origin.x)) / w).clamp(0.0, 1.0);
                    this.state.update(cx, |s, cx| {
                        let d = if s.player.duration_ms > 0 { s.player.duration_ms } else { s.player.current.as_ref().map(|t| t.duration_ms).unwrap_or(0) };
                        if d > 0 {
                            s.seek((f as f64 * d as f64) as u64, cx);
                        }
                    });
                }),
            )
            .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .child(div().h_full().w(relative(frac)).rounded(px(2.0)).bg(accent));

        let side = div().flex_1().min_w_0().flex().flex_col().gap(px(7.0)).child(info).child(viz_card).child(bar);

        div()
            .image_cache(self.images.clone())
            .id("mini-root")
            .track_focus(&self.focus)
            .key_context("NoxxMini")
            .size_full()
            .font_family(INTER_FAMILY)
            .text_color(col(FG))
            .text_size(px(13.0))
            .flex()
            .items_center()
            .gap(px(14.0))
            .py(px(8.0))
            .px(px(10.0))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
                "space" => {
                    this.state.update(cx, |s, cx| s.toggle_play(cx));
                    cx.stop_propagation();
                }
                "escape" => cx.defer(close),
                _ => {}
            }))
            .child(disc_box)
            .child(side)
    }
}

/// 48 levels in 0..1 while playing (the viz card in `render`).
fn levels(state: &Entity<AppState>, cx: &App) -> Option<Vec<f32>> {
    let st = state.read(cx);
    if !st.player.playing || st.player.loading {
        return None;
    }
    let spec = st.backend().spectrum();
    (spec.len() >= 48).then(|| spec[..48].to_vec())
}

/// "m:ss".
pub fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// A closed outline starting at the top and going clockwise: a circle (`amp` 0) or the
/// 12-wave cookie of mini.html (`r + amp·cos(12·(a − phase))`).
pub fn outline(cx: f32, cy: f32, r: f32, amp: f32, phase: f32) -> Vec<(f32, f32)> {
    const N: usize = 192;
    (0..=N)
        .map(|i| {
            let a = -PI / 2.0 + (i as f32 / N as f32) * TAU;
            let rr = r + amp * (12.0 * (a - phase)).cos();
            (cx + rr * a.cos(), cy + rr * a.sin())
        })
        .collect()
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

/// The dotted ring (dots ~7 px apart) with the accent arc over the played part.
fn paint_ring(pts: &[(f32, f32)], frac: f32, accent: Hsla, window: &mut Window) {
    let seg: Vec<f32> = pts.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).collect();
    let total: f32 = seg.iter().sum();
    if total <= 0.0 {
        return;
    }
    // Dots.
    let n = (total / 7.0).round().max(1.0) as usize;
    let step = total / n as f32;
    let (mut next, mut walked) = (0.0f32, 0.0f32);
    for (i, l) in seg.iter().enumerate() {
        while next < walked + l && next < total - step * 0.5 {
            let t = if *l > 0.0 { (next - walked) / l } else { 0.0 };
            let (x, y) = (pts[i].0 + (pts[i + 1].0 - pts[i].0) * t, pts[i].1 + (pts[i + 1].1 - pts[i].1) * t);
            round_dot(x, y, 2.4, col(FAINT), window);
            next += step;
        }
        walked += l;
    }
    // Played arc.
    if frac <= 0.0 {
        return;
    }
    let goal = total * frac.min(1.0);
    let mut b = stroke(3.0);
    b.move_to(point(px(pts[0].0), px(pts[0].1)));
    let mut walked = 0.0f32;
    let mut end = pts[0];
    for (i, l) in seg.iter().enumerate() {
        if walked + l >= goal {
            let t = if *l > 0.0 { (goal - walked) / l } else { 0.0 };
            end = (pts[i].0 + (pts[i + 1].0 - pts[i].0) * t, pts[i].1 + (pts[i + 1].1 - pts[i].1) * t);
            b.line_to(point(px(end.0), px(end.1)));
            break;
        }
        walked += l;
        end = pts[i + 1];
        b.line_to(point(px(end.0), px(end.1)));
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, accent);
    }
    // Round caps (in case the tessellator's caps are square).
    round_dot(pts[0].0, pts[0].1, 3.0, accent, window);
    round_dot(end.0, end.1, 3.0, accent, window);
}

/// Faint grooves on the record and two darker sheens that turn with it.
fn paint_grooves(b: Bounds<Pixels>, spin: f32, window: &mut Window) {
    let ctr = b.center();
    let (cx_, cy_) = (f32::from(ctr.x), f32::from(ctr.y));
    for r in [35.0f32, 38.5, 42.0] {
        let pts = outline(cx_, cy_, r, 0.0, 0.0);
        let mut p = PathBuilder::stroke(px(0.7));
        p.move_to(point(px(pts[0].0), px(pts[0].1)));
        for q in &pts[1..] {
            p.line_to(point(px(q.0), px(q.1)));
        }
        if let Ok(path) = p.build() {
            window.paint_path(path, hsla(0.0, 0.0, 0.0, 0.07));
        }
    }
    for k in 0..2 {
        let start = spin + k as f32 * PI;
        let mut p = stroke(3.0);
        for i in 0..=16 {
            let a = start + (i as f32 / 16.0) * 0.7;
            let pt = point(px(cx_ + 39.0 * a.cos()), px(cy_ + 39.0 * a.sin()));
            if i == 0 {
                p.move_to(pt)
            } else {
                p.line_to(pt)
            }
        }
        if let Ok(path) = p.build() {
            window.paint_path(path, hsla(0.0, 0.0, 0.0, 0.10));
        }
    }
}

/// mini.html's visualizer styles; `levels` None = idle (every band at .06).
fn paint_viz(b: Bounds<Pixels>, style: MiniViz, levels: Option<&[f32]>, frac: f32, accent: Hsla, window: &mut Window) {
    const N: usize = 48;
    const IDLE: f32 = 0.06;
    let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let level = |i: usize| -> f32 {
        match levels {
            Some(l) if !l.is_empty() => l[(i * l.len() / N).min(l.len() - 1)].clamp(0.0, 1.0),
            _ => IDLE,
        }
    };
    let dim = hsla(0.0, 0.0, 1.0, 0.28);
    match style {
        MiniViz::Off => {}
        MiniViz::Bars => {
            let bw = w / N as f32;
            for i in 0..N {
                let bh = (level(i) * h).max(2.0);
                let color = if i as f32 / N as f32 <= frac { accent } else { dim };
                let r = Bounds {
                    origin: point(px(x0 + i as f32 * bw + bw * 0.18), px(y0 + (h - bh) / 2.0)),
                    size: size(px(bw * 0.64), px(bh)),
                };
                window.paint_quad(fill(r, color).corner_radii(px(1.5)));
            }
        }
        MiniViz::Wave => {
            let split = x0 + w * frac;
            for (from, to, color) in [(x0, split, accent), (split, x0 + w, dim)] {
                if to - from < 0.5 {
                    continue;
                }
                let mut p = stroke(1.6);
                let mut started = false;
                for i in 0..N {
                    let x = x0 + i as f32 / (N - 1) as f32 * w;
                    let a = level(i) * (h / 2.0 - 1.0) * if i % 2 == 1 { -1.0 } else { 1.0 };
                    let (x, y) = (x.clamp(from, to), y0 + h / 2.0 + a);
                    if started {
                        p.line_to(point(px(x), px(y)));
                    } else {
                        p.move_to(point(px(x), px(y)));
                        started = true;
                    }
                }
                if let Ok(path) = p.build() {
                    window.paint_path(path, color);
                }
            }
        }
        MiniViz::Dots => {
            let cols = (w / 5.0).floor().max(1.0) as usize;
            let rows = 4usize;
            let rh = h / rows as f32;
            for cidx in 0..cols {
                let v = level(cidx * N / cols);
                let on = (v * rows as f32).round() as usize;
                for r in 0..rows {
                    let color = if r < on {
                        if cidx as f32 / cols as f32 <= frac { accent } else { hsla(0.0, 0.0, 1.0, 0.55) }
                    } else {
                        hsla(0.0, 0.0, 1.0, 0.12)
                    };
                    let q = Bounds {
                        origin: point(px(x0 + cidx as f32 * 5.0), px(y0 + h - (r as f32 + 1.0) * rh + 1.0)),
                        size: size(px(3.0), px((rh - 2.0).max(1.0))),
                    };
                    window.paint_quad(fill(q, color));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{H, MiniPos, W, fmt_time, outline, place};
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn placement_matches_tauri() {
        let d = Bounds { origin: point(px(0.0), px(0.0)), size: size(px(1920.0), px(1080.0)) };
        let at = |p| {
            let b = place(d, p);
            (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height))
        };
        assert_eq!(at(MiniPos::TopLeft), (16.0, 16.0, W, H));
        assert_eq!(at(MiniPos::TopCenter), ((1920.0 - W) / 2.0, 16.0, W, H));
        assert_eq!(at(MiniPos::TopRight), (1920.0 - W - 16.0, 16.0, W, H));
        // A second display to the left, lower down.
        let d2 = Bounds { origin: point(px(-1280.0), px(200.0)), size: size(px(1280.0), px(1024.0)) };
        let b = place(d2, MiniPos::TopRight);
        assert_eq!((f32::from(b.origin.x), f32::from(b.origin.y)), (-W - 16.0, 216.0));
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
}
