//! SoundCloud sign-in in a browser window of noxx's own (Windows, with the installed Edge,
//! Chrome or Brave).
//!
//! 1. noxx starts the browser with a new, empty profile folder and opens SoundCloud's sign-in
//!    page. It is an ordinary browser window: no remote control, nothing hidden or changed for
//!    the site. The user signs in there; noxx never sees what is typed.
//! 2. The window closes when SoundCloud's page behind the sign-in has come up ([`AutoClose`]
//!    reads the window's title for that, nothing in the page), when the user presses Finish in
//!    noxx, or when they close it. The browser keeps its cookie file to itself while it runs, so
//!    only then noxx can look: it starts the same browser once more on that
//!    profile, without a window and on an empty page (no site is contacted), connected through
//!    a private pipe that no other program can open (no debugging port). It asks for
//!    SoundCloud's cookies only, which includes ones page scripts can't read.
//! 3. The profile folder is deleted.
//!
//! The user's own browser profile is never touched. The login belongs to noxx alone, so
//! renewing it (refresh tokens work once) never collides with a browser that uses it too.

use std::time::{Duration, Instant};

use crate::{AppHandle, Paths};

const PREFIX: &str = "soundcloud-signin-";

/// Where a sign-in through the window is, for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The window is open. `again`: noxx closed it, but the login wasn't there yet.
    Open { again: bool },
    /// The window is closed or closing; the login is being taken over.
    Finishing,
}

/// What a browser window shows, by its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    /// SoundCloud's sign-in page.
    SignIn,
    /// Where SoundCloud goes once signed in.
    Discover,
    /// SoundCloud's app without a page name of its own.
    App,
    /// Anything else: Google, Apple or Facebook, SoundCloud's password and code steps, a bot
    /// check, an error, a page still loading.
    Other,
}

fn page_of(title: &str) -> Page {
    let t = title.trim().to_lowercase();
    if t.starts_with("soundcloud \u{2014} register, sign-in") {
        Page::SignIn
    } else if t.starts_with("discover the top streamed music") && t.contains("on soundcloud") {
        Page::Discover
    // The app's own title has an en dash; the server's error pages say the same with a hyphen.
    } else if t.starts_with("soundcloud \u{2013} hear the world") {
        Page::App
    } else {
        Page::Other
    }
}

/// Decides when the sign-in is over, from the titles of the browser's windows. A signed-out
/// visitor can reach the same pages, so it also takes: the sign-in page first, a single window
/// (no provider's pop-up), and a page that stays.
#[derive(Default)]
struct AutoClose {
    started: bool,
    since: Option<(Page, Instant)>,
}

impl AutoClose {
    fn done(&mut self, titles: &[String], now: Instant) -> bool {
        let page = match titles {
            [one] => page_of(one),
            _ => Page::Other,
        };
        let stay = match page {
            Page::SignIn => {
                self.started = true;
                None
            }
            Page::Discover => Some(Duration::from_secs(4)),
            Page::App => Some(Duration::from_secs(10)),
            Page::Other => None,
        };
        let Some(stay) = stay.filter(|_| self.started) else {
            self.since = None;
            return false;
        };
        let since = match self.since {
            Some((p, t)) if p == page => t,
            _ => now,
        };
        self.since = Some((page, since));
        now.duration_since(since) >= stay
    }
}

/// Who closed the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closed {
    User,
    /// "Finish" in noxx.
    Finish,
    /// [`AutoClose`].
    Auto,
}

#[derive(Debug, PartialEq, Eq)]
enum After {
    TakeOver(String, String),
    /// noxx closed the window too early: open it again.
    Reopen,
    GiveUp,
}

