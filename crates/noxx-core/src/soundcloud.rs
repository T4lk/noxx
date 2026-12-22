//! SoundCloud api-v2 client.
//!
//! Uses the same `client_id` the soundcloud.com web player uses (scraped from
//! its JS bundles) plus an optional OAuth token from the `oauth_token` cookie.
//!
//! Things this client gets right on purpose:
//! - Playlist / resolve payloads only carry full objects for the first few
//!   tracks; the rest are `{id, kind}` stubs. Those are fetched 50 at a time
//!   through `/tracks?ids=` (in parallel) and put back in playlist order.
//! - An expired OAuth token makes *every* request 401, even public ones. On a
//!   401 we refresh the client_id once; if it still fails with a token, we drop
//!   the token, retry anonymously and flag the session as expired.
//! - Likes are walked through `next_href` cursors (offsets are rejected).
//! - Streams: transcodings are ranked (progressive aac/mp3 first, encrypted
//!   HLS and snipped previews skipped) and `track_authorization` is sent.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::{stream, StreamExt};
use regex::Regex;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_LENGTH, COOKIE, ORIGIN, REFERER, SET_COOKIE, USER_AGENT as USER_AGENT_HEADER};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;
use url::Url;

use crate::sc_session::{Login, Renewal};

const WEB_BASE: &str = "https://soundcloud.com";
const API_BASE: &str = "https://api-v2.soundcloud.com";
const API_HOST: &str = "api-v2.soundcloud.com";
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const CLIENT_ID_TTL_SECS: u64 = 12 * 60 * 60;
const RETRY_DELAYS_MS: [u64; 2] = [280, 800];
const STREAM_CACHE_TTL: Duration = Duration::from_secs(60);
const HYDRATE_BATCH: usize = 50;
const HYDRATE_PARALLEL: usize = 6;

static SCRIPT_SRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<script[^>]+src="([^"]+)""#).unwrap());
static CLIENT_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"client_id\s*[:=]\s*"([A-Za-z0-9]{20,})""#).unwrap());
static ART_SIZE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-(?:\d+x\d+|large|t\d+x\d+)(\.\w+)(\?.*)?$").unwrap());

// ------------------------------------------------------------------
// errors
// ------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum ScError {
    #[error("{0}")]
    Msg(String),
    #[error("SoundCloud answered {0}")]
    Status(u16),
    #[error("Connect SoundCloud first.")]
    NotLoggedIn,
}

impl Serialize for ScError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

pub type Result<T> = std::result::Result<T, ScError>;

fn msg(text: impl Into<String>) -> ScError {
    ScError::Msg(text.into())
}

// ------------------------------------------------------------------
// public data
// ------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    /// seconds
    pub duration: u64,
    pub artwork: String,
    pub url: String,
    /// SoundCloud user id of the uploader (for artist pages / radio).
    #[serde(default)]
    pub artist_id: String,
    /// Uploader's profile URL.
    #[serde(default)]
    pub artist_url: String,
    #[serde(default)]
    pub genre: String,
    /// Genre / tags / title words, used by song radio to stay on style.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub style: String,
    /// "" for SoundCloud, otherwise e.g. "local" (feature modules).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// File path for local / downloaded tracks.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub oauth_token: String,
    pub user_id: String,
    pub username: String,
    pub avatar: String,
    /// The browser's DataDome cookie (SoundCloud's bot check) from the sign-in, sent with
    /// likes so they pass the check like the browser's own requests. "" when not handed over.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub datadome: String,
    /// The user agent of the browser that got that cookie: DataDome checks they match.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_agent: String,
    /// The web player's long-lived `oauth_refresh_token` cookie. The `oauth_token` is a JWT
    /// that lives about a day; this swaps it for a new one. Single use: every refresh hands
    /// out the next one. "" for sign-ins that didn't pass it over.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub refresh_token: String,
    /// When the access token runs out (unix seconds), for tokens that don't say it themselves
    /// (0 = unknown).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub expires_at: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// What the browser sign-in hands over besides the token.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BrowserContext {
    pub datadome: String,
    pub user_agent: String,
    pub refresh_token: String,
}

/// A request renews the access token when it expires this soon.
const RENEW_MARGIN: Duration = Duration::from_secs(5 * 60);
/// In the background it is renewed this long before, so requests never have to wait for it.
const RENEW_EARLY: Duration = Duration::from_secs(2 * 3600);
/// How often the background check looks at the login when nothing is wrong.
const LOGIN_CHECK: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub logged_in: bool,
    /// The login is over and only signing in again helps.
    pub expired: bool,
    pub username: String,
    pub avatar: String,
    /// When this login ends (unix seconds) because it can't be renewed; None for one that
    /// renews itself.
    #[serde(default)]
    pub ends_at: Option<u64>,
}

/// Why SoundCloud didn't take a like / unlike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LikeFail {
    /// The bot check in front of SoundCloud's write requests refused it.
    BotCheck,
    /// Not signed in, or the login doesn't work right now.
    Login,
    /// No connection, rate limit or server trouble: worth another try. `maybe`: it may have
    /// arrived all the same.
    Later { text: String, maybe: bool },
    /// SoundCloud doesn't take this one.
    Refused(u16),
}

