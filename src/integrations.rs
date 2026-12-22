//! Settings > Integrations: the accounts and services besides the SoundCloud account
//! (`AppState::account`). Spotify sign-in (`sp_dc`), Discord Rich Presence status and its
//! look, and when the SoundCloud likes last synced. The backend fills these
//! (`Backend::spotify` …); the views only read [`Integrations`].

use crate::app_state::AppState;
use gpui_kit::Context;
use std::time::{Duration, SystemTime};

pub use noxx_core::DiscordConfig;

/// Spotify sign-in in noxx (session cookie, for Liked songs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpotifyState {
    #[default]
    SignedOut,
    SignedIn,
    /// Spotify refused the saved sign-in (it was forgotten).
    Expired,
    /// Saved, but Spotify couldn't be reached to check it.
    Unknown,
}

#[derive(Clone, Debug, Default)]
pub struct SpotifyInfo {
    pub state: SpotifyState,
    pub name: Option<String>,
    pub avatar: Option<String>,
    /// A developer app (own Client ID, PKCE) is connected.
    pub app_connected: bool,
}

impl SpotifyInfo {
    pub fn signed_in(&self) -> bool {
        matches!(self.state, SpotifyState::SignedIn | SpotifyState::Unknown)
    }

    /// The Tauri app's `webText`.
    pub fn text(&self) -> String {
        match self.state {
            SpotifyState::Expired => "Sign-in expired. Sign in again".into(),
            SpotifyState::SignedOut => "Not signed in".into(),
            SpotifyState::SignedIn | SpotifyState::Unknown => {
                let who = match &self.name {
                    Some(n) => format!("Signed in as {n}"),
                    None => "Signed in".into(),
                };
                if self.state == SpotifyState::Unknown {
                    format!("{who} (couldn't reach Spotify to check)")
                } else {
                    who
                }
            }
        }
    }

    /// From the core's `spotify_web_status` JSON (+ the developer app flag).
    pub fn from_json(v: &serde_json::Value, app_connected: bool) -> Self {
        let s = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let state = match v["state"].as_str().unwrap_or("") {
            "signed-in" => SpotifyState::SignedIn,
            "expired" => SpotifyState::Expired,
            "unknown" => SpotifyState::Unknown,
            _ if v["signedIn"].as_bool() == Some(true) => SpotifyState::SignedIn,
            _ => SpotifyState::SignedOut,
        };
        SpotifyInfo { state, name: s("name"), avatar: s("avatar"), app_connected }
    }
}

/// Discord Rich Presence connection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiscordInfo {
    pub enabled: bool,
    pub connected: bool,
    pub user: Option<String>,
    pub error: Option<String>,
    /// Title currently on the profile.
    pub showing: Option<String>,
}

impl DiscordInfo {
    /// The Tauri app's `statusText`.
    pub fn text(&self) -> String {
        if !self.enabled {
            return "Off".into();
        }
        if self.connected {
            let who = match &self.user {
                Some(u) => format!("Connected as {u}"),
                None => "Connected".into(),
            };
            return match &self.showing {
                Some(s) => format!("{who} · showing {s}"),
                None => who,
            };
        }
        match &self.error {
            Some(e) => format!("{e} · retrying every 30s"),
            None => "Connecting…".into(),
        }
    }
}

impl From<&noxx_core::DiscordStatus> for DiscordInfo {
    fn from(s: &noxx_core::DiscordStatus) -> Self {
        DiscordInfo {
            enabled: s.enabled,
            connected: s.connected,
            user: s.user.clone(),
            error: s.error.clone(),
            showing: s.showing.clone(),
        }
    }
}

/// A Discord text field edited in a modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscordField {
    Line1,
    Line2,
    LargeText,
    CustomLabel,
    CustomUrl,
}

