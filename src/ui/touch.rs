//! Touch input shared by the views: sliders a finger can drag, and context menus a long
//! press opens. Desktop never sees a `TouchDragEvent`, so the mouse paths are untouched.

use super::{NoxxApp, SliderDrag};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::rc::Rc;

/// Makes its parent (a slider, `relative()`) draggable by touch: drop it in as a
/// child next to the slider's `on_mouse_down`.
///
/// On a touch screen a finger press is only a pan candidate: it becomes scroll
/// events once it moves, and a tap (mouse down + up) only on release, so the
/// sliders' `on_mouse_down` never starts a drag. GPUI first offers every touch
/// to the elements under it as a `TouchDragEvent`; one that prevents default on
/// `Started` claims the contact, which then arrives as a phased `TouchDragEvent`
/// stream instead of a pan, tap or long press. A claimed press jumps the slider
/// to the finger (tap to set), each move slides it, and the release commits.
/// `make` builds the drag (None: nothing to drag, e.g. no track for the seek bar).
/// Desktop never sees a `TouchDragEvent`, so the mouse path is untouched.
pub fn touch_slider(
    key: SharedString,
    make: impl Fn(&mut NoxxApp, &mut Context<NoxxApp>) -> Option<SliderDrag> + 'static,
    cx: &mut Context<NoxxApp>,
) -> impl IntoElement {
    let view = cx.entity().downgrade();
    let make = Rc::new(make);
    canvas(
        |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let (view, make, key) = (view.clone(), make.clone(), key.clone());
            window.on_mouse_event(move |ev: &TouchDragEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if ev.phase == TouchPhase::Started {
                    // GPUI hit-tests at the touch's start position; only the
                    // topmost slider under the finger claims it.
                    if !hitbox.is_hovered(window) {
                        return;
                    }
                    let claimed = view
                        .update(cx, |this, cx| match make(this, cx) {
                            Some(d) => {
                                this.begin_drag(d, ev.position, cx);
                                true
                            }
                            None => false,
                        })
                        .unwrap_or(false);
                    if claimed {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                let _ = view.update(cx, |this, cx| {
                    if this.drag.as_ref().is_none_or(|d| d.key != key) {
                        return;
                    }
                    this.slider_to(ev.position, cx);
                    if matches!(ev.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                        this.end_drag(cx);
                    }
                });
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Context menus on an element: [`MenuExt::on_menu`].
pub trait MenuExt {
    /// `open` runs at the pointer on a right click, or on a long press on touch (only
    /// if no menu is open: a right button's press may have opened it already).
    fn on_menu(self, open: impl Fn(&mut NoxxApp, Point<Pixels>, &mut Context<NoxxApp>) + 'static, cx: &mut Context<NoxxApp>) -> Self;
}

impl MenuExt for Stateful<Div> {
    fn on_menu(self, open: impl Fn(&mut NoxxApp, Point<Pixels>, &mut Context<NoxxApp>) + 'static, cx: &mut Context<NoxxApp>) -> Self {
        let open = Rc::new(open);
        let aux = open.clone();
        self.on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| open(this, ev.position, cx)))
            .on_aux_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if ev.is_secondary() && this.menu.is_none() {
                    aux(this, ev.position(), cx)
                }
            }))
    }
}