impl LikeFail {
    pub(crate) fn text(&self) -> String {
        match self {
            LikeFail::BotCheck => "SoundCloud's bot check refused it.".into(),
            LikeFail::Login => ScError::NotLoggedIn.to_string(),
            LikeFail::Later { text, .. } => text.clone(),
            LikeFail::Refused(status) => format!("SoundCloud refused it ({status})."),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistSummary {
    pub id: String,
    pub title: String,
    pub track_count: u64,
    pub artwork: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamInfo {
    pub url: String,
    /// "progressive" or "hls"
    pub protocol: String,
    pub preset: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct StoredClientId {
    client_id: String,
    at: u64,
}

// ------------------------------------------------------------------
// client
// ------------------------------------------------------------------

pub struct SoundCloud {
    pub(crate) http: reqwest::Client,
    dir: PathBuf,
    client_id: Mutex<StoredClientId>,
    pub(crate) login: Arc<Login>,
    streams: StdMutex<HashMap<String, (Instant, StreamInfo)>>,
    /// The token /me last said yes to, and when.
    known_good: StdMutex<Option<(String, Instant)>>,
    /// Tests: a local server instead of SoundCloud.
    #[cfg(test)]
    test_base: std::sync::OnceLock<String>,
}

/// `{"app": "1733..."}` -> "1733..." (soundcloud.com/versions.json).
fn app_version_of(v: &Value) -> String {
    match &v["app"] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// A 403 from DataDome (SoundCloud's bot protection) rather than from the API: its headers,
/// or a captcha / DataDome body.
pub(crate) fn is_datadome(dd_header: bool, body: &str) -> bool {
    let b = body.to_ascii_lowercase();
    dd_header || b.contains("captcha-delivery.com") || b.contains("datadome")
}

/// The value of a `Set-Cookie: datadome=...` header ("" or a deletion counts as none).
fn datadome_of_set_cookie(h: &str) -> Option<String> {
    let v = h.trim().strip_prefix("datadome=")?.split(';').next()?.trim();
    (!v.is_empty() && v.bytes().all(|b| b.is_ascii_graphic() && b != b',')).then(|| v.to_string())
}

pub(crate) fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &PathBuf) -> Option<T> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

pub fn write_json<T: Serialize>(path: &PathBuf, value: &T) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(value) {
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

impl SoundCloud {
    pub fn new(dir: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(12))
            .connect_timeout(Duration::from_secs(6))
            .pool_idle_timeout(Duration::from_secs(90))
            .gzip(true)
            .brotli(true)
            .build()
            .expect("http client");
        let client_id = read_json::<StoredClientId>(&dir.join("soundcloud-client.json")).unwrap_or_default();
        Self {
            login: Arc::new(Login::load(dir.clone(), http.clone())),
            http,
            dir,
            client_id: Mutex::new(client_id),
            streams: StdMutex::new(HashMap::new()),
            known_good: StdMutex::new(None),
            #[cfg(test)]
            test_base: Default::default(),
        }
    }

    /// Called when the sign-in changes on its own: it ended (so the UI can offer a
    /// reconnect), or works again.
    pub fn set_on_expired(&self, f: impl Fn() + Send + Sync + 'static) {
        self.login.set_on_change(f);
    }

    #[cfg(test)]
    pub(crate) fn use_test_server(&self, base: &str) {
        let _ = self.test_base.set(base.to_string());
    }

    /// `base` (soundcloud.com or its API), or the local server of a test.
    fn base<'a>(&'a self, base: &'a str) -> &'a str {
        #[cfg(test)]
        if let Some(t) = self.test_base.get() {
            return t;
        }
        base
    }

    /// [`build_url`](Self::build_url) for a request about to go out.
    fn request_url(&self, endpoint: &str, params: &[(&str, String)], client_id: &str) -> Result<Url> {
        let url = Self::build_url(endpoint, params, client_id)?;
        #[cfg(test)]
        if let Some(t) = self.test_base.get() {
            return Ok(Url::parse(&format!("{t}{}?{}", url.path(), url.query().unwrap_or(""))).unwrap());
        }
        Ok(url)
    }

    // ---------------- client id ----------------

    pub(crate) async fn client_id(&self, force: bool) -> Result<String> {
        if let Ok(env) = std::env::var("SOUNDCLOUD_CLIENT_ID") {
            if !env.trim().is_empty() {
                return Ok(env.trim().to_string());
            }
        }
        // Holding the lock across the scrape means concurrent callers wait for
        // one resolve instead of each scraping soundcloud.com.
        let mut cached = self.client_id.lock().await;
        let age = now_secs().saturating_sub(cached.at);
        let fresh = !cached.client_id.is_empty() && age <= CLIENT_ID_TTL_SECS;
        // A forced refresh that another request already did seconds ago is reused.
        if fresh && (!force || age < 15) {
            return Ok(cached.client_id.clone());
        }
        let id = self.scrape_client_id().await?;
        *cached = StoredClientId { client_id: id.clone(), at: now_secs() };
        write_json(&self.dir.join("soundcloud-client.json"), &*cached);
        Ok(id)
    }

    async fn scrape_client_id(&self) -> Result<String> {
        let html = self
            .http
            .get(format!("{}/discover", self.base(WEB_BASE)))
            .header(ACCEPT, "text/html")
            .send()
            .await
            .map_err(|e| msg(format!("Could not reach soundcloud.com: {e}")))?
            .text()
            .await
            .map_err(|e| msg(format!("Could not read soundcloud.com: {e}")))?;
        let mut scripts: Vec<String> = SCRIPT_SRC
            .captures_iter(&html)
            .map(|c| c[1].to_string())
            .filter(|src| src.contains("sndcdn.com"))
            .collect();
        // The id lives in one of the late bundles, so check from the back.
        scripts.reverse();
        let http = &self.http;
        let mut bundles = stream::iter(scripts)
            .map(|src| async move {
                let res = http.get(&src).send().await.ok()?;
                if !res.status().is_success() {
                    return None;
                }
                res.text().await.ok()
            })
            .buffered(4);
        while let Some(body) = bundles.next().await {
            if let Some(cap) = body.as_deref().and_then(|b| CLIENT_ID_RE.captures(b)) {
                return Ok(cap[1].to_string());
            }
        }
        Err(msg("Could not find a SoundCloud client id in the web player bundles."))
    }

    // ---------------- session ----------------

    /// The saved token, when signed in.
    pub fn session_token(&self) -> Option<String> {
        self.login.saved_token()
    }

    /// True when signed in and the saved token was rejected or expires within `margin`.
    /// SoundCloud's web tokens are JWTs that live about 24 hours; a token without a
    /// readable expiry only counts once it has been rejected.
    pub fn needs_renewal(&self, margin: Duration) -> bool {
        self.login.is_due(margin)
    }

    /// The token to send, or None when logged out or the token was rejected.
    pub(crate) fn token(&self) -> Option<String> {
        self.login.token()
    }

    /// One /me request with `token`: its status, or None without an answer.
    async fn ask_me(&self, token: &str, client_id: &str) -> Option<(u16, Value)> {
        let url = self.request_url("/me", &[], client_id).ok()?;
        let r = self.http.get(url).header(ACCEPT, "application/json").header(AUTHORIZATION, format!("OAuth {token}")).send().await.ok()?;
        let status = r.status().as_u16();
        Some((status, r.json::<Value>().await.unwrap_or(Value::Null)))
    }

    /// True only when SoundCloud clearly refuses `token` on /me (401, twice when the token
    /// itself says it should still work). Trouble of any other kind is not a dead login.
    /// A yes is remembered for 10 minutes so a burst of 401s from one endpoint costs one check.
    async fn token_is_dead(&self, token: &str, client_id: &str) -> bool {
        if self.known_good.lock().unwrap().as_ref().is_some_and(|(t, at)| t == token && at.elapsed() < Duration::from_secs(600)) {
            return false;
        }
        let tries = if jwt_exp(token).is_some_and(|exp| exp <= now_secs()) { 1 } else { 2 };
        for n in 0..tries {
            if n > 0 {
                tokio::time::sleep(Duration::from_millis(RETRY_DELAYS_MS[1])).await;
            }
            match self.ask_me(token, client_id).await {
                Some((401, _)) => {}
                Some((200..300, _)) => {
                    *self.known_good.lock().unwrap() = Some((token.to_string(), Instant::now()));
                    return false;
                }
                _ => return false,
            }
        }
        true
    }

    /// After a 401 for `token` (with a client id that was just checked): True when there is
    /// a newer token to try. A dead token that can't be renewed now is set aside, so requests
    /// go out anonymously; whether the login is over is up to [`Login`].
    async fn recover(&self, token: &str, client_id: &str) -> bool {
        if !self.token_is_dead(token, client_id).await {
            return false;
        }
        if self.renew(token).await {
            return true;
        }
        self.login.reject(token);
        false
    }

    pub fn status(&self) -> Status {
        self.login.status()
    }

    pub fn is_logged_in(&self) -> bool {
        self.login.is_signed_in()
    }

    pub(crate) fn user_id(&self) -> Result<String> {
        let s = self.login.session().ok_or(ScError::NotLoggedIn)?;
        if s.user_id.is_empty() {
            return Err(msg("The saved SoundCloud session has no user id. Reconnect it."));
        }
        Ok(s.user_id)
    }

    /// Validates a token with /me and saves it as the session.
    pub async fn login_with_token(&self, token: &str) -> Result<Status> {
        self.login_with_browser_token(token, BrowserContext::default()).await
    }

    /// [`login_with_token`](Self::login_with_token), keeping what the browser handed over
    /// besides the token (the refresh token is what makes the login last).
    pub async fn login_with_browser_token(&self, token: &str, browser: BrowserContext) -> Result<Status> {
        let token = token.trim();
        if token.is_empty() {
            return Err(msg("Empty token"));
        }
        let mut client_id = self.client_id(false).await?;
        let mut refreshed = false;
        let mut attempt = 0usize;
        let me: Value = loop {
            let (status, me) = self.ask_me(token, &client_id).await.unwrap_or((0, Value::Null));
            if (200..300).contains(&status) && me.is_object() {
                break me;
            }
            // Don't throw a good sign-in away over a hiccup.
            if !(400..500).contains(&status) && attempt < RETRY_DELAYS_MS.len() {
                tokio::time::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempt])).await;
                attempt += 1;
                continue;
            }
            if status == 0 {
                return Err(msg("Could not reach SoundCloud. Check your connection and try again."));
            }
            if (status == 401 || status == 403) && !refreshed {
                refreshed = true;
                client_id = self.client_id(true).await?;
                continue;
            }
            return Err(msg(format!("SoundCloud did not accept that sign-in ({status}).")));
        };
        let session = Session {
            oauth_token: token.to_string(),
            user_id: id_of(&me).unwrap_or_default(),
            username: str_of(&me, "username").or_else(|| str_of(&me, "full_name")).unwrap_or_default(),
            avatar: str_of(&me, "avatar_url").unwrap_or_default(),
            datadome: browser.datadome,
            user_agent: browser.user_agent,
            refresh_token: browser.refresh_token,
            expires_at: 0,
        };
        self.login.set(session);
        Ok(self.status())
    }

    /// True when the saved session holds a refresh token.
    pub fn can_renew(&self) -> bool {
        self.login.can_renew()
    }

    /// Renews the access token when it expires within [`RENEW_MARGIN`] (or was rejected)
    /// and a refresh token is saved.
    pub async fn renew_if_due(&self) {
        self.renew_within(RENEW_MARGIN).await;
    }

    async fn renew_within(&self, margin: Duration) {
        if self.can_renew() && self.needs_renewal(margin) && self.login.wait().is_zero() {
            if let Some(t) = self.login.saved_token() {
                self.renew(&t).await;
            }
        }
    }

    /// Swaps the saved refresh token for a new access token (see [`crate::sc_session`]).
    /// `stale` is the token the caller found dead or expiring: when the saved one already
    /// differs, another caller renewed it meanwhile. True when there is a newer token.
    pub async fn renew(&self, stale: &str) -> bool {
        let client_id = match jwt_client_id(stale) {
            None if self.can_renew() => self.client_id(false).await.ok(),
            _ => None,
        };
        self.login.renew(stale, client_id).await == Renewal::Renewed
    }

    /// The background check of the login (at launch, then when it says): renews it early,
    /// looks again at a token that was refused, and completes a session without a user id.
    /// Returns when to look again.
    pub async fn keep_login(&self) -> Duration {
        self.login.save_if_needed();
        if !self.is_logged_in() {
            return LOGIN_CHECK;
        }
        self.renew_within(RENEW_EARLY).await;
        let Some(s) = self.login.session() else { return LOGIN_CHECK };
        // Refused, not renewable, but by its own date still good: it may have been trouble on
        // SoundCloud's side.
        let second_look = self.login.is_rejected() && !self.can_renew() && jwt_exp(&s.oauth_token).is_none_or(|exp| exp > now_secs());
        if second_look || (s.user_id.is_empty() && !self.login.is_rejected()) {
            if let Ok(id) = self.client_id(false).await {
                if let Some((200..300, me)) = self.ask_me(&s.oauth_token, &id).await {
                    self.login.accept(&s.oauth_token);
                    self.login.edit(|cur| {
                        let fill = cur.oauth_token == s.oauth_token && cur.user_id.is_empty() && id_of(&me).is_some();
                        if fill {
                            cur.user_id = id_of(&me).unwrap_or_default();
                        }
                        fill
                    });
                }
            }
        }
        if self.can_renew() && self.needs_renewal(RENEW_EARLY) {
            return self.login.wait().clamp(Duration::from_secs(1), LOGIN_CHECK);
        }
        LOGIN_CHECK
    }

    /// Before the app exits: lets a renewal in flight finish (its answer is the next login).
    pub fn close(&self) {
        self.login.close(Duration::from_secs(8));
    }

    pub fn logout(&self) {
        self.login.sign_out();
    }

    // ---------------- request core ----------------

    fn build_url(endpoint: &str, params: &[(&str, String)], client_id: &str) -> Result<Url> {
        // Cursor links (next_href) arrive as absolute URLs; keep their path and
        // query but always send our own client_id.
        let mut url = if endpoint.starts_with("http") {
            Url::parse(endpoint).map_err(|e| msg(format!("Bad URL: {e}")))?
        } else {
            Url::parse(&format!("{API_BASE}{endpoint}")).map_err(|e| msg(format!("Bad URL: {e}")))?
        };
        let _ = url.set_scheme("https");
        let _ = url.set_host(Some(API_HOST));
        let keep: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(k, _)| k != "client_id" && !params.iter().any(|(p, _)| p == k))
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        {
            let mut q = url.query_pairs_mut();
            q.clear();
            for (k, v) in &keep {
                q.append_pair(k, v);
            }
            for (k, v) in params {
                if !v.is_empty() {
                    q.append_pair(k, v);
                }
            }
            q.append_pair("client_id", client_id);
        }
        Ok(url)
    }

    pub(crate) async fn api(&self, endpoint: &str, params: &[(&str, String)]) -> Result<Value> {
        self.request(endpoint, params, true).await
    }

    /// Same as `api`, but never sends the login: some endpoints answer differently for a
    /// signed-in account (a track's related list can come back nearly empty).
    pub(crate) async fn api_public(&self, endpoint: &str, params: &[(&str, String)]) -> Result<Value> {
        self.request(endpoint, params, false).await
    }

    async fn request(&self, endpoint: &str, params: &[(&str, String)], with_login: bool) -> Result<Value> {
        let mut client_id = self.client_id(false).await?;
        if with_login {
            self.renew_if_due().await;
        }
        let mut token = if with_login { self.token() } else { None };
        let mut refreshed = false;
        // The client id is known to be current, so a 401 is about the login.
        let mut id_is_fresh = false;
        let mut dropped_token = false;
        let mut attempt = 0usize;
        loop {
            let url = self.request_url(endpoint, params, &client_id)?;
            let mut req = self.http.get(url).header(ACCEPT, "application/json");
            if let Some(t) = &token {
                req = req.header(AUTHORIZATION, format!("OAuth {t}"));
            }
            let res = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    if attempt < RETRY_DELAYS_MS.len() {
                        tokio::time::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempt])).await;
                        attempt += 1;
                        continue;
                    }
                    return Err(msg(format!("SoundCloud request failed: {e}")));
                }
            };
            let status = res.status().as_u16();
            if res.status().is_success() {
                return res.json::<Value>().await.map_err(|e| msg(format!("Bad SoundCloud answer: {e}")));
            }
            // A stale client_id is the most common 401/403: refresh it once.
            if (status == 401 || status == 403) && !refreshed {
                refreshed = true;
                if let Ok(id) = self.client_id(true).await {
                    client_id = id;
                    id_is_fresh = true;
                    continue;
                }
            }
            // Still 401 with a fresh client_id: the saved login is dead. Flag it
            // and go anonymous so public requests keep working.
            // Some endpoints answer 401 for scopes this login doesn't have, so a 401 alone
            // doesn't mean the login is dead: ask /me before flagging the session expired.
            if status == 401 && !dropped_token {
                if let Some(t) = token.take() {
                    dropped_token = true;
                    // A dead token: swap the refresh token for a new one before giving up.
                    if id_is_fresh && self.recover(&t, &client_id).await {
                        token = self.token();
                    }
                    continue;
                }
            }
            if (status == 403 || status == 429 || status >= 500) && attempt < RETRY_DELAYS_MS.len() {
                tokio::time::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempt])).await;
                attempt += 1;
                continue;
            }
            return Err(ScError::Status(status));
        }
    }

    /// Likes (`on`) or unlikes a track on the signed-in account, sent the way soundcloud.com's
    /// web client sends it: PUT / DELETE `api-v2 /users/{me}/track_likes/{id}` with
    /// `client_id`, `app_version` and `app_locale` in the query, `Authorization: OAuth <token>`,
    /// `Origin` / `Referer` soundcloud.com, the web `Accept`, an empty body with
    /// `Content-Length: 0`. Unliking something that isn't liked (404) counts as done.
    ///
    /// Write endpoints sit behind DataDome bot protection, which may refuse noxx. noxx doesn't
    /// try to get around that: the refusal is reported as [`LikeFail::BotCheck`].
    pub async fn set_like(&self, track_id: &str, on: bool) -> Result<()> {
        self.push_like(track_id, on).await.map_err(|e| msg(e.text()))
    }

    pub(crate) async fn push_like(&self, track_id: &str, on: bool) -> std::result::Result<(), LikeFail> {
        let later = |text: String, maybe: bool| LikeFail::Later { text, maybe };
        if track_id.is_empty() || !track_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(LikeFail::Refused(404));
        }
        self.renew_if_due().await;
        let uid = self.user_id().map_err(|_| LikeFail::Login)?;
        let mut token = self.token().ok_or(LikeFail::Login)?;
        let endpoint = format!("/users/{uid}/track_likes/{track_id}");
        let mut client_id = self.client_id(false).await.map_err(|e| later(e.to_string(), false))?;
        let app_version = self.app_version().await;
        let (datadome, browser_ua) = self.login.session().map(|s| (s.datadome, s.user_agent)).unwrap_or_default();
        let mut refreshed = false;
        let mut id_is_fresh = false;
        let mut recovered = false;
        let mut attempt = 0usize;
        loop {
            let mut params = vec![("app_locale", "en".to_string())];
            if !app_version.is_empty() {
                params.push(("app_version", app_version.clone()));
            }
            let url = self.request_url(&endpoint, &params, &client_id).map_err(|e| later(e.to_string(), false))?;
            let req = if on { self.http.put(url) } else { self.http.delete(url) };
            let mut req = req
                .header(ACCEPT, "application/json, text/javascript, */*; q=0.01")
                .header(AUTHORIZATION, format!("OAuth {token}"))
                .header(ORIGIN, WEB_BASE)
                .header(REFERER, format!("{WEB_BASE}/"))
                .header(CONTENT_LENGTH, "0")
                .header("Sec-Fetch-Site", "same-site")
                .header("Sec-Fetch-Mode", "cors")
                .header("Sec-Fetch-Dest", "empty")
                .body(Vec::<u8>::new());
            if !datadome.is_empty() {
                req = req.header(COOKIE, format!("datadome={datadome}")).header("x-datadome-clientid", datadome.as_str());
            }
            if !browser_ua.is_empty() {
                req = req.header(USER_AGENT_HEADER, browser_ua.as_str());
            }
            let res = match req.send().await {
                Ok(r) => r,
                Err(_) if attempt < RETRY_DELAYS_MS.len() => {
                    tokio::time::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempt])).await;
                    attempt += 1;
                    continue;
                }
                Err(e) => return Err(later("Could not reach SoundCloud.".into(), !e.is_connect())),
            };
            let status = res.status().as_u16();
            // DataDome renews its cookie on answers: keep the newest.
            if let Some(v) = res.headers().get_all(SET_COOKIE).iter().filter_map(|h| h.to_str().ok()).find_map(datadome_of_set_cookie) {
                self.login.edit(|s| {
                    let new = s.datadome != v;
                    if new {
                        s.datadome = v.clone();
                    }
                    new
                });
            }
            if res.status().is_success() || (!on && status == 404) {
                return Ok(());
            }
            let dd_header = res.headers().keys().any(|k| k.as_str().starts_with("x-datadome") || k.as_str() == "x-dd-b");
            let body = if status == 401 || status == 403 { res.text().await.unwrap_or_default() } else { String::new() };
            if matches!(status, 401 | 403) && is_datadome(dd_header && status == 403, &body) {
                return Err(LikeFail::BotCheck);
            }
            // A stale client_id can also give 401/403.
            if (status == 401 || status == 403) && !refreshed {
                refreshed = true;
                if let Ok(id) = self.client_id(true).await {
                    client_id = id;
                    id_is_fresh = true;
                    continue;
                }
            }
            // Write endpoints can refuse a like while the login itself is fine: /me decides.
            if status == 401 && id_is_fresh && !recovered {
                recovered = true;
                if self.recover(&token, &client_id).await {
                    token = self.token().ok_or(LikeFail::Login)?;
                    continue;
                }
                if self.login.is_rejected() {
                    return Err(LikeFail::Login);
                }
            }
            if status == 429 || status >= 500 {
                if status != 429 && attempt < RETRY_DELAYS_MS.len() {
                    tokio::time::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempt])).await;
                    attempt += 1;
                    continue;
                }
                return Err(later(format!("SoundCloud answered {status}."), status != 429));
            }
            return Err(LikeFail::Refused(status));
        }
    }

    /// The web app's build (`app_version`, from soundcloud.com/versions.json), cached for
    /// the run; "" when it can't be read (the request then goes without it).
    async fn app_version(&self) -> String {
        static CACHED: StdMutex<String> = StdMutex::new(String::new());
        if let Some(v) = Some(CACHED.lock().unwrap().clone()).filter(|v| !v.is_empty()) {
            return v;
        }
        let v = match self.http.get(format!("{}/versions.json", self.base(WEB_BASE))).header(ACCEPT, "application/json").send().await {
            Ok(r) if r.status().is_success() => r.json::<Value>().await.ok().map(|j| app_version_of(&j)).unwrap_or_default(),
            _ => String::new(),
        };
        if !v.is_empty() {
            *CACHED.lock().unwrap() = v.clone();
        }
        v
    }

    // ---------------- hydration ----------------

    /// Replaces `{id, kind}` stubs with full track objects, keeping order.
    /// Stubs SoundCloud won't return (deleted / private) are dropped.
    pub(crate) async fn hydrate(&self, tracks: &Value) -> Vec<Value> {
        let list: Vec<Value> = tracks
            .as_array()
            .map(|a| a.iter().filter(|t| id_of(t).is_some()).cloned().collect())
            .unwrap_or_default();
        let missing: Vec<String> = list.iter().filter(|t| !is_full(t)).filter_map(id_of).collect();
        if missing.is_empty() {
            return list;
        }
        let batches: Vec<String> = missing.chunks(HYDRATE_BATCH).map(|c| c.join(",")).collect();
        let results: Vec<(String, Result<Value>)> = stream::iter(batches)
            .map(|ids| async move {
                let r = self.api("/tracks", &[("ids", ids.clone())]).await;
                (ids, r)
            })
            .buffer_unordered(HYDRATE_PARALLEL)
            .collect()
            .await;
        // A batch that failed (timeout, 429) is tried once more, so long playlists don't lose
        // a block of songs in the middle.
        let mut ok = Vec::new();
        for (ids, r) in results {
            match r {
                Ok(v) => ok.push(v),
                Err(_) => {
                    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                    if let Ok(v) = self.api("/tracks", &[("ids", ids)]).await {
                        ok.push(v);
                    }
                }
            }
        }
        let mut by_id: HashMap<String, Value> = HashMap::new();
        for batch in ok {
            if let Value::Array(items) = batch {
                for t in items {
                    if let Some(id) = id_of(&t) {
                        by_id.insert(id, t);
                    }
                }
            }
        }
        list.into_iter()
            .filter_map(|t| if is_full(&t) { Some(t) } else { by_id.remove(&id_of(&t)?) })
            .collect()
    }

    // ---------------- public calls ----------------

    pub async fn search(&self, query: &str, offset: u32) -> Result<Vec<Track>> {
        let q = query.trim();
        if q.starts_with("http://") || q.starts_with("https://") {
            return self.resolve(q).await;
        }
        let data = self
            .api("/search/tracks", &[("q", q.to_string()), ("limit", "50".into()), ("offset", offset.to_string())])
            .await?;
        Ok(collection(&data).iter().map(|i| unwrap_item(i, "track")).filter(|t| listable(t)).map(map_track).collect())
    }

    pub async fn trending(&self) -> Result<Vec<Track>> {
        let data = self
            .api(
                "/charts",
                &[("kind", "trending".into()), ("genre", "soundcloud:genres:all-music".into()), ("limit", "50".into())],
            )
            .await?;
        Ok(collection(&data).iter().map(|i| &i["track"]).filter(|t| playable(t)).map(map_track).collect())
    }

    pub async fn resolve(&self, link: &str) -> Result<Vec<Track>> {
        let data = self.api("/resolve", &[("url", link.to_string())]).await?;
        match data["kind"].as_str() {
            Some("track") => Ok(vec![map_track(&data)]),
            Some("playlist") => Ok(self.hydrate(&data["tracks"]).await.iter().filter(|t| playable(t)).map(map_track).collect()),
            other => Err(msg(format!("Unsupported SoundCloud link type: {}", other.unwrap_or("unknown")))),
        }
    }

    pub async fn my_playlists(&self) -> Result<Vec<PlaylistSummary>> {
        let user_id = self.user_id()?;
        let mut out = Vec::new();
        let mut next = String::new();
        for _ in 0..10 {
            let data = if next.is_empty() {
                self.api(&format!("/users/{user_id}/playlists"), &[("limit", "50".into())]).await?
            } else {
                self.api(&next, &[]).await?
            };
            for pl in collection(&data) {
                if pl["kind"].as_str() != Some("playlist") {
                    continue;
                }
                out.push(PlaylistSummary {
                    id: id_of(pl).unwrap_or_default(),
                    title: str_of(pl, "title").unwrap_or_else(|| "Untitled playlist".into()),
                    track_count: pl["track_count"].as_u64().unwrap_or(0),
                    artwork: artwork(&str_of(pl, "artwork_url").unwrap_or_default(), "t300x300"),
                });
            }
            next = str_of(&data, "next_href").unwrap_or_default();
            if next.is_empty() || collection(&data).is_empty() {
                break;
            }
        }
        Ok(out)
    }

    pub async fn playlist_tracks(&self, playlist_id: &str) -> Result<Vec<Track>> {
        if playlist_id.is_empty() || !playlist_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(msg("Not a SoundCloud playlist id"));
        }
        let data = self.api(&format!("/playlists/{playlist_id}"), &[]).await?;
        Ok(self.hydrate(&data["tracks"]).await.iter().filter(|t| listable(t)).map(map_track).collect())
    }

    /// All liked tracks in SoundCloud's order (newest like first), each with when it was
    /// liked (unix ms, 0 when SoundCloud didn't say).
    pub async fn liked_tracks(&self, max: usize) -> Result<Vec<(Track, i64)>> {
        let user_id = self.user_id()?;
        self.liked_tracks_of(&user_id, max).await
    }

    async fn liked_tracks_of(&self, user_id: &str, max: usize) -> Result<Vec<(Track, i64)>> {
        let mut out = Vec::new();
        let mut next = String::new();
        while out.len() < max {
            let data = if next.is_empty() {
                self.api(&format!("/users/{user_id}/track_likes"), &[("limit", "200".into())]).await?
            } else {
                self.api(&next, &[]).await?
            };
            let raw = collection(&data);
            out.extend(raw.iter().filter_map(|i| {
                let t = unwrap_item(i, "track");
                listable(t).then(|| (map_track(t), i["created_at"].as_str().map(iso_ms).unwrap_or(0)))
            }));
            next = str_of(&data, "next_href").unwrap_or_default();
            if next.is_empty() || raw.is_empty() {
                break;
            }
        }
        out.truncate(max);
        Ok(out)
    }

    /// Drops a cached stream link (used when playback hit an expired one).
    pub fn forget_stream(&self, track_id: &str) {
        self.streams.lock().unwrap().remove(track_id);
    }

    /// Settings → Clear cache: drop resolved stream URLs and the scraped
    /// client_id (the next request scrapes a fresh one).
    pub async fn clear_caches(&self) {
        self.streams.lock().unwrap().clear();
        *self.client_id.lock().await = StoredClientId::default();
        let _ = std::fs::remove_file(self.dir.join("soundcloud-client.json"));
    }

    pub async fn stream(&self, track_id: &str) -> Result<StreamInfo> {
        if track_id.is_empty() || !track_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(msg("Not a SoundCloud track id"));
        }
        if let Some((at, info)) = self.streams.lock().unwrap().get(track_id) {
            if at.elapsed() < STREAM_CACHE_TTL {
                return Ok(info.clone());
            }
        }
        let track = self.api(&format!("/tracks/{track_id}"), &[]).await?;
        if track["kind"].as_str() != Some("track") {
            return Err(msg("SoundCloud has no such track"));
        }
        let token = self.token();
        let policy = track["policy"].as_str().unwrap_or("");
        if policy == "SNIP" || track["snipped"].as_bool() == Some(true) {
            return Err(msg(if token.is_some() {
                "This track needs a SoundCloud Go+ subscription."
            } else {
                "This track only offers a preview without a SoundCloud subscription."
            }));
        }
        if policy == "BLOCK" {
            return Err(msg("This track is region-locked on SoundCloud."));
        }
        let ranked = rank_transcodings(&track["media"]["transcodings"]);
        if ranked.is_empty() {
            return Err(msg("No playable stream for this track."));
        }
        let client_id = self.client_id(false).await?;
        let auth = str_of(&track, "track_authorization");
        let mut last = String::from("SoundCloud refused to hand out a stream for this track.");
        // Fall through the list: one refused transcoding shouldn't fail the track.
        for tc in ranked {
            let Some(mut url) = tc["url"].as_str().and_then(|u| Url::parse(u).ok()) else { continue };
            {
                let mut q = url.query_pairs_mut();
                q.append_pair("client_id", &client_id);
                if let Some(a) = &auth {
                    q.append_pair("track_authorization", a);
                }
            }
            let mut req = self.http.get(url).header(ACCEPT, "application/json").header(REFERER, format!("{WEB_BASE}/"));
            if let Some(t) = &token {
                req = req.header(AUTHORIZATION, format!("OAuth {t}"));
            }
            let res = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    last = format!("Stream request failed: {e}");
                    continue;
                }
            };
            if !res.status().is_success() {
                last = format!("SoundCloud answered {} for the stream", res.status().as_u16());
                continue;
            }
            let Ok(body) = res.json::<Value>().await else { continue };
            let Some(stream_url) = str_of(&body, "url") else { continue };
            let protocol = tc["format"]["protocol"].as_str().unwrap_or("").to_ascii_lowercase();
            let info = StreamInfo {
                url: stream_url,
                protocol: if protocol == "hls" { "hls".into() } else { "progressive".into() },
                preset: str_of(tc, "preset").unwrap_or_default(),
            };
            self.streams.lock().unwrap().insert(track_id.to_string(), (Instant::now(), info.clone()));
            return Ok(info);
        }
        Err(msg(last))
    }
}

