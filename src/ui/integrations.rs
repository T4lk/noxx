//! Settings > Integrations (the Tauri app's integrations tab: `app.js` SoundCloud card,
//! `discord.js` status and its customisation, `youtube.js`, `imports.js` Spotify
//! account + import rows). Row order and text: `settings/catalog.rs`.

use super::settings::{Act, Ctl, Ctls};
use super::widgets::{Kind, avatar};
use super::{Cmd, ModalKind, NoxxApp};
use crate::imports::{ImportPhase, ImportSource};
use crate::integrations::{DiscordConfig, DiscordField, SpotifyState, ago, day_time, waiting_text};
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::rc::Rc;
use std::time::Duration;

const SPOTIFY_WEB: &str = "https://open.spotify.com/";

/// Row buttons' height: 40 on a phone (a finger's tap target), 32 otherwise.
fn btn_h(compact: bool) -> f32 {
    if compact { 40.0 } else { 32.0 }
}

impl NoxxApp {
    /// A row's buttons: right of the text, or under it on a phone (compact).
    fn buttons(items: Vec<Stateful<Div>>, compact: bool) -> AnyElement {
        div().flex().flex_wrap().when(!compact, |d| d.justify_end()).gap(px(6.0)).children(items).into_any_element()
    }

    fn soundcloud_ctl(&mut self, compact: bool, cx: &mut Context<Self>) -> Ctl {
        let h = btn_h(compact);
        let st = self.state.read(cx);
        let (acct, window) = (st.account.clone(), st.has_sign_in_window());
        let (syncing, last) = (st.integrations.sc_syncing, st.integrations.sc_last_sync);
        let sign_in = |this: &mut Self, label: &str, kind: Kind, cx: &mut Context<Self>| {
            this.button(format!("sc-in-{label}"), Some(IconName::LogIn), Some(label.to_string().into()), kind, h, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_modal(ModalKind::SignIn, w, cx)))
        };
        let out = |this: &mut Self, cx: &mut Context<Self>| {
            this.button("sc-out", Some(IconName::LogOut), Some("Disconnect".into()), Kind::OnRaised, h, cx)
                .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::SignOut, w, cx)))
        };
        if !acct.signed_in {
            let b = sign_in(self, "Connect", Kind::Accent, cx);
            Ctl::right(Self::buttons(vec![b], compact)).desc("Not connected. Connect to bring in your likes and playlists.").lead(avatar(None, 40.0))
        } else if acct.expired || acct.name.is_none() {
            // Expired, or a session whose account we couldn't read: no empty name.
            let b = sign_in(self, "Reconnect", Kind::Accent, cx);
            let o = out(self, cx);
            let who = acct.name.clone().unwrap_or_else(|| "SoundCloud".into());
            Ctl::right(Self::buttons(vec![b, o], compact))
                .desc(format!("{who} · SoundCloud ended this sign-in. Reconnect to sync your likes and playlists; everything else keeps working."))
                .warn(true)
                .lead(avatar(acct.avatar.as_deref(), 40.0))
        } else {
            let sync = self
                .button("sc-sync", Some(IconName::RefreshCw), Some(if syncing { "Syncing…" } else { "Sync likes" }.into()), Kind::OnRaised, h, cx)
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.sync_likes(cx))));
            let again = sign_in(self, "Reconnect", Kind::OnRaised, cx);
            let o = out(self, cx);
            let who = acct.name.clone().unwrap_or_default();
            let ends = acct.ends_at.map(|t| {
                let tip = if window { " Reconnect with the sign-in window for one that does." } else { "" };
                format!("{who} · Connected until {} only: SoundCloud didn't give noxx a login that lasts.{tip}", day_time(t))
            });
            let warn = ends.is_some();
            let mut desc = match last {
                _ if warn => ends.unwrap_or_default(),
                Some(t) => format!("{who} · Connected. Likes sync on launch and every 30 minutes · last synced {}", ago(t)),
                None => format!("{who} · Connected. Likes sync on launch and every 30 minutes."),
            };
            let waiting = waiting_text(acct.likes_waiting, acct.likes_blocked);
            if !waiting.is_empty() {
                desc = format!("{} · {waiting}.", desc.trim_end_matches('.'));
            }
            Ctl::right(Self::buttons(vec![sync, again, o], compact)).desc(desc).warn(warn).lead(avatar(acct.avatar.as_deref(), 40.0))
        }
    }

    fn spotify_ctl(&mut self, compact: bool, cx: &mut Context<Self>) -> Ctl {
        let h = btn_h(compact);
        let it = self.state.read(cx).integrations.clone();
        let Some(sp) = it.spotify.clone() else {
            return Ctl::text().desc(if it.loaded { "Checking…" } else { "" }).lead(avatar(None, 40.0));
        };
        let desc = if it.spotify_busy {
            "Checking your Spotify sign-in…".to_string()
        } else if sp.signed_in() {
            format!("{}{} · Liked songs can be imported", sp.name.as_deref().map(|n| format!("{n} · ")).unwrap_or_default(), sp.text())
        } else {
            sp.text()
        };
        // Liked songs import through the import dialog (its progress shows there).
        let likes_running = self.state.read(cx).import.as_ref().is_some_and(|j| j.running() && j.source == Some(ImportSource::SpotifyLikes));
        let control = if sp.signed_in() {
            let import = self
                .button("sp-likes", Some(IconName::Heart), Some(if likes_running { "Importing…" } else { "Import Liked songs" }.into()), Kind::Accent, h, cx)
                .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::ImportFrom(ImportSource::SpotifyLikes), w, cx)));
            let out = self
                .button("sp-out", Some(IconName::LogOut), Some("Sign out".into()), Kind::OnRaised, h, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_modal(ModalKind::SpotifySignOut, w, cx)));
            Self::buttons(vec![import, out], compact)
        } else {
            let web = self
                .button("sp-web", Some(IconName::ExternalLink), Some("Open Spotify".into()), Kind::OnRaised, h, cx)
                .tooltip(super::widgets::tip("Sign in at open.spotify.com, then copy its sp_dc cookie"))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Err(e) = crate::system::dialogs::open_url(SPOTIFY_WEB) {
                        this.state.update(cx, |s, cx| s.toast_err(format!("Couldn't open the browser: {e}"), cx));
                    }
                }));
            let label = if sp.state == SpotifyState::Expired { "Sign in again" } else { "Sign in" };
            let sign = self
                .button("sp-in", Some(IconName::LogIn), Some(label.into()), Kind::Accent, h, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_modal(ModalKind::SpotifySignIn, w, cx)));
            // With an in-app sign-in page (Android) there is no cookie to copy from a browser.
            let items = if noxx_core::platform::has_web_login() { vec![sign] } else { vec![web, sign] };
            Self::buttons(items, compact)
        };
        let picture = sp.signed_in().then(|| sp.avatar.clone()).flatten();
        Ctl::right(control).desc(desc).warn(sp.state == SpotifyState::Expired).lead(avatar(picture.as_deref(), 40.0))
    }

    /// yt-dlp: its status and the download button (Integrations › YouTube and
    /// Storage › Required tools show the same thing).
    pub(super) fn ytdlp_ctl(&mut self, key: &str, cx: &mut Context<Self>) -> Ctl {
        let tools = self.state.read(cx).sys.tools.clone();
        let (desc, label) = match &tools {
            None => ("Checking yt-dlp…".to_string(), None),
            Some(t) if t.downloading => (format!("Downloading yt-dlp… {}%", t.percent), None),
            Some(t) => match (&t.ytdlp, &t.error) {
                (_, Some(e)) => (format!("yt-dlp download failed: {e}"), Some("Try again")),
                (Some(path), None) => (format!("Direct streams, yt-dlp as fallback: {path}"), Some("Update")),
                (None, None) => ("Direct streams. yt-dlp is not installed (only needed when YouTube blocks a direct stream).".to_string(), Some("Download yt-dlp")),
            },
        };
        match label {
            Some(label) => {
                let b = self
                    .button(key.to_string(), Some(IconName::Download), Some(label.into()), Kind::OnRaised, 32.0, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.install_ytdlp(cx))));
                Ctl::right(b).desc(desc)
            }
            None => Ctl::text().desc(desc),
        }
    }

    fn discord_switch(&mut self, key: &str, on: bool, set: fn(&mut DiscordConfig, bool), cx: &mut Context<Self>) -> Ctl {
        let act: Act = Rc::new(move |this, _, cx| this.state.update(cx, |s, cx| s.set_discord_config(|c| set(c, !on), cx)));
        self.sw_act(key, on, act, cx)
    }

    fn discord_seg(&mut self, key: &str, list: &[(&'static str, &'static str)], cur: &str, set: fn(&mut DiscordConfig, String), cx: &mut Context<Self>) -> Ctl {
        let cur = list.iter().find(|o| o.0 == cur).unwrap_or(&list[0]).0;
        let seg = self.segmented(key, list, cur, move |this, v, _, cx| this.state.update(cx, |s, cx| s.set_discord_config(|c| set(c, v.to_string()), cx)), cx);
        Ctl::right(seg)
    }

    /// An inline text field for a Discord status line (the switcher's
    /// `text_field`), saved 300 ms after the last key (discord.js `save`).
    fn discord_text(&mut self, f: DiscordField, cfg: &DiscordConfig, window: &mut Window, cx: &mut Context<Self>) -> Ctl {
        let input = match self.settings_ui.texts.iter().find(|(k, _)| *k == f) {
            Some((_, e)) => e.clone(),
            None => {
                let (_, _, placeholder) = f.labels();
                let e = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                let sub = cx.subscribe_in(&e, window, move |this: &mut Self, s, ev: &InputEvent, _, cx| {
                    if !matches!(ev, InputEvent::Change) {
                        return;
                    }
                    let typed = s.read(cx).value().to_string();
                    let saved = this.state.read(cx).integrations.discord_cfg.clone().unwrap_or_default();
                    if f.get(&saved) == typed {
                        return;
                    }
                    let s = s.clone();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(300)).await;
                        let _ = this.update(cx, |this, cx| {
                            if s.read(cx).value() == typed.as_str() {
                                this.state.update(cx, |st, cx| st.set_discord_config(|c| f.set(c, typed.clone()), cx));
                            }
                        });
                    })
                    .detach();
                });
                self.settings_ui.subs.push(sub);
                self.settings_ui.texts.push((f, e.clone()));
                e
            }
        };
        // Follow the saved value (it loads late, and Reset changes it) unless
        // the field is being typed in.
        let now = f.get(cfg).to_string();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        if !focused && input.read(cx).value() != now.as_str() {
            input.update(cx, |s, cx| s.set_value(now.clone(), window, cx));
        }
        let typed = input.read(cx).value().to_string();
        let invalid = f == DiscordField::CustomUrl && !typed.is_empty() && !typed.starts_with("https://");
        Ctl::right(self.text_field(&input, 220.0, invalid, window, cx))
    }

    /// An import row's button: opens the import dialog on `src`. While a job
    /// from that source runs, the row says how far it got and the button shows
    /// the progress.
    fn import_ctl(&mut self, key: &str, src: ImportSource, compact: bool, cx: &mut Context<Self>) -> Ctl {
        let busy = self.state.read(cx).import.as_ref().filter(|j| j.running() && j.source == Some(src)).map(|j| match &j.phase {
            ImportPhase::Matching => format!("Importing: matched {} of {}", j.matched, j.searchable()),
            _ => "Importing: reading the playlist…".to_string(),
        });
        let b = self
            .button(key.to_string(), None, Some(if busy.is_some() { "Show" } else { "Import" }.into()), Kind::Accent, btn_h(compact), cx)
            .on_click(cx.listener(move |this, _, w, cx| this.run(Cmd::ImportFrom(src), w, cx)));
        let ctl = Ctl::right(b);
        match busy {
            Some(line) => ctl.desc(line),
            None => ctl,
        }
    }

    pub(super) fn integrations_ctls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Ctls {
        let it = self.state.read(cx).integrations.clone();
        let compact = super::frame_layout().compact;
        let mut m = Ctls::new();
        m.insert("sc", self.soundcloud_ctl(compact, cx));
        {
            let on = self.state.read(cx).prefs.discord_rpc;
            let status = match &it.discord {
                Some(d) if on => d.text(),
                _ if on => "Connecting…".to_string(),
                _ => "Show what you are listening to on Discord.".to_string(),
            };
            m.insert("discord", self.sw("discord", |p| p.discord_rpc, |p, v| p.discord_rpc = v, cx).desc(status));
        }
        let cfg = it.discord_cfg.clone().unwrap_or_default();
        const SHOWS: [(&str, &str); 3] = [("song", "Song name"), ("artist", "Artist name"), ("app", "noxx")];
        const IMAGE: [(&str, &str); 3] = [("cover", "Song cover"), ("logo", "noxx logo"), ("none", "None")];
        const TIME: [(&str, &str); 3] = [("progress", "Progress bar"), ("elapsed", "Time elapsed"), ("none", "Hidden")];
        m.insert("dc-shows", self.discord_seg("dc-shows", &SHOWS, &cfg.status_shows, |c, v| c.status_shows = v, cx));
        m.insert("dc-line1", self.discord_text(DiscordField::Line1, &cfg, window, cx));
        m.insert("dc-line2", self.discord_text(DiscordField::Line2, &cfg, window, cx));
        m.insert("dc-image", self.discord_seg("dc-image", &IMAGE, &cfg.large_image, |c, v| c.large_image = v, cx));
        m.insert("dc-large-text", self.discord_text(DiscordField::LargeText, &cfg, window, cx));
        m.insert("dc-logo", self.discord_switch("dc-logo", cfg.small_logo, |c, v| c.small_logo = v, cx));
        m.insert("dc-time", self.discord_seg("dc-time", &TIME, &cfg.time, |c, v| c.time = v, cx));
        m.insert("dc-listen", self.discord_switch("dc-listen", cfg.listen_button, |c, v| c.listen_button = v, cx));
        m.insert("dc-custom-label", self.discord_text(DiscordField::CustomLabel, &cfg, window, cx));
        m.insert("dc-custom-url", self.discord_text(DiscordField::CustomUrl, &cfg, window, cx));
        m.insert("dc-paused", self.discord_switch("dc-paused", cfg.show_paused, |c, v| c.show_paused = v, cx));
        m.insert(
            "dc-reset",
            self.btn("dc-reset", "Reset", |this, _, cx| this.state.update(cx, |s, cx| s.set_discord_config(|c| *c = DiscordConfig::default(), cx)), cx),
        );
        m.insert("yt-tools", self.ytdlp_ctl("ytdlp", cx));
        m.insert("album-ver", self.sw("album-ver", |p| p.album_version, |p, v| p.album_version = v, cx));
        m.insert("spotify", self.spotify_ctl(compact, cx));
        {
            let sp_desc = match &it.spotify {
                Some(s) if s.signed_in() => Some(format!("{}: playlists by link, plus your Liked songs", s.text())),
                Some(s) if s.app_connected => Some("Developer app connected: playlists import in full, plus your liked songs".to_string()),
                _ => None,
            };
            let mut c = self.import_ctl("imp-spotify", ImportSource::Spotify, compact, cx);
            if let (Some(d), None) = (sp_desc, &c.desc) {
                c = c.desc(d);
            }
            m.insert("imp-spotify", c);
        }
        for (key, src) in [
            ("imp-youtube", ImportSource::YouTube),
            ("imp-ytmusic", ImportSource::YouTubeMusic),
            ("imp-soundcloud", ImportSource::SoundCloud),
            ("imp-apple", ImportSource::Apple),
        ] {
            let c = self.import_ctl(key, src, compact, cx);
            m.insert(key, c);
        }
        m
    }
}
