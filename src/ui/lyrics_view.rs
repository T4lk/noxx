//! Synced lyrics (lyrics.js LyricsView): the active line, distance fading,
//! the karaoke sweep across its letters (or word by word), autoscroll that
//! centres the active line and pauses after a manual scroll, click to seek,
//! offset nudges, and the full-screen "TV" karaoke overlay.

use super::expressive::{COOKIE_9, COOKIE_12, FLOWER, SOFT_BURST, TILE_R, enter, shape_badge};
use super::widgets::{Fill, Round, cover, spinner};
use super::{Cmd, Layout, NoxxApp};
use crate::app_state::Load;
use crate::assets::icon;
use crate::lyrics::{fmt_offset, index_at, line_dist, line_ms, line_opacity, line_progress, lyric_ease, scroll_ms, scroll_target, sweep_k, sweep_t, word_at};
use crate::model::{Lyrics, WordStyle};
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LyricsSize {
    Panel,
    Page,
    Tv,
}

impl LyricsSize {
    /// The line font size; full screen follows the window (lyrics.css:165
    /// `font-size: clamp(1.8rem, 3.2vw, 2.8rem)`).
    fn font(self, vw: f32) -> f32 {
        match self {
            LyricsSize::Panel => 18.0,
            LyricsSize::Page => 24.0,
            LyricsSize::Tv => (vw * 0.032).clamp(28.8, 44.8),
        }
    }

    fn idx(self) -> usize {
        self as usize
    }
}

/// The active line grows to `scale(1.1)` (lyrics.css `.lyric-line.active` had 1.04;
/// the Expressive look makes the current line stand out more).
const ACTIVE_SCALE: f32 = 1.1;

/// One frame of the line transitions: the active line before and after the last
/// change and the eased progress between them.
#[derive(Clone, Copy)]
struct LineAnim {
    prev: Option<usize>,
    active: Option<usize>,
    e: f32,
}

impl LineAnim {
    fn mix(&self, i: usize, f: impl Fn(Option<usize>, usize) -> f32) -> f32 {
        let (a, b) = (f(self.prev, i), f(self.active, i));
        a + (b - a) * self.e
    }
    fn opacity(&self, i: usize) -> f32 {
        self.mix(i, |act, i| line_opacity(line_dist(act, i)))
    }
    fn scale(&self, i: usize) -> f32 {
        self.mix(i, |act, i| if act == Some(i) { ACTIVE_SCALE } else { 1.0 })
    }
}

/// Colour runs for the karaoke sweep (lyrics.css:79-86): a left-to-right gradient
/// from sung to dim whose edge sits at `k·(1+fw)` and is `fw` of the line wide
/// (`fw` = the "tightness" setting / 100), sampled at each letter's centre. Letters
/// of the same shade share a run.
pub fn sweep_runs(text: &str, k: f32, fw: f32, sung: Hsla, dim: Hsla) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let n = text.chars().count().max(1);
    let hs = |c: Hsla| HighlightStyle {
        color: Some(c),
        ..Default::default()
    };
    let mut runs: Vec<(std::ops::Range<usize>, HighlightStyle, i32)> = Vec::new();
    for (i, (b, ch)) in text.char_indices().enumerate() {
        let t = sweep_t((i as f32 + 0.5) / n as f32, k, fw);
        let q = (t * 64.0).round() as i32;
        let end = b + ch.len_utf8();
        match runs.last_mut() {
            Some(last) if last.2 == q => last.0.end = end,
            _ => runs.push((b..end, hs(motion::mix(dim, sung, q as f32 / 64.0)), q)),
        }
    }
    runs.into_iter().map(|(r, h, _)| (r, h)).collect()
}

/// A round lyrics button: tonal (or clear) at rest, the accent when `on`. `ink` is the
/// glyph and wash colour (white over the full-screen backdrop).
fn ly_round(size: f32, on: bool, tonal: bool, ink: Hsla) -> Round {
    Round::new(size, (size * 0.46).round())
        .fill(Fill::ink(ink, if tonal { 0.08 } else { 0.0 }, 0.14, 0.2))
        .fg_hover(ink.opacity(0.62), ink)
        .on(on)
}

