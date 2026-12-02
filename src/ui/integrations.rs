//! Settings > Integrations (the Tauri app's integrations tab: `app.js` SoundCloud card,
//! `imports.js` Spotify account + import rows, `youtube.js`, `discord.js`).

use super::widgets::{Kind, avatar};
use super::{Cmd, ModalKind, NoxxApp};
use crate::imports::{ImportPhase, ImportSource};
use crate::integrations::{DiscordConfig, DiscordField, SpotifyState, ago};
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

const SPOTIFY_WEB: &str = "https://open.spotify.com/";

impl NoxxApp {
    /// A picture, the name and a status line, then the buttons (the Tauri `.set-card`).
    fn account_row(&self, picture: Option<&str>, title: &str, desc: &str, warn: bool, control: AnyElement) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(avatar(picture, 40.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(div().text_size(tx(14.5)).font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
                    .child(
                        div()
                            .text_size(tx(12.5))
                            .line_height(tx(18.0))
                            .text_color(if warn { c(WARN) } else { c(DIM) })
                            .child(desc.to_string()),
                    ),
            )
            .child(control)
            .into_any_element()
    }

    fn buttons(items: Vec<Stateful<Div>>) -> AnyElement {
        div().flex().flex_wrap().justify_end().gap(px(6.0)).children(items).into_any_element()
    }

    fn soundcloud_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let st = self.state.read(cx);
        let acct = st.account.clone();
        let (syncing, last) = (st.integrations.sc_syncing, st.integrations.sc_last_sync);
        let sign_in = |this: &mut Self, label: &str, kind: Kind, cx: &mut Context<Self>| {
            this.button(format!("sc-in-{label}"), Some(IconName::LogIn), Some(label.to_string().into()), kind, 32.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_modal(ModalKind::SignIn, w, cx)))
        };
        let out = |this: &mut Self, cx: &mut Context<Self>| {
            this.button("sc-out", Some(IconName::LogOut), Some("Disconnect".into()), Kind::OnRaised, 32.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::SignOut, w, cx)))
        };
        let row = if !acct.signed_in {
            let b = sign_in(self, "Connect", Kind::Accent, cx);
            self.account_row(None, "Not connected", "Connect to bring in your likes and playlists.", false, Self::buttons(vec![b]))
        } else if acct.expired || acct.name.is_none() {
            // Expired, or a session whose account we couldn't read: no empty name.
            let b = sign_in(self, "Sign in", Kind::Accent, cx);
            let o = out(self, cx);
            self.account_row(
                acct.avatar.as_deref(),
                acct.name.as_deref().unwrap_or("SoundCloud"),
                "Session expired, sign in again",
                true,
                Self::buttons(vec![b, o]),
            )
        } else {
            let sync = self
                .button(
                    "sc-sync",
                    Some(IconName::RefreshCw),
                    Some(if syncing { "Syncing…" } else { "Sync likes" }.into()),
                    Kind::OnRaised,
                    32.0,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.sync_likes(cx))));
            let again = sign_in(self, "Reconnect", Kind::OnRaised, cx);
            let o = out(self, cx);
            let desc = match last {
                Some(t) => format!("Connected. Likes sync on launch and every 30 minutes · last synced {}", ago(t)),
                None => "Connected. Likes sync on launch and every 30 minutes.".to_string(),
            };
            self.account_row(acct.avatar.as_deref(), acct.name.as_deref().unwrap_or("SoundCloud"), &desc, false, Self::buttons(vec![sync, again, o]))
        };
        vec![row]
    }

    fn spotify_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let it = self.state.read(cx).integrations.clone();
        let Some(sp) = it.spotify.clone() else {
            let desc = if it.loaded { "Checking…" } else { "" };
            return vec![self.account_row(None, "Spotify", desc, false, div().into_any_element())];
        };
        let desc = if it.spotify_busy {
            "Checking your Spotify sign-in…".to_string()
        } else if sp.signed_in() {
            format!("{} · Liked songs can be imported", sp.text())
        } else {
            sp.text()
        };
        let likes_running = self.state.read(cx).import.as_ref().is_some_and(|j| j.running() && j.source == Some(ImportSource::SpotifyLikes));
        let control = if sp.signed_in() {
            let import = self
                .button(
                    "sp-likes",
                    Some(IconName::Heart),
                    Some(if likes_running { "Importing…" } else { "Import Liked songs" }.into()),
                    Kind::Accent,
                    32.0,
                    cx,
                )
                .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::ImportFrom(ImportSource::SpotifyLikes), w, cx)));
            let out = self
                .button("sp-out", Some(IconName::LogOut), Some("Sign out".into()), Kind::OnRaised, 32.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_modal(ModalKind::SpotifySignOut, w, cx)));
            Self::buttons(vec![import, out])
        } else {
            let web = self
                .button("sp-web", Some(IconName::ExternalLink), Some("Open Spotify".into()), Kind::OnRaised, 32.0, cx)
                .tooltip(super::widgets::tip("Sign in at open.spotify.com, then copy its sp_dc cookie"))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Err(e) = crate::system::dialogs::open_url(SPOTIFY_WEB) {
                        this.state.update(cx, |s, cx| s.toast_err(format!("Couldn't open the browser: {e}"), cx));
                    }
                }));
            let label = if sp.state == SpotifyState::Expired { "Sign in again" } else { "Sign in" };
            let sign = self
                .button("sp-in", Some(IconName::LogIn), Some(label.into()), Kind::Accent, 32.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_modal(ModalKind::SpotifySignIn, w, cx)));
            Self::buttons(vec![web, sign])
        };
        let picture = sp.signed_in().then(|| sp.avatar.clone()).flatten();
        vec![self.account_row(
            picture.as_deref(),
            sp.name.as_deref().filter(|_| sp.signed_in()).unwrap_or("Spotify"),
            &desc,
            sp.state == SpotifyState::Expired,
            control,
        )]
    }

    fn youtube_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tools = self.state.read(cx).sys.tools.clone();
        let (tools_desc, tools_btn) = match &tools {
            None => ("Checking yt-dlp…".to_string(), None),
            Some(t) if t.downloading => (format!("Downloading yt-dlp… {}%", t.percent), None),
            Some(t) => match (&t.ytdlp, &t.error) {
                (_, Some(e)) => (format!("yt-dlp download failed: {e}"), Some("Try again")),
                (Some(path), None) => (format!("Direct streams, yt-dlp as fallback: {path}"), Some("Update")),
                (None, None) => (
                    "Direct streams. yt-dlp is not installed (only needed when YouTube blocks a direct stream).".to_string(),
                    Some("Download yt-dlp"),
                ),
            },
        };
        let tools_ctl = match tools_btn {
            Some(label) => self
                .button("ytdlp", Some(IconName::Download), Some(label.into()), Kind::OnRaised, 32.0, cx)
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.install_ytdlp(cx))))
                .into_any_element(),
            None => div().into_any_element(),
        };
        vec![
            self.row("YouTube & YouTube Music", Some(&tools_desc), tools_ctl),
            self.toggle_row(
                "album-ver",
                "Album version of music videos",
                Some(
                    "A YouTube music video plays the audio of its album track when YouTube Music has the same song \
                     at the same length, so there are no intros or skits",
                ),
                |p| p.album_version,
                |p, v| p.album_version = v,
                cx,
            ),
        ]
    }

    fn discord_rows(&mut self, cx: &mut Context<Self>) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let it = self.state.read(cx).integrations.clone();
        let on = self.state.read(cx).prefs.discord_rpc;
        let status = match &it.discord {
            Some(d) if on => d.text(),
            _ if on => "Connecting…".to_string(),
            _ => "Show what you are listening to on Discord.".to_string(),
        };
        let main = vec![self.toggle_row("discord", "Discord Rich Presence", Some(&status), |p| p.discord_rpc, |p, v| p.discord_rpc = v, cx)];

        let cfg = it.discord_cfg.clone().unwrap_or_default();
        let mut custom = Vec::new();
        const SHOWS: [(&str, &str); 3] = [("song", "Song name"), ("artist", "Artist name"), ("app", "noxx")];
        const IMAGE: [(&str, &str); 3] = [("cover", "Song cover"), ("logo", "noxx logo"), ("none", "None")];
        const TIME: [(&str, &str); 3] = [("progress", "Progress bar"), ("elapsed", "Time elapsed"), ("none", "Hidden")];
        let pick = |list: &[(&'static str, &'static str)], v: &str| list.iter().find(|o| o.0 == v).unwrap_or(&list[0]).0;

        let seg = self.segmented("dc-shows", &SHOWS, pick(&SHOWS, &cfg.status_shows), |this, v, _, cx| {
            this.state.update(cx, |s, cx| s.set_discord_config(|c| c.status_shows = v.to_string(), cx))
        }, cx);
        custom.push(self.row("Listening to…", Some("What follows your name in the member list and DMs"), seg.into_any_element()));
        custom.push(self.discord_text_row(DiscordField::Line1, &cfg, cx));
        custom.push(self.discord_text_row(DiscordField::Line2, &cfg, cx));
        let seg = self.segmented("dc-image", &IMAGE, pick(&IMAGE, &cfg.large_image), |this, v, _, cx| {
            this.state.update(cx, |s, cx| s.set_discord_config(|c| c.large_image = v.to_string(), cx))
        }, cx);
        custom.push(self.row("Big image", None, seg.into_any_element()));
        custom.push(self.discord_text_row(DiscordField::LargeText, &cfg, cx));
        custom.push(self.discord_switch("dc-logo", "noxx logo on the cover", Some("Small badge in the corner of the cover"), cfg.small_logo, |c, v| c.small_logo = v, cx));
        let seg = self.segmented("dc-time", &TIME, pick(&TIME, &cfg.time), |this, v, _, cx| {
            this.state.update(cx, |s, cx| s.set_discord_config(|c| c.time = v.to_string(), cx))
        }, cx);
        custom.push(self.row("Time", None, seg.into_any_element()));
        custom.push(self.discord_switch(
            "dc-listen",
            "Listen button",
            Some("\"Listen on SoundCloud / YouTube\" opens the song"),
            cfg.listen_button,
            |c, v| c.listen_button = v,
            cx,
        ));
        custom.push(self.discord_text_row(DiscordField::CustomLabel, &cfg, cx));
        custom.push(self.discord_text_row(DiscordField::CustomUrl, &cfg, cx));
        custom.push(self.discord_switch(
            "dc-paused",
            "Show while paused",
            Some("Keep the song on your profile when paused, with a Paused badge"),
            cfg.show_paused,
            |c, v| c.show_paused = v,
            cx,
        ));
        custom.push(self.button_row(
            "dc-reset",
            "Reset",
            Some("Song name, artist, cover and progress bar"),
            "Reset",
            |this, _, cx| this.state.update(cx, |s, cx| s.set_discord_config(|c| *c = DiscordConfig::default(), cx)),
            cx,
        ));
        (main, custom)
    }

    fn discord_switch(
        &mut self,
        key: &str,
        title: &str,
        desc: Option<&str>,
        on: bool,
        set: fn(&mut DiscordConfig, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sw = self.toggle(key, on);
        let el = self.row(title, desc, sw);
        div()
            .id(SharedString::from(format!("{key}-row")))
            .cursor_pointer()
            .child(el)
            .on_click(cx.listener(move |this, _, _, cx| this.state.update(cx, |s, cx| s.set_discord_config(|c| set(c, !on), cx))))
            .into_any_element()
    }

    fn discord_text_row(&mut self, f: DiscordField, cfg: &DiscordConfig, cx: &mut Context<Self>) -> AnyElement {
        let (title, desc, _) = f.labels();
        let now = f.get(cfg);
        let value = if now.is_empty() { "Empty".to_string() } else { now.to_string() };
        let edit = self
            .button(format!("dc-edit-{f:?}"), None, Some("Edit".into()), Kind::OnRaised, 30.0, cx)
            .on_click(cx.listener(move |this, _, w, cx| this.open_modal(ModalKind::DiscordText(f), w, cx)));
        let control = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .max_w(px(200.0))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(tx(13.0))
                    .text_color(if now.is_empty() { c(MUTE) } else { c(DIM) })
                    .child(value),
            )
            .child(edit)
            .into_any_element();
        self.row(title, Some(desc), control)
    }

    fn import_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sp = self.state.read(cx).integrations.spotify.clone();
        let sp_desc = match &sp {
            Some(s) if s.signed_in() => format!("{}: playlists by link, plus your Liked songs", s.text()),
            Some(s) if s.app_connected => "Developer app connected: playlists import in full, plus your liked songs".to_string(),
            _ => "Playlists, albums and tracks by link, or sign in above for your Liked songs".to_string(),
        };
        let rows: [(&str, ImportSource, String); 5] = [
            ("imp-spotify", ImportSource::Spotify, sp_desc),
            ("imp-youtube", ImportSource::YouTube, "Import playlists from YouTube".into()),
            ("imp-ytmusic", ImportSource::YouTubeMusic, "Import playlists from YouTube Music".into()),
            ("imp-soundcloud", ImportSource::SoundCloud, "Import any public SoundCloud playlist by link".into()),
            ("imp-apple", ImportSource::Apple, "Playlists and albums by link".into()),
        ];
        // While a job runs, its row says how far it got and opens the progress.
        let running = self.state.read(cx).import.as_ref().filter(|j| j.running()).map(|j| {
            let line = match &j.phase {
                ImportPhase::Matching => format!("Importing: matched {} of {}", j.matched, j.searchable()),
                _ => "Importing: reading the playlist…".to_string(),
            };
            (j.source, line)
        });
        rows.into_iter()
            .map(|(key, src, desc)| {
                let busy = running.as_ref().filter(|r| r.0 == Some(src)).map(|r| r.1.clone());
                let b = self
                    .button(key, None, Some(if busy.is_some() { "Show" } else { "Import" }.into()), Kind::Accent, 32.0, cx)
                    .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::ImportFrom(src), w, cx)));
                self.row(src.label(), Some(busy.as_deref().unwrap_or(&desc)), b.into_any_element())
            })
            .collect()
    }

    pub(super) fn integrations_tab(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sc = self.soundcloud_rows(cx);
        let sp = self.spotify_rows(cx);
        let yt = self.youtube_rows(cx);
        let (dc, dc_custom) = self.discord_rows(cx);
        let imports = self.import_rows(cx);
        vec![
            self.group("SoundCloud", sc),
            self.group("Spotify account", sp),
            self.group("YouTube", yt),
            self.group("Discord", dc),
            self.group("Customize Discord status", dc_custom),
            self.group("Import playlists", imports),
        ]
    }
}
