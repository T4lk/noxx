//! Context menus (with submenus), modals and toasts: hand-rolled overlay
//! layers on the root, like noxx-switcher's overlay.rs, in the Expressive
//! look: round menus of pill items that pop open, modals that grow in with
//! a shape-badged title and pill buttons, and pill toasts that slide up.

use super::actions::combo_label;
use super::expressive::{CLOVER_4, COOKIE_9, COOKIE_12, FLOWER, SOFT_BURST, SUNNY, shape_badge};
use super::widgets::{Kind, cover, pop_shadow, tiny};
use super::{Cmd, NoxxApp};
use crate::app_state::{SignInStep, ToastKind};
use crate::assets::icon;
use crate::model::{Shortcut, TrackRow};
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::time::Duration;

const ITEM_H: f32 = 38.0;
/// Menu rows on a touch screen (the compact bottom sheet).
const TOUCH_ITEM_H: f32 = 48.0;
const SEP_H: f32 = 11.0;
const HEAD_H: f32 = 30.0;
const PAD: f32 = 8.0;
/// Compact sheet: the track header (a 48 px cover) and the grab handle above it.
const SHEET_HEAD_H: f32 = 64.0;
const GRAB_H: f32 = 22.0;
/// Compact sheet: dragged down this far, it closes.
const SHEET_DISMISS: f32 = 80.0;
const SHEET_IN_MS: u64 = 200;
const SHEET_OUT_MS: u64 = 160;
/// Menus, their item pills, modals.
const MENU_R: f32 = 20.0;
const ITEM_R: f32 = 14.0;
const MODAL_R: f32 = 28.0;
/// Compact: the gap between a modal and the screen's sides.
const MODAL_MARGIN: f32 = 16.0;

pub enum Item {
    Act {
        label: SharedString,
        icon: Option<IconName>,
        cmd: Cmd,
        danger: bool,
        check: bool,
    },
    Sub {
        label: SharedString,
        icon: Option<IconName>,
        items: Vec<Item>,
    },
    Sep,
    Head(SharedString),
}

