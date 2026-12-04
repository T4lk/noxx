//! Library (the minimal look's "Library" with `.nx-tabs`): Songs (likes),
//! Playlists, History, My files; and Downloads. Long lists are virtualized:
//! the header stays put and only the visible rows are built.

use super::home::{card_w, per_row};
use super::tracks::RowOpts;
use super::widgets::{Kind, cover, empty_state, page_title};
use super::{LibTab, Layout, ListSrc, NoxxApp, Route};
use crate::model::{DownloadState, LikeSource, LikesFilter, PlaylistCard, PlaylistKind, Source, fmt_total, plural};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

impl NoxxApp {
    /// noxx's tab chips (radius 7, active = accent).
    pub fn chips<T: Copy + PartialEq + 'static>(
        &mut self,
        key: &str,
        options: &[(T, String)],
        current: T,
        on_pick: impl Fn(&mut Self, T, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut row = div().flex().flex_wrap().gap(px(8.0));
        for (i, (val, label)) in options.iter().enumerate() {
            let on = *val == current;
            let k = format!("{key}-{i}");
            let val = *val;
            let pick = on_pick.clone();
            row = row.child(
                self.surface(
                    k,
                    if on { c(ACCENT) } else { c(RAISED) },
                    if on { c(ACCENT_HOVER) } else { c(HOVER) },
                    if on { c(ACCENT_PRESS) } else { c(HIGHEST) },
                    8.0,
                    cx,
                )
                .h(px(32.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .text_size(tx(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if on { c(ON_ACCENT) } else { c(TEXT) })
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

    /// Minimal layout: one Library page with tabs. Full: each page is in the side bar,
    /// so it has its own title and no tabs (look-noxx.js).
    fn lib_title(&self, tab: LibTab, cx: &App) -> &'static str {
        if !super::glow::full_layout(&self.state.read(cx).prefs) {
            return "Library";
        }
        match tab {
            LibTab::Likes => "Likes",
            LibTab::Playlists => "Playlists",
            LibTab::History => "History",
            LibTab::Files => "My files",
            LibTab::Downloads => "Downloads",
        }
    }

    fn lib_tabs(&mut self, tab: LibTab, cx: &mut Context<Self>) -> Option<AnyElement> {
        if super::glow::full_layout(&self.state.read(cx).prefs) {
            return None;
        }
        let show_local = self.state.read(cx).prefs.show_local;
        let mut opts = vec![
            (LibTab::Likes, "Songs".to_string()),
            (LibTab::Playlists, "Playlists".to_string()),
            (LibTab::History, "History".to_string()),
        ];
        if show_local {
            opts.push((LibTab::Files, "My files".to_string()));
        }
        Some(self.chips("lib-tab", &opts, tab, |this, t, cx| this.go(Route::Library(t), cx), cx))
    }

    /// Header above a virtualized list: title, tabs, a line, actions.
    fn list_head(&self, title: &str, tabs: Option<AnyElement>, sub: String, actions: Vec<AnyElement>) -> AnyElement {
        div()
            .flex_none()
            .px(px(28.0))
            .pt(px(24.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(page_title(title.to_string()))
            .children(tabs)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(div().text_size(tx(13.5)).text_color(c(DIM)).child(sub))
                    .child(div().flex().gap(px(8.0)).children(actions)),
            )
            .into_any_element()
    }

    /// Play + Shuffle for a list.
    pub fn play_buttons(&mut self, key: &str, src: ListSrc, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s1 = src.clone();
        let s2 = src;
        vec![
            self.button(format!("{key}-play"), Some(IconName::Play), Some("Play".into()), Kind::Accent, 34.0, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.play_all(&s1, false, cx)))
                .into_any_element(),
            self.button(format!("{key}-shuffle"), Some(IconName::Shuffle), Some("Shuffle".into()), Kind::Raised, 34.0, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.play_all(&s2, true, cx)))
                .into_any_element(),
        ]
    }

    pub(super) fn library_view(&mut self, tab: LibTab, lay: Layout, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(el) = Self::loading_state(&self.state.read(cx).library) {
            let tabs = self.lib_tabs(tab, cx);
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.list_head(self.lib_title(tab, cx), tabs, String::new(), vec![]))
                .child(el)
                .into_any_element();
        }
        match tab {
            LibTab::Likes => self.likes_tab(cx),
            LibTab::History => self.history_tab(cx),
            LibTab::Files => self.files_tab(cx),
            LibTab::Playlists => self.playlists_tab(lay, cx),
            LibTab::Downloads => self.downloads_view(cx),
        }
    }

    /// Likes: noxx, SoundCloud and Spotify likes in one list (app.js `renderLikes`, plus
    /// Spotify), with a chip per service.
    fn likes_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let page = &st.likes_page;
        let likes = &page.view;
        let total: u64 = likes.iter().map(|t| t.duration_ms).sum();
        let n = likes.len();
        let any = !page.all.is_empty();
        let filter = page.filter;
        let syncing = page.spotify_loading || st.integrations.sc_syncing;
        let sc = st.account.signed_in;
        let sp = page.spotify_connected;
        let sources = page.sources(sc);
        let counts: Vec<(LikesFilter, String)> = std::iter::once((LikesFilter::All, format!("All {}", page.all.len())))
            .chain(sources.iter().map(|&s| (LikesFilter::Only(s), format!("{} {}", s.label(), page.count(s)))))
            .collect();
        let mut sub = format!("{} · {} · {}", plural(n, "track", "tracks"), fmt_total(total), crate::likes::synced_text(sc, sp));
        if syncing {
            sub.push_str(" · syncing…");
        }
        let tabs = self.lib_tabs(LibTab::Likes, cx);
        let mut actions = self.play_buttons("likes", ListSrc::Likes, cx);
        if sc || sp {
            actions.push(
                self.button("likes-sync", Some(IconName::RefreshCw), None, Kind::Raised, 34.0, cx)
                    .tooltip(super::widgets::tip("Sync likes now"))
                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.sync_all_likes(cx))))
                    .into_any_element(),
            );
        }
        let chips = (sources.len() >= 2 || (sources.len() == 1 && filter != LikesFilter::All))
            .then(|| self.likes_chips(&counts, filter, cx));
        let head = self.list_head(self.lib_title(LibTab::Likes, cx), tabs, sub, actions);
        let body = if n == 0 && any {
            let msg = match filter {
                LikesFilter::Only(LikeSource::SoundCloud) => "No SoundCloud likes yet. Heart a SoundCloud song while signed in.",
                LikesFilter::Only(LikeSource::Spotify) => "No Spotify Liked songs yet.",
                _ => "No noxx-only likes. Hearts on YouTube songs and files, or on anything while signed out, land here.",
            };
            empty_state(IconName::Heart, "Nothing here", Some(msg.into()))
        } else if n == 0 {
            empty_state(
                IconName::Heart,
                "Songs you like show up here",
                Some("Tap the heart on any song. Connect SoundCloud or Spotify to bring your likes along.".into()),
            )
        } else {
            self.track_list(ListSrc::Likes, RowOpts { hide_fav: true, like_badges: true }, cx)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .children(chips.map(|ch| div().flex_none().px(px(28.0)).pb(px(12.0)).child(ch)))
            .child(body)
            .into_any_element()
    }

