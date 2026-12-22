//! SoundCloud sign-in in a browser window of noxx's own (Windows, with the installed Edge,
//! Chrome or Brave).
//!
//! 1. noxx starts the browser with a new, empty profile folder and opens SoundCloud's sign-in
//!    page. It is an ordinary browser window: no remote control, nothing hidden or changed for
//!    the site. The user signs in there; noxx never sees what is typed.
//! 2. When the user has closed the window, noxx starts the same browser once more on that
//!    profile, without a window and on an empty page (no site is contacted), connected through
//!    a private pipe that no other program can open (no debugging port). It asks for
//!    SoundCloud's cookies only, which includes ones page scripts can't read.
//! 3. The profile folder is deleted.
//!
//! The user's own browser profile is never touched. The login belongs to noxx alone, so
//! renewing it (refresh tokens work once) never collides with a browser that uses it too.

use crate::{AppHandle, Paths};

const PREFIX: &str = "soundcloud-signin-";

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

/// noxx is quitting: closes an open sign-in window and deletes its profile.
pub(crate) fn close() {
    imp::close()
}

/// Opens the window, waits until the user has closed it and takes over the login.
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
