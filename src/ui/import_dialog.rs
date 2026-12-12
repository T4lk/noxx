//! The import dialog (imports.js): paste one or more links (the source is detected as you
//! type), pick where the songs go, then watch the real progress from the core: the
//! playlist's name and cover, "Matched X of N", and each song found / not found / skipped.
//! Stop cancels the core job; the summary opens the new playlist. Closing the dialog while
//! it runs keeps the import going and ends with a toast.

use super::expressive::{CLOVER_8, COOKIE_12, FLOWER, SUNNY};
use super::overlay::{field, grow_in, sheet_head, sheet_shadow};
use super::widgets::{Fill, Kind, Round, cover, spinner, tip};
use super::{Cmd, NoxxApp, Route};
use crate::assets::icon;
use crate::imports::{split_links, ImportJob, ImportLink, ImportPhase, ImportSource, RowStatus};
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::*;

const ROW_H: f32 = 44.0;
const LIST_H: f32 = 300.0;
/// The song list's height on a phone (the dialog scrolls past it).
const LIST_H_COMPACT: f32 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RowFilter {
    #[default]
    All,
    Found,
    Missing,
    Skipped,
}

impl RowFilter {
    fn keep(self, s: &RowStatus) -> bool {
        match self {
            RowFilter::All => true,
            RowFilter::Found => s.is_found(),
            RowFilter::Missing => s.is_missing(),
            RowFilter::Skipped => s.is_skipped(),
        }
    }
}

pub struct ImportDialog {
    pub open: bool,
    pub epoch: u64,
    /// The chip picked (None: detect from the links).
    pub source: Option<ImportSource>,
    /// What the link field holds (for the detection line).
    pub text: String,
    /// Existing playlist to add to (id, name); None makes a new one per link.
    pub target: Option<(String, String)>,
    pub filter: RowFilter,
    pub list: UniformListScrollHandle,
}

impl Default for ImportDialog {
    fn default() -> Self {
        ImportDialog { open: false, epoch: 0, source: None, text: String::new(), target: None, filter: RowFilter::All, list: UniformListScrollHandle::new() }
    }
}

/// What the pasted text holds: the links noxx can read, and how many it can't.
pub fn parse_links(text: &str) -> (Vec<(ImportSource, String)>, usize) {
    let mut ok = Vec::new();
    let mut bad = 0;
    for l in split_links(text) {
        match ImportSource::detect(&l) {
            Some(s) => ok.push((s, l)),
            None => bad += 1,
        }
    }
    (ok, bad)
}

/// "Spotify playlist" / "2 links: Spotify, YouTube".
pub fn detected_label(ok: &[(ImportSource, String)]) -> String {
    let mut kinds: Vec<&str> = Vec::new();
    for (s, _) in ok {
        if !kinds.contains(&s.label()) {
            kinds.push(s.label());
        }
    }
    match ok.len() {
        0 => String::new(),
        1 => format!("{} link", kinds[0]),
        n => format!("{n} links: {}", kinds.join(", ")),
    }
}

impl NoxxApp {
    // ------------------------------------------------------------ open / close

