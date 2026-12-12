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
                    aux(this, ev.position(), cx);
                    if this.menu.is_some() {
                        crate::system::haptic::tick(crate::system::haptic::HapticKind::LongPress);
                    }
                }
            }))
    }
}

thread_local! {
    /// The [`touch_pan`] that claimed the touch in progress (its key).
    static PANNING: std::cell::RefCell<Option<SharedString>> = const { std::cell::RefCell::new(None) };
}

/// Makes its parent (`relative()`) a touch drag area: a touch that starts on it is
/// claimed (it does not scroll or tap what is under it), and `on` gets how far the finger
/// has moved from where it started, on every move and once more on release (`done`).
/// `key` tells this area's drag apart across frames. The mouse is untouched; desktop never
/// sees a `TouchDragEvent`.
pub fn touch_pan(
    key: impl Into<SharedString>,
    on: impl Fn(&mut NoxxApp, Point<Pixels>, bool, &mut Context<NoxxApp>) + 'static,
    cx: &mut Context<NoxxApp>,
) -> impl IntoElement {
    let view = cx.entity().downgrade();
    let on = Rc::new(on);
    let key: SharedString = key.into();
    canvas(
        |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let (view, on, key) = (view.clone(), on.clone(), key.clone());
            window.on_mouse_event(move |ev: &TouchDragEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if ev.phase == TouchPhase::Started {
                    // Only the topmost area under the finger claims it.
                    if hitbox.is_hovered(window) {
                        PANNING.with(|p| *p.borrow_mut() = Some(key.clone()));
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                if PANNING.with(|p| p.borrow().as_ref() != Some(&key)) {
                    return;
                }
                let done = matches!(ev.phase, TouchPhase::Ended | TouchPhase::Cancelled);
                if done {
                    PANNING.with(|p| p.borrow_mut().take());
                }
                let moved = ev.position - ev.start_position;
                let _ = view.update(cx, |this, cx| on(this, moved, done, cx));
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

// ------------------------------------------------------------ swipes

/// The axis a [`swipe`] follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}

/// A finger lifted at the end of a [`swipe`]: how far it went along the axis and how fast
/// it moved at the end (px/s), both signed (right / down positive), in unscaled UI px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Release {
    pub d: f32,
    pub v: f32,
}

impl Release {
    /// Past `dist` px, or flung faster than `fling` px/s, in the direction of `sign`
    /// (1: right / down, -1: left / up). A fling needs a little travel too (24 px), so
    /// a tap's jitter never counts.
    pub fn past(&self, sign: f32, dist: f32, fling: f32) -> bool {
        let (d, v) = (self.d * sign, self.v * sign);
        d > dist || (d > 24.0 && v > fling)
    }
}

/// One swipe's offset: live while the finger is down, then easing to where the release
/// sent it (`settle`).
#[derive(Default)]
struct SwipeState {
    live: bool,
    d: f32,
    /// Recent (time, offset) samples for the release speed.
    samples: std::collections::VecDeque<(std::time::Instant, f32)>,
    settle: Option<crate::motion::Tween>,
}

thread_local! {
    /// Every swipe's state by key: a swipe outlives the frame that drew it (the listener
    /// is made anew each paint), and the views read the offset back while drawing.
    static SWIPES: std::cell::RefCell<std::collections::HashMap<SharedString, SwipeState>> = Default::default();
}

/// The offset (unscaled px) of the swipe `key` right now and whether it still moves.
pub fn swipe_offset(key: &str) -> (f32, bool) {
    SWIPES.with(|s| match s.borrow().get(key) {
        None => (0.0, false),
        Some(st) if st.live => (st.d, true),
        Some(st) => match &st.settle {
            Some(tw) => tw.at(std::time::Instant::now()),
            None => (st.d, false),
        },
    })
}

/// Eases the swipe `key` from where it is to `to` over `ms` (the release animation:
/// a spring back to 0, or out to where the action takes over).
pub fn settle_swipe(key: &str, to: f32, ms: u64) {
    let (cur, _) = swipe_offset(key);
    SWIPES.with(|s| {
        let mut s = s.borrow_mut();
        let st = s.entry(SharedString::from(key.to_string())).or_default();
        st.live = false;
        st.d = to;
        let mut tw = crate::motion::Tween::settled(cur);
        tw.retarget(to, crate::motion::ui_ms(ms), std::time::Instant::now());
        st.settle = Some(tw);
    })
}

/// Puts the swipe `key` back at rest at once (its action took over).
pub fn reset_swipe(key: &str) {
    SWIPES.with(|s| {
        s.borrow_mut().remove(key);
    })
}

/// Release speed from the samples of the last 100 ms (px/s).
fn release_speed(samples: &std::collections::VecDeque<(std::time::Instant, f32)>) -> f32 {
    let Some(&(t1, d1)) = samples.back() else { return 0.0 };
    // The finger had stopped: nothing flings.
    if t1.elapsed().as_millis() > 80 {
        return 0.0;
    }
    let Some(&(t0, d0)) = samples.iter().find(|(t, _)| t1.duration_since(*t).as_millis() <= 100) else { return 0.0 };
    let dt = t1.duration_since(t0).as_secs_f32();
    if dt < 0.008 { 0.0 } else { (d1 - d0) / dt }
}

/// Makes its parent swipeable along `axis` by touch: drop it in as a child of a
/// `relative()` element, and draw the element moved by [`NoxxApp::swipe_at`]`(key)`.
///
/// A finger that moves more than GPUI's touch slop becomes a pan, axis-locked from its
/// first movement; this follows the pans that start on its parent along `axis` (a pan
/// along the other axis is left to whatever else listens: a list scrolls, another
/// swipe takes it). Taps and long presses still reach the parent's children, since
/// nothing is claimed before the finger moves. `allow` can turn a pan down when it
/// starts (at that position); `release` gets where and how fast it was let go, and
/// settles the swipe ([`settle_swipe`], or [`NoxxApp::swipe_then`] for an action).
/// The desktop's trackpad scrolls are not touch pans and never move it.
pub fn swipe(
    key: impl Into<SharedString>,
    axis: Axis,
    allow: impl Fn(&mut NoxxApp, Point<Pixels>, &mut Context<NoxxApp>) -> bool + 'static,
    release: impl Fn(&mut NoxxApp, Release, &mut Window, &mut Context<NoxxApp>) + 'static,
    cx: &mut Context<NoxxApp>,
) -> Canvas<Hitbox> {
    let key: SharedString = key.into();
    let view = cx.entity().downgrade();
    let (allow, release) = (Rc::new(allow), Rc::new(release));
    canvas(
        |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let (view, key, allow, release) = (view.clone(), key.clone(), allow.clone(), release.clone());
            window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || ev.source != ScrollSource::Touch {
                    return;
                }
                let k = crate::theme::scale().max(0.01);
                let delta = ev.delta.pixel_delta(gpui_kit::px(20.0));
                let along = f32::from(match axis {
                    Axis::X => delta.x,
                    Axis::Y => delta.y,
                }) / k;
                let live = SWIPES.with(|s| s.borrow().get(&key).is_some_and(|st| st.live));
                match ev.touch_phase {
                    TouchPhase::Started => {
                        // GPUI targets a pan at where it started: only a pan that began on
                        // the parent, along this axis.
                        if !hitbox.should_handle_scroll(window) {
                            return;
                        }
                        let across = f32::from(match axis {
                            Axis::X => delta.y,
                            Axis::Y => delta.x,
                        }) / k;
                        if along.abs() <= across.abs() {
                            return;
                        }
                        let ok = view.update(cx, |this, cx| allow(this, ev.position, cx)).unwrap_or(false);
                        if !ok {
                            return;
                        }
                        SWIPES.with(|s| {
                            let mut s = s.borrow_mut();
                            let st = s.entry(key.clone()).or_default();
                            *st = SwipeState { live: true, d: along, ..Default::default() };
                            st.samples.push_back((std::time::Instant::now(), along));
                        });
                        let _ = view.update(cx, |_, cx| cx.notify());
                    }
                    TouchPhase::Moved if live => {
                        SWIPES.with(|s| {
                            if let Some(st) = s.borrow_mut().get_mut(&key) {
                                st.d += along;
                                st.samples.push_back((std::time::Instant::now(), st.d));
                                while st.samples.len() > 12 {
                                    st.samples.pop_front();
                                }
                            }
                        });
                        let _ = view.update(cx, |_, cx| cx.notify());
                    }
                    TouchPhase::Ended | TouchPhase::Cancelled if live => {
                        let r = SWIPES.with(|s| {
                            let mut s = s.borrow_mut();
                            let st = s.get_mut(&key)?;
                            st.live = false;
                            st.d += along;
                            let r = Release { d: st.d, v: release_speed(&st.samples) };
                            st.samples.clear();
                            Some(r)
                        });
                        let Some(r) = r else { return };
                        // A cancelled pan goes back where it was.
                        let r = if ev.touch_phase == TouchPhase::Cancelled { Release { d: 0.0, v: 0.0 } } else { r };
                        let _ = view.update(cx, |this, cx| {
                            release(this, r, window, cx);
                            cx.notify();
                        });
                    }
                    _ => {}
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl NoxxApp {
    /// The swipe `key`'s offset to draw this frame (unscaled px); frames keep coming
    /// while it moves.
    pub fn swipe_at(&mut self, key: &str) -> f32 {
        let (d, moving) = swipe_offset(key);
        if moving {
            self.fx.use_transition();
        }
        d
    }

    /// A swipe went through: it slides on to `to` over `ms`, then `act` runs and the
    /// swipe is back at rest (the action's own view takes over from there).
    pub fn swipe_then(
        &mut self,
        key: &str,
        to: f32,
        ms: u64,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut NoxxApp, &mut Context<NoxxApp>) + 'static,
    ) {
        crate::system::haptic::tick(crate::system::haptic::HapticKind::Confirm);
        settle_swipe(key, to, ms);
        let key = key.to_string();
        let wait = std::time::Duration::from_millis(crate::motion::ui_ms(ms));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                act(this, cx);
                reset_swipe(&key);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// How long a touch press shows at least, so a quick tap still flashes.
const PRESS_MIN: std::time::Duration = std::time::Duration::from_millis(90);

/// Shows its parent (a [`NoxxApp::surface`] keyed `key`, `relative()`) pressed as a
/// finger lands on it. A tap's mouse down and up both arrive on release, and the
/// release clears the press before a frame draws it, so a surface showed no press on
/// touch. This listens to the `TouchDragEvent` every touch is first offered, without
/// claiming it (it still becomes a tap, pan or long press); the press lifts on release
/// ([`PRESS_MIN`] at least) or as soon as the finger pans ([`touch_moves`]). Nested
/// surfaces: the innermost under the finger takes it.
pub fn touch_press(key: SharedString, cx: &mut Context<NoxxApp>) -> impl IntoElement {
    let view = cx.entity().downgrade();
    canvas(
        |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let (view, key) = (view.clone(), key.clone());
            window.on_mouse_event(move |ev: &TouchDragEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || ev.phase != TouchPhase::Started || !hitbox.is_hovered(window) {
                    return;
                }
                let _ = view.update(cx, |this, cx| {
                    let now = std::time::Instant::now();
                    // An inner surface (bubbling comes to it first) has this touch.
                    if this.press_touch.is_some_and(|(at, t)| at == ev.start_position && now - t < PRESS_MIN) {
                        return;
                    }
                    this.press_touch = Some((ev.start_position, now));
                    this.press_until = Some(now + PRESS_MIN);
                    this.pressed = Some(key.clone());
                    cx.notify();
                });
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Window-wide (compact layout): a pan's scrolls, a claimed drag or a long press lift a touch press
/// ([`touch_press`]) and stop a scroll being restored (see `NoxxApp::touch_moved`).
pub fn touch_moves(cx: &mut Context<NoxxApp>) -> impl IntoElement {
    let view = cx.entity().downgrade();
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let v = view.clone();
            window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = v.update(cx, |this, cx| this.touch_moved(cx));
                }
            });
            // A drag something claimed (a slider, a swipe) never ends in a mouse up.
            let v = view.clone();
            window.on_mouse_event(move |ev: &TouchDragEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && ev.phase != TouchPhase::Started {
                    let _ = v.update(cx, |this, cx| this.touch_moved(cx));
                }
            });
            let v = view.clone();
            window.on_mouse_event(move |_: &LongPressEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = v.update(cx, |this, cx| this.touch_moved(cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}
