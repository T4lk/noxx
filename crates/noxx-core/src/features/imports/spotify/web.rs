//! "Sign in to Spotify" inside noxx: Spotify's own login page opens in a noxx window; once
//! you're signed in, open.spotify.com sets its `sp_dc` session cookie, which noxx reads and
//! keeps in `spotify-web.json` in the data folder. With it, `guest::liked` reads your Liked
//! Songs the way the web player does. No developer app, no export to wait for.
//!
//! The login page is a remote page: it gets no access to noxx (not in any capability).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use crate::AppHandle;

use super::guest;

const FILE: &str = "spotify-web.json";
const WINDOW: &str = "spotify-login";
const LOGIN_URL: &str = "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F";
const WAIT: Duration = Duration::from_secs(600);

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    sp_dc: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    avatar: String,
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

fn load(dir: &Path) -> Option<Saved> {
    std::fs::read(path(dir)).ok().and_then(|b| serde_json::from_slice::<Saved>(&b).ok()).filter(|s| !s.sp_dc.is_empty())
}

/// The saved `sp_dc` session cookie, if signed in (never logged or shown).
pub fn sp_dc(dir: &Path) -> Option<String> {
    load(dir).map(|s| s.sp_dc)
}

/// What's saved, without asking Spotify: { signedIn, name, state: "signed-in" | "signed-out" }.
pub fn status(dir: &Path) -> Value {
    match load(dir) {
        Some(s) => json!({ "signedIn": true, "name": s.name, "avatar": s.avatar, "state": "signed-in" }),
        None => json!({ "signedIn": false, "name": "", "avatar": "", "state": "signed-out" }),
    }
}

/// Asks Spotify whether the saved sign-in still works. state: "signed-in" (checked, name
/// refreshed), "expired" (Spotify refused it: forgotten, sign in again), "signed-out", or
/// "unknown" (couldn't reach Spotify: still saved, `error` says why).
pub async fn check(app: &AppHandle, dir: &Path) -> Value {
    let Some(mut s) = load(dir) else { return status(dir) };
    match guest::profile(&s.sp_dc).await {
        Ok((name, avatar)) => {
            if (!name.is_empty() && name != s.name) || avatar != s.avatar {
                if !name.is_empty() {
                    s.name = name;
                }
                s.avatar = avatar;
                crate::soundcloud::write_json(&path(dir), &s);
            }
            json!({ "signedIn": true, "name": s.name, "avatar": s.avatar, "state": "signed-in", "checked": true })
        }
        Err(e) if e.contains("SIGNED_OUT") => {
            logout(app, dir);
            json!({ "signedIn": false, "name": s.name, "state": "expired" })
        }
        Err(e) => json!({ "signedIn": true, "name": s.name, "avatar": s.avatar, "state": "unknown", "error": e }),
    }
}

/// Forgets the session. (The Tauri app also cleared the webview's Spotify cookies; there is
/// no webview here.)
pub fn logout(_app: &AppHandle, dir: &Path) {
    let _ = std::fs::remove_file(path(dir));
}

/// NOT AVAILABLE YET: the in-app Spotify sign-in needs a webview window to read the
/// HttpOnly `sp_dc` cookie (see docs/PARITY.md, webview sign-ins). Use `login_with_cookie`
/// with a pasted `sp_dc` value, or the PKCE login with your own Client ID.
pub async fn login(_app: &AppHandle, _dir: &Path) -> Result<Value, String> {
    let _ = (WINDOW, LOGIN_URL, WAIT);
    Err("Spotify in-app sign-in is not available yet in this version. Paste your sp_dc cookie or use your own Spotify Client ID.".into())
}

/// Saves a session from an `sp_dc` cookie value the user pasted (open.spotify.com, signed in).
pub async fn login_with_cookie(dir: &Path, sp_dc: &str) -> Result<Value, String> {
    let sp_dc = sp_dc.trim().trim_matches('"').to_string();
    if sp_dc.is_empty() {
        return Err("Paste the sp_dc cookie value.".into());
    }

    // Checks the session works, and gets the name and picture to show.
    let (name, avatar) = match guest::profile(&sp_dc).await {
        Ok(p) => p,
        Err(e) if e.contains("SIGNED_OUT") => return Err("Spotify didn't accept that sign-in. Try again.".into()),
        Err(e) => {
            eprintln!("[imports] spotify profile: {e}");
            (String::new(), String::new())
        }
    };
    let saved = Saved { sp_dc, name, avatar };
    crate::soundcloud::write_json(&path(dir), &saved);
    Ok(status(dir))
}

/// Liked Songs of the signed-in account: { likes: Item[], total, skipped: Skip[], error? }.
/// `skipped` are entries that can't be looked up (podcast episodes, nameless entries), with
/// the reason; `error` says why reading stopped early (what was read is still in `likes`).
pub async fn likes(app: &AppHandle, dir: &Path) -> Result<Value, String> {
    let s = load(dir).ok_or("Sign in to Spotify first.")?;
    match guest::liked(&s.sp_dc).await {
        Ok(l) => Ok(json!({ "likes": l.items, "total": l.total, "skipped": l.skipped, "error": l.error })),
        Err(e) if e.contains("SIGNED_OUT") => {
            logout(app, dir);
            Err("Your Spotify sign-in has expired. Sign in again.".into())
        }
        Err(e) => Err(e),
    }
}
