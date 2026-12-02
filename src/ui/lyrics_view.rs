//! Synced lyrics (lyrics.js LyricsView): the active line, distance fading,
//! the karaoke sweep across its letters (or word by word), autoscroll that
//! centres the active line and pauses after a manual scroll, click to seek,
//! offset nudges, and the full-screen "TV" karaoke overlay.

use super::widgets::{cover, spinner};
use super::{Cmd, Layout, NoxxApp};
use crate::app_state::Load;
use crate::assets::icon;
use crate::lyrics::{fmt_offset, index_at, line_dist, line_opacity, line_progress, scroll_target, sweep_k, word_at};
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
    fn font(self) -> f32 {
        match self {
            LyricsSize::Panel => 18.0,
            LyricsSize::Page => 24.0,
            LyricsSize::Tv => 38.0,
        }
    }
}

/// Byte offset of char index `i` in `s`.
fn byte_at(s: &str, i: usize) -> usize {
    s.char_indices().nth(i).map(|(b, _)| b).unwrap_or(s.len())
}

/// Colour runs for the karaoke sweep: sung letters bright, a soft edge
/// `edge` letters wide, the rest dim.
pub fn sweep_runs(text: &str, k: f32, edge: usize, sung: Hsla, dim: Hsla) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let n = text.chars().count();
    let pos = k * n as f32;
    let mut runs = Vec::new();
    let hs = |c: Hsla| HighlightStyle {
        color: Some(c),
        ..Default::default()
    };
    let full = (pos.floor() as usize).min(n);
    if full > 0 {
        runs.push((0..byte_at(text, full), hs(sung)));
    }
    let edge = edge.max(1);
    let mut i = full;
    while i < n && i < full + edge {
        let t = ((pos - i as f32) / edge as f32 + 0.5).clamp(0.0, 1.0);
        runs.push((byte_at(text, i)..byte_at(text, i + 1), hs(motion::mix(dim, sung, t))));
        i += 1;
    }
    if i < n {
        runs.push((byte_at(text, i)..text.len(), hs(dim)));
    }
    runs
}

