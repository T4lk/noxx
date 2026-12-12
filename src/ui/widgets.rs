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
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// Uppercase, bold, muted: noxx's tiny section label.
pub fn tiny(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(tx(10.5))
        .font_weight(FontWeight::BOLD)
        .text_color(c(MUTE_TEXT))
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

/// Under a slider knob: a soft drop at rest, an accent halo while held.
fn knob_shadow(held: bool) -> Vec<BoxShadow> {
    vec![if held {
        BoxShadow {
            color: c(ACCENT).opacity(0.18),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(7.0),
            inset: false,
        }
    } else {
        BoxShadow {
            color: ca(0x00000059),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(4.0),
            spread_radius: px(0.0),
            inset: false,
        }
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

thread_local! {
    /// [`hscroll`] rows that follow their open item: each one's scroll and the item it
    /// last opened on.
    static OPEN_ROWS: RefCell<HashMap<&'static str, (ScrollHandle, usize)>> = RefCell::new(HashMap::new());
}

/// A row that scrolls sideways (cards, chips). `bleed` runs it out that far past the
/// page's padding on both sides, keeping the padding inside (a phone's shelves reach the
/// screen's edges, so the next card peeks in). `open`: the open item and how many there
/// are; when it changes the row scrolls to it. These rows overflow by an item or two,
/// so one in the back half scrolls to the end, else to the start.
pub fn hscroll(id: &'static str, bleed: f32, row: impl IntoElement, open: Option<(usize, usize)>) -> AnyElement {
    let handle = open.map(|(ix, n)| {
        OPEN_ROWS.with(|m| {
            let mut m = m.borrow_mut();
            let (h, last) = m.entry(id).or_insert_with(|| (ScrollHandle::new(), usize::MAX));
            if *last != ix {
                *last = ix;
                let x = if 2 * ix >= n { -1.0e4 } else { 0.0 };
                h.set_offset(point(gpui_kit::px(x), gpui_kit::px(0.0)));
            }
            h.clone()
        })
    });
    div()
        .id(id)
        .map(|d| if bleed > 0.0 { d.mx(px(-bleed)) } else { d.w_full() })
        .flex()
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .when_some(handle, |d, h| d.track_scroll(&h))
        .child(div().flex().flex_none().px(px(bleed)).child(row))
        .into_any_element()
}

/// Cards `gap` apart in an [`hscroll`] row (`bleed`: see there; [`Layout::bleed`] for a
/// page's shelf).
pub fn shelf(id: &'static str, bleed: f32, items: Vec<AnyElement>, gap: f32) -> AnyElement {
    hscroll(id, bleed, div().flex().flex_none().gap(px(gap)).pb(px(6.0)).children(items), None)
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
    empty_state_with(glyph, title, body, None)
}

/// [`empty_state`] with an optional action (a pill) 16 px under the body.
pub fn empty_state_with(glyph: IconName, title: impl Into<SharedString>, body: Option<String>, action: Option<AnyElement>) -> AnyElement {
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
        .children(action.map(|a| div().pt(px(6.0)).child(a)))
        .into_any_element()
}

/// A load that failed: what to do, a "Try again" pill running `on_retry`, and the raw
/// error in a small line under it.
pub fn failed_state(err: &str, on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let retry = div()
        .id("failed-retry")
        .h(px(40.0))
        .pl(px(15.0))
        .pr(px(18.0))
        .rounded(rx(20.0))
        .bg(c(RAISED))
        .hover(|s| s.bg(c(HOVER)))
        .active(|s| s.bg(c(HIGHEST)))
        .flex()
        .items_center()
        .gap(px(7.0))
        .cursor_pointer()
        .text_size(tx(14.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c(TEXT))
        .child(icon(IconName::RefreshCw, 16.0, c(TEXT)))
        .child("Try again")
        .on_click(on_retry);
    let action = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.0))
        .child(retry)
        .when(!err.trim().is_empty(), |d| {
            d.child(div().max_w(px(420.0)).text_center().text_size(tx(12.0)).text_color(c(MUTE_TEXT)).line_clamp(2).child(err.trim().to_string()))
        })
        .into_any_element();
    empty_state_with(IconName::TriangleAlert, "Couldn't load this", Some("Check your connection and try again.".into()), Some(action))
}

/// A page whose data is still loading or failed to: the failure with a "Try again"
/// running `retry`, else a spinner, or with `rows` (a phone's lists) pulsing track-row
/// skeletons.
pub fn load_state(failed: Option<&str>, rows: bool, retry: impl Fn(&mut NoxxApp, &mut Context<NoxxApp>) + 'static, cx: &Context<NoxxApp>) -> AnyElement {
    match failed {
        Some(e) => failed_state(e, cx.listener(move |this, _, _, cx| retry(this, cx))),
        None if rows => skeleton_rows(8),
        None => centered_spinner("page-spin"),
    }
}

/// Placeholder track rows while a list loads: a cover square and two bars per row,
/// pulsing (one animation per row; still with motion off).
pub fn skeleton_rows(n: usize) -> AnyElement {
    let h = super::tracks::list_row_h();
    let art = if super::tracks::compact_rows() { row_avatar().0.max(48.0) } else { row_avatar().0 };
    let live = crate::motion::ui_motion();
    let fps = 1.0 / crate::motion::frame().as_secs_f32().max(1.0 / 480.0);
    let mut col = div().w_full().flex().flex_col();
    for i in 0..n {
        let row = div()
            .h(px(h))
            .w_full()
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(div().size(px(art)).flex_none().rounded(rx(10.0)).bg(c(RAISED)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(div().h(px(12.0)).w(relative(0.6)).rounded(rx(4.0)).bg(c(RAISED)))
                    .child(div().h(px(10.0)).w(relative(0.35)).rounded(rx(4.0)).bg(c(RAISED))),
            );
        col = col.child(if live {
            row.with_animation(
                ("skeleton-row", i as u64),
                Animation::new(Duration::from_millis(1200)).repeat().with_max_fps(fps.min(30.0)),
                |d, t| d.opacity(0.75 + 0.25 * (t * std::f32::consts::TAU).cos()),
            )
            .into_any_element()
        } else {
            row.opacity(0.75).into_any_element()
        });
    }
    col.into_any_element()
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
    match src {
        Some(s) => img(image_source(&super::images::sized(s, size)))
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

/// A round picture (artists, account).
pub fn avatar(src: Option<&str>, size: f32) -> AnyElement {
    cover(src, size, size / 2.0)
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

/// Segmented chips, switches and sliders (Material 3 Expressive sizes).
const SEG_H: f32 = 32.0;
const SW_W: f32 = 52.0;
const SW_H: f32 = 32.0;
const SLIDER_H: f32 = 24.0;

/// A button's fill at rest, hovered and pressed (cross-faded by [`NoxxApp::surface`]).
#[derive(Clone, Copy)]
pub struct Fill {
    pub rest: Hsla,
    pub hover: Hsla,
    pub press: Hsla,
}

impl Fill {
    /// A wash of `ink` at these opacities.
    pub fn ink(ink: Hsla, rest: f32, hover: f32, press: f32) -> Self {
        Self { rest: ink.opacity(rest), hover: ink.opacity(hover), press: ink.opacity(press) }
    }

    /// A wash of the text colour at these opacities.
    pub fn wash(rest: f32, hover: f32, press: f32) -> Self {
        Self::ink(c(TEXT), rest, hover, press)
    }

    /// Clear until hovered (most icon buttons).
    pub fn clear() -> Self {
        Self::wash(0.0, 0.1, 0.16)
    }

    /// A soft tonal circle.
    pub fn tonal() -> Self {
        Self::wash(0.08, 0.14, 0.2)
    }

    /// Clear until hovered, in the surface colours (dialogs' and panels' close buttons).
    pub fn quiet() -> Self {
        Self { rest: c(PANEL).opacity(0.0), hover: c(HOVER), press: c(HIGHEST) }
    }

    /// The accent (a toggled or primary button).
    pub fn accent() -> Self {
        Self { rest: c(ACCENT), hover: c(ACCENT_HOVER), press: c(ACCENT_PRESS) }
    }
}

/// A round icon button's look: `size` across, the glyph `glyph` px, its [`Fill`] and the
/// glyph's colour at rest and hovered (by default dim, brightening to the text colour).
#[derive(Clone, Copy)]
pub struct Round {
    pub size: f32,
    pub glyph: f32,
    pub fill: Fill,
    pub fg: (Hsla, Hsla),
}

impl Round {
    /// Clear until hovered, the glyph dim until hovered.
    pub fn new(size: f32, glyph: f32) -> Self {
        Self { size, glyph, fill: Fill::clear(), fg: (c(DIM), c(TEXT)) }
    }

    pub fn fill(self, fill: Fill) -> Self {
        Self { fill, ..self }
    }

    /// One glyph colour, hovered or not.
    pub fn fg(self, fg: Hsla) -> Self {
        Self { fg: (fg, fg), ..self }
    }

    /// The glyph's colour at rest and hovered.
    pub fn fg_hover(self, rest: Hsla, hover: Hsla) -> Self {
        Self { fg: (rest, hover), ..self }
    }

    /// When `on`, the accent fill with the glyph on it (a toggled button).
    pub fn on(self, on: bool) -> Self {
        if on { self.fill(Fill::accent()).fg(c(ON_ACCENT)) } else { self }
    }
}

/// A segmented control's look (see [`NoxxApp::segmented_with`]): the option height, the
/// track's fill, the label size, and whether it runs across the width (options share it).
#[derive(Clone, Copy)]
pub struct SegLook {
    pub h: f32,
    pub track: Hsla,
    pub text: f32,
    pub stretch: bool,
}

impl SegLook {
    /// The settings' control: 32 px options on the highest surface, sized to its labels.
    pub fn new() -> Self {
        SegLook { h: SEG_H, track: c(HIGHEST), text: 13.0, stretch: false }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The one near-white accent.
    Accent,
    Danger,
    /// No fill until hovered.
    Quiet,
    /// For buttons sitting on a raised group.
    OnRaised,
}

impl NoxxApp {
    /// A button with an optional icon and label: a fully round Material pill
    /// (round when it has no label).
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
            Kind::Accent => (c(ACCENT), c(ACCENT_HOVER), c(ACCENT_PRESS), c(ON_ACCENT)),
            Kind::Danger => (c(DANGER), crate::theme::blend(DANGER, TEXT, 0.12), crate::theme::blend(DANGER, 0x000000, 0.1), c(ON_ACCENT)),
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
            .surface(key, rest, hover, press, h / 2.0, cx)
            .h(px(h))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.0))
            .text_size(tx(if h >= 36.0 { 14.0 } else { 13.0 }))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .cursor_pointer();
        b = if icon_only {
            b.w(px(h))
        } else {
            let pad = (h * 0.5).clamp(14.0, 20.0);
            b.pl(px(if glyph.is_some() { pad - 3.0 } else { pad })).pr(px(pad))
        };
        if let Some(g) = glyph {
            b = b.child(icon(g, if h >= 36.0 { 16.0 } else { 15.0 }, fg));
        }
        if let Some(l) = label {
            b = b.child(l);
        }
        b
    }

    /// A centred round surface `r.size` across in `r`'s fill (see [`Self::round_btn`]),
    /// for a face other than a plain glyph (a heart, an avatar).
    pub fn round_surface(&mut self, key: impl Into<SharedString>, r: Round, cx: &mut Context<Self>) -> Stateful<Div> {
        let f = r.fill;
        self.surface(key, f.rest, f.hover, f.press, r.size / 2.0, cx)
            .size(px(r.size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
    }

    /// A round icon button: every round glyph button in the app, its look a [`Round`].
    pub fn round_btn(&mut self, key: impl Into<SharedString>, glyph: IconName, r: Round, cx: &mut Context<Self>) -> Stateful<Div> {
        let key: SharedString = key.into();
        let fg = if self.is_hover(&key) { r.fg.1 } else { r.fg.0 };
        self.round_surface(key, r, cx).child(icon(glyph, r.glyph, fg))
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

    /// noxx's chips: pills, the filled accent pill sliding to the picked one. They wrap
    /// onto more lines, or (`wrap` false) stay on one, for an [`hscroll`] row. `small`:
    /// 32 px tall (a list's filters) instead of 34 (tabs).
    #[allow(clippy::too_many_arguments)]
    pub fn chips<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        options: &[(T, String)],
        current: T,
        on_pick: impl Fn(&mut Self, T, &mut Context<Self>) + Clone + 'static,
        wrap: bool,
        small: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (h, pad, text, gap) = if small { (32.0, 14.0, 13.0, 6.0) } else { (34.0, 16.0, 13.5, 8.0) };
        let sel = options.iter().position(|(v, _)| *v == current).map(|i| format!("{key}-{i}"));
        let (thumb, grp) = self.group_pill(&format!("chips:{key}"), sel.as_deref(), c(ACCENT), h / 2.0, motion::Path::Slide, motion::FADE_MS);
        let mut row = div().relative().flex().when(wrap, |d| d.flex_wrap()).items_center().gap(px(gap)).child(thumb);
        for (i, (val, label)) in options.iter().enumerate() {
            let on = *val == current;
            let k = format!("{key}-{i}");
            let hovered = self.is_hover(&k);
            let probe = self.pill_probe(&grp, &k);
            let val = *val;
            let pick = on_pick.clone();
            let clear = c(TEXT).opacity(0.0);
            row = row.child(
                self.surface(
                    k,
                    if on { clear } else { c(TEXT).opacity(0.07) },
                    if on { clear } else { c(TEXT).opacity(0.12) },
                    if on { clear } else { c(TEXT).opacity(0.17) },
                    h / 2.0,
                    cx,
                )
                .child(probe)
                .flex_none()
                .h(px(h))
                .px(px(pad))
                .flex()
                .items_center()
                .text_size(tx(text))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on {
                    c(ON_ACCENT)
                } else if hovered {
                    c(TEXT)
                } else {
                    c(DIM)
                })
                .cursor_pointer()
                .child(label.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    pick(this, val, cx);
                    cx.notify();
                })),
            );
        }
        row.into_any_element()
    }

    /// A segmented control as Material chips: a pill track whose filled pill
    /// thumb slides to the picked option; the options are pills, hovers fade.
    pub fn segmented<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        options: &[(T, &'static str)],
        current: T,
        on_pick: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        self.segmented_with(key, options, current, on_pick, SegLook::new(), cx)
    }

    /// [`Self::segmented`] in the look `look` (taller, across the width, on its own track).
    pub fn segmented_with<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        options: &[(T, &'static str)],
        current: T,
        on_pick: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + Clone + 'static,
        look: SegLook,
        cx: &mut Context<Self>,
    ) -> Div {
        let h = look.h;
        let sel = options.iter().position(|(v, _)| *v == current).map(|i| format!("{key}-{i}"));
        let (thumb, grp) = self.group_pill(&format!("seg:{key}"), sel.as_deref(), c(ACCENT), h / 2.0, motion::Path::Slide, motion::FADE_MS);
        let mut seg = div()
            .relative()
            .p(px(4.0))
            .rounded(rx(h / 2.0 + 4.0))
            .bg(look.track)
            .flex()
            .when(look.stretch, |d| d.w_full())
            .when(!look.stretch, |d| d.flex_none())
            .gap(px(4.0))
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
                    if on { clear } else { c(BRIGHT) },
                    if on { clear } else { c(BRIGHTER) },
                    h / 2.0,
                    cx,
                )
                .child(probe)
                .h(px(h))
                .min_w(px(h))
                .when(look.stretch, |d| d.flex_1())
                .px(px(14.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(tx(look.text))
                .font_weight(FontWeight::MEDIUM)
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

    /// A Material 3 switch (52×32): an outlined track with a small knob when
    /// off; on, the track fills with the accent while the knob grows and
    /// slides over. Knob, size and outline move together; nothing replays
    /// when it mounts.
    pub fn toggle(&mut self, key: &str, on: bool) -> AnyElement {
        let track = self
            .fades
            .layer(key, if on { c(ACCENT) } else { c(HIGHEST) }, SW_H / 2.0);
        let knob = self.tweens.get(&format!("{key}-knob"));
        // Settings' switches report hover as `{key}-sw`: the off knob brightens.
        let off_c = if self.is_hover(&format!("{key}-sw")) { c(TEXT) } else { c(DIM) };
        let (on_c, ring) = (c(ON_ACCENT), c(MUTE));
        div()
            .w(px(SW_W))
            .h(px(SW_H))
            .flex_none()
            .relative()
            .child(track)
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, cx| {
                        let t = motion::drive(&knob, if on { 1.0 } else { 0.0 }, motion::FADE_MS, window, cx);
                        let k = crate::theme::scale();
                        let p = gpui_kit::px;
                        if t < 1.0 {
                            // The off track's outline.
                            window.paint_quad(
                                fill(b, ring.opacity(0.0))
                                    .border_widths(p(2.0 * k))
                                    .border_color(ring.opacity(1.0 - t))
                                    .corner_radii(rx(SW_H / 2.0)),
                            );
                        }
                        let d = 16.0 + 8.0 * t;
                        let mid = SW_H / 2.0 + (SW_W - SW_H) * t;
                        let at = point(b.origin.x + p((mid - d / 2.0) * k), b.origin.y + p((SW_H - d) / 2.0 * k));
                        let dd = p(d * k);
                        window.paint_quad(fill(Bounds::new(at, size(dd, dd)), motion::mix(off_c, on_c, t)).corner_radii(dd / 2.0));
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element()
    }

    /// A horizontal slider: a thick pill track filled with the accent and a
    /// round knob (bigger while hovered or held). `set` runs live while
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
        let track_h = if hovered { 12.0 } else { 10.0 };
        let fill_col = if held { c(ACCENT_HOVER) } else { c(ACCENT) };
        let (fill_l, fill_w) = if bipolar {
            (zero.min(frac), (frac - zero).abs())
        } else {
            (0.0, frac)
        };
        let k_hover = k.clone();
        let drag = {
            let k = k.clone();
            Rc::new(move |last: f32| SliderDrag {
                key: k.clone(),
                lo,
                hi,
                step,
                vertical: false,
                live: live2.clone(),
                commit: commit2.clone(),
                last,
            })
        };
        let drag2 = drag.clone();
        let mut el = div()
            .id(k.clone())
            .h(px(SLIDER_H))
            .relative()
            .flex()
            .items_center()
            .cursor_pointer()
            .when_some(width, |d, w| d.w(px(w)).flex_none())
            .when(width.is_none(), |d| d.w_full())
            .child(probe(&cell))
            .child(super::touch::touch_slider(k.clone(), move |_, _| Some(drag(value)), cx))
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
                    this.begin_drag(drag2(value), ev.position, cx);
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
                    .top(px(SLIDER_H / 2.0 - 9.0))
                    .left(relative(zero))
                    .ml(px(-1.5))
                    .w(px(3.0))
                    .h(px(18.0))
                    .rounded(rx(1.5))
                    .bg(c(MUTE)),
            );
        }
        let knob = if hovered { 20.0 } else { 16.0 };
        el.child(
            div()
                .absolute()
                .top(px((SLIDER_H - knob) / 2.0))
                .left(relative(frac))
                .ml(px(-knob / 2.0))
                .size(px(knob))
                .rounded_full()
                .bg(fill_col)
                .shadow(knob_shadow(held)),
        )
        .into_any_element()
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
        let drag = {
            let (k, set) = (k.clone(), set.clone());
            Rc::new(move |last: f32| SliderDrag {
                key: k.clone(),
                lo,
                hi,
                step: 0.5,
                vertical: true,
                live: set.clone(),
                commit: None,
                last,
            })
        };
        let drag2 = drag.clone();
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
            .child(super::touch::touch_slider(k.clone(), move |_, _| Some(drag(value)), cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        set(this, 0.0, cx);
                        return;
                    }
                    this.begin_drag(drag2(value), ev.position, cx);
                }),
            )
            .child(
                div()
                    .w(px(10.0))
                    .h_full()
                    .rounded(rx(5.0))
                    .bg(c(TEXT).opacity(0.12))
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .w_full()
                            .top(relative(top))
                            .h(relative(h))
                            .rounded(rx(5.0))
                            .bg(if held { c(ACCENT_HOVER) } else { c(ACCENT) }),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(4.0))
                    .top(relative(1.0 - frac))
                    .mt(px(-10.0))
                    .size(px(20.0))
                    .rounded_full()
                    .bg(if held { c(ACCENT_HOVER) } else { c(ACCENT) })
                    .shadow(knob_shadow(held)),
            )
            .into_any_element()
    }

    /// A dropdown pill: the current value, opening a menu of choices.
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
        self.surface(key.to_string(), c(HIGHEST), c(BRIGHT), c(BRIGHTER), 18.0, cx)
            .h(px(36.0))
            .min_w(px(width))
            .pl(px(16.0))
            .pr(px(12.0))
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

/// A small baked picture (a blurred cover, a glow canvas, a banner) stretched over its
/// host (`Fill`) or covering it (`Cover`, centred), corners rounded `radius` with the
/// host's. Use this rather than `img(..).object_fit(..)` for anything shown much bigger
/// than its texels.
///
/// GPUI packs images into a shared atlas with no gap between them and samples them
/// linearly, so a picture upscaled 10-30× blends its outer half-texel with whatever
/// sits next to it in the atlas: a band 5-20 px wide along the host's edges, which
/// flickers whenever the atlas around it changes (another image uploaded or dropped).
/// Here the picture's outermost texel all round is laid outside the host, so the
/// filtering only ever reaches the picture's own pixels. It costs one texel of
/// picture at each edge, invisible on a blur.
pub fn stretched_image(image: std::sync::Arc<RenderImage>, fit: ObjectFit, radius: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let s = image.size(0);
            let (tw, th) = (s.width.0 as f32, s.height.0 as f32);
            let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
            if bw <= 0.0 || bh <= 0.0 || tw < 1.0 || th < 1.0 {
                return;
            }
            let outer = edge_safe_bounds((tw, th), (bw, bh), fit);
            let outer = Bounds::new(
                point(b.origin.x + gpui_kit::px(outer.0), b.origin.y + gpui_kit::px(outer.1)),
                size(gpui_kit::px(outer.2), gpui_kit::px(outer.3)),
            );
            let _ = window.paint_image(b, outer, Corners::all(radius), image.clone(), 0, false);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Where [`stretched_image`] lays a `tw`×`th` texel picture for a `bw`×`bh` host
/// (x, y, w, h relative to the host): the inner `(tw−2)×(th−2)` texels fitted per
/// `fit`, plus one texel all round outside. Pictures under 3 texels are just fitted.
pub fn edge_safe_bounds((tw, th): (f32, f32), (bw, bh): (f32, f32), fit: ObjectFit) -> (f32, f32, f32, f32) {
    let m = if tw >= 3.0 && th >= 3.0 { 1.0 } else { 0.0 };
    let (iw, ih) = (tw - 2.0 * m, th - 2.0 * m);
    // Host px per texel.
    let (sx, sy) = match fit {
        ObjectFit::Cover => {
            let k = (bw / iw).max(bh / ih);
            (k, k)
        }
        ObjectFit::Contain | ObjectFit::ScaleDown => {
            let k = (bw / iw).min(bh / ih);
            (k, k)
        }
        _ => (bw / iw, bh / ih),
    };
    let (w, h) = (tw * sx, th * sy);
    ((bw - w) / 2.0, (bh - h) / 2.0, w, h)
}