impl NoxxApp {
    /// The lyrics of the playing song at `size`.
    pub fn lyrics_panel(&mut self, size: LyricsSize, dt: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let Some(t) = st.player.current.clone() else {
            return note(size, IconName::Music, "Play something to see its lyrics");
        };
        let lyr = st.lyrics.get(&t.key).cloned();
        let lyr = match lyr {
            None => {
                self.state.update(cx, |s, cx| s.ensure_lyrics(&t, cx));
                return loading(size);
            }
            Some(Load::Loading) => return loading(size),
            Some(Load::Failed(e)) if e.starts_with("No lyrics") => return note(size, IconName::MicVocal, &e),
            Some(Load::Failed(e)) => return note(size, IconName::TriangleAlert, &format!("Couldn't load lyrics: {e}")),
            Some(Load::Ready(l)) => l,
        };
        if lyr.instrumental {
            return note(size, IconName::AudioLines, "Instrumental");
        }
        if !lyr.found() {
            return note(size, IconName::MicVocal, "No lyrics for this song");
        }
        // lyrics.js translation: one translated line under each line.
        let tr: Option<Vec<String>> = if self.state.read(cx).translation_on(&t.key) {
            self.state.update(cx, |s, cx| s.translation(&t.key, cx).and_then(|l| l.ready().cloned()))
        } else {
            None
        };
        let st = self.state.read(cx);
        let center = size == LyricsSize::Tv;
        let plain_font = size.font(f32::from(window.viewport_size().width));
        if !lyr.synced {
            let lines: Vec<AnyElement> = lyr
                .plain
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    if l.is_empty() {
                        div().h(px(14.0)).into_any_element()
                    } else {
                        div()
                            .px(px(12.0))
                            .py(px(2.0))
                            .when(center, |d| d.text_center())
                            .text_size(tx(plain_font * 0.83))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(c(DIM))
                            .child(l.clone())
                            .children(translation_line(tr.as_deref(), i, plain_font * 0.66))
                            .into_any_element()
                    }
                })
                .collect();
            return div()
                .id("lyrics-plain")
                .size_full()
                .overflow_y_scroll().restrict_scroll_to_axis()
                .child(div().py(px(20.0)).flex().flex_col().children(lines))
                .into_any_element();
        }
        let offset = st.prefs.lyrics_offset(&t.key);
        let pos = st.player.position_now() as i64;
        let playing = st.player.playing;
        let time = pos + offset + 50;
        let active = index_at(&lyr.lines, time);
        let karaoke = st.prefs.lyrics_karaoke && st.prefs.lyrics_sweep;
        let words = st.prefs.lyrics_word_style == WordStyle::Words;
        let fw = (st.prefs.lyrics_tight / 100.0).clamp(0.0, 1.0);
        let autoscroll = st.prefs.lyrics_autoscroll;
        let speed = st.prefs.lyrics_speed;
        let curve = st.prefs.lyrics_ease;
        // Reduce motion and the Off style finish every transition at once.
        let animate = motion::ui_motion() && !st.prefs.reduce_motion;
        let vw = f32::from(window.viewport_size().width);
        let font = size.font(vw);
        let now = Instant::now();

        // Line transitions (lyrics.css:3 `--lyric-duration`) on the "Lyrics animation"
        // curve (lyrics.js:33-41), from the last active line to the new one.
        let m = &mut self.amb.lyrics[size.idx()];
        let new_track = m.track.as_deref() != Some(t.key.as_str());
        if new_track {
            *m = super::ambient::LyricMotion { track: Some(t.key.clone()), active, prev: active, ..Default::default() };
        } else if m.active != active {
            m.prev = m.active;
            m.active = active;
            m.since = now;
        }
        let ms = if animate { line_ms(speed) } else { 0 };
        let p = if ms == 0 { 1.0 } else { (now.duration_since(m.since).as_millis() as f32 / ms as f32).min(1.0) };
        let anim = LineAnim { prev: m.prev, active: m.active, e: lyric_ease(curve, p) };
        let mut moving = p < 1.0;
        let lines = self.lyric_lines(&lyr, tr.as_deref(), anim, time, karaoke, words, fw, offset, font, size, cx);
        if self.amb.lyrics[size.idx()].word.is_some_and(|(_, _, at)| now.duration_since(at).as_millis() < 150) {
            moving = true;
        }

        // Autoscroll: centre the active line with a timed, eased glide (lyrics.js:390-400),
        // unless the user scrolled in the last 2.5 s. Before the first line: the top. A
        // new song or a jump of over two screens snaps.
        let held = self.lyrics_hold.is_some_and(|h| h > Instant::now());
        let h = if size == LyricsSize::Tv { self.tv_lyrics_scroll.clone() } else { self.lyrics_scroll.clone() };
        if autoscroll && !held {
            let view = h.bounds();
            let item = match active {
                Some(ix) => h.bounds_for_item(ix + 1),
                None => h.bounds_for_item(0).map(|b| Bounds::new(b.origin, gpui_kit::size(b.size.width, gpui_kit::px(0.0)))),
            };
            if let Some(item) = item.filter(|_| f32::from(view.size.height) > 0.0) {
                let off = h.offset();
                // Child bounds are laid out unscrolled: their top relative to the view's top.
                let top = f32::from(item.top()) - f32::from(view.top());
                let view_h = f32::from(view.size.height);
                let target = match active {
                    Some(_) => scroll_target(top, f32::from(item.size.height), view_h, f32::from(h.max_offset().y)),
                    None => 0.0,
                };
                let cur = f32::from(off.y);
                let m = &mut self.amb.lyrics[size.idx()];
                let retarget = m.scroll.is_none_or(|(_, to, _, _)| (to - target).abs() > 0.5);
                if (target - cur).abs() > 0.5 && retarget {
                    let snap = !animate || new_track || (target - cur).abs() > view_h * 2.0;
                    m.scroll = (!snap).then(|| (cur, target, now, scroll_ms(target - cur, speed)));
                    if snap {
                        h.set_offset(point(off.x, gpui_kit::px(target)));
                    }
                }
                if let Some((from, to, start, ms)) = m.scroll {
                    let q = (now.duration_since(start).as_millis() as f32 / ms.max(1) as f32).min(1.0);
                    let y = from + (to - from) * lyric_ease(curve, q);
                    h.set_offset(point(off.x, gpui_kit::px(y)));
                    if q >= 1.0 {
                        m.scroll = None;
                    } else {
                        moving = true;
                    }
                }
            }
        } else {
            self.amb.lyrics[size.idx()].scroll = None;
        }
        // Frames: every frame while something moves or the karaoke sweep runs; a
        // line change needs only a few a second.
        if moving || (playing && karaoke) {
            motion::request_tick(window, cx);
        } else if playing {
            motion::request_tick_in(Duration::from_millis(50), window, cx);
        }
        let _ = dt;
        // Room above the first line and below the last, at most 40% of the view so
        // the first line starts in sight in a short view.
        let pad: f32 = match size {
            LyricsSize::Panel => 120.0,
            // The phone's player: its lyrics fill a short box.
            LyricsSize::Page if super::frame_layout().compact => 56.0,
            LyricsSize::Page => 160.0,
            LyricsSize::Tv => 260.0,
        };
        let view_h = f32::from(h.bounds().size.height);
        let pad = if view_h > 0.0 { pad.min(view_h * 0.4) } else { pad };
        div()
            .id("lyrics")
            .size_full()
            .overflow_y_scroll().restrict_scroll_to_axis()
            .track_scroll(&h)
            .on_scroll(cx.listener(move |this, _: &ScrollEvent, _, _| {
                this.lyrics_hold = Some(Instant::now() + Duration::from_millis(2500));
                this.amb.lyrics[size.idx()].scroll = None;
            }))
            .child(div().h(px(pad)))
            .children(lines)
            .child(div().h(px(pad)))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn lyric_lines(
        &mut self,
        lyr: &Lyrics,
        tr: Option<&[String]>,
        anim: LineAnim,
        time: i64,
        karaoke: bool,
        words: bool,
        fw: f32,
        offset: i64,
        font: f32,
        size: LyricsSize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let tv = size == LyricsSize::Tv;
        // Full screen is white on the dark backdrop (lyrics.css:165-168). Lines are
        // set light; the current one stands out by brightness and size.
        let ink = if tv { c(0xFFFFFF) } else { c(TEXT) };
        let weight = if tv { FontWeight::MEDIUM } else { FontWeight::NORMAL };
        let line_h = if tv { 1.5 } else { 1.45 };
        // The phone: the current line semibold, the others one even dim (readable at arm's
        // length; the fall-off by distance made the far lines too faint on a small screen).
        let phone = !tv && super::frame_layout().compact;
        let active = anim.active;
        let now = Instant::now();
        let mut out = Vec::with_capacity(lyr.lines.len());
        for (i, l) in lyr.lines.iter().enumerate() {
            let is_active = active == Some(i);
            let opacity = if phone { anim.mix(i, |act, i| if act == Some(i) { 1.0 } else { 0.45 }) } else { anim.opacity(i) };
            let weight = if phone && is_active { FontWeight::SEMIBOLD } else { weight };
            let scale = anim.scale(i);
            let seek_to = (l.t_ms as i64 - offset).max(0) as u64;
            let mut line = self
                .surface(format!("ly-{i}"), ink.opacity(0.0), ink.opacity(0.05), ink.opacity(0.08), 18.0, cx)
                .w_full()
                .px(px(14.0))
                .py(px(8.0))
                .when(tv, |d| d.my(px(6.0)))
                .cursor_pointer()
                .when(tv, |d| d.text_center())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.lyrics_hold = None;
                    this.state.update(cx, |s, cx| {
                        s.seek(seek_to, cx);
                        if !s.player.playing {
                            s.resume(cx);
                        }
                    });
                }));
            if l.text.is_empty() {
                line = line
                    .text_size(tx(font * 0.78))
                    .text_color(c(MUTE_TEXT).opacity(opacity))
                    .child("• • •");
                out.push(line.into_any_element());
                continue;
            }
            let dim = ink.opacity(0.38);
            // What the text looks like: karaoke runs on the active line, else one colour.
            let runs: Option<Vec<(std::ops::Range<usize>, HighlightStyle)>> = (is_active && karaoke).then(|| {
                let tau = line_progress(&lyr.lines, i, time);
                if words {
                    // lyrics.css:92-95: every word in full colour, the current one in the
                    // accent at weight 600, its colour easing over .15 s.
                    let w = word_at(&l.text, tau);
                    let m = &mut self.amb.lyrics[size.idx()];
                    if m.word.map(|(li, wi, _)| (li, wi)) != Some((i, w)) {
                        m.prev_word = m.word.map(|(li, wi, _)| (li, wi));
                        m.word = Some((i, w, now));
                    }
                    let ms = motion::ui_ms(150).max(1) as f32;
                    let t = m.word.map(|(_, _, at)| (now.duration_since(at).as_millis() as f32 / ms).min(1.0)).unwrap_or(1.0);
                    let prev = m.prev_word.filter(|(li, _)| *li == i).map(|(_, wi)| wi);
                    let mut runs = Vec::new();
                    let mut byte = 0;
                    for (k, word) in l.text.split_inclusive(char::is_whitespace).enumerate() {
                        let range = byte..byte + word.len();
                        byte += word.len();
                        let col = if k == w {
                            motion::mix(ink, c(ACCENT), t)
                        } else if Some(k) == prev {
                            motion::mix(c(ACCENT), ink, t)
                        } else {
                            ink
                        };
                        runs.push((
                            range,
                            HighlightStyle {
                                color: Some(col),
                                font_weight: (k == w).then_some(FontWeight::SEMIBOLD),
                                ..Default::default()
                            },
                        ));
                    }
                    runs
                } else {
                    sweep_runs(&l.text, sweep_k(&l.text, tau), fw, ink, dim)
                }
            });
            let base_color = if runs.is_some() { dim } else { ink.opacity(opacity) };
            // `hidden`: the layout-only copy. Karaoke runs carry their own colours, which
            // win over the base colour, so they are cleared here too or both copies show.
            let text_at = |f: f32, color: Hsla, hidden: bool| {
                let d = div().text_size(tx(f)).line_height(tx(f * line_h)).font_weight(weight).text_color(color);
                match &runs {
                    Some(r) => {
                        let mut tr = text_runs(r, weight, color);
                        if hidden {
                            for run in &mut tr {
                                run.color = color;
                            }
                        }
                        d.child(StyledText::new(l.text.clone()).with_runs(tr))
                    }
                    None => d.child(l.text.clone()),
                }
            };
            let body = if (scale - 1.0).abs() < 1e-3 {
                text_at(font, base_color, false).into_any_element()
            } else {
                // `transform: scale()` without reflow (GPUI has no transforms): an invisible
                // copy at the normal size holds the layout, and the visible copy is laid out
                // at `scale` times the size and width on top of it, centred vertically and
                // anchored left (full screen: centred), so it wraps the same way and grows
                // about the same origin as Tauri's `transform-origin`.
                // The text column is 1/ACTIVE_SCALE of the line wide (below), so the
                // grown copy still fits inside it.
                let ghost = text_at(font, ink.opacity(0.0), true);
                let shown = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .when(tv, |d| d.left(relative(-(scale - 1.0) / 2.0)))
                    .when(!tv, |d| d.left_0())
                    .w(relative(scale))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(text_at(font * scale, base_color, false));
                div().relative().child(ghost).child(shown).into_any_element()
            };
            let body = div()
                .w_full()
                .flex()
                .when(tv, |d| d.justify_center())
                .child(div().w(relative(1.0 / ACTIVE_SCALE)).flex_none().child(body));
            line = line.child(body).children(translation_line(tr, i, font * 0.66));
            out.push(line.into_any_element());
        }
        out
    }

    /// The lyrics header: Word/Line, offset nudge (this song), full screen. `touch`
    /// (compact) makes the buttons tap-sized.
    pub fn lyrics_bar(&mut self, touch: bool, cx: &mut Context<Self>) -> AnyElement {
        self.ly_controls(false, touch, cx)
    }

    /// The lyrics controls as round buttons and pill chips: the panel/page bar
    /// (with the source and full screen), or the full-screen view's floating
    /// pill (`tv`, white, with a close button).
    fn ly_controls(&mut self, tv: bool, touch: bool, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let sweep = st.prefs.lyrics_sweep;
        let tr_avail = st.prefs.lyrics_translate;
        let key = st.player.current.as_ref().map(|t| t.key.clone());
        let song_off = key.as_ref().map(|k| st.prefs.lyrics_offsets.get(k).copied().unwrap_or(0)).unwrap_or(0);
        let status = key
            .as_ref()
            .and_then(|k| st.lyrics.get(k))
            .and_then(|l| l.ready())
            .map(|l| {
                let kind = if l.synced { "Synced" } else { "Plain" };
                match &l.source {
                    Some(s) => format!("{kind} · {s}"),
                    None => kind.to_string(),
                }
            });
        let ink = if tv { c(0xFFFFFF) } else { c(TEXT) };
        let pre = if tv { "tv-ly" } else { "ly" };
        let btn = if tv || touch { 36.0 } else { 30.0 };
        let mode_key = format!("{pre}-mode");
        let mode = self
            .surface(mode_key, ink.opacity(0.1), ink.opacity(0.16), ink.opacity(0.22), btn / 2.0, cx)
            .h(px(btn))
            .flex_none()
            .pl(px(10.0))
            .pr(px(12.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .text_size(tx(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink)
            .child(icon(if sweep { IconName::AudioLines } else { IconName::ListMusic }, 14.0, ink))
            .child(if sweep { "Word" } else { "Line" })
            .tooltip(super::widgets::tip("Highlight word by word or whole lines"))
            .on_click(cx.listener(|this, _, w, cx| {
                this.run(Cmd::Prefs(std::rc::Rc::new(|p| p.lyrics_sweep = !p.lyrics_sweep)), w, cx)
            }));
        let small = if touch { btn } else { btn - 4.0 };
        let minus = self
            .round_btn(format!("{pre}-earlier"), IconName::Minus, ly_round(small, false, false, ink), cx)
            .tooltip(super::widgets::tip("Lines later (−0.25 s)"))
            .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::EditLyricsOffset(-250), w, cx)));
        let plus = self
            .round_btn(format!("{pre}-later"), IconName::Plus, ly_round(small, false, false, ink), cx)
            .tooltip(super::widgets::tip("Lines sooner (+0.25 s)"))
            .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::EditLyricsOffset(250), w, cx)));
        // The nudge as one pill: − offset +.
        let offset = div()
            .h(px(btn))
            .flex_none()
            .px(px(2.0))
            .rounded(rx(btn / 2.0))
            .bg(ink.opacity(0.08))
            .flex()
            .items_center()
            .child(minus)
            .child(
                div()
                    .w(px(if touch { 44.0 } else { 48.0 }))
                    .flex()
                    .justify_center()
                    .text_size(tx(12.0))
                    .text_color(if song_off != 0 { c(ACCENT) } else { ink.opacity(0.62) })
                    .child(fmt_offset(song_off)),
            )
            .child(plus);
        let reset = (song_off != 0).then(|| {
            self.round_btn(format!("{pre}-reset"), IconName::RotateCcw, ly_round(btn, false, true, ink), cx)
                .tooltip(super::widgets::tip("Reset this song's timing"))
                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::EditLyricsOffset(-song_off), w, cx)))
        });
        let translate = (tr_avail && key.is_some()).then(|| {
            let k = key.clone().unwrap_or_default();
            let on = self.state.read(cx).translation_on(&k);
            self.round_btn(format!("{pre}-tr"), IconName::Languages, ly_round(btn, on, true, ink), cx)
                .tooltip(super::widgets::tip(if on { "Hide translation" } else { "Translate lyrics" }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let k = k.clone();
                    this.state.update(cx, |s, cx| s.toggle_translation(&k, cx))
                }))
        });
        if tv {
            let close = self
                .round_btn("tv-close", IconName::X, ly_round(40.0, false, true, ink), cx)
                .tooltip(super::widgets::tip("Leave full screen (Esc)"))
                .on_click(cx.listener(|this, _, window, cx| this.set_tv(false, window, cx)));
            return div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .p(px(6.0))
                .rounded(rx(26.0))
                .bg(c(0x000000).opacity(0.35))
                .border_1()
                .border_color(ink.opacity(0.12))
                .child(mode)
                .child(offset)
                .children(reset)
                .children(translate)
                .child(close)
                .into_any_element();
        }
        let full = self
            .round_btn("ly-tv", IconName::Expand, ly_round(btn, false, true, ink), cx)
            .tooltip(super::widgets::tip("Full screen (F)"))
            .on_click(cx.listener(|this, _, window, cx| this.set_tv(true, window, cx)));
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(mode)
            .child(div().flex_1().min_w_0().truncate().text_size(tx(11.5)).text_color(c(MUTE_TEXT)).px(px(4.0)).children(status))
            .child(offset)
            .children(reset)
            .children(translate)
            .child(full)
            .into_any_element()
    }

    /// Full-screen karaoke: blurred cover backdrop, cover + controls, big lines.
    pub(super) fn tv_layer(&mut self, lay: Layout, dt: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.tv {
            return None;
        }
        let st = self.state.read(cx);
        let cur = st.player.current.clone();
        let epoch = self.view_gen;
        let sid = cur.as_ref().map(|t| {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            t.key.hash(&mut h);
            h.finish()
        });
        let sid = sid.unwrap_or(0);
        // lyrics.css:133 `.tvk-bg`: the cover blurred 40 px, brightness .55, saturate 1.1,
        // scaled 1.2 (baked at the window's shape in glow.rs; the filter is in the pixels).
        let backdrop = self.glow.tv.clone().map(|b| {
            div()
                .absolute()
                .top(px(-lay.vh * 0.1))
                .left(px(-lay.vw * 0.1))
                .w(px(lay.vw * 1.2))
                .h(px(lay.vh * 1.2))
                .child(super::widgets::stretched_image(b, ObjectFit::Fill, gpui_kit::px(0.0)))
        });
        let side_w = (lay.vw * 0.28).clamp(200.0, 420.0);
        let narrow = lay.vw < 900.0;
        // Compact: a smaller cover and title over the lyrics, inside the system bars.
        let compact = lay.compact;
        let art = if compact { 96.0 } else if narrow { 120.0 } else { side_w };
        let art_r = if narrow { TILE_R } else { TILE_R + 12.0 };
        let white = c(0xFFFFFF);
        let side = div()
            .w(px(if compact { lay.content_w() } else if narrow { lay.vw - 80.0 } else { side_w }))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(if compact { 12.0 } else { 18.0 }))
            .child(enter(
                div()
                    .rounded(rx(art_r))
                    .shadow(super::widgets::soft_shadow())
                    .child(cover(cur.as_ref().and_then(|t| t.artwork.as_deref()), art, art_r)),
                ("tv-in-cover", sid),
                0,
            ))
            .children(cur.as_ref().map(|t| {
                // The artist opens its page (and leaves full screen).
                let at = t.clone();
                enter(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_center()
                                .text_size(tx(if compact { 24.0 } else { 34.0 }))
                                .line_height(tx(if compact { 30.0 } else { 42.0 }))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(white)
                                .child(t.title.clone()),
                        )
                        .child(
                            div()
                                .id("tv-artist")
                                .max_w_full()
                                .truncate()
                                .text_size(tx(if compact { 15.0 } else { 18.0 }))
                                .text_color(white.opacity(0.7))
                                .cursor_pointer()
                                .hover(|s| s.text_color(white).underline())
                                .child(t.artist.clone())
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.set_tv(false, w, cx);
                                    this.run(Cmd::GoArtist(at.clone()), w, cx)
                                })),
                        ),
                    ("tv-in-song", sid),
                    1,
                )
            }))
            .child(self.transport("tv", if compact { 56.0 } else { 64.0 }, cx));
        let lyrics = self.lyrics_panel(LyricsSize::Tv, dt, window, cx);
        let bar = self.ly_controls(true, lay.compact, cx);
        let viz = self.karaoke_viz(lay.vw, lay.vh, window, cx);
        let mut row = div().size_full().px(px(60.0)).pt(px(84.0)).pb(px(40.0)).flex().gap(px(60.0)).items_center();
        row = if narrow { row.flex_col() } else { row };
        if compact {
            row = div()
                .size_full()
                .px(px(lay.pad()))
                .pt(px(lay.inset_top + 64.0))
                .pb(px(lay.inset_bottom + 16.0))
                .flex()
                .flex_col()
                .gap(px(16.0))
                .items_center();
        }
        let lyrics_box = if compact {
            div().w_full().flex_1().min_h_0().child(lyrics)
        } else {
            div().flex_1().min_w_0().h_full().max_w(px(900.0)).child(lyrics)
        };
        let bar = if compact {
            div().absolute().top(px(lay.inset_top + 10.0)).left_0().right_0().flex().justify_center().child(bar)
        } else {
            div().absolute().top(px(24.0)).right(px(24.0)).child(bar)
        };
        Some(
            div()
                .id("tv")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(c(0x000000))
                .overflow_hidden()
                .children(backdrop)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(ca(0x0000008C), 0.0),
                            linear_color_stop(ca(0x000000BF), 1.0),
                        )),
                )
                .child(row.child(side).child(lyrics_box))
                .children(viz)
                .child(bar)
                .with_animation(("tv-in", epoch), motion::anim(200), |d, t| d.opacity(t))
                .into_any_element(),
        )
    }
}