impl NoxxApp {
    /// The lyrics of the playing song at `size`.
    pub fn lyrics_panel(&mut self, size: LyricsSize, dt: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let Some(t) = st.player.current.clone() else {
            return note("Play something to see its lyrics");
        };
        let lyr = st.lyrics.get(&t.key).cloned();
        let lyr = match lyr {
            None => {
                self.state.update(cx, |s, cx| s.ensure_lyrics(&t, cx));
                return loading();
            }
            Some(Load::Loading) => return loading(),
            Some(Load::Failed(e)) if e.starts_with("No lyrics") => return note(&e),
            Some(Load::Failed(e)) => return note(&format!("Couldn't load lyrics: {e}")),
            Some(Load::Ready(l)) => l,
        };
        if lyr.instrumental {
            return note("Instrumental");
        }
        if !lyr.found() {
            return note("No lyrics for this song");
        }
        // lyrics.js translation: one translated line under each line.
        let tr: Option<Vec<String>> = if self.state.read(cx).translation_on(&t.key) {
            self.state.update(cx, |s, cx| s.translation(&t.key, cx).and_then(|l| l.ready().cloned()))
        } else {
            None
        };
        let st = self.state.read(cx);
        let center = size == LyricsSize::Tv;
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
                            .text_size(tx(size.font() * 0.83))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(DIM))
                            .child(l.clone())
                            .children(translation_line(tr.as_deref(), i, size.font() * 0.66))
                            .into_any_element()
                    }
                })
                .collect();
            return div()
                .id("lyrics-plain")
                .size_full()
                .overflow_y_scroll()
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
        let edge = (st.prefs.lyrics_tight / 2.0).round().max(1.0) as usize;
        let autoscroll = st.prefs.lyrics_autoscroll;
        let font = size.font();
        let lines = self.lyric_lines(&lyr, tr.as_deref(), active, time, karaoke, words, edge, offset, font, center, cx);

        // Autoscroll: centre the active line (eased), unless the user
        // scrolled in the last 2.5 s. Before the first line: the top.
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
                let target = match active {
                    Some(_) => scroll_target(top, f32::from(item.size.height), f32::from(view.size.height), f32::from(h.max_offset().y)),
                    None => 0.0,
                };
                let cur = f32::from(off.y);
                let jump = (target - cur).abs() > f32::from(view.size.height) * 2.0;
                let k = if jump || self.state.read(cx).prefs.reduce_motion {
                    1.0
                } else {
                    (dt * 9.0 * self.state.read(cx).prefs.lyrics_speed).clamp(0.05, 1.0)
                };
                let next = if (target - cur).abs() < 0.5 { target } else { cur + (target - cur) * k };
                if next != cur {
                    h.set_offset(point(off.x, gpui_kit::px(next)));
                    window.request_animation_frame();
                }
            }
        }
        if playing && !self.lyrics_tick {
            // Karaoke needs smooth frames; ~30 fps is plenty. One timer at a time
            // (every panel on screen renders through here).
            self.lyrics_tick = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let _ = this.update(cx, |this, cx| {
                    this.lyrics_tick = false;
                    cx.notify()
                });
            })
            .detach();
        }
        let pad = match size {
            LyricsSize::Panel => 120.0,
            LyricsSize::Page => 160.0,
            LyricsSize::Tv => 260.0,
        };
        div()
            .id("lyrics")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&h)
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, _| {
                this.lyrics_hold = Some(Instant::now() + Duration::from_millis(2500));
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
        active: Option<usize>,
        time: i64,
        karaoke: bool,
        words: bool,
        edge: usize,
        offset: i64,
        font: f32,
        center: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::with_capacity(lyr.lines.len());
        for (i, l) in lyr.lines.iter().enumerate() {
            let dist = line_dist(active, i);
            let is_active = active == Some(i);
            let opacity = line_opacity(dist);
            let seek_to = (l.t_ms as i64 - offset).max(0) as u64;
            let mut line = div()
                .id(SharedString::from(format!("ly-{i}")))
                .w_full()
                .px(px(12.0))
                .py(px(font * 0.36))
                .rounded(rx(12.0))
                .cursor_pointer()
                .hover(|s| s.bg(c(TEXT).opacity(0.05)))
                .when(center, |d| d.text_center())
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
                    .text_color(c(MUTE).opacity(opacity))
                    .child("• • •");
                out.push(line.into_any_element());
                continue;
            }
            line = line
                .text_size(tx(if is_active { font * 1.04 } else { font }))
                .line_height(tx(font * 1.45))
                .font_weight(if center { FontWeight::BOLD } else { FontWeight::SEMIBOLD });
            if is_active && karaoke {
                let tau = line_progress(&lyr.lines, i, time);
                let dim = c(TEXT).opacity(0.38);
                let runs = if words {
                    let w = word_at(&l.text, tau);
                    let mut runs = Vec::new();
                    let mut byte = 0;
                    for (k, word) in l.text.split_inclusive(char::is_whitespace).enumerate() {
                        let range = byte..byte + word.len();
                        byte += word.len();
                        let col = if k < w {
                            c(TEXT)
                        } else if k == w {
                            c(ACCENT)
                        } else {
                            dim
                        };
                        runs.push((
                            range,
                            HighlightStyle {
                                color: Some(col),
                                font_weight: (k == w).then_some(FontWeight::BOLD),
                                ..Default::default()
                            },
                        ));
                    }
                    runs
                } else {
                    sweep_runs(&l.text, sweep_k(&l.text, tau), edge, c(TEXT), dim)
                };
                let weight = if center { FontWeight::BOLD } else { FontWeight::SEMIBOLD };
                line = line
                    .text_color(dim)
                    .child(StyledText::new(l.text.clone()).with_runs(text_runs(&runs, weight, dim)));
            } else {
                line = line.text_color(c(TEXT).opacity(opacity)).child(l.text.clone());
            }
            line = line.children(translation_line(tr, i, font * 0.66));
            out.push(line.into_any_element());
        }
        out
    }

    /// The lyrics header: Word/Line, offset nudge (this song), full screen.
    pub fn lyrics_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
        let mode = self
            .surface("ly-mode", c(TEXT).opacity(0.08), c(HOVER), c(HIGHEST), 13.0, cx)
            .h(px(26.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(tx(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .child(if sweep { "Word" } else { "Line" })
            .on_click(cx.listener(|this, _, w, cx| {
                this.run(Cmd::Prefs(std::rc::Rc::new(|p| p.lyrics_sweep = !p.lyrics_sweep)), w, cx)
            }));
        let minus = self
            .icon_btn("ly-earlier", IconName::Minus, 26.0, 13.0, false, cx)
            .tooltip(super::widgets::tip("Lines later (−0.25 s)"))
            .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::EditLyricsOffset(-250), w, cx)));
        let plus = self
            .icon_btn("ly-later", IconName::Plus, 26.0, 13.0, false, cx)
            .tooltip(super::widgets::tip("Lines sooner (+0.25 s)"))
            .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::EditLyricsOffset(250), w, cx)));
        let reset = (song_off != 0).then(|| {
            self.icon_btn("ly-reset", IconName::RotateCcw, 26.0, 13.0, false, cx)
                .tooltip(super::widgets::tip("Reset this song's timing"))
                .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::EditLyricsOffset(-song_off), w, cx)))
        });
        let translate = (tr_avail && key.is_some()).then(|| {
            let k = key.clone().unwrap_or_default();
            let on = self.state.read(cx).translation_on(&k);
            self.icon_btn("ly-tr", IconName::Languages, 26.0, 13.0, on, cx)
                .tooltip(super::widgets::tip(if on { "Hide translation" } else { "Translate lyrics" }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let k = k.clone();
                    this.state.update(cx, |s, cx| s.toggle_translation(&k, cx))
                }))
        });
        let full = self
            .icon_btn("ly-tv", IconName::Expand, 26.0, 13.0, false, cx)
            .tooltip(super::widgets::tip("Full screen (F)"))
            .on_click(cx.listener(|this, _, window, cx| this.set_tv(true, window, cx)));
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .py(px(3.0))
            .rounded(rx(16.0))
            .bg(c(GROUND).opacity(0.25))
            .child(mode)
            .child(div().flex_1().min_w_0().truncate().text_size(tx(10.5)).text_color(c(MUTE)).pl(px(6.0)).children(status))
            .child(minus)
            .child(
                div()
                    .w(px(50.0))
                    .flex()
                    .justify_center()
                    .text_size(tx(11.0))
                    .text_color(if song_off != 0 { c(ACCENT) } else { c(DIM) })
                    .child(fmt_offset(song_off)),
            )
            .child(plus)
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
        let backdrop = self.glow.banner.clone().map(|b| {
            div()
                .absolute()
                .top(px(-lay.vh * 0.1))
                .left(px(-lay.vw * 0.1))
                .w(px(lay.vw * 1.2))
                .h(px(lay.vh * 1.2))
                .child(img(b).size_full().object_fit(ObjectFit::Cover).opacity(0.55))
        });
        let side_w = (lay.vw * 0.28).clamp(200.0, 420.0);
        let narrow = lay.vw < 900.0;
        let side = div()
            .w(px(if narrow { lay.vw - 80.0 } else { side_w }))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.0))
            .child(
                div()
                    .rounded(rx(28.0))
                    .shadow(super::widgets::soft_shadow())
                    .child(cover(cur.as_ref().and_then(|t| t.artwork.as_deref()), if narrow { 120.0 } else { side_w }, 28.0)),
            )
            .children(cur.as_ref().map(|t| {
                // The artist opens its page (and leaves full screen).
                let at = t.clone();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(div().w_full().truncate().text_center().text_size(tx(28.0)).font_weight(FontWeight::BOLD).text_color(c(0xFFFFFF)).child(t.title.clone()))
                    .child(
                        div()
                            .id("tv-artist")
                            .max_w_full()
                            .truncate()
                            .text_size(tx(17.0))
                            .text_color(c(0xFFFFFF).opacity(0.75))
                            .cursor_pointer()
                            .hover(|s| s.text_color(c(0xFFFFFF)).underline())
                            .child(t.artist.clone())
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.set_tv(false, w, cx);
                                this.run(Cmd::GoArtist(at.clone()), w, cx)
                            })),
                    )
            }))
            .child(self.transport("tv", 60.0, cx));
        let lyrics = self.lyrics_panel(LyricsSize::Tv, dt, window, cx);
        let close = self
            .icon_btn("tv-close", IconName::X, 44.0, 20.0, false, cx)
            .rounded_full()
            .bg(c(0xFFFFFF).opacity(0.15))
            .on_click(cx.listener(|this, _, window, cx| this.set_tv(false, window, cx)));
        let viz = self.tv_viz(lay.vw, lay.vh, cx);
        let mut row = div().size_full().px(px(60.0)).py(px(40.0)).flex().gap(px(60.0)).items_center();
        row = if narrow { row.flex_col() } else { row };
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
                .child(row.child(side).child(div().flex_1().min_w_0().h_full().max_w(px(900.0)).child(lyrics)))
                .children(viz)
                .child(div().absolute().top(px(28.0)).right(px(28.0)).child(close))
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
            .text_color(c(MUTE))
            .child(text.to_string())
            .into_any_element()
    })
}

fn note(text: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(tx(14.0))
        .text_color(c(DIM))
        .child(text.to_string())
        .into_any_element()
}

fn loading() -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .child(spinner("ly-spin", 22.0, c(DIM)))
        .child(div().text_size(tx(13.0)).text_color(c(DIM)).child("Loading lyrics…"))
        .into_any_element()
}

#[allow(dead_code)]
fn _icon_used() -> IconName {
    let _ = icon;
    IconName::MicVocal
}

#[cfg(test)]
mod tests {
    use super::sweep_runs;
    use gpui_kit::hsla;

    #[test]
    fn sweep_runs_cover_the_text() {
        let text = "héllo world";
        for k in [0.0, 0.3, 0.5, 1.0] {
            let runs = sweep_runs(text, k, 2, hsla(0.0, 0.0, 1.0, 1.0), hsla(0.0, 0.0, 1.0, 0.4));
            // Contiguous, valid char boundaries, end at the text's end.
            let mut at = 0;
            for (r, _) in &runs {
                assert_eq!(r.start, at);
                assert!(text.is_char_boundary(r.end));
                at = r.end;
            }
            assert_eq!(at, text.len());
        }
    }
}
