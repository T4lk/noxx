//! What a host platform without the desktop's services plugs in (Android: `noxx-android`
//! registers these in `android_main`). Unset, the desktop behaviour applies.
//!
//! - Opening a link: the `opener` crate on the desktop; an Intent on Android.
//! - An in-app sign-in page: none on the desktop. On Android a WebView over the app, whose
//!   cookie jar is noxx's own, so sign-ins can read the session cookie a site sets (including
//!   HttpOnly ones like Spotify's `sp_dc`) without browser bookmarks or developer tools.

use std::sync::OnceLock;

type UrlOpener = Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>;
type WebLoginFn = Box<dyn Fn(&WebLoginRequest) -> Result<WebLogin, String> + Send + Sync>;

static URL_OPENER: OnceLock<UrlOpener> = OnceLock::new();
static WEB_LOGIN: OnceLock<WebLoginFn> = OnceLock::new();

/// Replaces how links open in the browser. Set once, before the app starts.
pub fn set_url_opener(f: UrlOpener) {
    let _ = URL_OPENER.set(f);
}

/// Opens an http(s) link in the default browser.
pub fn open_browser(url: &str) -> Result<(), String> {
    match URL_OPENER.get() {
        Some(f) => f(url),
        None => opener::open_browser(url).map_err(|e| e.to_string()),
    }
}

/// A sign-in page shown inside the app.
pub struct WebLoginRequest<'a> {
    /// The page to open.
    pub url: &'a str,
    /// Whose cookies to watch, e.g. `https://open.spotify.com/`.
    pub cookie_url: &'a str,
    /// Signed in once this cookie is set (non-empty) for `cookie_url`.
    pub cookie: &'a str,
}

/// What a finished in-app sign-in hands back. Never log these values.
pub struct WebLogin {
    /// The `Cookie` header for `cookie_url` (`a=1; b=2`).
    pub cookies: String,
    /// The user agent of the page that signed in.
    pub user_agent: String,
}

impl WebLogin {
    /// One cookie's value, if set and non-empty.
    pub fn cookie(&self, name: &str) -> Option<String> {
        cookie(&self.cookies, name)
    }
}

/// One value out of a `Cookie` header.
pub fn cookie(header: &str, name: &str) -> Option<String> {
    header
        .split(';')
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| k.trim() == name)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Installs the in-app sign-in page. Set once, before the app starts.
pub fn set_web_login(f: WebLoginFn) {
    let _ = WEB_LOGIN.set(f);
}

/// Whether this platform has an in-app sign-in page.
pub fn has_web_login() -> bool {
    WEB_LOGIN.get().is_some()
}

/// Shows the sign-in page and blocks until `req.cookie` is set, the user closes the page, or
/// it times out. `None` when the platform has no in-app sign-in page.
/// Blocking: call it from a thread of its own or `spawn_blocking`.
pub fn web_login(req: &WebLoginRequest) -> Option<Result<WebLogin, String>> {
    WEB_LOGIN.get().map(|f| f(req))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_header() {
        let h = "a=1; sp_dc=xyz=; empty=; oauth_token=2-1-abc";
        assert_eq!(cookie(h, "sp_dc").as_deref(), Some("xyz="));
        assert_eq!(cookie(h, "oauth_token").as_deref(), Some("2-1-abc"));
        assert_eq!(cookie(h, "empty"), None);
        assert_eq!(cookie(h, "missing"), None);
        assert_eq!(cookie(h, "a").as_deref(), Some("1"));
    }
}
