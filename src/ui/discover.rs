//! Discover (discover.js): the My Wave card with its coverflow, For you,
//! Stations, Your artists and Song radio.

use super::expressive::{CLOVER_8, COOKIE_9, COOKIE_12, FLOWER, SOFT_BURST, SUNNY, TILE_R, enter, shape_badge, tile};
use super::home::{card_w, heading, peek_w, per_row, rise};
use super::widgets::{Fill, Round, cover, load_state, shelf, tip};
use super::{Cmd, Layout, NoxxApp};
use crate::app_state::Load;
use crate::assets::icon;
use crate::model::{Blocked, TrackRow};
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::HashSet;

/// My Wave card size: discover.css:50 `--wave-card: clamp(170px, 26vh, 290px)`.
pub fn wave_card_size(vh: f32) -> f32 {
    (vh * 0.26).clamp(170.0, 290.0)
}

/// A coverflow card's look at continuous distance `d` from the focused one
/// (discover.css:60-88): focused scale 1; near (within 2) scale .72, opacity .6 and
/// `blur(4px)`; further scale .5, opacity 0. Returns (scale, opacity, blur 0..1),
/// eased linearly between the steps as the 200 ms transitions do mid-slide.
pub fn wave_look(d: f32) -> (f32, f32, f32) {
    let d = d.abs();
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t.clamp(0.0, 1.0);
    if d <= 1.0 {
        (lerp(1.0, 0.72, d), lerp(1.0, 0.6, d), d)
    } else if d <= 2.0 {
        (0.72, 0.6, 1.0)
    } else {
        let t = d - 2.0;
        (lerp(0.72, 0.5, t), lerp(0.6, 0.0, t), 1.0)
    }
}

impl NoxxApp {
    pub(super) fn discover_view(&mut self, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        // Compact: the top bar already says "Discover", so only the kicker.
        let compact = lay.compact;
        let title = move || {
            let kicker = "Fresh picks, stations and radio";
            let head = if compact { super::home::kicker(kicker) } else { heading(kicker, "Discover") };
            enter(head, "dc-head", 0)
        };
        let feed = match &st.discover {
            Load::Ready(d) => {
                let mut d = d.clone();
                // "Don't play this" takes effect here at once, not with the next batch.
                if !st.prefs.blocked.is_empty() {
                    d.wave = unblocked(d.wave, &st.prefs.blocked);
                }
                d
            }
            other => {
                let el = load_state(other.failed(), false, |this, cx| this.state.update(cx, |s, cx| s.load_discover(cx)), cx);
                return self.page("discover", vec![title(), el]);
            }
        };
        let feed_now = super::home::feed_id(&st.discover, |d| [d.for_you.as_ptr() as usize, d.stations.as_ptr() as usize, d.artists.as_ptr() as usize]);
        let signed_in = st.account.signed_in;
        let wave_on = st.prefs.my_wave;
        let current = st.player.current.clone();
        let cw = lay.content_w();
        let mut out: Vec<AnyElement> = vec![title()];

        if wave_on {
            let wave = self.wave_card(&feed.wave, &feed.wave_basis, lay, window, cx);
            out.push(enter(div().w_full().child(wave), "dc-wave-in", 1));
        }

        // A phone: two cards and a bit of the third in each scrolling row.
        let (w, gap) = if lay.compact { (peek_w(cw, 2.3, 12.0), 12.0) } else { (card_w(cw, per_row(cw, 150.0, 18.0), 18.0).min(190.0), 18.0) };
        let artist_w = if lay.compact { peek_w(cw, 3.3, 12.0) } else { 132.0 };
        if !signed_in {
            let btn = self
                .pill("dc-connect", Some(IconName::Cloud), "Connect SoundCloud", true, 42.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_modal(super::ModalKind::SignIn, w, cx)));
            // `tile` without its subtitle: signed out, the body says it all.
            let t = div()
                .p(px(20.0))
                .rounded(rx(TILE_R))
                .bg(c(RAISED))
                .flex()
                .flex_col()
                .gap(px(18.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .child(shape_badge("dc-foryou-b", COOKIE_9, SUNNY, 48.0, c(ACCENT), IconName::Sparkles, c(ON_ACCENT), 20.0))
                        .child(div().text_size(tx(18.0)).text_color(c(TEXT)).child("For you")),
                )
                .child(div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .text_size(tx(14.0))
                            .text_color(c(DIM))
                            .child("Connect SoundCloud to see the mixes and stations it makes for you."),
                    )
                    .child(btn),
                );
            out.push(enter(t, "dc-foryou-in", 2));
        } else if !feed.for_you.is_empty() {
            let cards: Vec<AnyElement> = feed.for_you.iter().map(|p| self.playlist_card(p, w, cx)).collect();
            let body = shelf("dc-foryou", lay.bleed(), rise("dc-foryou", 3, cards), gap);
            out.push(self.home_section("dc-foryou", 2, IconName::Sparkles, (COOKIE_9, SUNNY), "For you", None, body));
        }
        if !feed.stations.is_empty() {
            let cards: Vec<AnyElement> = feed.stations.iter().map(|m| self.mix_card(m, w, cx)).collect();
            let body = shelf("dc-stations", lay.bleed(), rise("dc-stations", 4, cards), gap);
            out.push(self.home_section("dc-stations", 3, IconName::Radio, (FLOWER, CLOVER_8), "Stations", None, body));
        }
        if !feed.artists.is_empty() {
            let cards: Vec<AnyElement> = feed.artists.iter().map(|a| self.artist_card(a, artist_w, cx)).collect();
            let body = shelf("dc-artists", lay.bleed(), rise("dc-artists", 5, cards), gap);
            out.push(self.home_section("dc-artists", 4, IconName::User, (CLOVER_8, COOKIE_9), "Your artists", None, body));
        }