/// What to do with the cookies of a closed window.
fn after(by: Closed, login: Option<(String, String)>) -> After {
    match login {
        // Half a login may be one that was still being made; closing by itself happens once.
        Some((_, refresh)) if refresh.is_empty() && by == Closed::Auto => After::Reopen,
        Some((token, refresh)) => After::TakeOver(token, refresh),
        None if by == Closed::User => After::GiveUp,
        None => After::Reopen,
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Cookie {
    name: String,
    value: String,
    http_only: bool,
}

fn profiles_dir(paths: &Paths) -> std::path::PathBuf {
    match dirs::data_local_dir() {
        Some(d) if !paths.portable => d.join(crate::paths::IDENTIFIER),
        _ => paths.data_dir.clone(),
    }
}

/// Deletes sign-in profiles left behind by a crash (not ones another noxx may be using).
pub(crate) fn clean_up(paths: &Paths) {
    clean_dir(&profiles_dir(paths), std::time::Duration::from_secs(3600));
}

fn clean_dir(dir: &std::path::Path, older: std::time::Duration) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.created()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a >= older);
        if old && e.file_name().to_string_lossy().starts_with(PREFIX) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Which login the cookies hold: (token, refresh token).
fn login_of(cookies: &[Cookie]) -> Option<(String, String)> {
    let get = |n: &str| cookies.iter().find(|c| c.name == n).map(|c| crate::browser_login::clean_token(&c.value)).filter(|v| crate::browser_login::plausible(v));
    Some((get("oauth_token")?, get("oauth_refresh_token").unwrap_or_default()))
}

/// For the log: which login cookies there were, never their values.
fn describe(cookies: &[Cookie]) -> String {
    let mut names: Vec<String> = cookies
        .iter()
        .filter(|c| c.name.to_ascii_lowercase().contains("oauth"))
        .map(|c| format!("{}{}", c.name, if c.http_only { " (http only)" } else { "" }))
        .collect();
    names.sort();
    names.dedup();
    if names.is_empty() { format!("no login among {} cookies", cookies.len()) } else { names.join(", ") }
}

#[cfg(not(windows))]
mod imp {
    pub fn available() -> bool {
        false
    }
    pub fn to_front() -> bool {
        false
    }
    pub fn close() {}
    pub fn finish() {}
    pub fn run(_app: super::AppHandle) -> Result<String, String> {
        Err("The sign-in window isn't available here. Use your browser instead.".into())
    }
}

#[cfg(windows)]
#[path = "signin_window_win.rs"]
mod imp;

/// A browser that can show the window is installed.
pub fn available() -> bool {
    imp::available()
}

/// Brings an open sign-in window to the front. False when none is open.
pub fn to_front() -> bool {
    imp::to_front()
}

/// Closes an open sign-in window and goes on with its login.
pub fn finish() {
    imp::finish()
}

/// noxx is quitting: closes an open sign-in window and deletes its profile.
pub(crate) fn close() {
    imp::close()
}

/// Opens the window, waits until the sign-in is over and takes over the login.
/// Blocking: run it on a blocking thread. Returns the username.
pub fn run(app: AppHandle) -> Result<String, String> {
    imp::run(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, value: &str, http_only: bool) -> Cookie {
        Cookie { name: name.into(), value: value.into(), http_only }
    }

    #[test]
    fn picks_the_login_and_logs_names_only() {
        let all = [c("sc_anonymous_id", "x", false), c("oauth_token", "2-1-1-SECRETa", false), c("oauth_refresh_token", "SECRETb", true)];
        assert_eq!(login_of(&all), Some(("2-1-1-SECRETa".into(), "SECRETb".into())));
        assert_eq!(describe(&all), "oauth_refresh_token (http only), oauth_token");
        assert_eq!(login_of(&all[..2]), Some(("2-1-1-SECRETa".into(), String::new())));
        assert_eq!(login_of(&all[..1]), None);
        assert_eq!(describe(&all[..1]), "no login among 1 cookies");
        assert_eq!(login_of(&[c("oauth_token", "", false)]), None);
    }

    const SIGN_IN: &str = "SoundCloud \u{2014} Register, sign-in or access our Homepage - Personal - Microsoft\u{200b} Edge";
    const DISCOVER: &str = "Discover the top streamed music and songs online on Soundcloud - Google Chrome";
    const APP: &str = "SoundCloud \u{2013} Hear the world\u{2019}s sounds - Brave";

    /// The seconds (one look each) after which the window closes, if it does.
    fn closes_at(looks: &[&[&str]]) -> Option<usize> {
        let (mut a, start) = (AutoClose::default(), Instant::now());
        looks.iter().enumerate().position(|(i, t)| a.done(&t.iter().map(|s| s.to_string()).collect::<Vec<_>>(), start + Duration::from_secs(i as u64)))
    }

    #[test]
    fn closes_once_the_page_behind_the_sign_in_stays() {
        assert_eq!(closes_at(&[&[SIGN_IN], &[DISCOVER], &[DISCOVER], &[DISCOVER], &[DISCOVER], &[DISCOVER]]), Some(5));
        let mut slow: Vec<&[&str]> = vec![&[SIGN_IN]];
        slow.extend([&[APP] as &[&str]; 12]);
        assert_eq!(closes_at(&slow), Some(11));
        // Going back to the sign-in starts the wait over.
        assert_eq!(closes_at(&[&[SIGN_IN], &[DISCOVER], &[DISCOVER], &[SIGN_IN], &[DISCOVER], &[DISCOVER], &[DISCOVER], &[DISCOVER]]), None);
    }

    #[test]
    fn stays_open_while_signing_in() {
        for other in [
            SIGN_IN,
            "Sign in - Google Accounts - Google Chrome",
            "Sign in with Apple ID - Google Chrome",
            "Log in to Facebook - Google Chrome",
            "SoundCloud \u{2013} Listen to free music and podcasts on SoundCloud - Google Chrome",
            // A bot check, loading, the front page, error pages.
            "soundcloud.com - Google Chrome",
            "soundcloud.com/discover - Google Chrome",
            "Stream and listen to music online for free with SoundCloud - Google Chrome",
            "SoundCloud - Hear the world\u{2019}s sounds - Google Chrome",
            "This track was not found | Free Listening on SoundCloud - Google Chrome",
            "",
        ] {
            let mut looks: Vec<&[&str]> = vec![&[SIGN_IN]];
            let one = [other];
            looks.extend([&one as &[&str]; 60]);
            assert_eq!(closes_at(&looks), None, "{other}");
        }
        // A provider's window on top, or no window for a moment.
        let mut looks: Vec<&[&str]> = vec![&[SIGN_IN]];
        looks.extend([&[DISCOVER, "Sign in - Google Accounts"] as &[&str]; 30]);
        looks.extend([&[] as &[&str]; 30]);
        assert_eq!(closes_at(&looks), None);
        // Discover without having seen the sign-in page.
        assert_eq!(closes_at(&[&[DISCOVER] as &[&str]; 30]), None);
    }

    #[test]
    fn a_window_closed_too_early_opens_again() {
        let l = |r: &str| Some(("t".to_string(), r.to_string()));
        for by in [Closed::User, Closed::Finish, Closed::Auto] {
            assert_eq!(after(by, l("r")), After::TakeOver("t".into(), "r".into()));
        }
        assert_eq!(after(Closed::Auto, None), After::Reopen);
        assert_eq!(after(Closed::Auto, l("")), After::Reopen);
        assert_eq!(after(Closed::Finish, None), After::Reopen);
        assert_eq!(after(Closed::Finish, l("")), After::TakeOver("t".into(), String::new()));
        assert_eq!(after(Closed::User, None), After::GiveUp);
    }

    #[test]
    fn cleans_only_old_sign_in_profiles() {
        let dir = std::env::temp_dir().join(format!("noxx-signin-clean-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(format!("{PREFIX}1/Default"))).unwrap();
        std::fs::create_dir_all(dir.join("keep")).unwrap();
        clean_dir(&dir, std::time::Duration::from_secs(3600));
        assert!(dir.join(format!("{PREFIX}1")).exists(), "a sign-in that may be going on");
        clean_dir(&dir, std::time::Duration::ZERO);
        assert!(!dir.join(format!("{PREFIX}1")).exists() && dir.join("keep").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