impl DiscordField {
    pub fn get(self, c: &DiscordConfig) -> &str {
        match self {
            DiscordField::Line1 => &c.line1,
            DiscordField::Line2 => &c.line2,
            DiscordField::LargeText => &c.large_text,
            DiscordField::CustomLabel => &c.custom_label,
            DiscordField::CustomUrl => &c.custom_url,
        }
    }

    pub fn set(self, c: &mut DiscordConfig, v: String) {
        *match self {
            DiscordField::Line1 => &mut c.line1,
            DiscordField::Line2 => &mut c.line2,
            DiscordField::LargeText => &mut c.large_text,
            DiscordField::CustomLabel => &mut c.custom_label,
            DiscordField::CustomUrl => &mut c.custom_url,
        } = v;
    }

    /// (title, description, placeholder)
    pub fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            DiscordField::Line1 => ("Top line", "Use {title}, {artist} and {source}. Leave empty to hide it.", "{title}"),
            DiscordField::Line2 => ("Second line", "Use {title}, {artist} and {source}", "{artist}"),
            DiscordField::LargeText => ("Image hover text", "Shown when someone hovers the big image", "{title}"),
            DiscordField::CustomLabel => ("Extra button text", "Optional second button, e.g. \"Get noxx\"", "Button text"),
            DiscordField::CustomUrl => ("Extra button link", "Must start with https://", "https://"),
        }
    }
}

/// SoundCloud likes sync result.
#[derive(Clone, Copy, Debug, Default)]
pub struct LikesSync {
    pub added: usize,
    pub removed: usize,
    pub changed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Integrations {
    /// Read once since Settings > Integrations opened.
    pub loaded: bool,
    pub spotify: Option<SpotifyInfo>,
    /// Signing in / out or checking.
    pub spotify_busy: bool,
    pub discord: Option<DiscordInfo>,
    pub discord_cfg: Option<DiscordConfig>,
    pub sc_last_sync: Option<SystemTime>,
    pub sc_syncing: bool,
}

/// A coming moment (unix seconds): "today 18:40", "tomorrow 09:05", "28 Dec 09:05".
pub fn day_time(at: u64) -> String {
    use chrono::TimeZone as _;
    let Some(t) = chrono::Local.timestamp_opt(at as i64, 0).single() else { return "tomorrow".into() };
    day_time_from(t.naive_local(), chrono::Local::now().date_naive())
}

fn day_time_from(t: chrono::NaiveDateTime, today: chrono::NaiveDate) -> String {
    let day = match (t.date() - today).num_days() {
        0 => "today".to_string(),
        1 => "tomorrow".to_string(),
        _ => t.format("%-d %b").to_string(),
    };
    format!("{day} {}", t.format("%H:%M"))
}

/// What the SoundCloud row adds about hearts that aren't on SoundCloud ("" = nothing).
pub fn waiting_text(count: usize, blocked: bool) -> String {
    let n = if count == 1 { "1 like".to_string() } else { format!("{count} likes") };
    match (count, blocked) {
        (0, _) => String::new(),
        (_, true) => format!("{n} not on SoundCloud: it isn't taking them from noxx right now"),
        (_, false) => format!("{n} waiting to go to SoundCloud"),
    }
}

/// "just now", "5 min ago", "2 h ago", "3 days ago".
pub fn ago(t: SystemTime) -> String {
    let s = SystemTime::now().duration_since(t).unwrap_or(Duration::ZERO).as_secs();
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        _ if s < 2 * 86_400 => "yesterday".into(),
        _ => format!("{} days ago", s / 86_400),
    }
}

impl AppState {
    /// Reads the Spotify, Discord and likes-sync state (Settings > Integrations opened).
    /// `check` asks Spotify whether a saved sign-in still works.
    pub fn refresh_integrations(&mut self, check: bool, cx: &mut Context<Self>) {
        self.integrations.loaded = true;
        let b = self.backend();
        if let Some((d, cfg)) = b.discord() {
            self.integrations.discord = Some(d);
            self.integrations.discord_cfg = Some(cfg);
        }
        self.integrations.sc_last_sync = b.likes_synced_at();
        self.load_spotify(false, cx);
        if check {
            self.load_spotify(true, cx);
        }
    }

