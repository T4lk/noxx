//! Small building blocks shared by the views (noxx-switcher's widgets.rs,
//! plus covers, sliders and the player's icon buttons).

use super::{BoundsCell, NoxxApp, SliderDrag, motion};
use crate::assets::icon;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// Uppercase, bold, muted: noxx's tiny section label.
pub fn tiny(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(tx(10.5))
        .font_weight(FontWeight::BOLD)
        .text_color(c(MUTE))
        .child(text.into().to_uppercase())
}

/// Page title (look-noxx: 24px·fs, 800).
pub fn page_title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(tx(26.0))
        .line_height(tx(32.0))
        .font_weight(FontWeight::EXTRA_BOLD)
        .text_color(c(TEXT))
        .child(text.into())
}

/// Section title (700).
pub fn section_title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(tx(19.0))
        .font_weight(FontWeight::BOLD)
        .text_color(c(TEXT))
        .child(text.into())
}

pub fn pop_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: ca(RING),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
            inset: true,
        },
        BoxShadow {
            color: ca(0x00000099),
            offset: point(px(0.0), px(18.0)),
            blur_radius: px(48.0),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

pub fn ring() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: ca(RING),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(1.0),
        inset: true,
    }]
}

pub fn soft_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: ca(0x00000066),
        offset: point(px(0.0), px(8.0)),
        blur_radius: px(24.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

/// Records where its parent was laid out (parent must be `relative()`).
pub fn probe(cell: &BoundsCell) -> impl IntoElement {
    let cell = cell.clone();
    canvas(move |b, _, _| cell.set(b), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// The bounds cell of item `key` in pill group `group`.
fn pill_cell(group: &str, key: &str) -> String {
    format!("pc:{group}/{key}")
}

/// noxx's thin scrollbar (6 px thumb, shown on hover).
pub fn scrollbar<H: gpui_kit::component::scroll::ScrollbarHandle + Clone>(h: &H) -> AnyElement {
    use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
    Scrollbar::vertical(h)
        .mode(ScrollbarMode::Hover)
        .styles(|s| {
            s.track(|t| t.bg(c(PANEL).opacity(0.0)).width(px(10.0)))
                .thumb(|t| t.bg(c(HIGHEST)).width(px(6.0)).radius(px(3.0)))
                .thumb_hover(|t| t.bg(c(BRIGHT)).width(px(6.0)).radius(px(3.0)))
                .thumb_active(|t| t.bg(c(BRIGHTER)).width(px(6.0)).radius(px(3.0)))
        })
        .into_any_element()
}

/// noxx's spinner: a ring turning once every 0.9 s (a loop, not a transition).
pub fn spinner(id: impl Into<ElementId>, size: f32, color: Hsla) -> AnyElement {
    icon(IconName::LoaderCircle, size, color)
        .with_animation(
            id,
            Animation::new(Duration::from_millis(900)).repeat().with_max_fps(1.0 / crate::motion::frame().as_secs_f32().max(1.0 / 480.0)),
            |s, t| s.with_transformation(Transformation::rotate(percentage(t))),
        )
        .into_any_element()
}

pub fn centered_spinner(id: &'static str) -> AnyElement {
    div()
        .size_full()
        .min_h(px(200.0))
        .flex()
        .items_center()
        .justify_center()
        .child(spinner(id, 30.0, c(DIM)))
        .into_any_element()
}

pub fn empty_state(glyph: IconName, title: impl Into<SharedString>, body: Option<String>) -> AnyElement {
    div()
        .w_full()
        .py(px(60.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.0))
        .child(icon(glyph, 34.0, c(MUTE)))
        .child(
            div()
                .text_size(tx(16.0))
                .font_weight(FontWeight::BOLD)
                .text_color(c(TEXT))
                .child(title.into()),
        )
        .children(body.map(|b| {
            div()
                .max_w(px(420.0))
                .text_center()
                .text_size(tx(13.5))
                .text_color(c(DIM))
                .child(b)
        }))
        .into_any_element()
}

/// An image source from a URL or a local path.
pub fn image_source(s: &str) -> ImageSource {
    if s.starts_with("http://") || s.starts_with("https://") {
        ImageSource::from(SharedUri::from(s.to_string()))
    } else {
        ImageSource::from(PathBuf::from(s))
    }
}

/// The empty cover: a quiet tile with a note.
pub fn placeholder(size: f32, radius: f32) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .rounded(rx(radius))
        .bg(c(HOVER))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(IconName::Music, (size * 0.36).clamp(10.0, 48.0), c(MUTE)))
}

/// A square cover, loaded asynchronously with a placeholder while it loads
/// (and if it fails).
pub fn cover(src: Option<&str>, size: f32, radius: f32) -> AnyElement {
    cover_from(src, size, size, radius)
}

/// A cover drawn at `size` but fetched at `fetch` px: for covers whose size animates
/// (My Wave), so the source stays one image instead of switching resolution (and
/// flashing the placeholder) as the size crosses a CDN size step.
pub fn cover_from(src: Option<&str>, fetch: f32, size: f32, radius: f32) -> AnyElement {
    match src {
        Some(s) => img(image_source(&super::images::sized(s, fetch)))
            .size(px(size))
            .flex_none()
            .rounded(rx(radius))
            .object_fit(ObjectFit::Cover)
            .with_loading(move || placeholder(size, radius).into_any_element())
            .with_fallback(move || placeholder(size, radius).into_any_element())
            .into_any_element(),
        None => placeholder(size, radius).into_any_element(),
    }
}

/// A cover with only its left corners rounded (list tiles whose own left corners
/// it sits in: GPUI clips children to the parent's rectangle, not its rounding).
pub fn cover_left(src: Option<&str>, size: f32, radius: f32) -> AnyElement {
    match src {
        Some(s) => img(image_source(&super::images::sized(s, size)))
            .size(px(size))
            .flex_none()
            .rounded_l(rx(radius))
            .object_fit(ObjectFit::Cover)
            .with_loading(move || placeholder(size, radius).into_any_element())
            .with_fallback(move || placeholder(size, radius).into_any_element())
            .into_any_element(),
        None => placeholder(size, radius).into_any_element(),
    }
}

/// A round picture (artists, account).
pub fn avatar(src: Option<&str>, size: f32) -> AnyElement {
    cover(src, size, size / 2.0)
}

/// Four covers as a 2x2 collage (mix cards).
pub fn collage(covers: &[String], size: f32, radius: f32) -> AnyElement {
    if covers.len() < 4 {
        return cover(covers.first().map(|s| s.as_str()), size, radius);
    }
    let h = size / 2.0;
    let q = |i: usize| cover(Some(covers[i].as_str()), h, 0.0);
    div()
        .size(px(size))
        .flex_none()
        .rounded(rx(radius))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(div().flex().child(q(0)).child(q(1)))
        .child(div().flex().child(q(2)).child(q(3)))
        .into_any_element()
}

/// A small tooltip view.
pub struct Tip(pub SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .font_family(crate::assets::INTER_FAMILY)
            .px(px(9.0))
            .py(px(5.0))
            .rounded(rx(8.0))
            .bg(c(HIGHEST))
            .shadow(pop_shadow())
            .text_size(tx(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(TEXT))
            .child(self.0.clone())
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Raised fill (noxx `.btn`).
    Raised,
    /// The one near-white accent.
    Accent,
    Danger,
    /// No fill until hovered.
    Quiet,
    /// For buttons sitting on a raised group.
    OnRaised,
}

impl NoxxApp {
    /// A button with an optional icon and label (the switcher's `button`).
    pub fn button(
        &mut self,
        key: impl Into<SharedString>,
        glyph: Option<IconName>,
        label: Option<SharedString>,
        kind: Kind,
        h: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key: SharedString = key.into();
        let (rest, hover, press, fg) = match kind {
            Kind::Raised => (c(RAISED), c(HOVER), c(HIGHEST), c(TEXT)),
            Kind::Accent => (c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS), c(ON_ACCENT)),
            Kind::Danger => (c(DANGER), c(0xF49494), c(0xD96B6B), c(ON_ACCENT)),
            Kind::Quiet => (c(PANEL).opacity(0.0), c(HOVER), c(HIGHEST), c(DIM)),
            Kind::OnRaised => (c(HOVER), c(HIGHEST), c(BRIGHT), c(TEXT)),
        };
        let hovered = self.is_hover(&key);
        let fg = if kind == Kind::Quiet && hovered {
            c(TEXT)
        } else {
            fg
        };
        let icon_only = label.is_none();
        let mut b = self
            .surface(key, rest, hover, press, if h >= 36.0 { 10.0 } else { 8.0 }, cx)
            .h(px(h))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.0))
            .text_size(tx(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(fg)
            .cursor_pointer();
        b = if icon_only {
            b.w(px(h))
        } else {
            b.pl(px(if glyph.is_some() { 11.0 } else { 14.0 })).pr(px(14.0))
        };
        if let Some(g) = glyph {
            b = b.child(icon(g, if h >= 36.0 { 16.0 } else { 15.0 }, fg));
        }
        if let Some(l) = label {
            b = b.child(l);
        }
        b
    }

    /// A square icon button (playbar controls, row actions): no fill until
    /// hovered, `on` = accent fill.
    pub fn icon_btn(
        &mut self,
        key: impl Into<SharedString>,
        glyph: IconName,
        size: f32,
        glyph_size: f32,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key: SharedString = key.into();
        let hovered = self.is_hover(&key);
        let (rest, hover, press) = if on {
            (c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS))
        } else {
            (c(PANEL).opacity(0.0), c(HOVER), c(HIGHEST))
        };
        let fg = if on {
            c(ON_ACCENT)
        } else if hovered {
            c(TEXT)
        } else {
            c(DIM)
        };
        self.surface(key, rest, hover, press, 8.0, cx)
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon(glyph, glyph_size, fg))
    }

    /// The sliding selection pill of a group (see [`motion::pill`]): put it as
    /// the first child of the group's `relative()` container, and give each item
    /// `pill_probe(&group, key)` with the group key returned here (unique in the
    /// frame, so two groups can never measure or drive each other's pill).
    pub fn group_pill(&mut self, group: &str, sel: Option<&str>, color: Hsla, radius: f32, path: motion::Path, ms: u64) -> (AnyElement, SharedString) {
        let (group, slot) = self.pills.claim(group);
        let sel = sel.map(|k| (SharedString::from(k.to_string()), self.cell(&pill_cell(&group, k))));
        (motion::pill(slot, sel, color, rx(radius), path, ms), group)
    }

    /// Records an item's bounds for its group's pill (the item must be `relative()`).
    pub fn pill_probe(&mut self, group: &str, key: &str) -> AnyElement {
        let cell = self.cell(&pill_cell(group, key));
        probe(&cell).into_any_element()
    }

    /// A segmented control (noxx `.th-seg`, the switcher's `segmented`): the
    /// accent thumb slides to the picked option, hovers fade.
    pub fn segmented<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        options: &[(T, &'static str)],
        current: T,
        on_pick: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let sel = options.iter().position(|(v, _)| *v == current).map(|i| format!("{key}-{i}"));
        let (thumb, grp) = self.group_pill(&format!("seg:{key}"), sel.as_deref(), c(ACCENT), 7.0, motion::Path::Slide, motion::FADE_MS);
        let mut seg = div()
            .relative()
            .p(px(3.0))
            .rounded(rx(10.0))
            .bg(c(HIGHEST))
            .flex()
            .flex_none()
            .gap(px(2.0))
            .child(thumb);
        for (i, (val, label)) in options.iter().enumerate() {
            let on = *val == current;
            let k = format!("{key}-{i}");
            let hovered = self.is_hover(&k);
            let val = *val;
            let pick = on_pick.clone();
            let clear = c(HIGHEST).opacity(0.0);
            let probe = self.pill_probe(&grp, &k);
            seg = seg.child(
                self.surface(
                    k,
                    clear,
                    if on { clear } else { c(HOVER) },
                    if on { clear } else { c(RAISED) },
                    7.0,
                    cx,
                )
                .child(probe)
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(tx(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if on {
                    c(ON_ACCENT)
                } else if hovered {
                    c(TEXT)
                } else {
                    c(DIM)
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, w, cx| {
                    pick(this, val, w, cx);
                    cx.notify();
                }))
                .child(*label),
            );
        }
        seg
    }

    /// A noxx switch (38×22, the switcher's look): the knob slides 16 px and
    /// its colour fades with the track's; nothing replays when it mounts.
    pub fn toggle(&mut self, key: &str, on: bool) -> AnyElement {
        let track = self
            .fades
            .layer(key, if on { c(ACCENT) } else { c(HIGHEST) }, 11.0);
        let knob = self.tweens.get(&format!("{key}-knob"));
        let (off_c, on_c) = (c(MUTE), c(GROUND));
        div()
            .w(px(38.0))
            .h(px(22.0))
            .flex_none()
            .relative()
            .child(track)
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, cx| {
                        let t = motion::drive(&knob, if on { 1.0 } else { 0.0 }, motion::FADE_MS, window, cx);
                        let k = crate::theme::scale();
                        let d = gpui_kit::px(16.0 * k);
                        let at = point(b.origin.x + gpui_kit::px((3.0 + 16.0 * t) * k), b.origin.y + gpui_kit::px(3.0 * k));
                        window.paint_quad(fill(Bounds::new(at, size(d, d)), motion::mix(off_c, on_c, t)).corner_radii(d / 2.0));
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element()
    }

    /// A horizontal slider (noxx `.nx-range`): 4 px track (6 on hover), fill
    /// TEXT (accent while held), knob shown on hover. `set` runs live while
    /// dragging; double-click resets to `reset`.
    #[allow(clippy::too_many_arguments)]
    pub fn slider(
        &mut self,
        key: &str,
        value: f32,
        lo: f32,
        hi: f32,
        step: f32,
        reset: Option<f32>,
        width: Option<f32>,
        set: impl Fn(&mut Self, f32, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.slider_with(key, value, lo, hi, step, reset, width, Rc::new(set), None, cx)
    }

    /// [`Self::slider`] with an optional `commit` run when the slider is let
    /// go (the switcher's `slider_commit`): then `live` only previews while
    /// held, and a double-click reset or the wheel commit straight away.
    #[allow(clippy::too_many_arguments)]
    pub fn slider_with(
        &mut self,
        key: &str,
        value: f32,
        lo: f32,
        hi: f32,
        step: f32,
        reset: Option<f32>,
        width: Option<f32>,
        live: Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)>,
        commit: Option<Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let k: SharedString = SharedString::from(key.to_string());
        let cell = self.cell(key);
        let held = self.drag.as_ref().is_some_and(|d| d.key == k);
        let hovered = self.is_hover(key) || held;
        let frac = ((value - lo) / (hi - lo)).clamp(0.0, 1.0);
        let bipolar = lo < 0.0 && hi > 0.0;
        let zero = ((0.0 - lo) / (hi - lo)).clamp(0.0, 1.0);
        // What a reset or a wheel step applies: the commit when there is one.
        let set: Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)> = commit.clone().unwrap_or_else(|| live.clone());
        let set2 = set.clone();
        let live2 = live.clone();
        let commit2 = commit.clone();
        let track_h = if hovered { 6.0 } else { 4.0 };
        let fill_col = if held { c(ACCENT) } else { c(TEXT).opacity(0.82) };
        let (fill_l, fill_w) = if bipolar {
            (zero.min(frac), (frac - zero).abs())
        } else {
            (0.0, frac)
        };
        let k_hover = k.clone();
        let mut el = div()
            .id(k.clone())
            .h(px(20.0))
            .relative()
            .flex()
            .items_center()
            .cursor_pointer()
            .when_some(width, |d, w| d.w(px(w)).flex_none())
            .when(width.is_none(), |d| d.w_full())
            .child(probe(&cell))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                if *h {
                    this.hover = Some(k_hover.clone());
                } else if this.hover.as_ref() == Some(&k_hover) {
                    this.hover = None;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        if let Some(r) = reset {
                            set2(this, r, cx);
                        }
                        return;
                    }
                    this.begin_drag(
                        SliderDrag {
                            key: k.clone(),
                            lo,
                            hi,
                            step,
                            vertical: false,
                            live: live2.clone(),
                            commit: commit2.clone(),
                            last: value,
                        },
                        ev.position,
                        cx,
                    );
                }),
            )
            // Only the volume slider takes the wheel (Tauri app.js:2977); every other
            // slider lets it scroll the page, so scrolling past one never changes it.
            .when(key == "volume", |d| d.on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(gpui_kit::px(20.0)).y);
                if dy == 0.0 {
                    return;
                }
                let st = if step > 0.0 { step } else { (hi - lo) / 100.0 };
                let span = (hi - lo) / 20.0;
                let delta = (span / st).round().max(1.0) * st * dy.signum();
                set(this, (value + delta).clamp(lo, hi), cx);
                cx.stop_propagation();
            })))
            .child(
                div()
                    .w_full()
                    .h(px(track_h))
                    .rounded(rx(3.0))
                    .bg(c(TEXT).opacity(0.14))
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .h_full()
                            .left(relative(fill_l))
                            .w(relative(fill_w))
                            .rounded(rx(3.0))
                            .bg(fill_col),
                    ),
            );
        if bipolar {
            el = el.child(
                div()
                    .absolute()
                    .top(px(5.0))
                    .left(relative(zero))
                    .ml(px(-1.0))
                    .w(px(2.0))
                    .h(px(10.0))
                    .rounded(rx(1.0))
                    .bg(c(MUTE)),
            );
        }
        if hovered {
            el = el.child(
                div()
                    .absolute()
                    .top(px(3.0))
                    .left(relative(frac))
                    .ml(px(-7.0))
                    .size(px(14.0))
                    .rounded_full()
                    .bg(if held { c(ACCENT) } else { c(TEXT) })
                    .when(held, |d| {
                        d.shadow(vec![BoxShadow {
                            color: c(ACCENT).opacity(0.16),
                            offset: point(px(0.0), px(0.0)),
                            blur_radius: px(0.0),
                            spread_radius: px(6.0),
                            inset: false,
                        }])
                    }),
            );
        }
        el.into_any_element()
    }

    /// A vertical fader (EQ bands): bipolar around 0.
    #[allow(clippy::too_many_arguments)]
    pub fn fader(
        &mut self,
        key: &str,
        value: f32,
        lo: f32,
        hi: f32,
        height: f32,
        set: impl Fn(&mut Self, f32, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let k: SharedString = SharedString::from(key.to_string());
        let cell = self.cell(key);
        let held = self.drag.as_ref().is_some_and(|d| d.key == k);
        let frac = ((value - lo) / (hi - lo)).clamp(0.0, 1.0);
        let zero = ((0.0 - lo) / (hi - lo)).clamp(0.0, 1.0);
        let set: Rc<dyn Fn(&mut NoxxApp, f32, &mut Context<NoxxApp>)> = Rc::new(set);
        let (top, h) = if frac >= zero {
            (1.0 - frac, frac - zero)
        } else {
            (1.0 - zero, zero - frac)
        };
        div()
            .id(k.clone())
            .w(px(28.0))
            .h(px(height))
            .flex_none()
            .relative()
            .flex()
            .justify_center()
            .cursor_pointer()
            .child(probe(&cell))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        set(this, 0.0, cx);
                        return;
                    }
                    this.begin_drag(
                        SliderDrag {
                            key: k.clone(),
                            lo,
                            hi,
                            step: 0.5,
                            vertical: true,
                            live: set.clone(),
                            commit: None,
                            last: value,
                        },
                        ev.position,
                        cx,
                    );
                }),
            )
            .child(
                div()
                    .w(px(4.0))
                    .h_full()
                    .rounded(rx(2.0))
                    .bg(c(TEXT).opacity(0.14))
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .w_full()
                            .top(relative(top))
                            .h(relative(h))
                            .rounded(rx(2.0))
                            .bg(if held { c(ACCENT) } else { c(TEXT).opacity(0.82) }),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(7.0))
                    .top(relative(1.0 - frac))
                    .mt(px(-7.0))
                    .size(px(14.0))
                    .rounded_full()
                    .bg(if held { c(ACCENT) } else { c(TEXT) })
                    .shadow(ring()),
            )
            .into_any_element()
    }

    /// A dropdown: the current value, opening a menu of choices.
    pub fn dropdown(
        &mut self,
        key: &str,
        current: String,
        choices: Vec<(String, super::Cmd)>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cell = self.cell(key);
        let cell2 = cell.clone();
        let cur = current.clone();
        let hovered = self.is_hover(key);
        self.surface(key.to_string(), c(HIGHEST), c(BRIGHT), c(BRIGHTER), 9.0, cx)
            .h(px(32.0))
            .min_w(px(width))
            .pl(px(12.0))
            .pr(px(9.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .cursor_pointer()
            .child(probe(&cell))
            .child(
                div()
                    .text_size(tx(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(TEXT))
                    .truncate()
                    .child(current),
            )
            .child(icon(
                IconName::ChevronDown,
                13.0,
                if hovered { c(TEXT) } else { c(DIM) },
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                let b = cell2.get();
                let items: Vec<super::Item> = choices
                    .iter()
                    .map(|(label, cmd)| super::Item::act(label.clone(), None, cmd.clone()).checked(*label == cur))
                    .collect();
                let w = f32::from(b.size.width).max(200.0) / scale();
                this.open_menu(point(b.left(), b.bottom() + gpui_kit::px(6.0)), items, w, cx);
            }))
            .into_any_element()
    }
}

/// A drag ghost for queue rows.
pub struct DragGhost {
    pub title: SharedString,
    pub artist: SharedString,
    pub artwork: Option<String>,
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .font_family(crate::assets::INTER_FAMILY)
            .w(px(240.0))
            .p(px(6.0))
            .rounded(rx(10.0))
            .bg(c(POP))
            .shadow(pop_shadow())
            .flex()
            .items_center()
            .gap(px(10.0))
            .opacity(0.95)
            .child(cover(self.artwork.as_deref(), 32.0, 6.0))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(tx(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(TEXT))
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(tx(11.5))
                            .text_color(c(DIM))
                            .child(self.artist.clone()),
                    ),
            )
    }
}
