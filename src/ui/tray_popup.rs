//! The tray's own menu (Windows): a small top-most window at the tray icon, drawn like
//! noxx instead of the Windows menu, the same way noxx-switcher does it. The song that is
//! playing with its cover, the transport buttons, then Show / Hide, Mini player, Settings
//! and Quit. A highlight slides between whatever the pointer or the arrow keys are on;
//! clicking away or Escape closes it.

use std::time::{Duration, Instant};

use crate::app_state::AppState;
use crate::assets::INTER_FAMILY;
use crate::motion::{self, Style};
use crate::system::{SystemEvent, SystemHandle, TrayAction};
use crate::theme::{ACCENT, DANGER, DIM, MUTE, ON_ACCENT, OK, RAISED, SEP, TEXT, c, ca};
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

const W: f32 = 252.0;
const PAD: f32 = 5.0;
const HEAD_H: f32 = 50.0;
const LABEL_H: f32 = 22.0;
const TRACK_H: f32 = 48.0;
const TRANSPORT_H: f32 = 44.0;
const BTN: f32 = 34.0;
const BTN_GAP: f32 = 14.0;
const SEP_H: f32 = 11.0;
const ACT_H: f32 = 34.0;
const COVER: f32 = 34.0;
const ROW_R: f32 = 10.0;
/// The highlight's slide between rows.
const SLIDE_MS: u64 = 140;

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Show,
    Prev,
    PlayPause,
    Next,
    ToggleWindow,
    Mini,
    Settings,
    Quit,
}

impl Act {
    fn tray(self) -> TrayAction {
        match self {
            Act::Show => TrayAction::Show,
            Act::Prev => TrayAction::Previous,
            Act::PlayPause => TrayAction::PlayPause,
            Act::Next => TrayAction::Next,
            Act::ToggleWindow => TrayAction::ToggleWindow,
            Act::Mini => TrayAction::MiniPlayer,
            Act::Settings => TrayAction::Settings,
            Act::Quit => TrayAction::Quit,
        }
    }

    /// The menu keeps running after these (the song changes under it).
    fn stays_open(self) -> bool {
        matches!(self, Act::Prev | Act::PlayPause | Act::Next)
    }
}

/// A clickable spot, in px inside the panel's padding.
#[derive(Clone, Copy)]
struct Slot {
    act: Act,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
}

/// What the popup shows that doesn't change while it is open.
struct Model {
    has_track: bool,
    window_visible: bool,
    mini_open: bool,
}