        // Song radio from what is playing.
        let (sub, body): (String, AnyElement) = match current {
            Some(t) => {
                let t2 = t.clone();
                let btn = self
                    .pill("dc-radio", Some(IconName::Radio), "Start radio", true, 42.0, cx)
                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::StartRadio(t2.clone()), w, cx)));
                let art = if lay.compact { 52.0 } else { 64.0 };
                let info = div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(cover(t.artwork.as_deref(), art, 16.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child("From what's playing"))
                            .child(div().truncate().text_size(tx(18.0)).text_color(c(TEXT)).child(format!("{} radio", t.title)))
                            .child(div().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(t.artist.clone())),
                    );
                // A phone: the button under the song, not squeezing it.
                let body = if lay.compact {
                    div().flex().flex_col().items_start().gap(px(14.0)).child(info).child(btn)
                } else {
                    info.child(btn)
                };
                ("Songs like the one playing now, and it keeps going".into(), body.into_any_element())
            }
            None => (
                "Endless songs like any one you pick".into(),
                div()
                    .text_size(tx(14.0))
                    .text_color(c(DIM))
                    .child("Play a song, then start a radio from it here or from any song's ⋯ menu.")
                    .into_any_element(),
            ),
        };
        let radio = tile(
            shape_badge("dc-radio-b", SOFT_BURST, COOKIE_12, 48.0, c(ACCENT), IconName::Radio, c(ON_ACCENT), 20.0),
            "Song radio",
            sub,
            body,
        );
        out.push(enter(radio, "dc-radio-in", 5));
        let refresh = super::home::Refresh { run: crate::app_state::AppState::load_discover, feed: feed_now };
        self.refresh_page("discover", out, refresh, cx)
    }

    fn wave_card(&mut self, wave: &[TrackRow], basis: &str, lay: Layout, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let cw = lay.content_w();
        // The card's padding each side.
        let pad = if lay.compact { 14.0 } else { 20.0 };
        let n = wave.len();
        let focus = self.wave_focus.min(n.saturating_sub(1));
        // Never-ending: fetch more songs while a few are still ahead.
        if n > 0 && focus + 15 >= n {
            self.state.update(cx, |s, cx| s.extend_wave(cx));
        }
        // A phone: no taller than the screen is wide allows, so the near cards still peek in.
        let card = if lay.compact {
            wave_card_size(lay.vh).min(((cw - 2.0 * pad) * 0.62).floor())
        } else {
            wave_card_size(f32::from(window.viewport_size().height))
        };
        let refresh = self
            .round_btn("wave-refresh", IconName::RefreshCw, Round::new(42.0, 18.0).fill(Fill { rest: c(TEXT).opacity(0.08), ..Fill::quiet() }), cx)
            .tooltip(tip("New songs"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.wave_focus = 0;
                this.state.update(cx, |s, cx| s.refresh_wave(cx))
            }));
        let play = self
            .pill("wave-play", Some(IconName::Play), "Play wave", true, 42.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.play_wave(cx))));

        // Coverflow: the focused card full size, two either side smaller.
        let step_px = card + 24.0;
        let touch = lay.compact;
        let mut flow = div()
            .id("wave-flow")
            .relative()
            .w_full()
            .h(px(card + 40.0))
            .overflow_hidden()
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let last = n.saturating_sub(1) as f32;
                match ev.delta {
                    // Mouse wheel: one card per notch. No throttle, so a fast spin
                    // glides across several cards in one eased slide.
                    ScrollDelta::Lines(l) => {
                        let horizontal = l.x.abs() > l.y.abs();
                        let v = if horizontal { l.x } else { l.y };
                        if v.abs() < 0.01 {
                            return;
                        }
                        let steps = wheel_steps(&mut this.wave_wheel_acc, -v, crate::system::window::wheel_lines_per_notch(horizontal));
                        this.wave_drag = 0.0;
                        if steps == 0.0 {
                            cx.stop_propagation();
                            return;
                        }
                        this.wave_focus = (this.wave_focus as f32 + steps).clamp(0.0, last) as usize;
                    }
                    // Trackpad / smooth scrolling: the flow follows the fingers,
                    // then settles on the nearest card.
                    ScrollDelta::Pixels(p) => {
                        let horizontal = f32::from(p.x).abs() > f32::from(p.y).abs();
                        // A phone: an up/down swipe scrolls the page, not the flow.
                        if touch && !horizontal {
                            return;
                        }
                        let v = f32::from(if horizontal { p.x } else { p.y });
                        if v.abs() < 0.5 {
                            return;
                        }
                        let at = (this.wave_focus as f32 + this.wave_drag - v / step_px).clamp(-0.25, last + 0.25);
                        let f = at.round().clamp(0.0, last);
                        this.wave_focus = f as usize;
                        this.wave_drag = at - f;
                        let stamp = std::time::Instant::now();
                        this.wave_wheel_at = stamp;
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(std::time::Duration::from_millis(140)).await;
                            let _ = this.update(cx, |this, cx| {
                                if this.wave_wheel_at == stamp {
                                    this.wave_drag = 0.0;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let center = (cw - 2.0 * pad) / 2.0;
        // The coverflow slides: its position eases toward the focused card (≈180 ms).
        let reduce = self.state.read(cx).prefs.reduce_motion;
        let pos = self.fx.wave_step(focus as f32 + self.wave_drag, reduce);
        // Far cards first so nearer ones paint over them.
        let mut order: Vec<usize> = (0..n).filter(|&i| (i as f32 - pos).abs() < 3.0).collect();
        order.sort_by(|a, b| (*b as f32 - pos).abs().total_cmp(&(*a as f32 - pos).abs()));
        let hover_t = self.fx.wave_hover_t();
        for i in order {
            let t = &wave[i];
            let d = i as f32 - pos;
            let (s, o, blur) = wave_look(d);
            if o <= 0.01 {
                continue;
            }
            let size = card * s;
            // A flex row with a 24 px gap (discover.css:31-38): centres a card + 24 apart;
            // the scale does not move them.
            let x = center + d * (card + 24.0) - size / 2.0;
            let y = 8.0 + (card - size) / 2.0;
            let wave_list = wave.to_vec();
            let is_focus = i == focus;
            // `.near { filter: blur(4px) }`: a blurred copy faded in over the cover.
            let blurred = if blur > 0.01 { t.artwork.as_deref().and_then(|a| self.wave_blur(a, card, window, cx)) } else { None };
            let el = div()
                .id(SharedString::from(format!("wave-{i}")))
                .absolute()
                .left(px(x))
                .top(px(y))
                .size(px(size))
                .rounded(rx(28.0 * s))
                .shadow(vec![BoxShadow {
                    color: ca(0x00000077),
                    offset: point(gpui_kit::px(0.0), gpui_kit::px(16.0 * s)),
                    blur_radius: gpui_kit::px(40.0 * s),
                    spread_radius: gpui_kit::px(0.0),
                    inset: false,
                }])
                .opacity(o)
                .cursor_pointer()
                .child(cover(t.artwork.as_deref(), size, 28.0 * s))
                .children(blurred.map(|b| {
                    div().absolute().top_0().left_0().size_full().opacity(blur).child(super::widgets::stretched_image(b, ObjectFit::Cover, rx(28.0 * s)))
                }))
                // The round play button on the focused card's hover (discover.css .dc-play):
                // opacity 0 → 1 and scale .85 → 1.
                .when(is_focus && hover_t > 0.0, |d| {
                    let b = 42.0 * (0.85 + 0.15 * hover_t);
                    let inset = 10.0 + (42.0 - b) / 2.0;
                    d.child(
                        div()
                            .absolute()
                            .right(px(inset))
                            .bottom(px(inset))
                            .size(px(b))
                            .rounded_full()
                            .bg(c(ACCENT))
                            .opacity(hover_t)
                            .shadow(vec![BoxShadow {
                                color: ca(0x00000066),
                                offset: point(gpui_kit::px(0.0), gpui_kit::px(4.0)),
                                blur_radius: gpui_kit::px(12.0),
                                spread_radius: gpui_kit::px(0.0),
                                inset: false,
                            }])
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::Play, 18.0 * (0.85 + 0.15 * hover_t), c(ON_ACCENT))),
                    )
                })
                .when(is_focus, |d| {
                    d.on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.fx.wave_hover = *h;
                        cx.notify();
                    }))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if i == this.wave_focus {
                        let list = wave_list.clone();
                        this.state.update(cx, |s, cx| {
                            s.play_list(list, i, Some(false), cx);
                            s.player.radio = Some("My Wave".into());
                        });
                    } else {
                        this.wave_focus = i;
                        cx.notify();
                    }
                }));
            flow = flow.child(el);
        }
        let meta = wave.get(focus).map(|t| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .when(lay.compact, |d| d.flex_1())
                .min_w_0()
                .gap(px(2.0))
                .child(div().max_w_full().truncate().text_size(tx(20.0)).text_color(c(TEXT)).child(t.title.clone()))
                .child(div().max_w_full().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(t.artist.clone()))
        });
        // A phone: a roomier tap target.
        let arrow = if lay.compact { 44.0 } else { 40.0 };
        let arrows = |this: &mut Self, key: &str, glyph: IconName, delta: i32, cx: &mut Context<Self>| {
            this.round_btn(key.to_string(), glyph, Round::new(arrow, 18.0).fill(Fill { rest: c(TEXT).opacity(0.08), ..Fill::quiet() }), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let f = this.wave_focus as i32 + delta;
                    this.wave_drag = 0.0;
                    this.wave_focus = f.clamp(0, n.saturating_sub(1) as i32) as usize;
                    cx.notify();
                }))
        };
        let left = arrows(self, "wave-left", IconName::ChevronLeft, -1, cx);
        let right = arrows(self, "wave-right", IconName::ChevronRight, 1, cx);
        // Ambient light: the focused cover, blurred, glowing behind the card (discover.css .dc-wave-ambient).
        let ambient_on = self.state.read(cx).prefs.home_ambient;
        let amb_src = wave.get(focus).and_then(|t| t.artwork.clone()).filter(|_| ambient_on);
        let seq = self.fx.ambient_seq;
        // The previous cover stays underneath while the new one fades in, so a
        // slide crossfades instead of dipping to dark.
        // Both lie exactly over the card, stretched and rounded like it: the card clips to a
        // plain rectangle, so a bigger or cropped image would show past its corners. Pinned
        // to all four edges: `size_full` here is the card's padded inside, 40 px short, so
        // the glow stopped short of the right and bottom edges in a flat, unrounded line.
        let prev = self.fx.ambient_prev.clone().filter(|_| ambient_on).map(|amb| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .opacity(0.35)
                .child(super::widgets::stretched_image(amb, ObjectFit::Fill, rx(TILE_R)))
        });
        let ambient = self.wave_ambient(amb_src.as_deref(), window, cx).filter(|_| ambient_on).map(|amb| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .child(super::widgets::stretched_image(amb, ObjectFit::Fill, rx(TILE_R)))
                .with_animation(("wave-amb", seq), motion::anim(motion::FADE_MS + 40), |d, t| d.opacity(0.35 * t))
        });
        let badge = if lay.compact {
            shape_badge("wave-badge", COOKIE_12, SUNNY, 44.0, c(ACCENT), IconName::AudioLines, c(ON_ACCENT), 18.0)
        } else {
            shape_badge("wave-badge", COOKIE_12, SUNNY, 52.0, c(ACCENT), IconName::AudioLines, c(ON_ACCENT), 22.0)
        };
        let title = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(badge)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child("Never-ending, made for you"))
                    .child(div().truncate().text_size(tx(28.0)).line_height(tx(32.0)).text_color(c(TEXT)).child("My Wave"))
                    .child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child(basis.to_string())),
            );
        // A phone: the buttons on their own row under the title.
        let head = if lay.compact {
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(title)
                .child(div().flex().items_center().gap(px(10.0)).child(play).child(refresh))
        } else {
            title.child(refresh).child(play)
        };
        div()
            .w_full()
            .relative()
            .overflow_hidden()
            .p(px(pad))
            .rounded(rx(TILE_R))
            .bg(c(RAISED))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .children(prev)
            .children(ambient)
            .child(head)
            .child(flow)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(if lay.compact { 10.0 } else { 16.0 }))
                    .child(left)
                    .children(meta)
                    .child(right),
            )
            .into_any_element()
    }
}

