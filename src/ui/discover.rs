//! Discover (discover.js): the My Wave card with its coverflow, For you,
//! Stations, Your artists and Song radio.

use super::home::{card_w, per_row};
use super::widgets::{Kind, cover, page_title, tip};
use super::{Cmd, Layout, NoxxApp};
use crate::app_state::Load;
use crate::assets::icon;
use crate::model::TrackRow;
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// Scale and opacity of a coverflow card `d` steps from the focused one (the steps
/// `covers::flow_at` eases between).
#[cfg(test)]
pub fn flow_look(d: usize) -> (f32, f32) {
    match d {
        0 => (1.0, 1.0),
        1 | 2 => (0.72, 0.6),
        _ => (0.5, 0.0),
    }
}

/// Lines GPUI reports for one mouse-wheel notch (Linux `SCROLL_LINES`).
const WHEEL_LINES: f32 = 3.0;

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
        let feed = match &st.discover {
            Load::Ready(d) => d.clone(),
            other => {
                let el = Self::loading_state(other).unwrap_or_else(|| div().into_any_element());
                return self.page("discover", vec![page_title("Discover").into_any_element(), el]);
            }
        };
        let signed_in = st.account.signed_in;
        let wave_on = st.prefs.my_wave;
        let current = st.player.current.clone();
        let cw = lay.content_w();
        let mut out: Vec<AnyElement> = vec![page_title("Discover").into_any_element()];

        if wave_on {
            out.push(self.wave_card(&feed.wave, &feed.wave_basis, cw, lay.body_h, window, cx));
        }

        let w = card_w(cw, per_row(cw, 150.0, 18.0), 18.0).min(190.0);
        if !signed_in {
            let btn = self
                .button("dc-connect", Some(IconName::Cloud), Some("Connect SoundCloud".into()), Kind::Accent, 34.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_modal(super::ModalKind::SignIn, w, cx)));
            out.push(self.section(
                "For you",
                None,
                div()
                    .p(px(20.0))
                    .rounded(rx(16.0))
                    .bg(c(RAISED))
                    .flex()
                    .items_center()
                    .gap(px(18.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(tx(14.0))
                            .text_color(c(DIM))
                            .child("Connect SoundCloud to see the mixes and stations it makes for you."),
                    )
                    .child(btn)
                    .into_any_element(),
            ));
        } else if !feed.for_you.is_empty() {
            let cards: Vec<AnyElement> = feed.for_you.iter().map(|p| self.playlist_card(p, w, cx)).collect();
            let body = self.hrow("dc-foryou", cards, 18.0);
            out.push(self.section("For you", None, body));
        }
        if !feed.stations.is_empty() {
            let cards: Vec<AnyElement> = feed.stations.iter().map(|m| self.mix_card(m, w, cx)).collect();
            let body = self.hrow("dc-stations", cards, 18.0);
            out.push(self.section("Stations", None, body));
        }
        if !feed.artists.is_empty() {
            let cards: Vec<AnyElement> = feed.artists.iter().map(|a| self.artist_card(a, 132.0, cx)).collect();
            let body = self.hrow("dc-artists", cards, 18.0);
            out.push(self.section("Your artists", None, body));
        }

        // Song radio from what is playing.
        let radio_body = match current {
            Some(t) => {
                let t2 = t.clone();
                let btn = self
                    .button("dc-radio", Some(IconName::Radio), Some("Start radio".into()), Kind::Accent, 34.0, cx)
                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::StartRadio(t2.clone()), w, cx)));
                div()
                    .p(px(16.0))
                    .rounded(rx(16.0))
                    .bg(c(RAISED))
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(cover(t.artwork.as_deref(), 56.0, 10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(tx(15.0)).font_weight(FontWeight::SEMIBOLD).child(format!("{} radio", t.title)))
                            .child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child("Songs like the one playing now, and it keeps going.")),
                    )
                    .child(btn)
                    .into_any_element()
            }
            None => div()
                .p(px(18.0))
                .rounded(rx(16.0))
                .bg(c(RAISED))
                .text_size(tx(14.0))
                .text_color(c(DIM))
                .child("Play a song, then start a radio from it here or from any song's ⋯ menu.")
                .into_any_element(),
        };
        out.push(self.section("Song radio", None, radio_body));
        self.page("discover", out)
    }

    fn wave_card(&mut self, wave: &[TrackRow], basis: &str, cw: f32, body_h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let n = wave.len();
        let focus = self.wave_focus.min(n.saturating_sub(1));
        // Preload the covers around the focus (more ahead than behind) at the size the
        // cards fetch them, so a fast scroll finds them decoded instead of empty.
        {
            let card_px = wave_card_size(f32::from(window.viewport_size().height));
            let lo = focus.saturating_sub(4);
            let hi = (focus + 14).min(n);
            for t in &wave[lo..hi] {
                if let Some(a) = t.artwork.as_deref() {
                    let url = super::images::sized(a, card_px);
                    let res: Resource = if url.starts_with("http://") || url.starts_with("https://") {
                        Resource::Uri(SharedUri::from(url))
                    } else {
                        std::path::PathBuf::from(url).into()
                    };
                    self.images.update(cx, |c, cx| {
                        let _ = c.load(&res, window, cx);
                    });
                }
            }
        }
        // Never-ending: fetch more songs while a few are still ahead.
        if n > 0 && focus + 15 >= n {
            self.state.update(cx, |s, cx| s.extend_wave(cx));
        }
        let _ = body_h;
        let card = wave_card_size(f32::from(window.viewport_size().height));
        let refresh = self
            .icon_btn("wave-refresh", IconName::RefreshCw, 34.0, 16.0, false, cx)
            .tooltip(tip("New songs"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.wave_focus = 0;
                this.state.update(cx, |s, cx| s.refresh_wave(cx))
            }));
        let play = self
            .button("wave-play", Some(IconName::Play), Some("Play wave".into()), Kind::Accent, 34.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.play_wave(cx))));

        // Coverflow: the focused card full size, two either side smaller.
        let step_px = card + 24.0;
        let mut flow = div()
            .id("wave-flow")
            .relative()
            .w_full()
            .h(px(card + 40.0))
            .overflow_hidden()
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let last = n.saturating_sub(1) as f32;
                match ev.delta {
                    // Mouse wheel: exactly one card per notch. GPUI reports a notch as
                    // 3 lines (Linux `SCROLL_LINES`; high-res wheels split it into
                    // smaller events), so lines add up and every 3 move one card. A
                    // fast spin still glides across several cards in one eased slide.
                    ScrollDelta::Lines(l) => {
                        let v = if l.x.abs() > l.y.abs() { l.x } else { l.y };
                        if v.abs() < 0.01 {
                            return;
                        }
                        let now = std::time::Instant::now();
                        let idle = now.duration_since(this.wave_wheel_at).as_millis() > 300;
                        if idle || this.wave_lines.signum() != v.signum() {
                            this.wave_lines = 0.0;
                        }
                        this.wave_wheel_at = now;
                        this.wave_lines += v / WHEEL_LINES;
                        let cards = this.wave_lines.trunc();
                        this.wave_lines -= cards;
                        if cards == 0.0 {
                            return;
                        }
                        this.wave_drag = 0.0;
                        this.wave_focus = (this.wave_focus as f32 - cards).clamp(0.0, last) as usize;
                    }
                    // Trackpad / smooth scrolling: the flow follows the fingers,
                    // then settles on the nearest card.
                    ScrollDelta::Pixels(p) => {
                        let v = f32::from(if f32::from(p.x).abs() > f32::from(p.y).abs() { p.x } else { p.y });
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
        // The card has 20 px padding each side.
        let center = (cw - 40.0) / 2.0;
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
                // Fetched at the full card size: the scale animates every slide.
                .child(super::widgets::cover_from(t.artwork.as_deref(), card, size, 28.0 * s))
                .children(blurred.map(|b| {
                    img(b).absolute().top_0().left_0().size_full().rounded(rx(28.0 * s)).object_fit(ObjectFit::Cover).opacity(blur)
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
                .gap(px(2.0))
                .child(div().text_size(tx(16.0)).font_weight(FontWeight::BOLD).child(t.title.clone()))
                .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(t.artist.clone()))
        });
        let arrows = |this: &mut Self, key: &str, glyph: IconName, delta: i32, cx: &mut Context<Self>| {
            this.icon_btn(key.to_string(), glyph, 32.0, 16.0, false, cx)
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
        // Both fill the card exactly and round themselves: GPUI clips children to the
        // card's rectangle, not its rounded corners, so a bigger image squared them off.
        let prev = self.fx.ambient_prev.clone().filter(|_| ambient_on).map(|amb| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .opacity(0.35)
                .child(img(amb).size_full().rounded(rx(16.0)).object_fit(ObjectFit::Cover))
        });
        let ambient = self.wave_ambient(amb_src.as_deref(), window, cx).filter(|_| ambient_on).map(|amb| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(img(amb).size_full().rounded(rx(16.0)).object_fit(ObjectFit::Cover))
                .with_animation(("wave-amb", seq), motion::anim(motion::FADE_MS + 40), |d, t| d.opacity(0.35 * t))
        });
        div()
            .w_full()
            .relative()
            .overflow_hidden()
            .p(px(20.0))
            .rounded(rx(16.0))
            .bg(c(RAISED))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .children(prev)
            .children(ambient)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .size(px(40.0))
                            .rounded_full()
                            .bg(c(HIGHEST))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::AudioLines, 18.0, c(TEXT))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(tx(18.0)).font_weight(FontWeight::BOLD).child("My Wave"))
                            .child(div().truncate().text_size(tx(13.0)).text_color(c(DIM)).child(basis.to_string())),
                    )
                    .child(refresh)
                    .child(play),
            )
            .child(flow)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(16.0))
                    .child(left)
                    .children(meta)
                    .child(right),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::flow_look;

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

    #[test]
    fn coverflow_fades_with_distance() {
        assert_eq!(flow_look(0), (1.0, 1.0));
        assert_eq!(flow_look(2), (0.72, 0.6));
        assert_eq!(flow_look(3).1, 0.0);
    }
}
