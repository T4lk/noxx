//! The saved SoundCloud login: keeping it on disk safely and renewing it.
//!
//! SoundCloud's web access token lives about a day. The refresh token swaps it for a new one,
//! and is itself replaced every time (single use), so a renewal's answer must never be lost:
//! - a renewal runs in its own task: dropping the request that asked for it (a skipped song, a
//!   timeout) doesn't cancel it, and quitting waits for it ([`Login::close`]),
//! - the answer is on disk (flushed) before anything else happens ([`save_session`]),
//! - one renewal at a time, in this process and across processes (`soundcloud-session.lock`).
//!
//! Only a clear "this refresh token is used up" (`invalid_grant`) ends a login. No network, a
//! server error or a bot check keeps it and tries again later, less and less often.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use reqwest::header::{ACCEPT, CONTENT_TYPE, ORIGIN, REFERER};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::soundcloud::{is_datadome, jwt_client_id, jwt_exp, now_secs, Session, Status};

/// Where the web player renews its access token.
const TOKEN_URL: &str = "https://secure.soundcloud.com/oauth/token";
const WEB: &str = "https://soundcloud.com";
const FILE: &str = "soundcloud-session.json";
/// A complete newer session that didn't make it to [`FILE`] yet.
const NEW_FILE: &str = "soundcloud-session.new";
const LOCK_FILE: &str = "soundcloud-session.lock";
/// Generous: an answer that arrives after giving up is a lost login.
const RENEW_TIMEOUT: Duration = Duration::from_secs(30);
/// Never renew a token that was only just renewed because the PC's clock says it is old.
const RENEW_GAP: Duration = Duration::from_secs(10 * 60);
/// After this many refusals in a row the user is asked to reconnect (noxx keeps trying).
const REFUSALS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Renewal {
    /// There is a newer access token than the one the caller had.
    Renewed,
    /// SoundCloud no longer accepts the refresh token: only a new sign-in helps.
    Dead,
    /// The sign-in came without a refresh token.
    NoToken,
    /// Not now (no network, server trouble, bot check): the login is kept.
    Later,
}

/// What an unsuccessful answer of the token endpoint means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    Dead,
    /// Refused without saying the token is bad (a bot check, an unknown client...).
    Unclear,
    /// 429 / 5xx.
    Server,
}

fn refusal(status: u16, body: &str) -> Refusal {
    if status == 429 || status >= 500 {
        Refusal::Server
    } else if matches!(status, 400 | 401) && !is_datadome(false, body) && error_code(body) == "invalid_grant" {
        Refusal::Dead
    } else {
        Refusal::Unclear
    }
}

/// The OAuth `error` of an answer when it is one of the standard codes (safe to log), else "".
fn error_code(body: &str) -> &'static str {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let e = v["error"].as_str().unwrap_or("");
    ["invalid_grant", "invalid_client", "invalid_request", "unauthorized_client", "unsupported_grant_type", "invalid_scope"]
        .into_iter()
        .find(|c| *c == e)
        .unwrap_or("")
}

#[derive(Default)]
struct Backoff {
    not_before: Option<Instant>,
    offline: u32,
    failures: u32,
    /// Refusals in a row that weren't about the network or the server.
    refusals: u32,
    renewed_at: Option<Instant>,
}

impl Backoff {
    fn wait(&mut self, steps: &[u64], n: u32) {
        let secs = steps[(n as usize).min(steps.len() - 1)];
        self.not_before = Some(Instant::now() + Duration::from_secs(secs));
    }

    /// No network: right after a restart it is often back within seconds.
    fn offline(&mut self) {
        self.wait(&[3, 5, 10, 20, 30, 60, 120, 300], self.offline);
        self.offline += 1;
    }

    fn failed(&mut self, refused: bool) {
        self.wait(&[30, 120, 600, 1800, 3600], self.failures);
        self.failures += 1;
        self.refusals = if refused { self.refusals + 1 } else { self.refusals };
    }
}