fn unblocked(wave: Vec<TrackRow>, blocked: &[Blocked]) -> Vec<TrackRow> {
    let (mut keys, mut artists) = (HashSet::new(), HashSet::new());
    for b in blocked {
        match b {
            Blocked::Song { key, .. } => keys.insert(key.clone()),
            Blocked::Artist { name } => artists.insert(name.to_lowercase()),
        };
    }
    wave.into_iter().filter(|t| !keys.contains(&t.key) && !artists.contains(&t.artist.to_lowercase())).collect()
}

/// Whole cards to move for a wheel delta of `lines` (signed, + = forward). GPUI reports each
/// notch as `per_notch` lines (3 by default on Windows), so one notch is one card; fractions
/// from high-resolution wheels add up in `acc` until they make a notch. `None`: the system
/// scrolls a page per notch, so each event is one card.
fn wheel_steps(acc: &mut f32, lines: f32, per_notch: Option<f32>) -> f32 {
    let Some(per) = per_notch.filter(|p| *p > 0.0) else {
        *acc = 0.0;
        return lines.signum();
    };
    // Turning back drops what was left over the other way.
    if *acc != 0.0 && acc.signum() != lines.signum() {
        *acc = 0.0;
    }
    *acc += lines / per;
    // A hair under a whole notch still counts (float noise from the division).
    let steps = (*acc + 0.01 * acc.signum()).trunc();
    *acc -= steps;
    if steps != 0.0 && acc.abs() < 0.02 {
        *acc = 0.0;
    }
    steps
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_wheel_notch_is_one_card() {
        use super::wheel_steps;
        let mut acc = 0.0;
        // Windows default: 3 lines per notch.
        assert_eq!(wheel_steps(&mut acc, 3.0, Some(3.0)), 1.0);
        assert_eq!(wheel_steps(&mut acc, -3.0, Some(3.0)), -1.0);
        assert_eq!(wheel_steps(&mut acc, 6.0, Some(3.0)), 2.0, "two notches in one event");
        // A high-resolution wheel: thirds of a notch add up to one card.
        assert_eq!(wheel_steps(&mut acc, 1.0, Some(3.0)), 0.0);
        assert_eq!(wheel_steps(&mut acc, 1.0, Some(3.0)), 0.0);
        assert_eq!(wheel_steps(&mut acc, 1.0, Some(3.0)), 1.0);
        assert_eq!(acc, 0.0);
        // Turning back forgets the partial notch the other way.
        assert_eq!(wheel_steps(&mut acc, 2.0, Some(3.0)), 0.0);
        assert_eq!(wheel_steps(&mut acc, -3.0, Some(3.0)), -1.0);
        // Other lines-per-notch settings, and page scrolling.
        assert_eq!(wheel_steps(&mut acc, 10.0, Some(10.0)), 1.0);
        assert_eq!(wheel_steps(&mut acc, 1.0, Some(1.0)), 1.0);
        assert_eq!(wheel_steps(&mut acc, 1.0, None), 1.0);
        assert_eq!(wheel_steps(&mut acc, -1.0, None), -1.0);
    }

    #[test]
    fn blocked_songs_leave_the_wave() {
        use super::{Blocked, TrackRow, unblocked};
        let t = |key: &str, artist: &str| TrackRow { key: key.into(), artist: artist.into(), ..Default::default() };
        let wave = vec![t("sc:1", "Ann"), t("sc:2", "Bob"), t("yt:3", "Cy")];
        let blocked = [Blocked::Song { key: "sc:1".into(), title: "x".into(), artist: "Ann".into() }, Blocked::Artist { name: "bob".into() }];
        let left: Vec<String> = unblocked(wave, &blocked).into_iter().map(|t| t.key).collect();
        assert_eq!(left, ["yt:3"]);
    }

    #[test]
    fn wave_cards_follow_discover_css() {
        use super::{wave_card_size, wave_look};
        assert_eq!(wave_card_size(400.0), 170.0);
        assert!((wave_card_size(900.0) - 234.0).abs() < 1e-3);
        assert_eq!(wave_card_size(2000.0), 290.0);
        assert_eq!(wave_look(0.0), (1.0, 1.0, 0.0));
        assert_eq!(wave_look(1.0), (0.72, 0.6, 1.0));
        assert_eq!(wave_look(-2.0), (0.72, 0.6, 1.0));
        assert_eq!(wave_look(3.0), (0.5, 0.0, 1.0));
        let (s, o, b) = wave_look(0.5);
        assert!(s < 1.0 && s > 0.72 && o > 0.6 && b == 0.5);
    }
}