// ------------------------------------------------------------------
// helpers / mapping
// ------------------------------------------------------------------

/// The `exp` claim (unix seconds) of a JWT, read without checking the signature.
pub(crate) fn jwt_exp(token: &str) -> Option<u64> {
    jwt_claims(token)?.get("exp")?.as_u64()
}

/// The `client_id` claim of a JWT: the web player refreshes with the client the token was
/// issued to.
pub(crate) fn jwt_client_id(token: &str) -> Option<String> {
    jwt_claims(token)?.get("client_id")?.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// A JWT's payload, read without checking the signature.
fn jwt_claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let mut bytes = Vec::with_capacity(payload.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in payload.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    serde_json::from_slice::<Value>(&bytes).ok()
}

pub(crate) fn id_of(v: &Value) -> Option<String> {
    match &v["id"] {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

pub(crate) fn str_of(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

pub(crate) fn collection(v: &Value) -> &[Value] {
    v["collection"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Search / likes items are sometimes wrapped (`{track: {...}}`).
/// "2024-05-01T12:34:56Z" -> unix ms (0 if it doesn't parse).
pub(crate) fn iso_ms(s: &str) -> i64 {
    let b = s.as_bytes();
    let num = |a: usize, n: usize| -> Option<i64> { s.get(a..a + n)?.parse().ok() };
    let (Some(y), Some(mo), Some(d)) = (num(0, 4), num(5, 2), num(8, 2)) else { return 0 };
    if b.len() < 10 || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return 0;
    }
    let (h, mi, se) = (num(11, 2).unwrap_or(0), num(14, 2).unwrap_or(0), num(17, 2).unwrap_or(0));
    // days from civil (Howard Hinnant)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    ((days * 86400) + h * 3600 + mi * 60 + se) * 1000
}

pub(crate) fn unwrap_item<'a>(item: &'a Value, key: &str) -> &'a Value {
    if item[key].is_object() {
        &item[key]
    } else {
        item
    }
}

fn is_full(t: &Value) -> bool {
    t["title"].as_str().is_some_and(|s| !s.is_empty()) && t["user"].is_object()
}

pub(crate) fn listable(t: &Value) -> bool {
    t["kind"].as_str() == Some("track")
        && t["streamable"].as_bool() != Some(false)
        && t["policy"].as_str() != Some("BLOCK")
        && t["snipped"].as_bool() != Some(true)
}

pub(crate) fn playable(t: &Value) -> bool {
    listable(t) && t["policy"].as_str() != Some("SNIP")
}

pub fn artwork(url: &str, size: &str) -> String {
    if url.is_empty() {
        return String::new();
    }
    ART_SIZE_RE.replace(url, format!("-{size}$1$2").as_str()).into_owned()
}

pub(crate) fn map_track(t: &Value) -> Track {
    let user = &t["user"];
    let ms = t["full_duration"].as_u64().or_else(|| t["duration"].as_u64()).unwrap_or(0);
    let art = str_of(t, "artwork_url").or_else(|| str_of(user, "avatar_url")).unwrap_or_default();
    let url = str_of(t, "permalink_url").unwrap_or_else(|| {
        format!(
            "{WEB_BASE}/{}/{}",
            user["permalink"].as_str().unwrap_or(""),
            t["permalink"].as_str().unwrap_or("")
        )
    });
    Track {
        id: id_of(t).unwrap_or_default(),
        title: str_of(t, "title").unwrap_or_else(|| "untitled".into()),
        artist: str_of(user, "username")
            .or_else(|| str_of(&t["publisher_metadata"], "artist"))
            .unwrap_or_else(|| "unknown artist".into()),
        duration: (ms + 500) / 1000,
        artwork: artwork(&art, "t500x500"),
        url,
        artist_id: id_of(user).unwrap_or_default(),
        artist_url: str_of(user, "permalink_url").unwrap_or_default(),
        genre: str_of(t, "genre").unwrap_or_default(),
        style: format!(
            "{} {} {}",
            t["title"].as_str().unwrap_or(""),
            t["genre"].as_str().unwrap_or(""),
            t["tag_list"].as_str().unwrap_or("")
        )
        .trim()
        .to_string(),
        source: String::new(),
        path: String::new(),
    }
}

fn transcoding_score(tc: &Value) -> i32 {
    let preset = tc["preset"].as_str().unwrap_or("").to_ascii_lowercase();
    let protocol = tc["format"]["protocol"].as_str().unwrap_or("").to_ascii_lowercase();
    let quality = if preset.contains("aac_256") || preset.contains("aac_1_0") {
        40
    } else if preset.contains("aac_160") {
        30
    } else if preset.contains("aac_96") {
        25
    } else if preset.contains("mp3") {
        20
    } else if preset.contains("opus") {
        5
    } else if preset.contains("abr") {
        // abr_sq is listed on most tracks but its stream endpoint answers 404.
        1
    } else {
        0
    };
    // Progressive plays natively and starts/seeks faster than HLS.
    quality + if protocol == "progressive" { 100 } else { 0 }
}

/// Usable transcodings, best first. Encrypted HLS and Opus can't be played and snipped
/// ones are 30-second previews.
fn rank_transcodings(list: &Value) -> Vec<&Value> {
    let mut out: Vec<&Value> = list
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(|tc| tc["url"].as_str().is_some_and(|u| !u.is_empty()))
        .filter(|tc| tc["preset"].as_str().is_some_and(|p| !p.is_empty()))
        .filter(|tc| tc["snipped"].as_bool() != Some(true))
        .filter(|tc| !tc["format"]["protocol"].as_str().unwrap_or("").to_ascii_lowercase().contains("encrypted"))
        // Opus in Ogg: the GPUI player has no Opus decoder yet.
        .filter(|tc| !tc["preset"].as_str().unwrap_or("").to_ascii_lowercase().contains("opus") && !tc["format"]["mime_type"].as_str().unwrap_or("").contains("opus"))
        .collect();
    out.sort_by_key(|tc| std::cmp::Reverse(transcoding_score(tc)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_dates() {
        assert_eq!(iso_ms("1970-01-01T00:00:00Z"), 0);
        assert_eq!(iso_ms("2024-05-01T12:34:56Z"), 1_714_566_896_000);
        assert_eq!(iso_ms("2000-02-29T00:00:00Z"), 951_782_400_000);
        assert_eq!(iso_ms("nope"), 0);
    }
    use serde_json::json;

    #[test]
    fn ranks_progressive_first_and_skips_encrypted_and_snipped() {
        let list = json!([
            {"url": "a", "preset": "aac_160k", "format": {"protocol": "hls"}},
            {"url": "b", "preset": "aac_160k", "format": {"protocol": "ctr-encrypted-hls"}},
            {"url": "c", "preset": "mp3_1_0", "format": {"protocol": "progressive"}},
            {"url": "d", "preset": "mp3_1_0", "format": {"protocol": "progressive"}, "snipped": true},
            {"url": "e", "preset": "opus_0_0", "format": {"protocol": "hls"}},
        ]);
        let ranked: Vec<&str> = rank_transcodings(&list).iter().map(|t| t["url"].as_str().unwrap()).collect();
        assert_eq!(ranked, vec!["c", "a"], "Opus (no decoder in the GPUI player) is skipped");
    }

    #[test]
    fn reads_jwt_expiry() {
        // {"exp":1795623457,"sub":"x"}
        let token = "eyJhbGciOiJSUzI1NiJ9.eyJleHAiOjE3OTU2MjM0NTcsInN1YiI6IngifQ.sig";
        assert_eq!(jwt_exp(token), Some(1795623457));
        assert_eq!(jwt_exp("not-a-jwt"), None);
        assert_eq!(jwt_exp("2-1234567-abcdef"), None);
    }

    #[test]
    fn artwork_resizes() {
        assert_eq!(
            artwork("https://i1.sndcdn.com/artworks-abc-large.jpg", "t500x500"),
            "https://i1.sndcdn.com/artworks-abc-t500x500.jpg"
        );
        assert_eq!(
            artwork("https://i1.sndcdn.com/avatars-x-000-large.jpg?abc", "t300x300"),
            "https://i1.sndcdn.com/avatars-x-000-t300x300.jpg?abc"
        );
    }

    #[test]
    fn cursor_urls_keep_query_and_swap_client_id() {
        let url = SoundCloud::build_url(
            "https://api-v2.soundcloud.com/users/1/track_likes?offset=abc&limit=200&client_id=OLD",
            &[],
            "NEW",
        )
        .unwrap();
        assert_eq!(url.as_str(), "https://api-v2.soundcloud.com/users/1/track_likes?offset=abc&limit=200&client_id=NEW");
    }

    /// Hits the real API. Run with: cargo test -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_search_stream_and_playlist_hydration() {
        let dir = std::env::temp_dir().join("noxx-live-test");
        let sc = SoundCloud::new(dir);
        let started = Instant::now();
        let found = sc.search("lofi hip hop", 0).await.expect("search");
        println!("search: {} tracks in {:?}", found.len(), started.elapsed());
        assert!(!found.is_empty());

        let mut streamed = false;
        for t in found.iter().take(5) {
            let started = Instant::now();
            match sc.stream(&t.id).await {
                Ok(s) => {
                    println!("stream {} -> {} {} in {:?}", t.title, s.protocol, s.preset, started.elapsed());
                    let head = sc.http.get(&s.url).header("Range", "bytes=0-1023").send().await.expect("fetch stream");
                    assert!(head.status().is_success(), "stream url answered {}", head.status());
                    streamed = true;
                    break;
                }
                Err(e) => println!("stream {} failed: {e}", t.title),
            }
        }
        assert!(streamed, "no track could be streamed");

        let lists = sc.api("/search/playlists", &[("q", "lofi".into()), ("limit", "10".into())]).await.expect("playlists");
        let pl = collection(&lists).iter().find(|p| p["track_count"].as_u64().unwrap_or(0) >= 20).expect("big playlist");
        let id = id_of(pl).unwrap();
        let count = pl["track_count"].as_u64().unwrap();
        let started = Instant::now();
        let tracks = sc.playlist_tracks(&id).await.expect("playlist tracks");
        println!("playlist {id}: {}/{} tracks hydrated in {:?}", tracks.len(), count, started.elapsed());
        assert!(tracks.len() as u64 > count / 2);
        assert!(tracks.iter().all(|t| t.title != "untitled" && t.artist != "unknown artist" && t.duration > 0));
    }

    /// Likes walk next_href cursors past the first page, newest first.
    #[tokio::test]
    #[ignore]
    async fn live_likes_paging() {
        let sc = SoundCloud::new(std::env::temp_dir().join("noxx-live-test"));
        let user = sc.api("/resolve", &[("url", "https://soundcloud.com/lofi_girl".into())]).await.expect("resolve user");
        let id = id_of(&user).unwrap();
        println!("user {id} likes_count={}", user["likes_count"]);
        let started = Instant::now();
        let likes: Vec<Track> = sc.liked_tracks_of(&id, 450).await.expect("likes").into_iter().map(|(t, _)| t).collect();
        println!("likes: {} in {:?}; first: {} / {}", likes.len(), started.elapsed(), likes[0].title, likes[0].artist);
        assert!(!likes.is_empty());
        let unique: std::collections::HashSet<_> = likes.iter().map(|t| &t.id).collect();
        assert_eq!(unique.len(), likes.len(), "duplicate tracks across pages");
        assert!(likes.iter().all(|t| t.title != "untitled" && t.duration > 0));
    }

    /// Uses the real signed-in session (copied, read only) to unlike a track that is not
    /// liked: checks auth and the endpoint without changing the account.
    /// RIFF_LIVE_SESSION_DIR = folder holding soundcloud-session.json, RIFF_LIVE_TRACK = an unliked track id.
    #[tokio::test]
    #[ignore]
    async fn live_unlike_noop() {
        let src = std::env::var("RIFF_LIVE_SESSION_DIR").expect("RIFF_LIVE_SESSION_DIR");
        let id = std::env::var("RIFF_LIVE_TRACK").expect("RIFF_LIVE_TRACK");
        let dir = std::env::temp_dir().join("noxx-live-like");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(PathBuf::from(src).join("soundcloud-session.json"), dir.join("soundcloud-session.json")).unwrap();
        let sc = SoundCloud::new(dir.clone());
        assert!(sc.is_logged_in(), "no session");
        let res = sc.set_like(&id, false).await;
        let _ = std::fs::remove_dir_all(&dir);
        println!("unlike {id}: {res:?}");
        res.expect("unlike request");
    }

    /// Is the saved session still accepted? Read-only /me call on a copy of the session.
    #[tokio::test]
    #[ignore]
    async fn live_session_me() {
        let src = std::env::var("RIFF_LIVE_SESSION_DIR").expect("RIFF_LIVE_SESSION_DIR");
        let dir = std::env::temp_dir().join("noxx-live-me");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(PathBuf::from(src).join("soundcloud-session.json"), dir.join("soundcloud-session.json")).unwrap();
        let sc = SoundCloud::new(dir.clone());
        let me = sc.api("/me", &[]).await;
        let st = sc.status();
        let _ = std::fs::remove_dir_all(&dir);
        println!("me ok={} expired={} followers={:?}", me.is_ok(), st.expired, me.as_ref().ok().map(|v| v["followers_count"].clone()));
        assert!(me.is_ok() && !st.expired, "token not accepted: {:?}", me.err());
    }

    #[test]
    fn jwt_client_id_and_old_sessions() {
        // {"client_id":"abc123","exp":1795623457}
        let tok = "eyJhbGciOiJSUzI1NiJ9.eyJjbGllbnRfaWQiOiJhYmMxMjMiLCJleHAiOjE3OTU2MjM0NTd9.sig";
        assert_eq!(jwt_client_id(tok).as_deref(), Some("abc123"));
        assert_eq!(jwt_exp(tok), Some(1795623457));
        assert_eq!(jwt_client_id("2-1234567-abcdef"), None);
        // Sessions saved before refresh tokens still load, and don't write an empty one.
        let s: Session = serde_json::from_str(r#"{"oauth_token":"t","user_id":"1","username":"u","avatar":""}"#).unwrap();
        assert!(s.refresh_token.is_empty());
        assert!(!serde_json::to_string(&s).unwrap().contains("refresh_token"));
    }

    #[tokio::test]
    async fn renew_without_refresh_token_does_nothing() {
        let dir = std::env::temp_dir().join(format!("noxx-renew-test-{}", std::process::id()));
        let sc = SoundCloud::new(dir.clone());
        assert!(!sc.renew("x").await);
        sc.login.set(Session {
            oauth_token: "old".into(),
            user_id: "1".into(),
            username: "u".into(),
            avatar: String::new(),
            datadome: String::new(),
            user_agent: String::new(),
            refresh_token: String::new(),
            expires_at: 0,
        });
        assert!(!sc.can_renew());
        assert!(!sc.renew("old").await);
        // Someone else already swapped the token: nothing to do, and it counts as renewed.
        assert!(sc.renew("older").await);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// SoundCloud against a local server (API, web pages and token endpoint).
    fn mocked(dir: &crate::test_http::Tmp, base: &str, s: Session) -> SoundCloud {
        std::fs::write(dir.0.join("soundcloud-client.json"), format!(r#"{{"client_id":"cid","at":{}}}"#, now_secs() - 60)).unwrap();
        std::fs::write(dir.0.join("soundcloud-session.json"), serde_json::to_vec(&s).unwrap()).unwrap();
        let mut sc = SoundCloud::new(dir.0.clone());
        sc.login = Arc::new(Login::load_with(dir.0.clone(), sc.http.clone(), format!("{base}/oauth/token")));
        sc.use_test_server(base);
        sc
    }

    /// `good`: the token the API takes; without a login everything public works. `token`: the
    /// token endpoint's answer. `web`: soundcloud.com is up (so a new client id can be read).
    fn api(good: &str, token: (u16, String), web: bool) -> crate::test_http::Mock {
        let good = format!("OAuth {good}");
        let me = std::sync::OnceLock::<String>::new();
        let m = std::sync::Arc::new(me);
        let base = m.clone();
        let mock = crate::test_http::Mock::start(move |r| match r.what.as_str() {
            "POST /oauth/token" => (token.0, "", token.1.clone()),
            "GET /discover" if web => (200, "", format!(r#"<script crossorigin src="{}/sndcdn.com/a.js"></script>"#, m.get().unwrap())),
            "GET /sndcdn.com/a.js" => (200, "", r#"{client_id:"abcdefghijklmnopqrstuvwxyz"}"#.into()),
            "GET /discover" => (503, "", String::new()),
            "GET /versions.json" => (404, "", String::new()),
            _ if r.auth.is_empty() || r.auth == good => (200, "", r#"{"id":1,"collection":[]}"#.into()),
            _ => (401, "", "{}".into()),
        });
        base.set(mock.base.clone()).unwrap();
        mock
    }

    #[tokio::test]
    async fn a_refused_token_is_renewed_and_the_request_sent_again() {
        use crate::test_http::{jwt, session, Tmp};
        let dir = Tmp::new("sc-renew");
        let new = jwt("t1", 86400);
        let m = api(&new, (200, format!(r#"{{"access_token":"{new}","refresh_token":"r1"}}"#)), true);
        // Still good by its own date, but SoundCloud says no.
        let sc = mocked(&dir, &m.base, session(&jwt("t0", 9000), "r0"));
        sc.api("/me/x", &[]).await.unwrap();
        assert_eq!(sc.token(), Some(new));
        assert!(!sc.status().expired);
    }

    #[tokio::test]
    async fn trouble_after_a_restart_never_ends_a_good_login() {
        use crate::test_http::{jwt, session, Tmp};
        let old = jwt("t0", -60);
        // The renewal can't be done right now: public requests work, the login is kept.
        let dir = Tmp::new("sc-later");
        let m = api("none", (503, String::new()), true);
        let sc = mocked(&dir, &m.base, session(&old, "r0"));
        sc.api("/tracks/1", &[]).await.unwrap();
        sc.api("/tracks/1", &[]).await.unwrap();
        assert!(!sc.status().expired && sc.can_renew());
        assert_eq!(m.count("POST"), 1, "one try, not one per request");

        // 401, but soundcloud.com can't be read: it may be the client id, so no verdict.
        let dir = Tmp::new("sc-cid");
        let m = api("none", (503, String::new()), false);
        let good = jwt("t0", 9000);
        let sc = mocked(&dir, &m.base, session(&good, ""));
        let _ = sc.api("/tracks/1", &[]).await;
        assert!(!sc.status().expired && sc.token() == Some(good.clone()));

        // No network at all.
        let dir = Tmp::new("sc-off");
        let sc = mocked(&dir, "http://127.0.0.1:1", session(&good, ""));
        assert!(sc.api("/tracks/1", &[]).await.is_err());
        assert!(sc.keep_login().await > Duration::ZERO);
        assert!(!sc.status().expired && sc.token() == Some(good));
    }

    #[tokio::test]
    async fn one_endpoint_saying_no_is_not_a_dead_login_and_a_dead_one_is() {
        use crate::test_http::{jwt, session, Mock, Tmp};
        let t = jwt("t0", 9000);
        let dir = Tmp::new("sc-scope");
        let m = Mock::start(|r| match r.what.as_str() {
            "GET /me" => (200, "", r#"{"id":1}"#.into()),
            _ => (401, "", "{}".into()),
        });
        let sc = mocked(&dir, &m.base, session(&t, ""));
        *sc.client_id.lock().await = StoredClientId { client_id: "cid".into(), at: now_secs() };
        assert!(sc.api("/private", &[]).await.is_err());
        assert!(!sc.status().expired);

        let dir = Tmp::new("sc-dead");
        let m = api("none", (400, r#"{"error":"invalid_grant"}"#.into()), true);
        let sc = mocked(&dir, &m.base, session(&t, "r0"));
        sc.api("/tracks/1", &[]).await.expect("public things still work");
        assert!(sc.status().expired && !sc.can_renew());
        assert!(matches!(sc.push_like("5", true).await, Err(LikeFail::Login)));
        // SoundCloud takes the same token again later: no sign-in needed after all.
        let m = api(&t, (400, String::new()), true);
        let dir = Tmp::new("sc-back");
        let sc = mocked(&dir, &m.base, session(&t, ""));
        sc.login.reject(&t);
        assert!(sc.status().expired);
        sc.keep_login().await;
        assert!(!sc.status().expired);
    }

    #[tokio::test]
    async fn the_background_check_renews_early_and_fills_in_the_account() {
        use crate::test_http::{jwt, session, Tmp};
        let dir = Tmp::new("sc-early");
        let new = jwt("t1", 86400);
        let m = api(&new, (200, format!(r#"{{"access_token":"{new}","refresh_token":"r1"}}"#)), true);
        let mut s = session(&jwt("t0", 3600), "r0");
        s.user_id.clear();
        let sc = mocked(&dir, &m.base, s);
        assert!(sc.user_id().is_err());
        sc.keep_login().await;
        assert_eq!((sc.token(), sc.user_id().unwrap()), (Some(new), "1".to_string()));
    }

    /// A dead token must not break public requests; the session reads as expired.
    #[tokio::test]
    #[ignore]
    async fn live_expired_token_falls_back_to_anonymous() {
        let dir = std::env::temp_dir().join("noxx-live-test-expired");
        let sc = SoundCloud::new(dir);
        sc.login.set(Session {
            oauth_token: "2-000000-000000-deadtokendeadtoken".into(),
            user_id: "1".into(),
            username: "x".into(),
            avatar: String::new(),
            datadome: String::new(),
            user_agent: String::new(),
            refresh_token: String::new(),
            expires_at: 0,
        });
        let fired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f = fired.clone();
        sc.set_on_expired(move || f.store(true, std::sync::atomic::Ordering::SeqCst));
        let found = sc.search("house", 0).await.expect("search should still work anonymously");
        assert!(!found.is_empty());
        assert!(sc.status().expired);
        assert!(fired.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn maps_track_fields() {
        let t = json!({"id": 5, "kind": "track", "title": "Song", "duration": 61500,
            "user": {"username": "dj", "avatar_url": "https://i1.sndcdn.com/avatars-1-large.jpg"},
            "permalink_url": "https://soundcloud.com/dj/song"});
        let m = map_track(&t);
        assert_eq!((m.id.as_str(), m.title.as_str(), m.artist.as_str(), m.duration), ("5", "Song", "dj", 62));
        assert!(m.artwork.ends_with("t500x500.jpg"));
    }

    #[test]
    fn like_refusals_and_app_version() {
        assert!(is_datadome(false, r#"{"url":"https://geo.captcha-delivery.com/captcha/?initialCid=x"}"#));
        assert!(is_datadome(true, ""));
        assert!(!is_datadome(false, r#"{"errors":[{"error_message":"Forbidden"}]}"#));
        assert_eq!(
            datadome_of_set_cookie("datadome=Ab~12_x; Max-Age=31536000; Domain=.soundcloud.com; Path=/; Secure; SameSite=Lax").as_deref(),
            Some("Ab~12_x")
        );
        assert_eq!(datadome_of_set_cookie("datadome=; Max-Age=0"), None);
        assert_eq!(datadome_of_set_cookie("sc_anonymous_id=1"), None);
        assert!(LikeFail::BotCheck.text().contains("bot check"));
        assert!(LikeFail::Refused(403).text().contains("(403)"));
        assert_eq!(app_version_of(&serde_json::json!({ "app": "1733488523" })), "1733488523");
        assert_eq!(app_version_of(&serde_json::json!({ "app": 1733488523u64 })), "1733488523");
        assert_eq!(app_version_of(&serde_json::json!({})), "");
    }

    /// Likes and at once unlikes one track on the signed-in account, then prints only the
    /// outcome (never the token). Copies only `soundcloud-session.json` (and the client id
    /// cache) from the real data folder into a temp folder.
    /// NOXX_LIKE_TRACK=<numeric track id> cargo test -p noxx-core live_like_unlike -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_like_unlike() {
        let Ok(track) = std::env::var("NOXX_LIKE_TRACK") else { return println!("set NOXX_LIKE_TRACK") };
        let real = crate::Paths::detect().expect("data folder").data_dir;
        let tmp = std::env::temp_dir().join(format!("noxx-like-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        for f in ["soundcloud-session.json", "soundcloud-client.json"] {
            let _ = std::fs::copy(real.join(f), tmp.join(f));
        }
        let sc = SoundCloud::new(tmp.clone());
        assert!(sc.is_logged_in(), "not signed in");
        let like = sc.set_like(&track, true).await;
        println!("like: {}", match &like { Ok(()) => "ok".to_string(), Err(e) => e.to_string() });
        if like.is_ok() {
            let unlike = sc.set_like(&track, false).await;
            println!("unlike: {}", match &unlike { Ok(()) => "ok".to_string(), Err(e) => e.to_string() });
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

}