pub(crate) struct Login {
    dir: PathBuf,
    http: reqwest::Client,
    token_url: String,
    session: RwLock<Option<Session>>,
    /// Token SoundCloud answered 401 to. While it matches the saved one, requests go out
    /// anonymously.
    rejected: RwLock<String>,
    one: Mutex<()>,
    backoff: StdMutex<Backoff>,
    /// The session in memory is newer than the one on disk (the write failed).
    unsaved: AtomicBool,
    in_flight: AtomicBool,
    closing: AtomicBool,
    on_change: OnceLock<Box<dyn Fn() + Send + Sync>>,
    shown: StdMutex<Option<Status>>,
}

struct InFlight<'a>(&'a AtomicBool);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Login {
    pub fn load(dir: PathBuf, http: reqwest::Client) -> Self {
        Self::load_with(dir, http, TOKEN_URL.into())
    }

    pub(crate) fn load_with(dir: PathBuf, http: reqwest::Client, token_url: String) -> Self {
        let session = load_session(&dir);
        let me = Self {
            dir,
            http,
            token_url,
            session: RwLock::new(session),
            rejected: Default::default(),
            one: Mutex::new(()),
            backoff: Default::default(),
            unsaved: AtomicBool::new(false),
            in_flight: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            on_change: OnceLock::new(),
            shown: Default::default(),
        };
        *me.shown.lock().unwrap() = Some(me.status());
        me
    }

    fn log(&self, level: &str, text: &str) {
        crate::logging::line(&self.dir, level, &format!("soundcloud login: {text}"));
    }