impl Item {
    pub fn act(label: impl Into<SharedString>, icon: Option<IconName>, cmd: Cmd) -> Item {
        Item::Act {
            label: label.into(),
            icon,
            cmd,
            danger: false,
            check: false,
        }
    }
    pub fn sub(label: impl Into<SharedString>, icon: Option<IconName>, items: Vec<Item>) -> Item {
        Item::Sub {
            label: label.into(),
            icon,
            items,
        }
    }
    pub fn checked(mut self, on: bool) -> Item {
        if let Item::Act { check, .. } = &mut self {
            *check = on;
        }
        self
    }
    pub fn danger(mut self) -> Item {
        if let Item::Act { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }
    fn height(&self) -> f32 {
        self.height_at(ITEM_H)
    }
    /// With rows `row_h` tall (the touch sheet's are taller).
    fn height_at(&self, row_h: f32) -> f32 {
        match self {
            Item::Act { .. } | Item::Sub { .. } => row_h,
            Item::Sep => SEP_H,
            Item::Head(_) => HEAD_H,
        }
    }
}

pub struct Menu {
    pub pos: Point<Pixels>,
    pub items: Vec<Item>,
    pub epoch: u64,
    pub width: f32,
    pub hi: Option<usize>,
    pub sub: Option<usize>,
    pub sub_gen: u64,
    /// Compact sheet: how far its grab handle is dragged down.
    pub drag: f32,
    /// Compact sheet: let go short of closing, it slides back up from here (`.1` counts
    /// the releases, so each one plays).
    pub settle: (f32, u64),
    /// Compact sheet: sliding away; the menu goes once it is out.
    pub closing: bool,
}

impl Menu {
    pub fn new(pos: Point<Pixels>, items: Vec<Item>, epoch: u64, width: f32) -> Self {
        Self {
            pos,
            items,
            epoch,
            width,
            hi: None,
            sub: None,
            sub_gen: 0,
            drag: 0.0,
            settle: (0.0, 0),
            closing: false,
        }
    }
}

fn list_height(items: &[Item]) -> f32 {
    items.iter().map(Item::height).sum::<f32>() + PAD * 2.0
}

fn offset_of(items: &[Item], ix: usize) -> f32 {
    PAD + items[..ix].iter().map(Item::height).sum::<f32>()
}

pub enum ModalKind {
    /// New playlist; the song is added to it once made.
    CreatePlaylist(Option<TrackRow>),
    Shortcuts,
    SignIn,
    /// Rename a local playlist (id, current name).
    RenamePlaylist(String, String),
    /// Delete a local playlist (id, name).
    DeletePlaylist(String, String),
    /// Paste the Spotify `sp_dc` cookie (masked input), or, where the platform has an in-app
    /// sign-in page (Android), open Spotify's login there and read the cookie from it.
    SpotifySignIn,
    SpotifySignOut,
}

/// Spotify's login page; it ends on open.spotify.com, which sets `sp_dc`.
const SPOTIFY_LOGIN: &str = "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F";

/// Sign-ins open their page inside the app (Android) instead of asking for a pasted value.
fn in_app_sign_in() -> bool {
    noxx_core::platform::has_web_login()
}

pub struct Modal {
    pub kind: ModalKind,
    pub epoch: u64,
}

/// The card that shows [`SignInStep`].
#[derive(Clone)]
pub struct SignCard {
    id: u64,
    step: SignInStep,
    /// Counts the steps shown, each fades in.
    change: u64,
    leaving: bool,
}

pub struct Toast {
    pub id: u64,
    pub text: SharedString,
    pub kind: ToastKind,
    pub leaving: bool,
}

enum Side {
    Main,
    Sub(usize),
}

impl NoxxApp {
    /// A menu's rows. `touch`: taller rows and no hover (a tap opens a submenu).
    fn menu_rows(
        &mut self,
        items: &[Item],
        level: usize,
        hi: Option<usize>,
        open_sub: Option<usize>,
        touch: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let row_h = if touch { TOUCH_ITEM_H } else { ITEM_H };
        let mut out = Vec::new();
        for (i, it) in items.iter().enumerate() {
            match it {
                Item::Sep => out.push(
                    div()
                        .h(px(SEP_H))
                        .flex()
                        .items_center()
                        .px(px(12.0))
                        .child(div().h(px(1.0)).w_full().bg(ca(SEP)))
                        .into_any_element(),
                ),
                Item::Head(t) => out.push(
                    div()
                        .h(px(HEAD_H))
                        .px(px(14.0))
                        .flex()
                        .items_end()
                        .pb(px(6.0))
                        .child(tiny(t.clone()))
                        .into_any_element(),
                ),
                Item::Act {
                    label,
                    icon: glyph,
                    cmd,
                    danger,
                    check,
                } => {
                    let on = hi == Some(i);
                    let fg = if *danger { c(DANGER) } else { c(TEXT) };
                    let cmd = cmd.clone();
                    let key = format!("mi-{level}-{i}");
                    let mut row = self
                        .menu_fill(&key, on)
                        .id(SharedString::from(key))
                        .h(px(row_h))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .cursor_pointer()
                        .when(!touch, |d| {
                            d.on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                if *h && let Some(m) = &mut this.menu {
                                    if level == 0 {
                                        m.hi = Some(i);
                                        m.sub = None;
                                    }
                                    cx.notify();
                                }
                            }))
                        })
                        .on_click(cx.listener(move |this, _, w, cx| this.run(cmd.clone(), w, cx)));
                    if let Some(g) = glyph {
                        row = row.child(icon(*g, 16.0, if *danger { c(DANGER) } else if on { c(TEXT) } else { c(DIM) }));
                    }
                    row = row
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(tx(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(label.clone()),
                        )
                        .when(*check, |d| d.child(icon(IconName::Check, 15.0, c(ACCENT))));
                    out.push(row.into_any_element());
                }
                Item::Sub { label, icon: glyph, .. } => {
                    let on = hi == Some(i) || open_sub == Some(i);
                    let key = format!("mi-{level}-{i}");
                    let open = move |this: &mut Self, cx: &mut Context<Self>| {
                        if let Some(m) = &mut this.menu {
                            m.hi = Some(i);
                            if m.sub != Some(i) {
                                m.sub = Some(i);
                                m.sub_gen += 1;
                            }
                            cx.notify();
                        }
                    };
                    // Hover opens it; a click (or a tap, where nothing hovers) too.
                    let mut row = self
                        .menu_fill(&key, on)
                        .id(SharedString::from(key))
                        .h(px(row_h))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .cursor_pointer()
                        .when(!touch, |d| {
                            d.on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                if *h {
                                    open(this, cx)
                                }
                            }))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| open(this, cx)));
                    if let Some(g) = glyph {
                        row = row.child(icon(*g, 16.0, if on { c(TEXT) } else { c(DIM) }));
                    }
                    row = row
                        .child(
                            div()
                                .flex_1()
                                .text_size(tx(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(c(TEXT))
                                .child(label.clone()),
                        )
                        .child(icon(IconName::ChevronRight, 14.0, c(MUTE)));
                    out.push(row.into_any_element());
                }
            }
        }
        out
    }

    /// A menu row's pill fill, cross-faded.
    fn menu_fill(&mut self, key: &str, on: bool) -> Div {
        let layer = self
            .fades
            .layer(key, if on { c(BRIGHT) } else { c(POP).opacity(0.0) }, ITEM_R);
        div().relative().rounded(rx(ITEM_R)).child(layer)
    }

    fn menu_panel(&mut self, side: Side, at: Point<Pixels>, width: f32, max_h: f32, full_h: f32, cx: &mut Context<Self>) -> AnyElement {
        let Some(m) = self.menu.as_ref() else {
            return div().into_any_element();
        };
        let (epoch, rows) = match side {
            Side::Main => {
                let (hi, sub) = (m.hi, m.sub);
                let epoch = SharedString::from(format!("menu-{}", m.epoch));
                let items = std::mem::take(&mut self.menu.as_mut().expect("menu").items);
                let rows = self.menu_rows(&items, 0, hi, sub, false, cx);
                self.menu.as_mut().expect("menu").items = items;
                (epoch, rows)
            }
            Side::Sub(s) => {
                let epoch = SharedString::from(format!("sub-{}-{}", m.epoch, m.sub_gen));
                let mut items = Vec::new();
                if let Some(Item::Sub { items: sub, .. }) = self.menu.as_mut().expect("menu").items.get_mut(s) {
                    items = std::mem::take(sub);
                }
                let rows = self.menu_rows(&items, 1, None, None, false, cx);
                if let Some(Item::Sub { items: sub, .. }) = self.menu.as_mut().expect("menu").items.get_mut(s) {
                    *sub = items;
                }
                (epoch, rows)
            }
        };
        div()
            .id(epoch.clone())
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(px(width))
            .max_h(gpui_kit::px(max_h))
            .overflow_y_scroll().restrict_scroll_to_axis()
            .p(px(PAD))
            .rounded(rx(MENU_R))
            .bg(c(POP))
            .shadow(pop_shadow())
            .flex()
            .flex_col()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(rows)
            // Pops open: unrolls from the top while it fades in and settles.
            .with_animation(epoch, motion::anim(motion::MENU_MS + 60), move |d, t| {
                let h = full_h.min(max_h);
                d.opacity((t * 1.6).min(1.0)).max_h(gpui_kit::px(h * (0.55 + 0.45 * t))).mt(px(-6.0 * (1.0 - t)))
            })
            .into_any_element()
    }

    pub(super) fn menu_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.menu.as_ref()?;
        let lay = self.layout(window, cx);
        if lay.compact {
            return Some(self.menu_sheet(lay, window, cx));
        }
        let m = self.menu.as_ref()?;
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let k = crate::theme::scale();
        let w = m.width * k;
        let max_h = vh - 16.0;
        let h = (list_height(&m.items) * k).min(max_h);
        let x = f32::from(m.pos.x).min(vw - w - 8.0).max(8.0);
        let y = f32::from(m.pos.y).min(vh - h - 8.0).max(8.0);
        let sub = m.sub.and_then(|s| match &m.items[s] {
            Item::Sub { items, .. } => Some((s, list_height(items) * k)),
            _ => None,
        });
        let sub_y = sub.map(|(s, sh)| {
            let top = y + (offset_of(&m.items, s) - PAD) * k;
            top.min(vh - sh - 8.0).max(8.0)
        });
        let sub_w = 220.0 * k;
        let sub_x = if x + w + sub_w - 4.0 > vw - 8.0 {
            x - sub_w + 4.0
        } else {
            x + w - 4.0
        };
        let p = gpui_kit::px;
        let width = m.width;
        let main = self.menu_panel(Side::Main, point(p(x), p(y)), width, max_h, h, cx);
        let subp = sub.map(|(s, sh)| {
            self.menu_panel(Side::Sub(s), point(p(sub_x), p(sub_y.unwrap_or(y))), 220.0, max_h, sh, cx)
        });
        Some(
            div()
                .id("menu-layer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.notify();
                    }),
                )
                .child(main)
                .children(subp)
                .into_any_element(),
        )
    }

    /// Closes the menu. The compact sheet slides away first ([`SHEET_OUT_MS`]); a desktop
    /// menu goes at once.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.menu.as_mut() else { return };
        if !super::frame_layout().compact || motion::style() == motion::Style::Off {
            self.menu = None;
            cx.notify();
            return;
        }
        if m.closing {
            return;
        }
        m.closing = true;
        let epoch = m.epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(motion::scaled(SHEET_OUT_MS) + 10)).await;
            let _ = this.update(cx, |this, cx| {
                if this.menu.as_ref().is_some_and(|m| m.epoch == epoch && m.closing) {
                    this.menu = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Compact: the menu as a bottom sheet over a scrim, with touch-sized rows under the
    /// song it is about. A submenu replaces the list, under a row that goes back. It slides
    /// up from its full height, slides away when closed, and follows its grab handle down
    /// (past [`SHEET_DISMISS`] it closes).
    fn menu_sheet(&mut self, lay: super::Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(m) = self.menu.as_mut() else {
            return div().into_any_element();
        };
        let (epoch, sub_gen, sub) = (m.epoch, m.sub_gen, m.sub);
        let (drag, settle, closing) = (m.drag, m.settle, m.closing);
        let mut items = std::mem::take(&mut m.items);
        let sub_label = sub.and_then(|s| match items.get(s) {
            Some(Item::Sub { label, .. }) => Some(label.clone()),
            _ => None,
        });
        let head = menu_track(&items).map(sheet_track_head);
        let sep = || div().h(px(SEP_H)).flex().items_center().px(px(12.0)).child(div().h(px(1.0)).w_full().bg(ca(SEP)));
        let mut rows = Vec::new();
        let mut rows_h = PAD;
        match (sub, &sub_label) {
            (Some(s), Some(label)) => {
                let back = self
                    .menu_fill("mi-back", false)
                    .id("mi-back")
                    .h(px(TOUCH_ITEM_H))
                    .px(px(14.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(m) = &mut this.menu {
                            m.sub = None;
                            m.hi = None;
                            m.sub_gen += 1;
                            cx.notify();
                        }
                    }))
                    .child(icon(IconName::ChevronLeft, 18.0, c(DIM)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(tx(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(TEXT))
                            .child(label.clone()),
                    );
                rows.push(back.into_any_element());
                rows.push(sep().into_any_element());
                rows_h += TOUCH_ITEM_H + SEP_H;
                if let Some(Item::Sub { items: list, .. }) = items.get_mut(s) {
                    let list_items = std::mem::take(list);
                    rows_h += list_items.iter().map(|i| i.height_at(TOUCH_ITEM_H)).sum::<f32>();
                    rows.extend(self.menu_rows(&list_items, 1, None, None, true, cx));
                    if let Some(Item::Sub { items: list, .. }) = items.get_mut(s) {
                        *list = list_items;
                    }
                }
            }
            _ => {
                rows_h += items.iter().map(|i| i.height_at(TOUCH_ITEM_H)).sum::<f32>();
                rows = self.menu_rows(&items, 0, None, None, true, cx);
            }
        }
        if let Some(m) = self.menu.as_mut() {
            m.items = items;
        }
        let k = crate::theme::scale();
        let vh = f32::from(window.viewport_size().height);
        let max_h = vh * 0.8;
        // The sheet's height (as laid out below), for sliding it in and out by all of it.
        let head_h = if head.is_some() { SHEET_HEAD_H + SEP_H } else { 0.0 };
        let full_h = ((10.0 + GRAB_H + head_h + rows_h) * k + lay.inset_bottom + 10.0).min(max_h);

        // The grab handle and the song: dragging them down pulls the sheet with the finger.
        let grab = div()
            .flex_none()
            .relative()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(GRAB_H))
                    .flex()
                    .justify_center()
                    .child(div().w(px(36.0)).h(px(4.0)).rounded(rx(2.0)).bg(c(TEXT).opacity(0.24))),
            )
            .when_some(head, |d, h| d.child(h).child(sep()))
            .child(super::touch::touch_pan(
                "menu-sheet",
                |this, moved, done, cx| {
                    let Some(m) = this.menu.as_mut() else { return };
                    if m.closing {
                        return;
                    }
                    let y = f32::from(moved.y).max(0.0);
                    if !done {
                        m.drag = y;
                    } else if y > SHEET_DISMISS {
                        crate::system::haptic::tick(crate::system::haptic::HapticKind::Confirm);
                        this.close_menu(cx);
                        return;
                    } else {
                        m.settle = (y, m.settle.1 + 1);
                        m.drag = 0.0;
                    }
                    cx.notify();
                },
                cx,
            ));

        let sheet = div()
            .id(SharedString::from(format!("sheet-{epoch}")))
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .max_h(gpui_kit::px(max_h))
            .pt(px(10.0))
            .px(px(8.0))
            .pb(px(lay.inset_bottom + 10.0))
            .rounded_t(rx(MODAL_R))
            .bg(c(POP))
            .shadow(pop_shadow())
            .flex()
            .flex_col()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(grab)
            .child(
                div()
                    .id(SharedString::from(format!("sheet-rows-{epoch}-{sub_gen}")))
                    .flex_shrink_1()
                    .min_h_0()
                    .pt(px(PAD))
                    .overflow_y_scroll().restrict_scroll_to_axis()
                    .flex()
                    .flex_col()
                    .children(rows)
                    .with_animation(("sheet-rows", sub_gen), motion::anim(motion::FADE_MS), |d, t| d.opacity(t)),
            );
        // One motion at a time: sliding away (from where the finger left it), sliding back
        // up after a short drag, or sliding in from its full height. The finger's drag adds.
        let at = move |d: Stateful<Div>, off: f32| d.bottom(gpui_kit::px(-(off + drag)));
        let sheet = if closing {
            sheet
                .with_animation(("sheet-out", epoch), motion::anim(SHEET_OUT_MS), move |d, t| at(d, (full_h - drag) * t))
                .into_any_element()
        } else if settle.1 > 0 {
            sheet
                .with_animation(("sheet-settle", settle.1), motion::anim(motion::FADE_MS), move |d, t| at(d, settle.0 * (1.0 - t)))
                .into_any_element()
        } else {
            sheet
                .with_animation(("sheet-in", epoch), motion::anim(SHEET_IN_MS), move |d, t| at(d, full_h * (1.0 - t)))
                .into_any_element()
        };
        // The scrim lightens as the sheet is pulled down, and fades with it.
        let dim = 1.0 - (drag / full_h.max(1.0)).clamp(0.0, 1.0) * 0.6;
        let layer = div()
            .id("menu-layer")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(ca(SCRIM))
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_menu(cx)))
            .child(sheet);
        if closing {
            layer
                .with_animation(("sheet-scrim-out", epoch), motion::anim(SHEET_OUT_MS), move |d, t| d.opacity(dim * (1.0 - t)))
                .into_any_element()
        } else {
            layer
                .with_animation(("sheet-scrim", epoch), motion::anim(120), move |d, t| d.opacity(t * dim))
                .into_any_element()
        }
    }

    // ------------------------------------------------------------ modals

    pub fn open_modal(&mut self, kind: ModalKind, window: &mut Window, cx: &mut Context<Self>) {
        self.modal_seq += 1;
        self.menu = None;
        let (value, placeholder) = match &kind {
            ModalKind::CreatePlaylist(_) => ("", "My playlist"),
            ModalKind::RenamePlaylist(_, name) => (name.as_str(), "Playlist name"),
            ModalKind::SpotifySignIn if !in_app_sign_in() => ("", "sp_dc cookie value"),
            _ => ("", ""),
        };
        let (value, placeholder) = (value.to_string(), placeholder.to_string());
        let has_input = matches!(kind, ModalKind::CreatePlaylist(_) | ModalKind::RenamePlaylist(..)) || matches!(kind, ModalKind::SpotifySignIn if !in_app_sign_in());
        let masked = matches!(kind, ModalKind::SpotifySignIn);
        self.modal = Some(Modal {
            kind,
            epoch: self.modal_seq,
        });
        if has_input {
            self.modal_input.update(cx, |s, cx| {
                s.set_masked(masked, window, cx);
                s.set_value(value.clone(), window, cx);
                s.set_placeholder(placeholder.clone(), window, cx);
            });
            let h = self.modal_input.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        }
        cx.notify();
    }

    pub fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.modal.as_ref().map(|m| &m.kind), Some(ModalKind::SpotifySignIn)) {
            // Don't keep a pasted sign-in cookie around in the shared input.
            self.modal_input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.modal = None;
        self.rebinding = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn confirm_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.modal.take() else { return };
        let text = self.modal_input.read(cx).value().trim().to_string();
        match m.kind {
            ModalKind::CreatePlaylist(t) => {
                let name = if text.is_empty() { "My playlist".to_string() } else { text };
                self.state.update(cx, |s, cx| s.create_playlist(name, t, cx));
            }
            ModalKind::SignIn => self.state.update(cx, |s, cx| s.sign_in(false, cx)),
            ModalKind::RenamePlaylist(id, _) => {
                if !text.is_empty() {
                    self.state.update(cx, |s, cx| s.rename_playlist(&id, text, cx));
                }
            }
            ModalKind::DeletePlaylist(id, _) => {
                self.state.update(cx, |s, cx| s.delete_playlist(&id, cx));
                if self.route == super::Route::Playlist(id) {
                    self.go_back(cx);
                }
            }
            ModalKind::SpotifySignIn if in_app_sign_in() => {
                if let Some(page) = crate::system::dialogs::web_login(SPOTIFY_LOGIN, &["https://open.spotify.com/"], "sp_dc") {
                    cx.spawn(async move |this, cx| {
                        let r = page.await;
                        let _ = this.update(cx, |this, cx| {
                            this.state.update(cx, |s, cx| match r.map(|p| p.cookie("sp_dc")) {
                                Ok(Some(sp_dc)) => s.spotify_sign_in(sp_dc, cx),
                                Ok(None) => s.toast_err("Spotify didn't finish the sign-in. Try again.", cx),
                                Err(e) => s.toast_err(e, cx),
                            })
                        });
                    })
                    .detach();
                }
            }
            ModalKind::SpotifySignIn => {
                if text.is_empty() {
                    self.modal = Some(m);
                    return;
                }
                self.modal_input.update(cx, |s, cx| s.set_value("", window, cx));
                self.state.update(cx, |s, cx| s.spotify_sign_in(text, cx));
            }
            ModalKind::SpotifySignOut => self.state.update(cx, |s, cx| s.spotify_sign_out(cx)),
            ModalKind::Shortcuts => {}
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn modal_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.modal.as_ref()?;
        let epoch = m.epoch;
        let (title, body, ok, input, width): (&str, Option<String>, Option<&str>, bool, f32) = match &m.kind {
            ModalKind::CreatePlaylist(t) => (
                "New playlist",
                Some(match t {
                    Some(t) => format!("Make a playlist and add “{}” to it.", t.title),
                    None => "Give your playlist a name.".to_string(),
                }),
                Some("Create"),
                true,
                420.0,
            ),
            ModalKind::SignIn => (
                "Connect SoundCloud",
                Some(if in_app_sign_in() {
                    "Sign in to sync your likes and playlists. Your likes sync on launch and every 30 minutes. \
                     SoundCloud's sign-in page opens inside noxx: sign in with your email there. Continue with \
                     Google finishes in Chrome, but only connects for a day."
                        .to_string()
                } else if self.state.read(cx).has_sign_in_window() {
                    "Brings in your likes and playlists. A window opens with SoundCloud's own sign-in page and closes by itself \
                     once you're signed in. noxx never sees your password. “Use my browser” only connects for a day."
                        .to_string()
                } else {
                    "Brings in your likes and playlists. Your browser opens and shows the steps. This connects noxx for about a day.".to_string()
                }),
                Some(if in_app_sign_in() {
                    "Open sign-in"
                } else if self.state.read(cx).has_sign_in_window() {
                    "Open sign-in window"
                } else {
                    "Open browser"
                }),
                false,
                480.0,
            ),
            ModalKind::Shortcuts => ("Keyboard shortcuts", None, None, false, 560.0),
            ModalKind::RenamePlaylist(..) => ("Rename playlist", None, Some("Rename"), true, 420.0),
            ModalKind::DeletePlaylist(_, name) => (
                "Delete playlist?",
                Some(format!("“{name}” will be deleted. The songs stay in your library.")),
                Some("Delete"),
                false,
                420.0,
            ),
            ModalKind::SpotifySignIn if in_app_sign_in() => (
                "Sign in to Spotify",
                Some(
                    "Spotify's sign-in page opens inside noxx. Sign in with your email and password, a \
                     one-time code sent by email, or Continue with Google (it asks for your Google \
                     password: this page can't use the phone's Google sign-in). noxx keeps only the \
                     session cookie, in its data folder, to read your Liked songs."
                        .to_string(),
                ),
                Some("Open sign-in"),
                false,
                480.0,
            ),
            ModalKind::SpotifySignIn => (
                "Sign in to Spotify",
                Some(
                    "noxx can't show Spotify's sign-in page inside the app yet. Sign in at open.spotify.com                      in your browser, copy the value of its sp_dc cookie (developer tools → Application →                      Cookies) and paste it here. noxx keeps it in its data folder to read your Liked songs."
                        .to_string(),
                ),
                Some("Sign in"),
                true,
                480.0,
            ),
            ModalKind::SpotifySignOut => (
                "Sign out of Spotify",
                Some("noxx forgets your Spotify sign-in. Playlists you already imported stay.".to_string()),
                Some("Sign out"),
                false,
                420.0,
            ),
        };
        let shortcuts = matches!(m.kind, ModalKind::Shortcuts);
        // Connecting SoundCloud: the sign-in window, or the user's own browser.
        let both_ways = matches!(m.kind, ModalKind::SignIn) && self.state.read(cx).has_sign_in_window();
        let danger = matches!(m.kind, ModalKind::DeletePlaylist(..) | ModalKind::SpotifySignOut);
        let (glyph, a, b) = match &m.kind {
            ModalKind::CreatePlaylist(_) => (IconName::ListPlus, COOKIE_9, FLOWER),
            ModalKind::Shortcuts => (IconName::Keyboard, CLOVER_4, COOKIE_12),
            ModalKind::SignIn => (IconName::Cloud, SUNNY, COOKIE_9),
            ModalKind::RenamePlaylist(..) => (IconName::Pencil, FLOWER, CLOVER_4),
            ModalKind::DeletePlaylist(..) => (IconName::Trash, SOFT_BURST, COOKIE_12),
            ModalKind::SpotifySignIn => (IconName::LogIn, COOKIE_12, SUNNY),
            ModalKind::SpotifySignOut => (IconName::LogOut, SOFT_BURST, FLOWER),
        };
        let focused = self.modal_input.read(cx).focus_handle(cx).is_focused(window);
        // Compact: near the full width, and above where the keyboard comes up when the
        // modal has a field.
        let lay = self.layout(window, cx);
        let width = if lay.compact { width.min(lay.vw - 2.0 * MODAL_MARGIN) } else { width };
        let mut panel = div()
            .id("modal")
            .max_h(px(f32::from(window.viewport_size().height) / scale() * 0.84))
            .bg(c(PANEL))
            .rounded(rx(MODAL_R))
            .p(px(if lay.compact { 22.0 } else { 28.0 }))
            .shadow(sheet_shadow())
            .flex()
            .flex_col()
            .gap(px(12.0))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(sheet_head(("modal-badge", epoch), a, b, glyph, title, danger))
            .children(body.map(|b| {
                div()
                    .text_size(tx(14.0))
                    .line_height(tx(21.0))
                    .text_color(c(DIM))
                    .child(b)
            }))
            .when(input, |d| d.child(field(focused, div().flex_1().min_w_0().child(Input::new(&self.modal_input).appearance(false))).mt(px(6.0))));
        if shortcuts {
            panel = panel.child(self.shortcuts_table(cx));
        }
        let cancel = self
            .button(
                "modal-cancel",
                None,
                Some(if ok.is_some() { "Cancel" } else { "Close" }.into()),
                Kind::OnRaised,
                40.0,
                cx,
            )
            .on_click(cx.listener(|this, _, w, cx| this.close_modal(w, cx)));
        let own_browser = both_ways.then(|| {
            self.button("modal-own-browser", None, Some("Use my browser".into()), Kind::OnRaised, 40.0, cx).on_click(cx.listener(|this, _, w, cx| {
                this.close_modal(w, cx);
                this.state.update(cx, |s, cx| s.sign_in(true, cx));
            }))
        });
        let mut buttons = div().mt(px(12.0)).flex().justify_end().gap(px(10.0)).child(cancel).children(own_browser);
        if let Some(ok) = ok {
            buttons = buttons.child(
                self.button("modal-ok", None, Some(ok.to_string().into()), if danger { Kind::Danger } else { Kind::Accent }, 40.0, cx)
                    .on_click(cx.listener(|this, _, w, cx| this.confirm_modal(w, cx))),
            );
        }
        let panel = grow_in(panel.child(buttons), ("modal-pop", epoch), width);
        Some(
            div()
                .id("modal-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(ca(SCRIM))
                .flex()
                .justify_center()
                .map(|d| {
                    if lay.compact && input {
                        d.items_start().pt(px(lay.inset_top + COMPACT_TOPBAR_H + 16.0))
                    } else {
                        d.items_center()
                    }
                })
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, w, cx| this.close_modal(w, cx)))
                .child(panel)
                .with_animation(("modal-scrim", epoch), motion::anim(120), |d, t| d.opacity(t))
                .into_any_element(),
        )
    }

    /// Shortcuts: action | in noxx (click, then press keys; Backspace clears).
    fn shortcuts_table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let keys = self.state.read(cx).prefs.keys.clone();
        let mut col = div()
            .id("shortcuts")
            .flex()
            .flex_col()
            .max_h(px(440.0))
            .min_h_0()
            .flex_shrink_1()
            .overflow_y_scroll().restrict_scroll_to_axis()
            .child(
                div()
                    .flex()
                    .py(px(6.0))
                    .child(div().flex_1().child(tiny("Action")))
                    .child(div().w(px(180.0)).child(tiny("In noxx"))),
            );
        for sc in Shortcut::ALL {
            if sc == Shortcut::ShowWindow {
                continue;
            }
            let combos = keys.get(&sc).cloned().unwrap_or_default();
            let listening = self.rebinding == Some(sc);
            let label = if listening {
                "Press keys…".to_string()
            } else if combos.is_empty() {
                "—".to_string()
            } else {
                combos.iter().map(|c| combo_label(c)).collect::<Vec<_>>().join("  or  ")
            };
            let key = format!("sc-{sc:?}");
            let cell = self
                .surface(
                    key,
                    if listening { c(ACCENT) } else { c(RAISED) },
                    if listening { c(ACCENT) } else { c(HOVER) },
                    c(HIGHEST),
                    16.0,
                    cx,
                )
                .w(px(180.0))
                .h(px(32.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(tx(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if listening { c(ON_ACCENT) } else { c(TEXT) })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.rebinding = Some(sc);
                    cx.notify();
                }));
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .py(px(3.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(tx(13.5))
                            .text_color(c(TEXT))
                            .child(sc.name()),
                    )
                    .child(cell),
            );
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_shrink_1()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(tx(12.5))
                    .text_color(c(DIM))
                    .child("Click a shortcut, then press the keys. Backspace clears it, Esc cancels. Esc closes menus and the full-screen lyrics; F opens them."),
            )
            .child(col)
            .into_any_element()
    }

    // ------------------------------------------------------------ toasts

    /// `AppState::sign_in_step` changed: the card comes, changes or goes.
    pub(super) fn sign_in_changed(&mut self, cx: &mut Context<Self>) {
        let step = self.state.read(cx).sign_in_step.clone();
        match (step, &mut self.sign_card) {
            (Some(step), Some(card)) if !card.leaving => {
                card.step = step;
                card.change += 1;
            }
            (Some(step), card) => {
                let id = card.as_ref().map_or(0, |c| c.id) + 1;
                *card = Some(SignCard { id, step, change: 0, leaving: false });
            }
            (None, Some(card)) if !card.leaving => {
                card.leaving = true;
                let id = card.id;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(motion::FADE_MS + 20)).await;
                    let _ = this.update(cx, |this, cx| {
                        // Kept until then only to fade out; a new one has another id.
                        if this.sign_card.as_ref().is_some_and(|c| c.id == id && c.leaving) {
                            this.sign_card = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            (None, _) => {}
        }
        cx.notify();
    }

    /// Connecting SoundCloud, until it is done: what to do in the sign-in window, and the
    /// buttons for when it doesn't close by itself.
    fn sign_in_card(&mut self, from: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let SignCard { id, step, change, leaving } = self.sign_card.clone()?;
        let (glyph, title, desc) = match &step {
            SignInStep::Open { again: false } => (IconName::LogIn, "Signing in to SoundCloud".to_string(), "Its window closes once you're signed in. Signed in and still open? Press Finish."),
            SignInStep::Open { again: true } => (IconName::LogIn, "Not signed in yet".to_string(), "SoundCloud's window is open again. Sign in there, then press Finish."),
            SignInStep::Finishing => (IconName::RefreshCw, "Finishing…".to_string(), "Connecting noxx to your SoundCloud account."),
            SignInStep::Done(text) => (IconName::Check, text.clone(), "Your likes and playlists are on their way."),
        };
        let done = matches!(step, SignInStep::Done(_));
        let mut buttons = div().flex().flex_none().items_center().gap(px(6.0));
        if matches!(step, SignInStep::Open { .. }) {
            buttons = buttons
                .child(
                    self.button("sign-show", None, Some("Show window".into()), Kind::OnRaised, 32.0, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.sign_in(false, cx)))),
                )
                .child(
                    self.button("sign-finish", None, Some("Finish".into()), Kind::Accent, 32.0, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, _| s.finish_sign_in()))),
                )
                .child(
                    self.button("sign-cancel", Some(IconName::X), None, Kind::OnRaised, 32.0, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.cancel_sign_in(cx)))),
                );
        }
        let inside = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .size(px(36.0))
                    .flex_none()
                    .rounded_full()
                    .bg(c(ACCENT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, 18.0, c(ON_ACCENT))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.0))
                    .child(div().text_size(tx(14.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(title))
                    .child(div().text_size(tx(12.5)).text_color(c(crate::theme::MUTE)).child(desc)),
            )
            .child(buttons)
            .with_animation(("sign-step", change), motion::anim(motion::FADE_MS), |d, t| d.opacity(t));
        let card = div()
            .w(px(560.0))
            .max_w_full()
            .p(px(12.0))
            .rounded(rx(24.0))
            .bg(if done { blend(HIGHEST, ACCENT, 0.18) } else { c(HIGHEST) })
            .shadow(pop_shadow())
            .occlude()
            .child(inside);
        Some(if leaving {
            card.with_animation(("sign-out", id), motion::anim(motion::FADE_MS), |d, t| d.relative().opacity(1.0 - t).top(px(14.0 * t))).into_any_element()
        } else {
            card.with_animation(("sign-in", id), motion::anim(motion::FADE_MS), move |d, t| d.relative().opacity(t).top(px(from * (1.0 - t)))).into_any_element()
        })
    }

    pub(super) fn toasts_layer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Compact draws a tab bar (it records its bounds each frame): sit above it and
        // the mini player. Cleared here so a window grown out of compact forgets it.
        let compact = self.cells.get(super::mobile::NAV_CELL).is_some_and(|cell| {
            let on = f32::from(cell.get().size.height) > 0.0;
            cell.set(Bounds::default());
            on
        });
        if self.toasts.is_empty() && self.sign_card.is_none() {
            return None;
        }
        // Now Playing has no mini player and its controls fill the bottom: toasts drop in
        // at the top instead, under the status bar and the page's 44 px header.
        let top = compact && self.route == super::Route::NowPlaying;
        let (inset_top, inset_bottom) = crate::system::insets();
        let bottom = if compact {
            COMPACT_NOW_H + COMPACT_NAV_H + inset_bottom + 12.0
        } else {
            NOW_H + 30.0
        };
        // Toasts slide in from the edge they sit at.
        let from = if top { -28.0 } else { 28.0 };
        let mut col = div().flex().flex_col().items_center().gap(px(8.0)).when(compact, |d| d.px(px(MODAL_MARGIN)));
        col = col.children(self.sign_in_card(from, cx));
        for t in &self.toasts {
            let err = t.kind == ToastKind::Error;
            let body = div()
                .max_w(px(560.0))
                .min_h(px(44.0))
                .pl(px(6.0))
                .pr(px(20.0))
                .py(px(6.0))
                .rounded(rx(22.0))
                .bg(if err { blend(HIGHEST, DANGER, 0.22) } else { c(HIGHEST) })
                .shadow(pop_shadow())
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .size(px(32.0))
                        .flex_none()
                        .rounded_full()
                        .bg(if err { c(DANGER) } else { c(ACCENT) })
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(if err { IconName::TriangleAlert } else { IconName::Check }, 16.0, c(ON_ACCENT))),
                )
                .child(
                    div()
                        .text_size(tx(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(TEXT))
                        .child(t.text.clone()),
                );
            let el = if t.leaving {
                body.with_animation(("toast-out", t.id), motion::anim(motion::FADE_MS), |d, t| {
                    // An offset, not a margin: the other toasts keep their places.
                    d.relative().opacity(1.0 - t).top(px(14.0 * t))
                })
                .into_any_element()
            } else {
                // Slides up out of the player bar with a little overshoot.
                body.with_animation(("toast-in", t.id), motion::anim(motion::MODAL_MS * 2).with_easing(motion::ease_spring), move |d, t| {
                    d.relative().opacity(t.min(1.0)).top(px(from * (1.0 - t)))
                })
                .into_any_element()
            };
            col = col.child(el);
        }
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .map(|d| if top { d.top(px(inset_top + 60.0)) } else { d.bottom(px(bottom)) })
                .flex()
                .justify_center()
                .child(col)
                .into_any_element(),
        )
    }
}