impl Model {
    fn actions(&self) -> [(Act, IconName, &'static str); 4] {
        [
            (Act::ToggleWindow, IconName::AppWindow, if self.window_visible { "Hide noxx" } else { "Show noxx" }),
            (Act::Mini, IconName::PictureInPicture2, if self.mini_open { "Close mini player" } else { "Mini player" }),
            (Act::Settings, IconName::Settings, "Settings"),
            (Act::Quit, IconName::Power, "Quit"),
        ]
    }

    fn slots(&self) -> Vec<Slot> {
        let inner = W - PAD * 2.0;
        let mut out = Vec::new();
        let mut y = HEAD_H;
        if self.has_track {
            y += LABEL_H;
            out.push(Slot { act: Act::Show, x: 0.0, y, w: inner, h: TRACK_H, r: ROW_R });
            y += TRACK_H;
            let top = y + (TRANSPORT_H - BTN) / 2.0;
            for (k, act) in [(-1.0, Act::Prev), (0.0, Act::PlayPause), (1.0, Act::Next)] {
                let x = inner / 2.0 - BTN / 2.0 + k * (BTN + BTN_GAP);
                out.push(Slot { act, x, y: top, w: BTN, h: BTN, r: BTN / 2.0 });
            }
            y += TRANSPORT_H;
        }
        y += SEP_H;
        for (act, ..) in self.actions() {
            out.push(Slot { act, x: 0.0, y, w: inner, h: ACT_H, r: ROW_R });
            y += ACT_H;
        }
        out
    }

    /// The window's size in unscaled px.
    fn size(&self) -> (f32, f32) {
        let inner = self.slots().last().map(|s| s.y + s.h).unwrap_or(HEAD_H);
        (W, inner + PAD * 2.0)
    }
}

/// The highlight: where it slides from and to, and how visible it is.
#[derive(Clone, Copy)]
struct Pill {
    from: [f32; 6],
    to: [f32; 6],
    at: Instant,
}

impl Pill {
    /// (x, y, w, h, radius, alpha) now, and whether it has arrived.
    fn now(&self) -> ([f32; 6], bool) {
        let t = if motion::style() == Style::Off {
            1.0
        } else {
            let ms = motion::scaled(SLIDE_MS).max(1) as f32;
            (self.at.elapsed().as_secs_f32() * 1000.0 / ms).clamp(0.0, 1.0)
        };
        let e = 1.0 - (1.0 - t).powi(3);
        let mut v = [0.0; 6];
        for i in 0..6 {
            v[i] = self.from[i] + (self.to[i] - self.from[i]) * e;
        }
        (v, t >= 1.0)
    }
}

pub struct TrayPopup {
    state: Entity<AppState>,
    model: Model,
    slots: Vec<Slot>,
    tx: flume::Sender<SystemEvent>,
    hi: Option<usize>,
    pill: Option<Pill>,
    focus: FocusHandle,
    done: bool,
}

impl TrayPopup {
    fn new(state: Entity<AppState>, model: Model, tx: flume::Sender<SystemEvent>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Clicking anywhere else closes it, like a menu.
        cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() {
                this.close(window);
            }
        })
        .detach();
        // The song and play state can change while it is open.
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { state, slots: model.slots(), model, tx, hi: None, pill: None, focus, done: false }
    }

    fn close(&mut self, window: &mut Window) {
        if !self.done {
            self.done = true;
            window.remove_window();
        }
    }

    fn run(&mut self, act: Act, window: &mut Window) {
        let _ = self.tx.send(SystemEvent::Tray(act.tray()));
        if !act.stays_open() {
            self.close(window);
        }
    }

    /// Moves the highlight to slot `i` (or away with `None`).
    fn hover(&mut self, i: Option<usize>, cx: &mut Context<Self>) {
        if self.hi == i {
            return;
        }
        self.hi = i;
        let cur = self.pill.map(|p| p.now().0).unwrap_or([0.0; 6]);
        let to = match i.and_then(|i| self.slots.get(i)) {
            Some(s) => [s.x, s.y, s.w, s.h, s.r, 1.0],
            None => [cur[0], cur[1], cur[2], cur[3], cur[4], 0.0],
        };
        // From nothing it fades in where it lands; otherwise it slides.
        let from = if cur[5] < 0.05 { [to[0], to[1], to[2], to[3], to[4], 0.0] } else { cur };
        self.pill = Some(Pill { from, to, at: Instant::now() });
        cx.notify();
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.slots.len();
        if n == 0 {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => self.close(window),
            "down" | "tab" | "right" => self.hover(Some(self.hi.map_or(0, |i| (i + 1) % n)), cx),
            "up" | "left" => self.hover(Some(self.hi.map_or(n - 1, |i| (i + n - 1) % n)), cx),
            "enter" | "space" => {
                if let Some(s) = self.hi.and_then(|i| self.slots.get(i)).copied() {
                    self.run(s.act, window);
                }
            }
            _ => {}
        }
    }

    fn slot_index(&self, act: Act) -> usize {
        self.slots.iter().position(|s| s.act == act).unwrap_or(0)
    }

    /// A hoverable, clickable box for `act`.
    fn hit(&self, act: Act, cx: &mut Context<Self>) -> Stateful<Div> {
        let i = self.slot_index(act);
        div()
            .id(("tray-slot", i))
            .flex_none()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                if *h {
                    this.hover(Some(i), cx);
                }
            }))
            .on_click(cx.listener(move |this, _, window, _| this.run(act, window)))
    }

    fn header(&self, cx: &App) -> Div {
        let p = &self.state.read(cx).player;
        let sub = match (&p.current, p.playing) {
            (None, _) => "Nothing playing",
            (Some(_), true) => "Playing",
            (Some(_), false) => "Paused",
        };
        div()
            .h(px(HEAD_H))
            .flex_none()
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .size(px(30.0))
                    .flex_none()
                    .rounded_full()
                    .bg(c(ACCENT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::assets::mark(15.0, c(ON_ACCENT))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(div().text_size(tx(13.5)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child("noxx"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .when(p.playing && p.current.is_some(), |d| {
                                d.child(div().size(px(6.0)).flex_none().rounded_full().bg(c(OK)))
                            })
                            .child(div().truncate().text_size(tx(11.0)).text_color(c(MUTE)).child(sub)),
                    ),
            )
    }

    fn track_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let (art, title, artist) = match &self.state.read(cx).player.current {
            Some(t) => (t.artwork.clone(), t.title.clone(), t.artist.clone()),
            None => (None, "Nothing playing".to_string(), String::new()),
        };
        self.hit(Act::Show, cx)
            .w_full()
            .h(px(TRACK_H))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(rx(ROW_R))
            .child(super::widgets::cover(art.as_deref(), COVER, 8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(div().truncate().text_size(tx(12.5)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(title))
                    .child(div().truncate().text_size(tx(10.5)).text_color(c(MUTE)).child(artist)),
            )
            .into_any_element()
    }

    fn transport(&self, cx: &mut Context<Self>) -> AnyElement {
        let playing = self.state.read(cx).player.playing;
        let mut row = div().relative().w_full().h(px(TRANSPORT_H)).flex_none();
        let top = (TRANSPORT_H - BTN) / 2.0;
        for (act, glyph) in [
            (Act::Prev, IconName::SkipBack),
            (Act::PlayPause, if playing { IconName::Pause } else { IconName::Play }),
            (Act::Next, IconName::SkipForward),
        ] {
            let s = self.slots[self.slot_index(act)];
            let main = act == Act::PlayPause;
            let mut b = self
                .hit(act, cx)
                .absolute()
                .left(px(s.x))
                .top(px(top))
                .size(px(BTN))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center();
            if main {
                b = b.bg(c(ACCENT));
            }
            row = row.child(b.child(
                svg()
                    .path(glyph.path())
                    .size(px(if main { 16.0 } else { 15.0 }))
                    .text_color(if main { c(ON_ACCENT) } else { c(TEXT) }),
            ));
        }
        row.into_any_element()
    }
}

impl Render for TrayPopup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().relative().flex().flex_col().p(px(PAD));
        if let Some(p) = self.pill {
            let ([x, y, w, h, r, a], finished) = p.now();
            if !finished {
                window.request_animation_frame();
            }
            if a > 0.01 {
                list = list.child(
                    div()
                        .absolute()
                        .left(px(PAD + x))
                        .top(px(PAD + y))
                        .w(px(w))
                        .h(px(h))
                        .rounded(rx(r))
                        .bg(c(TEXT).opacity(0.07 * a)),
                );
            }
        }
        list = list.child(self.header(cx));
        if self.model.has_track {
            list = list
                .child(
                    div()
                        .h(px(LABEL_H))
                        .flex_none()
                        .px(px(12.0))
                        .flex()
                        .items_end()
                        .pb(px(6.0))
                        .child(super::widgets::tiny("Now playing")),
                )
                .child(self.track_row(cx))
                .child(self.transport(cx));
        }
        list = list.child(
            div()
                .h(px(SEP_H))
                .flex_none()
                .flex()
                .items_center()
                .px(px(12.0))
                .child(div().h(px(1.0)).w_full().bg(ca(SEP))),
        );
        for (act, glyph, label) in self.model.actions() {
            let danger = act == Act::Quit;
            let tone = if danger { c(DANGER) } else { c(TEXT) };
            list = list.child(
                self.hit(act, cx)
                    .w_full()
                    .h(px(ACT_H))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(rx(ROW_R))
                    .child(svg().path(glyph.path()).size(px(15.0)).flex_none().text_color(if danger { c(DANGER) } else { c(DIM) }))
                    .child(div().text_size(tx(12.5)).text_color(tone).child(label)),
            );
        }

        div()
            .id("tray-popup")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.key(ev, window, cx)))
            .size_full()
            .font_family(INTER_FAMILY)
            .bg(c(RAISED))
            .child(
                div()
                    .id("tray-panel")
                    .size_full()
                    .overflow_hidden()
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        if !*h {
                            this.hover(None, cx);
                        }
                    }))
                    .child(list)
                    .with_animation("tray-in", motion::anim(160), |d, t| d.opacity(t).mt(px(10.0 * (1.0 - t)))),
            )
    }
}