/// Explicit text runs for the karaoke colours. `with_highlights` would blend
/// each colour over the line's dim base and keep the base's alpha, so a
/// half-sung letter (or any colour with alpha) would stay as dim as the rest.
fn text_runs(spans: &[(std::ops::Range<usize>, HighlightStyle)], weight: FontWeight, base: Hsla) -> Vec<TextRun> {
    spans
        .iter()
        .map(|(r, hs)| {
            let mut f = font(crate::assets::INTER_FAMILY);
            f.weight = hs.font_weight.unwrap_or(weight);
            TextRun {
                len: r.len(),
                font: f,
                color: hs.color.unwrap_or(base),
                background_color: None,
                underline: None,
                strikethrough: None,
            }
        })
        .collect()
}

/// The translation under lyrics line `i` (nothing for blank or untranslated lines).
fn translation_line(tr: Option<&[String]>, i: usize, size: f32) -> Option<AnyElement> {
    let text = tr?.get(i)?.trim();
    (!text.is_empty()).then(|| {
        div()
            .pt(px(2.0))
            .text_size(tx(size))
            .line_height(tx(size * 1.35))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(MUTE_TEXT))
            .child(text.to_string())
            .into_any_element()
    })
}

/// An empty, error or waiting state: a turning shape badge and a light line.
fn ly_state(size: LyricsSize, glyph: IconName, text: &str, busy: bool) -> AnyElement {
    let tv = size == LyricsSize::Tv;
    let ink = if tv { c(0xFFFFFF) } else { c(TEXT) };
    let (badge, font) = match size {
        LyricsSize::Panel => (56.0, 15.0),
        LyricsSize::Page => (76.0, 18.0),
        LyricsSize::Tv => (96.0, 22.0),
    };
    let (a, b) = if busy { (COOKIE_9, SOFT_BURST) } else { (COOKIE_12, FLOWER) };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(16.0))
        .px(px(20.0))
        .child(
            div()
                .relative()
                .child(shape_badge("ly-state-badge", a, b, badge, ink.opacity(0.08), glyph, ink.opacity(if busy { 0.0 } else { 0.6 }), badge * 0.38))
                .when(busy, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(spinner("ly-spin", badge * 0.36, ink.opacity(0.6))),
                    )
                }),
        )
        .child(
            div()
                .max_w(px(360.0))
                .text_center()
                .text_size(tx(font))
                .line_height(tx(font * 1.35))
                .font_weight(FontWeight::LIGHT)
                .text_color(ink.opacity(0.7))
                .child(text.to_string()),
        )
        .into_any_element()
}