    /// Opens the dialog. `source` preselects a chip (SpotifyLikes starts that import at once).
    pub fn open_import(&mut self, source: Option<ImportSource>, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.close_sound_panel(cx);
        let d = &mut self.import_dialog;
        d.epoch += 1;
        d.open = true;
        d.filter = RowFilter::All;
        let running = self.state.read(cx).import.as_ref().is_some_and(|j| j.running());
        if !running {
            self.import_dialog.source = source.filter(|s| *s != ImportSource::SpotifyLikes);
        }
        self.state.update(cx, |s, _| s.import_visible = true);
        if source == Some(ImportSource::SpotifyLikes) && !running {
            self.state.update(cx, |s, cx| s.start_import(Some(ImportSource::SpotifyLikes), vec![ImportLink::SpotifyLikes], None, cx));
        } else if self.state.read(cx).import.is_none() {
            let ph = self.import_dialog.source.map_or("Paste playlist links (one or more)", ImportSource::placeholder);
            self.import_input.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.set_placeholder(ph, window, cx);
            });
            self.import_dialog.text.clear();
            let h = self.import_input.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        }
        cx.notify();
    }

    pub fn close_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.import_dialog.open {
            return;
        }
        self.import_dialog.open = false;
        self.state.update(cx, |s, cx| {
            s.import_visible = false;
            // A finished job is forgotten; a running one keeps going and ends in a toast.
            s.clear_import(cx);
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Import / Enter: read the pasted links.
    pub fn submit_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.import_input.read(cx).value().to_string();
        let (ok, _) = parse_links(&text);
        if ok.is_empty() {
            return;
        }
        let source = self.import_dialog.source.or(Some(ok[0].0));
        let links = ok.into_iter().map(|(_, l)| ImportLink::Url(l)).collect();
        let target = self.import_dialog.target.clone();
        self.import_dialog.filter = RowFilter::All;
        self.state.update(cx, |s, cx| s.start_import(source, links, target, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn new_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| s.clear_import(cx));
        self.import_input.update(cx, |s, cx| s.set_value("", window, cx));
        self.import_dialog.text.clear();
        let h = self.import_input.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    fn pick_import_source(&mut self, s: ImportSource, window: &mut Window, cx: &mut Context<Self>) {
        if s == ImportSource::SpotifyLikes {
            self.state.update(cx, |st, cx| st.start_import(Some(s), vec![ImportLink::SpotifyLikes], self.import_dialog.target.clone(), cx));
            cx.notify();
            return;
        }
        let d = &mut self.import_dialog;
        d.source = if d.source == Some(s) { None } else { Some(s) };
        let ph = d.source.map_or("Paste playlist links (one or more)", ImportSource::placeholder);
        self.import_input.update(cx, |st, cx| st.set_placeholder(ph, window, cx));
        let h = self.import_input.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    // ------------------------------------------------------------ layer

    pub(super) fn import_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.import_dialog.open {
            return None;
        }
        let epoch = self.import_dialog.epoch;
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width) / scale(), f32::from(vp.height) / scale());
        let compact = super::frame_layout().compact;
        let has_job = self.state.read(cx).import.is_some();
        let content = if has_job { self.import_progress(compact, cx) } else { self.import_form(compact, window, cx) };
        // Phone: nearly the full width, inside the system bars, and it scrolls
        // when taller than the screen.
        let (inset_top, inset_bottom) = if compact { crate::system::insets() } else { (0.0, 0.0) };
        let (width, max_h) = if compact { (vw - 2.0 * COMPACT_PAD, vh - inset_top - inset_bottom - 2.0 * COMPACT_PAD) } else { (580.0, vh * 0.88) };
        let panel = div()
            .id("import-dialog")
            .max_h(px(max_h))
            .when(compact, |d| d.overflow_y_scroll().restrict_scroll_to_axis())
            .bg(c(PANEL))
            .rounded(rx(28.0))
            .p(px(if compact { 20.0 } else { 28.0 }))
            .shadow(sheet_shadow())
            .flex()
            .flex_col()
            .gap(px(14.0))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(content);
        let panel = grow_in(panel, ("import-pop", epoch), width);
        Some(
            div()
                .id("import-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(ca(SCRIM))
                .when(compact, |d| d.pt(px(inset_top)).pb(px(inset_bottom)))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, w, cx| this.close_import(w, cx)))
                .child(panel)
                .with_animation(("import-scrim", epoch), motion::anim(120), |d, t| d.opacity(t))
                .into_any_element(),
        )
    }

    fn import_title(title: impl Into<SharedString>, sub: Option<String>) -> Vec<AnyElement> {
        let mut v = vec![sheet_head("imp-badge", COOKIE_12, FLOWER, IconName::Import, title, false).into_any_element()];
        if let Some(s) = sub {
            v.push(div().text_size(tx(14.0)).line_height(tx(21.0)).text_color(c(DIM)).child(s).into_any_element());
        }
        v
    }

    // ------------------------------------------------------------ form

    fn import_form(&mut self, compact: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let spotify_in = self.state.read(cx).integrations.spotify.as_ref().is_some_and(|s| s.signed_in());
        let picked = self.import_dialog.source;
        let mut out = Self::import_title(
            "Import a playlist",
            Some("Paste links to Spotify, YouTube, YouTube Music, SoundCloud or Apple Music playlists. noxx finds every song and saves each playlist here.".into()),
        );

        // ---- source chips
        let mut chips = div().flex().flex_wrap().gap(px(8.0));
        let mut all: Vec<ImportSource> = ImportSource::LINKS.to_vec();
        if spotify_in {
            all.insert(1, ImportSource::SpotifyLikes);
        }
        for s in all {
            let on = picked == Some(s);
            let glyph = if s == ImportSource::SpotifyLikes { Some(IconName::Heart) } else { None };
            chips = chips.child(
                self.button(format!("imp-src-{s:?}"), glyph, Some(s.label().into()), if on { Kind::Accent } else { Kind::OnRaised }, if compact { 40.0 } else { 34.0 }, cx)
                    .on_click(cx.listener(move |this, _, w, cx| this.pick_import_source(s, w, cx))),
            );
        }
        out.push(chips.into_any_element());

        // ---- links
        let focused = self.import_input.read(cx).focus_handle(cx).is_focused(window);
        out.push(
            field(focused, div().flex_1().min_w_0().child(Input::new(&self.import_input).appearance(false)))
                .child(icon(IconName::Link, 16.0, if focused { c(TEXT) } else { c(MUTE) }))
                .flex_row_reverse()
                .into_any_element(),
        );
        let (ok, bad) = parse_links(&self.import_dialog.text);
        let (line, color, glyph) = if self.import_dialog.text.trim().is_empty() {
            ("Several links import as several playlists.".to_string(), c(MUTE_TEXT), IconName::Info)
        } else if ok.is_empty() {
            ("That isn't a playlist link noxx can read.".to_string(), c(DANGER), IconName::TriangleAlert)
        } else if bad > 0 {
            (format!("{} · {bad} not recognised", detected_label(&ok)), c(WARN), IconName::TriangleAlert)
        } else {
            (detected_label(&ok), c(OK), IconName::Check)
        };
        out.push(
            div()
                .px(px(6.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(tx(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(icon(glyph, 14.0, color))
                .child(line)
                .into_any_element(),
        );

        // ---- target
        let targets = self.state.read(cx).import_targets();
        let current = self.import_dialog.target.as_ref().map_or("A new playlist".to_string(), |t| t.1.clone());
        let mut choices = vec![("A new playlist".to_string(), Cmd::ImportTarget(None))];
        for t in targets {
            choices.push((t.1.clone(), Cmd::ImportTarget(Some(t))));
        }
        let dd = self.dropdown("imp-target", current, choices, if compact { 150.0 } else { 220.0 }, cx);
        out.push(
            div()
                .p(px(12.0))
                .pl(px(16.0))
                .rounded(rx(24.0))
                .bg(c(RAISED))
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(icon(IconName::ListMusic, 18.0, c(ACCENT)))
                .child(div().flex_1().text_size(tx(14.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child("Import into"))
                .child(dd)
                .into_any_element(),
        );

        // ---- buttons
        let cancel = self
            .button("imp-cancel", None, Some("Cancel".into()), Kind::OnRaised, 40.0, cx)
            .on_click(cx.listener(|this, _, w, cx| this.close_import(w, cx)));
        let ready = !ok.is_empty();
        let go = self
            .button("imp-go", Some(IconName::Import), Some("Import".into()), if ready { Kind::Accent } else { Kind::OnRaised }, 40.0, cx)
            .when(!ready, |d| d.opacity(0.5))
            .on_click(cx.listener(|this, _, w, cx| this.submit_import(w, cx)));
        out.push(div().mt(px(8.0)).flex().flex_wrap().justify_end().gap(px(10.0)).child(cancel).child(go).into_any_element());
        out
    }

    // ------------------------------------------------------------ progress

    fn import_progress(&mut self, compact: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(j) = self.state.read(cx).import.clone() else { return Vec::new() };
        let mut out = Vec::new();

        // ---- header: cover, name, source
        let (name, cover_src) = match &j.preview {
            Some(p) => (p.name.clone(), p.cover.clone()),
            None => ("Reading the playlist…".to_string(), None),
        };
        let mut sub = j.source.map(|s| s.label().to_string()).unwrap_or_default();
        if j.lists > 1 {
            let at = (j.finished.len() + usize::from(j.running())).min(j.lists);
            sub = format!("{sub} · playlist {at} of {}", j.lists);
        }
        let lead = if cover_src.is_some() {
            cover(cover_src.as_deref(), 72.0, 18.0)
        } else {
            super::expressive::shape_badge("imp-prog-badge", SUNNY, CLOVER_8, 72.0, c(ACCENT), IconName::Import, c(ON_ACCENT), 30.0)
        };
        out.push(
            div()
                .flex()
                .items_center()
                .gap(px(16.0))
                .child(lead)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(div().truncate().text_size(tx(21.0)).line_height(tx(27.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(name))
                        .child(div().text_size(tx(13.0)).text_color(c(DIM)).child(sub)),
                )
                .into_any_element(),
        );

        // ---- status line + bar
        let total = j.searchable();
        let (line, color): (String, Hsla) = match j.phase.clone() {
            ImportPhase::Reading { read, total } if total > 0 => (format!("Reading songs… {read} of {total}"), c(DIM)),
            ImportPhase::Reading { read, .. } if read > 0 => (format!("Reading songs… {read}"), c(DIM)),
            ImportPhase::Reading { .. } => ("Reading the playlist…".into(), c(DIM)),
            ImportPhase::Matching => (format!("Matched {} of {total}", j.matched), c(TEXT)),
            ImportPhase::Done => (j.summary(), c(TEXT)),
            ImportPhase::Failed(e) => (e, c(DANGER)),
            ImportPhase::Cancelled => ("Import stopped. Nothing from this playlist was saved.".into(), c(WARN)),
        };
        let busy = j.running();
        out.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .when(busy, |d| d.child(spinner("imp-spin", 15.0, c(DIM))))
                .child(div().flex_1().text_size(tx(14.0)).font_weight(FontWeight::MEDIUM).text_color(color).child(line))
                .when(matches!(j.phase, ImportPhase::Matching), |d| {
                    d.child(div().text_size(tx(12.5)).text_color(c(MUTE_TEXT)).child(format!("{} of {total} searched", j.done)))
                })
                .into_any_element(),
        );
        let frac = j.fraction();
        out.push(
            div()
                .h(px(10.0))
                .rounded(rx(5.0))
                .bg(c(HIGHEST))
                .child(div().h_full().w(relative(frac)).min_w(px(10.0)).rounded(rx(5.0)).bg(if matches!(j.phase, ImportPhase::Failed(_)) { c(DANGER) } else { c(ACCENT) }))
                .into_any_element(),
        );
        if let Some(p) = j.preview.as_ref().filter(|p| !p.note.is_empty()) {
            out.push(
                div()
                    .flex()
                    .items_start()
                    .gap(px(6.0))
                    .text_size(tx(12.5))
                    .line_height(tx(17.0))
                    .text_color(c(WARN))
                    .child(icon(IconName::TriangleAlert, 13.0, c(WARN)))
                    .child(div().flex_1().child(p.note.clone()))
                    .into_any_element(),
            );
        }

        // ---- rows
        if !j.rows.is_empty() {
            let found = j.count(RowStatus::is_found);
            let missing = j.count(RowStatus::is_missing);
            let skipped = j.count(RowStatus::is_skipped);
            let filters = [
                (RowFilter::All, "All"),
                (RowFilter::Found, "Found"),
                (RowFilter::Missing, "Not found"),
                (RowFilter::Skipped, "Skipped"),
            ];
            let seg = self.segmented("imp-filter", &filters, self.import_dialog.filter, |this, v, _, cx| {
                this.import_dialog.filter = v;
                this.import_dialog.list.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }, cx);
            // Phone: the counts wrap under the filter.
            out.push(
                div()
                    .flex()
                    .when(compact, |d| d.flex_wrap())
                    .items_center()
                    .gap(px(10.0))
                    .child(seg)
                    .child(
                        div()
                            .flex_1()
                            .when(!compact, |d| d.text_right())
                            .text_size(tx(12.0))
                            .text_color(c(MUTE_TEXT))
                            .child(format!("{found} found · {missing} not found · {skipped} skipped")),
                    )
                    .into_any_element(),
            );
            out.push(self.import_rows_list(&j, compact, cx));
        }

        // ---- buttons
        let mut buttons = div().mt(px(6.0)).flex().flex_wrap().justify_end().gap(px(10.0));
        if busy {
            let hide = self
                .button("imp-hide", None, Some("Hide".into()), Kind::OnRaised, 40.0, cx)
                .tooltip(tip("The import keeps going"))
                .on_click(cx.listener(|this, _, w, cx| this.close_import(w, cx)));
            let stop = self
                .button("imp-stop", Some(IconName::Square), Some("Stop".into()), Kind::Danger, 40.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.cancel_import(cx))));
            buttons = buttons.child(hide).child(stop);
        } else {
            let more = self
                .button("imp-more", Some(IconName::Plus), Some("Import more".into()), Kind::OnRaised, 40.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.new_import(w, cx)));
            let close = self
                .button("imp-close", None, Some("Close".into()), Kind::OnRaised, 40.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.close_import(w, cx)));
            buttons = buttons.child(more).child(close);
            if let Some(id) = j.first_playlist() {
                buttons = buttons.child(
                    self.button("imp-open", Some(IconName::ListMusic), Some("Open playlist".into()), Kind::Accent, 40.0, cx)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.close_import(w, cx);
                            this.go(Route::Playlist(id.clone()), cx);
                        })),
                );
            }
        }
        out.push(buttons.into_any_element());
        out
    }

    fn import_rows_list(&mut self, j: &ImportJob, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let filter = self.import_dialog.filter;
        let shown: Vec<usize> = (0..j.rows.len()).filter(|&i| filter.keep(&j.rows[i].status)).collect();
        if shown.is_empty() {
            return div()
                .h(px(64.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(tx(13.0))
                .text_color(c(MUTE_TEXT))
                .child("Nothing here")
                .into_any_element();
        }
        let n = shown.len();
        let h = (n as f32 * ROW_H).min(if compact { LIST_H_COMPACT } else { LIST_H });
        div()
            .h(px(h))
            .rounded(rx(20.0))
            .bg(c(RAISED))
            .py(px(4.0))
            .overflow_hidden()
            .child(
                uniform_list(
                    "import-rows",
                    n,
                    cx.processor(move |this, range: std::ops::Range<usize>, _w, cx| {
                        let Some(j) = this.state.read(cx).import.clone() else { return Vec::new() };
                        range
                            .filter_map(|k| shown.get(k).copied())
                            .filter_map(|i| j.rows.get(i).map(|r| (i, r.clone())))
                            .map(|(i, r)| this.import_row(i, &r.track, &r.status, compact, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.import_dialog.list)
                .size_full(),
            )
            .into_any_element()
    }

    fn import_row(&mut self, i: usize, t: &crate::imports::ImportTrack, s: &RowStatus, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let (glyph, color) = match s {
            RowStatus::Found { .. } => (IconName::CircleCheck, c(OK)),
            RowStatus::NotFound | RowStatus::Missed(_) | RowStatus::Failed(_) => (IconName::CircleX, c(DANGER)),
            RowStatus::Skipped(_) => (IconName::CircleMinus, c(MUTE)),
            RowStatus::Duplicate => (IconName::Copy, c(MUTE)),
            RowStatus::Pending => (IconName::Clock, c(BRIGHTER)),
        };
        let detail: Option<String> = match s {
            RowStatus::Found { title, artist, source } => Some(format!("{} · {}", if artist.is_empty() { title.clone() } else { format!("{artist} – {title}") }, source.label())),
            RowStatus::NotFound | RowStatus::Missed(_) => Some("Not found".into()),
            RowStatus::Failed(_) => Some("Search failed".into()),
            RowStatus::Skipped(why) => Some(why.clone()),
            RowStatus::Duplicate => Some("Same song as another in the list (saved once)".into()),
            RowStatus::Pending => None,
        };
        // Why a song wasn't imported goes on its second line (and whole in the tooltip).
        let why = match s {
            RowStatus::Missed(w) | RowStatus::Failed(w) if !w.is_empty() => Some(w.clone()),
            _ => None,
        };
        let who = match (&why, t.artist.is_empty()) {
            (Some(w), true) => w.clone(),
            (Some(w), false) => format!("{} · {w}", t.artist),
            (None, _) => t.artist.clone(),
        };
        let mut row = div()
            .id(("imp-row", i))
            .when_some(why, |d, w| d.tooltip(tip(w)))
            .h(px(ROW_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(div().size(px(30.0)).flex_none().rounded_full().bg(color.opacity(0.14)).flex().items_center().justify_center().child(icon(glyph, 16.0, color)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().text_size(tx(13.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(if t.title.is_empty() { "Untitled".to_string() } else { t.title.clone() }))
                    .child(div().truncate().text_size(tx(11.5)).text_color(c(DIM)).child(who)),
            )
            .children(detail.map(|d| {
                div()
                    .max_w(px(if compact { 110.0 } else { 190.0 }))
                    .truncate()
                    .text_size(tx(11.5))
                    .text_color(if s.is_found() { c(DIM) } else { color })
                    .child(d)
            }));
        if s.is_missing() {
            let q = format!("{} {}", t.artist, t.title).trim().to_string();
            row = row.child(
                self.round_btn(format!("imp-q-{i}"), IconName::Search, Round::new(if compact { 40.0 } else { 28.0 }, 14.0).fill(Fill::quiet()), cx)
                    .tooltip(tip("Search for it"))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.close_import(w, cx);
                        this.run(Cmd::Search(q.clone()), w, cx);
                    })),
            );
        }
        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // not GPUI's `test` from the glob import

    #[test]
    fn detects_what_was_pasted() {
        let (ok, bad) = parse_links("https://open.spotify.com/playlist/abc, https://youtube.com/playlist?list=PL1\nnope");
        assert_eq!(ok.len(), 2);
        assert_eq!(bad, 1);
        assert_eq!(detected_label(&ok), "2 links: Spotify, YouTube");
        let (one, _) = parse_links("https://music.apple.com/us/playlist/x/pl.1");
        assert_eq!(detected_label(&one), "Apple Music link");
    }

    #[test]
    fn filters() {
        assert!(RowFilter::Missing.keep(&RowStatus::NotFound));
        assert!(RowFilter::Missing.keep(&RowStatus::Missed("Closest was …".into())));
        assert!(RowFilter::Missing.keep(&RowStatus::Failed("Search failed: HTTP 429".into())));
        assert!(!RowFilter::Found.keep(&RowStatus::NotFound));
        assert!(RowFilter::Skipped.keep(&RowStatus::Skipped("Local file".into())));
        assert!(RowFilter::All.keep(&RowStatus::Pending));
    }
}