    /// The source chips (All · noxx · SoundCloud · Spotify, with counts): the accent pill
    /// slides to the picked one (≤ 200 ms).
    fn likes_chips(&mut self, options: &[(LikesFilter, String)], current: LikesFilter, cx: &mut Context<Self>) -> AnyElement {
        let sel = options.iter().position(|(f, _)| *f == current).map(|i| format!("likes-src-{i}"));
        let (thumb, grp) = self.group_pill("likes-src", sel.as_deref(), c(ACCENT), 8.0, crate::motion::Path::Slide, crate::motion::FADE_MS);
        let mut row = div()
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(thumb);
        for (i, (f, label)) in options.iter().enumerate() {
            let on = *f == current;
            let k = format!("likes-src-{i}");
            let hovered = self.is_hover(&k);
            let probe = self.pill_probe(&grp, &k);
            let clear = c(RAISED).opacity(0.0);
            let f = *f;
            row = row.child(
                self.surface(k, if on { clear } else { c(RAISED) }, if on { clear } else { c(HOVER) }, if on { clear } else { c(HIGHEST) }, 8.0, cx)
                    .relative()
                    .child(probe)
                    .h(px(30.0))
                    .px(px(13.0))
                    .flex()
                    .items_center()
                    .text_size(tx(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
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
                        this.list_scroll
                            .0
                            .borrow()
                            .base_handle
                            .set_offset(point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
                        this.state.update(cx, |s, cx| s.set_likes_filter(f, cx));
                        cx.notify();
                    })),
            );
        }
        row.into_any_element()
    }