fn note(size: LyricsSize, glyph: IconName, text: &str) -> AnyElement {
    ly_state(size, glyph, text, false)
}

fn loading(size: LyricsSize) -> AnyElement {
    ly_state(size, IconName::LoaderCircle, "Loading lyrics…", true)
}

#[cfg(test)]
mod tests {
    use super::sweep_runs;
    use gpui_kit::hsla;

    #[test]
    fn sweep_runs_cover_the_text() {
        let text = "héllo world";
        for k in [0.0, 0.3, 0.5, 1.0] {
            let runs = sweep_runs(text, k, 0.2, hsla(0.0, 0.0, 1.0, 1.0), hsla(0.0, 0.0, 1.0, 0.4));
            // Contiguous, valid char boundaries, end at the text's end.
            let mut at = 0;
            for (r, _) in &runs {
                assert_eq!(r.start, at);
                assert!(text.is_char_boundary(r.end));
                at = r.end;
            }
            assert_eq!(at, text.len());
        }
        // Fully sung: one bright run; not started: one dim run.
        let sung = hsla(0.0, 0.0, 1.0, 1.0);
        let all = sweep_runs(text, 1.0, 0.2, sung, hsla(0.0, 0.0, 1.0, 0.4));
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].1.color, Some(sung));
        assert_eq!(sweep_runs(text, 0.0, 0.2, sung, hsla(0.0, 0.0, 1.0, 0.4)).len(), 1);
        // Mid-way: a ramp in between.
        assert!(sweep_runs(text, 0.5, 0.3, sung, hsla(0.0, 0.0, 1.0, 0.4)).len() >= 3);
    }
}