/// Puts the window by the cursor inside the monitor's work area (physical pixels), on top,
/// rounded like Windows 11's own menus (with their shadow), and focused.
#[cfg(windows)]
fn place(hwnd: isize, x: i32, y: i32, work: [i32; 4], w: i32, h: i32) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos};
    let gap = 8;
    let [l, t, r, b] = [work[0] + gap, work[1] + gap, work[2] - gap, work[3] - gap];
    let left = (x - w).clamp(l, (r - w).max(l));
    let top = (y - h).clamp(t, (b - h).max(t));
    unsafe {
        let pref = DWMWCP_ROUND;
        DwmSetWindowAttribute(
            hwnd as _,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &pref as *const _ as *const std::ffi::c_void,
            std::mem::size_of_val(&pref) as u32,
        );
        SetWindowPos(hwnd as _, HWND_TOPMOST, left, top, w, h, SWP_SHOWWINDOW);
        SetForegroundWindow(hwnd as _);
    }
}

#[cfg(not(windows))]
fn place(_: isize, _: i32, _: i32, _: [i32; 4], _: i32, _: i32) {}

struct Open(Option<AnyWindowHandle>);
impl Global for Open {}

/// Opens the popup for a right-click at (`x`, `y`) (physical pixels; `work` is that
/// monitor's work area), replacing one already open.
pub fn open(state: Entity<AppState>, sys: SystemHandle, x: i32, y: i32, work: [i32; 4], cx: &mut App) {
    cx.defer(move |cx| {
        if let Some(old) = cx.try_global::<Open>().and_then(|o| o.0) {
            let _ = old.update(cx, |_, w, _| w.remove_window());
        }
        let window_visible = sys
            .hwnd()
            .map(|h| crate::system::window::is_visible(h) && !crate::system::window::is_minimized(h))
            .unwrap_or(true);
        let model = Model { has_track: state.read(cx).player.current.is_some(), window_visible, mini_open: super::mini::is_open(cx) };
        let (w, h) = model.size();
        let (lw, lh) = (f32::from(px(w)), f32::from(px(h)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(gpui_kit::px(-10000.0), gpui_kit::px(-10000.0)),
                size: size(gpui_kit::px(lw), gpui_kit::px(lh)),
            })),
            titlebar: None,
            focus: true,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            app_id: Some("noxx".into()),
            ..Default::default()
        };
        let tx = sys.sender();
        // Opening a window is async since gpui-pre 0.3.16: place it once it is there.
        let opened = cx.open_window(options, move |window, cx| cx.new(|cx| TrayPopup::new(state, model, tx, window, cx)));
        cx.spawn(async move |cx| {
            let handle = match opened.await {
                Ok(h) => h,
                Err(e) => {
                    log::warn!("tray popup: {e:#}");
                    return;
                }
            };
            let at = cx
                .update(|cx| {
                    cx.set_global(Open(Some(handle.into())));
                    handle
                        .update(cx, |_, window, _| crate::system::window::hwnd_of(window).map(|h| (h, window.scale_factor())))
                        .ok()
                        .flatten()
                });
            if let Some((hwnd, scale)) = at {
                let (pw, ph) = ((lw * scale).round() as i32, (lh * scale).round() as i32);
                // Outside the update: moving the window re-enters GPUI's handlers.
                cx.background_executor().timer(Duration::from_millis(1)).await;
                place(hwnd, x, y, work, pw, ph);
                let _ = cx.update(|_| ());
            }
        })
        .detach();
    });
}