    fn load_spotify(&mut self, check: bool, cx: &mut Context<Self>) {
        let f = self.backend().spotify(check);
        cx.spawn(async move |this, cx| {
            let r = f.await;
            let _ = this.update(cx, |s, cx| {
                if let Ok(i) = r {
                    s.integrations.spotify = Some(i);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A while after start: tell once if the saved Spotify sign-in stopped working.
    pub(crate) fn check_spotify_later(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(20)).await;
            let Ok(f) = this.update(cx, |s, _| s.backend().spotify(false)) else { return };
            let Ok(saved) = f.await else { return };
            if !saved.signed_in() {
                return;
            }
            let Ok(f) = this.update(cx, |s, _| s.backend().spotify(true)) else { return };
            let Ok(now) = f.await else { return };
            let _ = this.update(cx, |s, cx| {
                if now.state == SpotifyState::Expired {
                    s.toast_err("Your Spotify sign-in has expired. Sign in again in Settings → Integrations", cx);
                }
                s.integrations.spotify = Some(now);
                cx.notify();
            });
        })
        .detach();
    }

    /// Signs in to Spotify with a pasted `sp_dc` cookie value (never logged or kept here).
    pub fn spotify_sign_in(&mut self, sp_dc: String, cx: &mut Context<Self>) {
        self.integrations.spotify_busy = true;
        cx.notify();
        let f = self.backend().spotify_cookie(sp_dc);
        cx.spawn(async move |this, cx| {
            let r = f.await;
            let _ = this.update(cx, |s, cx| {
                s.integrations.spotify_busy = false;
                match r {
                    Ok(i) => {
                        s.toast(
                            match &i.name {
                                Some(n) => format!("Signed in to Spotify as {n}"),
                                None => "Signed in to Spotify".into(),
                            },
                            cx,
                        );
                        s.integrations.spotify = Some(i);
                        // The Likes page gets the Spotify Liked songs.
                        s.load_spotify_likes(true, cx);
                    }
                    Err(e) => s.toast_err(format!("{e:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn spotify_sign_out(&mut self, cx: &mut Context<Self>) {
        let f = self.backend().spotify_sign_out();
        cx.spawn(async move |this, cx| {
            let r = f.await;
            let _ = this.update(cx, |s, cx| {
                match r {
                    Ok(i) => {
                        s.integrations.spotify = Some(i);
                        s.toast("Signed out of Spotify", cx);
                        s.load_spotify_likes(false, cx);
                    }
                    Err(e) => s.toast_err(format!("{e:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Sync likes": reads the SoundCloud likes now.
    pub fn sync_likes(&mut self, cx: &mut Context<Self>) {
        if self.integrations.sc_syncing {
            return;
        }
        self.integrations.sc_syncing = true;
        cx.notify();
        let f = self.backend().sync_likes();
        cx.spawn(async move |this, cx| {
            let r = f.await;
            let _ = this.update(cx, |s, cx| {
                s.integrations.sc_syncing = false;
                s.integrations.sc_last_sync = s.backend().likes_synced_at();
                match r {
                    Ok(r) if !r.changed => s.toast("Likes are up to date", cx),
                    Ok(r) => {
                        let mut parts = Vec::new();
                        if r.added > 0 {
                            parts.push(format!("{} new", r.added));
                        }
                        if r.removed > 0 {
                            parts.push(format!("{} removed", r.removed));
                        }
                        s.toast(format!("Likes synced · {}", parts.join(" · ")), cx);
                        s.reload_library(cx);
                    }
                    Err(e) => s.toast_err(format!("{e:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Changes the Discord status look (saved by the core, applied at once).
    pub fn set_discord_config(&mut self, f: impl FnOnce(&mut DiscordConfig), cx: &mut Context<Self>) {
        let mut cfg = self.integrations.discord_cfg.clone().unwrap_or_default();
        f(&mut cfg);
        self.integrations.discord_cfg = Some(cfg.clone());
        cx.notify();
        let fut = self.backend().set_discord_config(cfg);
        cx.spawn(async move |this, cx| {
            let r = fut.await;
            let _ = this.update(cx, |s, cx| match r {
                Ok(c) => {
                    s.integrations.discord_cfg = Some(c);
                    cx.notify();
                }
                Err(e) => s.toast_err(format!("{e:#}"), cx),
            });
        })
        .detach();
    }

    /// Discord connection changed (backend event).
    pub(crate) fn on_discord(&mut self, d: DiscordInfo, cx: &mut Context<Self>) {
        if self.integrations.discord.as_ref() != Some(&d) {
            self.integrations.discord = Some(d);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_when_a_sign_in_ends_and_what_waits() {
        let d = |d| chrono::NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        let at = |x| d(x).and_hms_opt(9, 5, 0).unwrap();
        assert_eq!(day_time_from(at(22), d(22)), "today 09:05");
        assert_eq!(day_time_from(at(23), d(22)), "tomorrow 09:05");
        assert_eq!(day_time_from(at(28), d(22)), "28 Dec 09:05");
        assert_eq!(waiting_text(0, true), "");
        assert_eq!(waiting_text(1, false), "1 like waiting to go to SoundCloud");
        assert!(waiting_text(3, true).starts_with("3 likes not on SoundCloud"));
    }
    use serde_json::json;

    #[test]
    fn spotify_states_read_like_the_tauri_app() {
        let i = SpotifyInfo::from_json(&json!({ "signedIn": true, "name": "Ana", "state": "signed-in" }), false);
        assert!(i.signed_in());
        assert_eq!(i.text(), "Signed in as Ana");
        let i = SpotifyInfo::from_json(&json!({ "signedIn": true, "name": "", "state": "unknown" }), false);
        assert!(i.signed_in());
        assert_eq!(i.text(), "Signed in (couldn't reach Spotify to check)");
        let i = SpotifyInfo::from_json(&json!({ "signedIn": false, "name": "Ana", "state": "expired" }), true);
        assert!(!i.signed_in() && i.app_connected);
        assert_eq!(i.text(), "Sign-in expired. Sign in again");
        let i = SpotifyInfo::from_json(&json!({ "signedIn": false, "state": "signed-out" }), false);
        assert_eq!(i.text(), "Not signed in");
    }

    #[test]
    fn discord_status_text() {
        let mut d = DiscordInfo { enabled: true, ..Default::default() };
        assert_eq!(d.text(), "Connecting…");
        d.error = Some("Discord isn't running".into());
        assert_eq!(d.text(), "Discord isn't running · retrying every 30s");
        d.connected = true;
        d.user = Some("ana".into());
        d.showing = Some("Midnight City".into());
        assert_eq!(d.text(), "Connected as ana · showing Midnight City");
        d.enabled = false;
        assert_eq!(d.text(), "Off");
    }

    #[test]
    fn discord_fields_round_trip() {
        let mut c = DiscordConfig::default();
        for f in [DiscordField::Line1, DiscordField::Line2, DiscordField::LargeText, DiscordField::CustomLabel, DiscordField::CustomUrl] {
            f.set(&mut c, format!("{f:?}"));
            assert_eq!(f.get(&c), format!("{f:?}"));
        }
    }

    #[test]
    fn ago_reads_well() {
        let now = SystemTime::now();
        assert_eq!(ago(now), "just now");
        assert_eq!(ago(now - Duration::from_secs(5 * 60)), "5 min ago");
        assert_eq!(ago(now - Duration::from_secs(3 * 3600)), "3 h ago");
        assert_eq!(ago(now - Duration::from_secs(30 * 3600)), "yesterday");
        assert_eq!(ago(now - Duration::from_secs(4 * 86_400)), "4 days ago");
    }
}