// ------------------------------------------------------------ dialog pieces
// (shared with the import dialog and the sound panel)

/// Under a dialog: a hairline ring and a deep, soft drop.
/// The song a track menu is about: its "Play next" (or like) row carries it.
fn menu_track(items: &[Item]) -> Option<&TrackRow> {
    items.iter().find_map(|i| match i {
        Item::Act { cmd: Cmd::PlayNext(t) | Cmd::ToggleLike(t), .. } => Some(t),
        _ => None,
    })
}

/// The compact menu sheet's header: the song's cover, title and artist.
fn sheet_track_head(t: &TrackRow) -> Div {
    div()
        .h(px(SHEET_HEAD_H))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(14.0))
        .child(cover(t.artwork.as_deref(), 48.0, 10.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(div().truncate().text_size(tx(15.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(t.title.clone()))
                .child(div().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(t.artist.clone())),
        )
}

pub(super) fn sheet_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow { color: ca(RING), offset: point(px(0.0), px(0.0)), blur_radius: px(0.0), spread_radius: px(1.0), inset: true },
        BoxShadow { color: ca(0x000000B3), offset: point(px(0.0), px(24.0)), blur_radius: px(70.0), spread_radius: px(0.0), inset: false },
    ]
}

/// A dialog's title next to its shape badge (accent, or danger for a destructive one).
pub(super) fn sheet_head(id: impl Into<ElementId>, a: usize, b: usize, glyph: IconName, title: impl Into<SharedString>, danger: bool) -> Div {
    let fill = if danger { c(DANGER) } else { c(ACCENT) };
    div()
        .flex()
        .items_center()
        .gap(px(14.0))
        .child(shape_badge(id, a, b, 48.0, fill, glyph, c(ON_ACCENT), 21.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(tx(21.0))
                .line_height(tx(27.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT))
                .child(title.into()),
        )
}

/// A pill text field holding `input`: an accent ring while focused.
pub(super) fn field(focused: bool, input: impl IntoElement) -> Div {
    div()
        .key_context("NoxxInput")
        .h(px(44.0))
        .px(px(18.0))
        .rounded(rx(22.0))
        .bg(if focused { c(HIGHEST) } else { c(RAISED) })
        .shadow(vec![BoxShadow {
            color: if focused { c(ACCENT).opacity(0.6) } else { ca(RING) },
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(if focused { 1.5 } else { 1.0 }),
            inset: true,
        }])
        .flex()
        .items_center()
        .gap(px(10.0))
        .text_size(tx(14.0))
        .child(input)
}

/// A dialog growing in: from 94% of its `width` (GPUI cannot scale a div, so
/// the width grows) while it fades in and settles.
pub(super) fn grow_in<E>(el: E, id: impl Into<ElementId>, width: f32) -> AnyElement
where
    E: IntoElement + Styled + AnimationExt + 'static,
{
    el.with_animation(id, motion::anim(motion::MODAL_MS + 40), move |d, t| {
        d.opacity((t * 1.4).min(1.0)).w(px(width * (0.94 + 0.06 * t))).mt(px(14.0 * (1.0 - t)))
    })
    .into_any_element()
}