    pub fn set_on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_change.set(Box::new(f));
    }

    /// Tells the app when what it shows about the login changed (once per change).
    fn changed(&self) {
        let now = self.status();
        let mut shown = self.shown.lock().unwrap();
        if shown.as_ref() != Some(&now) {
            *shown = Some(now);
            drop(shown);
            if let Some(cb) = self.on_change.get() {
                cb();
            }
        }
    }

    pub fn session(&self) -> Option<Session> {
        self.session.read().unwrap().clone()
    }

    pub fn is_signed_in(&self) -> bool {
        self.session.read().unwrap().is_some()
    }

    pub fn saved_token(&self) -> Option<String> {
        self.session.read().unwrap().as_ref().map(|s| s.oauth_token.clone())
    }

    pub fn is_rejected(&self) -> bool {
        self.saved_token().is_some_and(|t| *self.rejected.read().unwrap() == t)
    }

    /// The token to send, or None when signed out or SoundCloud no longer takes it.
    pub fn token(&self) -> Option<String> {
        self.saved_token().filter(|t| *self.rejected.read().unwrap() != *t)
    }

    pub fn can_renew(&self) -> bool {
        self.session.read().unwrap().as_ref().is_some_and(|s| !s.refresh_token.is_empty())
    }

    pub fn status(&self) -> Status {
        let Some(s) = self.session() else {
            return Status { logged_in: false, expired: false, username: String::new(), avatar: String::new(), ends_at: None };
        };
        let renews = !s.refresh_token.is_empty();
        let stuck = !renews || self.backoff.lock().unwrap().refusals >= REFUSALS;
        Status {
            logged_in: true,
            // A renewable login that is only waiting for the network isn't over.
            expired: *self.rejected.read().unwrap() == s.oauth_token && stuck,
            ends_at: if renews { None } else { expiry(&s) },
            username: s.username,
            avatar: s.avatar,
        }
    }

    /// The access token was refused or runs out within `margin`.
    pub fn is_due(&self, margin: Duration) -> bool {
        let Some(s) = self.session() else { return false };
        if *self.rejected.read().unwrap() == s.oauth_token {
            return true;
        }
        // Wrong PC clock: a token from a minute ago isn't old, whatever its date says.
        if self.backoff.lock().unwrap().renewed_at.is_some_and(|t| t.elapsed() < RENEW_GAP) {
            return false;
        }
        expiry(&s).is_some_and(|exp| exp <= now_secs() + margin.as_secs())
    }

    /// How long until another renewal may be tried (zero = now).
    pub fn wait(&self) -> Duration {
        let b = self.backoff.lock().unwrap();
        b.not_before.map(|t| t.saturating_duration_since(Instant::now())).unwrap_or_default()
    }

    /// Replaces the login (a new sign-in).
    pub fn set(&self, s: Session) {
        *self.session.write().unwrap() = Some(s);
        self.rejected.write().unwrap().clear();
        *self.backoff.lock().unwrap() = Backoff::default();
        self.save();
        // The caller announces a sign-in itself.
        *self.shown.lock().unwrap() = Some(self.status());
    }

    /// Changes a detail of the saved login; `f` returns whether anything changed.
    pub fn edit(&self, f: impl FnOnce(&mut Session) -> bool) {
        if self.session.write().unwrap().as_mut().is_some_and(f) {
            self.save();
            self.changed();
        }
    }

    pub fn sign_out(&self) {
        *self.session.write().unwrap() = None;
        self.rejected.write().unwrap().clear();
        *self.backoff.lock().unwrap() = Backoff::default();
        self.unsaved.store(false, Ordering::SeqCst);
        for f in [NEW_FILE, FILE] {
            let _ = std::fs::remove_file(self.dir.join(f));
        }
        *self.shown.lock().unwrap() = Some(self.status());
    }

    /// SoundCloud no longer takes `token`.
    pub fn reject(&self, token: &str) {
        {
            let mut r = self.rejected.write().unwrap();
            if r.as_str() == token {
                return;
            }
            *r = token.to_string();
        }
        self.log("warn", if self.can_renew() { "access token refused, renewal pending" } else { "access token refused and it can't be renewed: sign-in needed" });
        self.changed();
    }

    /// `token` works after all.
    pub fn accept(&self, token: &str) {
        let was = {
            let mut r = self.rejected.write().unwrap();
            let was = r.as_str() == token;
            if was {
                r.clear();
            }
            was
        };
        if was {
            self.log("info", "access token accepted again");
            self.changed();
        }
    }

    fn save(&self) {
        let s = self.session();
        if let Some(s) = s {
            let r = save_session(&self.dir, &s);
            self.unsaved.store(r.is_err(), Ordering::SeqCst);
            if let Err(e) = r {
                self.log("error", &format!("could not save the login ({}); trying again", e.kind()));
            }
        }
    }

    /// Tries again when the last save failed (disk full, file held by a scanner).
    pub fn save_if_needed(&self) {
        if self.unsaved.load(Ordering::SeqCst) {
            self.save();
        }
    }

    /// Before the app exits: no new renewals, and one in flight gets up to `max` to land.
    pub fn close(&self, max: Duration) {
        self.closing.store(true, Ordering::SeqCst);
        let end = Instant::now() + max;
        while self.in_flight.load(Ordering::SeqCst) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(15));
        }
        self.save_if_needed();
    }

    /// Swaps the refresh token for a new access token, the way the web player does. `stale` is
    /// the token the caller found dead or expiring; `client_id` is used when the token doesn't
    /// name its own. Runs to the end even when the caller goes away.
    pub async fn renew(self: &Arc<Self>, stale: &str, client_id: Option<String>) -> Renewal {
        let (me, stale) = (self.clone(), stale.to_string());
        tokio::spawn(async move { me.renew_now(&stale, client_id).await }).await.unwrap_or(Renewal::Later)
    }

    async fn renew_now(&self, stale: &str, client_id: Option<String>) -> Renewal {
        let _one = self.one.lock().await;
        self.in_flight.store(true, Ordering::SeqCst);
        let _flight = InFlight(&self.in_flight);
        if self.closing.load(Ordering::SeqCst) {
            return Renewal::Later;
        }
        match self.session() {
            None => return Renewal::NoToken,
            // Another caller renewed it meanwhile.
            Some(s) if s.oauth_token != stale => return Renewal::Renewed,
            Some(s) if s.refresh_token.is_empty() => return Renewal::NoToken,
            _ => {}
        }
        if !self.wait().is_zero() {
            return Renewal::Later;
        }
        let Some(_file) = self.lock_file().await else { return Renewal::Later };
        if self.adopt_from_disk() {
            return Renewal::Renewed;
        }
        let Some(s) = self.session() else { return Renewal::NoToken };
        let Some(client_id) = jwt_client_id(&s.oauth_token).or(client_id) else {
            self.backoff.lock().unwrap().offline();
            return Renewal::Later;
        };
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", &client_id)
            .append_pair("grant_type", "refresh_token")
            .append_pair("refresh_token", &s.refresh_token)
            .finish();
        let res = self
            .http
            .post(&self.token_url)
            .timeout(RENEW_TIMEOUT)
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(ORIGIN, WEB)
            .header(REFERER, format!("{WEB}/"))
            .body(body)
            .send()
            .await;
        let res = match res {
            Ok(r) => r,
            Err(e) => {
                let mut b = self.backoff.lock().unwrap();
                // Not one line per retry while the PC is offline.
                if b.offline == 0 {
                    self.log("warn", &format!("renewal didn't reach SoundCloud ({}); trying again", if e.is_timeout() { "timeout" } else { "no connection" }));
                }
                b.offline();
                return Renewal::Later;
            }
        };
        let status = res.status().as_u16();
        let dd_header = res.headers().keys().any(|k| k.as_str().starts_with("x-datadome") || k.as_str() == "x-dd-b");
        let ok = res.status().is_success();
        let text = match res.text().await {
            Ok(t) => t,
            Err(_) => {
                self.log("warn", &format!("renewal answer ({status}) was cut off; trying again"));
                self.backoff.lock().unwrap().offline();
                return Renewal::Later;
            }
        };
        if !ok {
            return self.refused(&s, status, dd_header, &text);
        }
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let clean = |k: &str| v[k].as_str().map(str::trim).filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic())).map(str::to_string);
        let Some(access) = clean("access_token") else {
            self.log("warn", "renewal answer had no access token; trying again later");
            self.backoff.lock().unwrap().failed(true);
            self.changed();
            return Renewal::Later;
        };
        let rotated = clean("refresh_token");
        let was_rotated = rotated.is_some();
        {
            let mut g = self.session.write().unwrap();
            // Signed out, or signed in again, while this was on its way: that wins.
            let Some(cur) = g.as_mut().filter(|c| c.refresh_token == s.refresh_token) else { return Renewal::Renewed };
            cur.oauth_token = access;
            cur.expires_at = v["expires_in"].as_u64().map(|n| now_secs() + n).unwrap_or(0);
            // Single use: keep the next one (or the same one if none came back).
            if let Some(r) = rotated {
                cur.refresh_token = r;
            }
        }
        self.save();
        self.rejected.write().unwrap().clear();
        *self.backoff.lock().unwrap() = Backoff { renewed_at: Some(Instant::now()), ..Default::default() };
        self.log("info", if was_rotated { "renewed" } else { "renewed (same refresh token)" });
        self.changed();
        Renewal::Renewed
    }

    fn refused(&self, sent: &Session, status: u16, dd_header: bool, body: &str) -> Renewal {
        let code = error_code(body);
        match refusal(status, body) {
            Refusal::Dead => {
                // Another noxx (an older one doesn't take the lock) may have used it first.
                if self.adopt_from_disk() {
                    return Renewal::Renewed;
                }
                self.log("warn", &format!("renewal refused ({status} {code}): this login is over, sign-in needed"));
                self.edit(|s| {
                    let same = s.refresh_token == sent.refresh_token;
                    if same {
                        s.refresh_token.clear();
                    }
                    same
                });
                Renewal::Dead
            }
            r => {
                let what = match r {
                    Refusal::Server => "server trouble",
                    _ if is_datadome(dd_header, body) => "bot check",
                    _ => "unclear answer",
                };
                self.log("warn", &format!("renewal not accepted ({status} {code}, {what}); the login is kept, trying again later"));
                self.backoff.lock().unwrap().failed(r == Refusal::Unclear);
                self.changed();
                Renewal::Later
            }
        }
    }

    /// Takes over a login that another noxx renewed and saved.
    fn adopt_from_disk(&self) -> bool {
        if self.unsaved.load(Ordering::SeqCst) {
            return false;
        }
        let Some(disk) = load_session(&self.dir) else { return false };
        {
            let mut g = self.session.write().unwrap();
            let Some(cur) = g.as_mut().filter(|c| c.user_id == disk.user_id && c.oauth_token != disk.oauth_token) else { return false };
            *cur = disk;
        }
        self.rejected.write().unwrap().clear();
        *self.backoff.lock().unwrap() = Backoff { renewed_at: Some(Instant::now()), ..Default::default() };
        self.log("info", "took over the login another noxx renewed");
        self.changed();
        true
    }

    /// One renewal at a time across processes. None: another one is still at it.
    async fn lock_file(&self) -> Option<Option<std::fs::File>> {
        let _ = std::fs::create_dir_all(&self.dir);
        let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(self.dir.join(LOCK_FILE)) else {
            return Some(None);
        };
        let end = Instant::now() + RENEW_TIMEOUT + Duration::from_secs(5);
        loop {
            match f.try_lock() {
                Ok(()) => return Some(Some(f)),
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < end => tokio::time::sleep(Duration::from_millis(100)).await,
                Err(std::fs::TryLockError::WouldBlock) => return None,
                // No locks on this file system: go on without.
                Err(std::fs::TryLockError::Error(_)) => return Some(None),
            }
        }
    }
}