    fn history_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let n = self.lib(cx).map(|l| l.history.len()).unwrap_or(0);
        let tabs = self.lib_tabs(LibTab::History, cx);
        let mut actions = self.play_buttons("hist", ListSrc::History, cx);
        actions.push(
            self.button("hist-wrapped", Some(IconName::Sparkles), Some("Wrapped".into()), Kind::Raised, 34.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.go(Route::Wrapped, cx)))
                .into_any_element(),
        );
        actions.push(
            self.button("hist-clear", Some(IconName::Trash), Some("Clear history".into()), Kind::Raised, 34.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.clear_history(cx))))
                .into_any_element(),
        );
        let head = self.list_head(self.lib_title(LibTab::History, cx), tabs, format!("Recently played · {}", plural(n, "song", "songs")), actions);
        let body = if n == 0 {
            empty_state(IconName::Clock, "Nothing played yet", Some("Songs you play show up here.".into()))
        } else {
            self.track_list(ListSrc::History, RowOpts::default(), cx)
        };
        div().size_full().flex().flex_col().child(head).child(body).into_any_element()
    }

    fn files_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let n = self.lib(cx).map(|l| l.local_files.len()).unwrap_or(0);
        let folder = self.state.read(cx).prefs.music_folder.clone();
        let tabs = self.lib_tabs(LibTab::Files, cx);
        let mut actions = self.play_buttons("files", ListSrc::Files, cx);
        actions.push(
            self.button("files-folder", Some(IconName::FolderOpen), Some("Music folder".into()), Kind::Raised, 34.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.pick_folder(FolderPref::Music, cx)))
                .into_any_element(),
        );
        let sub = match folder {
            Some(f) => format!("{} · {f}", plural(n, "file", "files")),
            None => plural(n, "file", "files"),
        };
        let head = self.list_head(self.lib_title(LibTab::Files, cx), tabs, sub, actions);
        let body = if n == 0 {
            empty_state(
                IconName::FileMusic,
                "No music files yet",
                Some("Pick your music folder, or drop files onto the window.".into()),
            )
        } else {
            self.track_list(ListSrc::Files, RowOpts::default(), cx)
        };
        div().size_full().flex().flex_col().child(head).child(body).into_any_element()
    }

    fn playlists_tab(&mut self, lay: Layout, cx: &mut Context<Self>) -> AnyElement {
        let Some(lib) = self.lib(cx).cloned() else {
            return div().into_any_element();
        };
        let cw = lay.content_w();
        let w = card_w(cw, per_row(cw, 150.0, 18.0), 18.0);
        let tabs = self.lib_tabs(LibTab::Playlists, cx);
        let new_btn = self
            .button("pl-new", Some(IconName::Plus), Some("New playlist".into()), Kind::Accent, 34.0, cx)
            .on_click(cx.listener(|this, _, w, cx| this.run(super::Cmd::NewPlaylist(None), w, cx)));
        let import_btn = self
            .button("pl-import", Some(IconName::Import), Some("Import".into()), Kind::Raised, 34.0, cx)
            .on_click(cx.listener(|this, _, w, cx| this.run(super::Cmd::ImportPlaylist, w, cx)));
        let mut out: Vec<AnyElement> = vec![page_title(self.lib_title(LibTab::Playlists, cx)).into_any_element()];
        out.extend(tabs);
        out.push(
            div()
                .flex()
                .gap(px(8.0))
                .child(new_btn)
                .child(import_btn)
                .into_any_element(),
        );
        let liked = PlaylistCard {
            id: "likes".into(),
            title: "Liked Songs".into(),
            subtitle: plural(lib.likes.len(), "song", "songs"),
            artwork: None,
            track_count: lib.likes.len(),
            kind: PlaylistKind::Liked,
            source: Source::Local,
        };
        let mut yours: Vec<AnyElement> = vec![self.playlist_card(&liked, w, cx)];
        for p in &lib.local_playlists {
            yours.push(self.playlist_card(p, w, cx));
        }
        out.push(self.section("Your playlists", None, self.grid(yours, 18.0)));
        if !lib.playlists.is_empty() {
            let cards: Vec<AnyElement> = lib.playlists.iter().map(|p| self.playlist_card(p, w, cx)).collect();
            out.push(self.section("From SoundCloud", None, self.grid(cards, 18.0)));
        }
        self.page("playlists", out)
    }

    fn downloads_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let downloads = self.lib(cx).map(|l| l.downloads.clone()).unwrap_or_default();
        let active = downloads
            .iter()
            .filter(|d| matches!(d.state, DownloadState::Queued | DownloadState::Running { .. }))
            .count();
        let folder = self.state.read(cx).prefs.download_folder.clone();
        let folder_btn = self
            .button("dl-folder", Some(IconName::FolderOpen), Some("Download folder".into()), Kind::Raised, 34.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.pick_folder(FolderPref::Downloads, cx)));
        let mut out: Vec<AnyElement> = vec![
            page_title("Downloads").into_any_element(),
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_size(tx(13.5)).text_color(c(DIM)).child(format!(
                    "{} · {} running{}",
                    plural(downloads.len(), "song", "songs"),
                    active,
                    folder.map(|f| format!(" · {f}")).unwrap_or_default()
                )))
                .child(folder_btn)
                .into_any_element(),
        ];
        if downloads.is_empty() {
            out.push(empty_state(
                IconName::Download,
                "No downloads yet",
                Some("Download songs from their ⋯ menu to play them offline.".into()),
            ));
            return self.page("downloads", out);
        }
        let mut rows = Vec::new();
        for (i, d) in downloads.iter().enumerate() {
            let (status, frac, col) = match &d.state {
                DownloadState::Queued => ("Waiting".to_string(), None, c(DIM)),
                DownloadState::Running { done, total } => {
                    let f = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
                    (format!("{:.0}%", f * 100.0), Some(f), c(TEXT))
                }
                DownloadState::Done => ("Downloaded".to_string(), None, c(OK)),
                DownloadState::Failed(e) => (format!("Failed: {e}"), None, c(DANGER)),
            };
            let t = d.track.clone();
            let tm = d.track.clone();
            rows.push(
                self.surface(format!("dl-{i}"), c(RAISED).opacity(0.0), c(RAISED), c(HIGHEST), 10.0, cx)
                    .h(px(TRACK_ROW_H))
                    .px(px(14.0))
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let t = t.clone();
                        this.state.update(cx, |s, cx| s.play_list(vec![t], 0, None, cx))
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_track_menu(&tm, None, ev.position, cx)),
                    )
                    .child(cover(d.track.artwork.as_deref(), 40.0, 8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(tx(15.0)).font_weight(FontWeight::MEDIUM).child(d.track.title.clone()))
                            .child(div().truncate().text_size(tx(13.5)).text_color(c(DIM)).child(d.track.artist.clone())),
                    )
                    .children(frac.map(|f| {
                        div()
                            .w(px(120.0))
                            .h(px(4.0))
                            .rounded(rx(2.0))
                            .bg(c(TEXT).opacity(0.14))
                            .child(div().h_full().w(relative(f)).rounded(rx(2.0)).bg(c(ACCENT)))
                    }))
                    .child(
                        div()
                            .w(px(150.0))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .truncate()
                            .text_size(tx(13.0))
                            .text_color(col)
                            .child(status),
                    )
                    .into_any_element(),
            );
        }
        out.push(
            div()
                .flex()
                .flex_col()
                .mx(px(-14.0))
                .children(rows)
                .into_any_element(),
        );
        self.page("downloads", out)
    }

    /// Ask for a folder and keep it in the settings (the backend scans it).
    pub fn pick_folder(&mut self, which: FolderPref, cx: &mut Context<Self>) {
        let rx_ = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use this folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx_.await else { return };
            let Some(p) = paths.first().map(|p| p.display().to_string()) else { return };
            let _ = this.update(cx, |this, cx| {
                this.state.update(cx, |s, cx| {
                    s.update_prefs(cx, |prefs| match which {
                        FolderPref::Music => {
                            if !prefs.local_folders.contains(&p) {
                                prefs.local_folders.push(p.clone());
                            }
                            prefs.music_folder = prefs.local_folders.first().cloned();
                        }
                        FolderPref::Downloads => prefs.download_folder = Some(p.clone()),
                    })
                });
                this.info(format!("Folder set: {p}"), cx);
            });
        })
        .detach();
    }
}

#[derive(Clone, Copy)]
pub enum FolderPref {
    Music,
    Downloads,
}