fn expiry(s: &Session) -> Option<u64> {
    jwt_exp(&s.oauth_token).or((s.expires_at > 0).then_some(s.expires_at))
}

// ---------------------------------------------------------------- disk

fn read_session(path: &Path) -> Option<Session> {
    serde_json::from_slice::<Session>(&std::fs::read(path).ok()?).ok().filter(|s| !s.oauth_token.trim().is_empty())
}

/// The saved login. A complete `.new` file is newer than the main one: noxx stopped between
/// writing it and moving it into place.
fn load_session(dir: &Path) -> Option<Session> {
    let (new, main) = (dir.join(NEW_FILE), dir.join(FILE));
    if let Some(s) = read_session(&new) {
        let _ = std::fs::rename(&new, &main);
        return Some(s);
    }
    read_session(&main)
}

/// Writes the login so that a crash or power cut at any point leaves the old or the new one,
/// never neither: the new file is complete and flushed before it replaces the old one.
fn save_session(dir: &Path, s: &Session) -> std::io::Result<()> {
    static ONE: StdMutex<()> = StdMutex::new(());
    let _g = ONE.lock();
    std::fs::create_dir_all(dir)?;
    let (new, main) = (dir.join(NEW_FILE), dir.join(FILE));
    let bytes = serde_json::to_vec(s).map_err(std::io::Error::other)?;
    let mut f = std::fs::File::create(&new)?;
    f.write_all(&bytes)?;
    f.sync_all()?;
    drop(f);
    // A virus scanner can hold the old file for a moment. When it stays busy the `.new` file
    // is picked up by the next load.
    for _ in 0..5 {
        if std::fs::rename(&new, &main).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::{jwt, session, Mock, Tmp};

    fn login(dir: &Tmp, base: &str) -> Arc<Login> {
        Arc::new(Login::load_with(dir.0.clone(), reqwest::Client::new(), format!("{base}/oauth/token")))
    }

    fn on_disk(dir: &Tmp) -> Session {
        read_session(&dir.0.join(FILE)).unwrap()
    }

    /// A server with single-use refresh tokens r0, r1, r2...
    fn rotating() -> Mock {
        let n = StdMutex::new(0u32);
        Mock::start(move |r| {
            let mut n = n.lock().unwrap();
            if !r.body.contains(&format!("refresh_token=r{n}")) || !r.body.contains("client_id=web") {
                return (400, "", r#"{"error":"invalid_grant"}"#.into());
            }
            *n += 1;
            (200, "", format!(r#"{{"access_token":"{}","refresh_token":"r{n}","expires_in":86400}}"#, jwt(&format!("t{n}"), 86400)))
        })
    }

    impl Login {
        fn no_wait(&self) {
            self.backoff.lock().unwrap().not_before = None;
        }
    }

    #[tokio::test]
    async fn renewing_keeps_the_rotated_token() {
        let (dir, m) = (Tmp::new("ren-ok"), rotating());
        let old = jwt("t0", 60);
        save_session(&dir.0, &session(&old, "r0")).unwrap();
        let l = login(&dir, &m.base);
        assert!(l.is_due(Duration::from_secs(300)));
        assert_eq!(l.renew(&old, None).await, Renewal::Renewed);
        let d = on_disk(&dir);
        assert_eq!((d.refresh_token.as_str(), d.oauth_token.clone()), ("r1", l.token().unwrap()));
        assert_ne!(d.oauth_token, old);
        assert!(!l.is_due(Duration::from_secs(300)) && !dir.0.join(NEW_FILE).exists());
        // After a restart the next one works too.
        let l = login(&dir, &m.base);
        assert_eq!(l.renew(&d.oauth_token, None).await, Renewal::Renewed);
        assert_eq!(on_disk(&dir).refresh_token, "r2");
        let log = std::fs::read_to_string(crate::logging::log_file(&dir.0)).unwrap();
        assert!(log.contains("renewed") && !log.contains(&d.oauth_token) && !log.contains("r1"));
    }

    #[tokio::test]
    async fn a_used_up_refresh_token_ends_the_login_once() {
        let dir = Tmp::new("ren-dead");
        let m = Mock::start(|_| (400, "", r#"{"error":"invalid_grant","error_description":"x"}"#.into()));
        let old = jwt("t0", -60);
        save_session(&dir.0, &session(&old, "r0")).unwrap();
        let l = login(&dir, &m.base);
        let told = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = told.clone();
        l.set_on_change(move || {
            n.fetch_add(1, Ordering::SeqCst);
        });
        l.reject(&old);
        assert!(!l.status().expired, "not over while it can be renewed");
        assert_eq!(l.renew(&old, None).await, Renewal::Dead);
        assert!(l.status().expired && !l.can_renew() && on_disk(&dir).refresh_token.is_empty());
        l.reject(&old);
        assert_eq!(l.renew(&old, None).await, Renewal::NoToken);
        assert_eq!((told.load(Ordering::SeqCst), m.count("POST")), (1, 1));
    }

    #[tokio::test]
    async fn a_bot_check_or_unclear_refusal_keeps_the_login() {
        for (status, head, body) in [
            (403, "x-datadome: protected\r\n", r#"{"url":"https://geo.captcha-delivery.com/x"}"#),
            (403, "", "Forbidden"),
            (401, "", r#"{"error":"invalid_client"}"#),
            (200, "", "<html>not json</html>"),
        ] {
            let dir = Tmp::new("ren-403");
            let m = Mock::start(move |_| (status, head, body.to_string()));
            let old = jwt("t0", -60);
            save_session(&dir.0, &session(&old, "r0")).unwrap();
            let l = login(&dir, &m.base);
            l.reject(&old);
            assert_eq!(l.renew(&old, None).await, Renewal::Later);
            assert_eq!(on_disk(&dir).refresh_token, "r0");
            assert!(!l.status().expired);
            // Not hammered: the next try waits.
            assert_eq!(l.renew(&old, None).await, Renewal::Later);
            assert_eq!(m.count("POST"), 1);
            // When it goes on, the user is asked, but the token stays.
            for _ in 0..2 {
                l.no_wait();
                l.renew(&old, None).await;
            }
            assert!(l.status().expired && l.can_renew());
        }
    }

    #[tokio::test]
    async fn server_trouble_never_ends_a_login() {
        let dir = Tmp::new("ren-503");
        let m = Mock::start(|_| (503, "", r#"{"error":"invalid_grant"}"#.into()));
        let old = jwt("t0", -60);
        save_session(&dir.0, &session(&old, "r0")).unwrap();
        let l = login(&dir, &m.base);
        l.reject(&old);
        for _ in 0..6 {
            l.no_wait();
            assert_eq!(l.renew(&old, None).await, Renewal::Later);
        }
        assert!(!l.status().expired && on_disk(&dir).refresh_token == "r0");
        assert!(l.wait() > Duration::from_secs(1000), "tries get rarer");
    }

    #[tokio::test]
    async fn offline_at_start_then_online() {
        let dir = Tmp::new("ren-off");
        let old = jwt("t0", -60);
        save_session(&dir.0, &session(&old, "r0")).unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        drop(l);
        let l = login(&dir, &format!("http://{addr}"));
        assert_eq!(l.renew(&old, None).await, Renewal::Later);
        assert!(!l.status().expired && l.can_renew());
        assert!(l.wait() <= Duration::from_secs(3), "soon again after a restart");
        let next = jwt("t1", 86400);
        let answer = next.clone();
        let _m = Mock::on(std::net::TcpListener::bind(addr).unwrap(), move |_| (200, "", format!(r#"{{"access_token":"{answer}","refresh_token":"r1"}}"#)));
        l.no_wait();
        assert_eq!(l.renew(&old, None).await, Renewal::Renewed);
        assert_eq!((l.token().unwrap(), on_disk(&dir).refresh_token.as_str()), (next, "r1"));
    }

    #[test]
    fn a_crash_while_saving_keeps_the_newest_complete_login() {
        let dir = Tmp::new("ren-crash");
        save_session(&dir.0, &session("a", "r0")).unwrap();
        // Stopped after writing the renewed login, before it replaced the old one.
        std::fs::write(dir.0.join(NEW_FILE), serde_json::to_vec(&session("b", "r1")).unwrap()).unwrap();
        assert_eq!(load_session(&dir.0).unwrap().refresh_token, "r1");
        assert_eq!(on_disk(&dir).refresh_token, "r1");
        assert!(!dir.0.join(NEW_FILE).exists());
        // Stopped half way through writing it: the old one is still whole.
        let whole = serde_json::to_vec(&session("c", "r2")).unwrap();
        for n in 0..whole.len() {
            std::fs::write(dir.0.join(NEW_FILE), &whole[..n]).unwrap();
            assert_eq!(load_session(&dir.0).unwrap().refresh_token, "r1");
        }
    }

    #[tokio::test]
    async fn a_crash_before_the_answer_is_saved_can_be_tried_again() {
        // The answer was lost: after the restart the old refresh token is still there to try.
        let (dir, m) = (Tmp::new("ren-lost"), rotating());
        let old = jwt("t0", -60);
        save_session(&dir.0, &session(&old, "r0")).unwrap();
        let l = login(&dir, &m.base);
        assert_eq!(on_disk(&dir).refresh_token, "r0");
        assert_eq!(l.renew(&old, None).await, Renewal::Renewed);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn many_callers_and_two_noxxes_renew_once() {
        let (dir, m) = (Tmp::new("ren-many"), rotating());
        let old = jwt("t0", 60);
        save_session(&dir.0, &session(&old, "r0")).unwrap();
        // Two instances on one data folder, as two processes would be.
        let (a, b) = (login(&dir, &m.base), login(&dir, &m.base));
        let all = (0..24).map(|i| {
            let (l, old) = (if i % 2 == 0 { a.clone() } else { b.clone() }, old.clone());
            tokio::spawn(async move { l.renew(&old, None).await })
        });
        for r in futures::future::join_all(all).await {
            assert_eq!(r.unwrap(), Renewal::Renewed);
        }
        assert_eq!(m.count("POST"), 1);
        assert_eq!(a.token(), b.token());
        assert_eq!(on_disk(&dir).refresh_token, "r1");
    }

    fn slow() -> Mock {
        Mock::start(|_| {
            std::thread::sleep(Duration::from_millis(400));
            (200, "", format!(r#"{{"access_token":"{}","refresh_token":"r1"}}"#, jwt("t1", 86400)))
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn giving_up_on_a_request_or_quitting_doesnt_lose_the_answer() {
        let (dir, m) = (Tmp::new("ren-quit"), slow());
        let old = jwt("t0", 60);
        save_session(&dir.0, &session(&old, "r0")).unwrap();
        let l = login(&dir, &m.base);
        assert!(tokio::time::timeout(Duration::from_millis(100), l.renew(&old, None)).await.is_err());
        let q = l.clone();
        tokio::task::spawn_blocking(move || q.close(Duration::from_secs(5))).await.unwrap();
        assert_eq!(on_disk(&dir).refresh_token, "r1");
        // Nothing new starts while quitting.
        assert_eq!(l.renew(&l.token().unwrap(), None).await, Renewal::Later);
        assert_eq!(m.count("POST"), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn signing_in_or_out_during_a_renewal_wins() {
        let (dir, m) = (Tmp::new("ren-race"), slow());
        let old = jwt("t0", 60);
        save_session(&dir.0, &session(&old, "r0")).unwrap();
        let l = login(&dir, &m.base);
        let (x, o) = (l.clone(), old.clone());
        let t = tokio::spawn(async move { x.renew(&o, None).await });
        tokio::time::sleep(Duration::from_millis(150)).await;
        l.set(session("new", "other"));
        t.await.unwrap();
        assert_eq!((l.token().as_deref(), on_disk(&dir).refresh_token.as_str()), (Some("new"), "other"));
        l.sign_out();
        assert!(load_session(&dir.0).is_none() && !l.status().logged_in);
    }

    #[tokio::test]
    async fn a_wrong_clock_doesnt_renew_over_and_over() {
        let dir = Tmp::new("ren-clock");
        // Every token looks a day old already.
        let m = Mock::start(|_| (200, "", format!(r#"{{"access_token":"{}","refresh_token":"r1"}}"#, jwt("t1", -86400))));
        let old = jwt("t0", -86400);
        save_session(&dir.0, &session(&old, "r0")).unwrap();
        let l = login(&dir, &m.base);
        assert_eq!(l.renew(&old, None).await, Renewal::Renewed);
        assert!(!l.is_due(Duration::from_secs(300)));
        assert!(l.token().is_some() && !l.status().expired);
    }

    #[test]
    fn a_login_without_renewal_says_when_it_ends() {
        let dir = Tmp::new("ren-ends");
        let t = jwt("t0", 3600);
        save_session(&dir.0, &session(&t, "")).unwrap();
        let l = login(&dir, "http://127.0.0.1:1");
        let st = l.status();
        assert!(st.logged_in && !st.expired);
        assert_eq!(st.ends_at, jwt_exp(&t));
        l.set(session(&t, "r0"));
        assert_eq!(l.status().ends_at, None);
    }
}
