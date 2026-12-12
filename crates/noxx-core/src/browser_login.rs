//! "Sign in with your browser": SoundCloud has no public OAuth app registration, and noxx
//! can't read the browser's cookies, so a small loopback page bridges the two.
//!
//! 1. noxx listens on 127.0.0.1:47231 and opens `http://127.0.0.1:47231/` in the default browser.
//! 2. That page links to soundcloud.com and offers a bookmark button ("Send login to noxx").
//! 3. Clicked on soundcloud.com, the bookmark reads the `oauth_token` cookie and navigates to
//!    `/cb#<token>`. The fragment never reaches any server; the /cb page POSTs it to `/token`.
//! 4. noxx checks the token with /me, saves the session, and the listener stops.
//!
//! The token only ever travels between the browser and this PC. The listener runs for at most
//! 10 minutes and only while a sign-in is in progress.
//!
//! On a phone (Android) the sign-in first opens inside noxx ([`crate::platform::web_login`]),
//! which reads the cookies itself. Its "Continue with Google" can't work there (Google refuses
//! embedded pages), so that button hands over to this loopback flow in Chrome, where the
//! phone's Google account is already signed in. The page then shows phone steps: the bookmark
//! is made by pasting its code, and run by typing its name in the address bar.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use crate::AppHandle;

pub const PORT: u16 = 47231;
const LIFETIME: Duration = Duration::from_secs(600);

fn bookmarklet() -> String {
    format!(
        "javascript:(()=>{{if(!/(^|\\.)soundcloud\\.com$/.test(location.hostname)){{alert('Open soundcloud.com first, then click this bookmark there.');return}}const c=n=>(document.cookie.match(new RegExp('(?:^|; )'+n+'=([^;]+)'))||[])[1]||'',t=c('oauth_token');if(!t){{alert('Sign in to SoundCloud first, then click this bookmark again.');return}}location.href='http://127.0.0.1:{PORT}/cb#'+new URLSearchParams({{t,r:c('oauth_refresh_token'),dd:c('datadome'),ua:navigator.userAgent}})}})()"
    )
}

/// The phone variant. The browser there is the user's everyday one (no private window: that's
/// where the phone's Google account is signed in), so after reading the login it removes the
/// login cookies from the browser: noxx then owns that login, and the browser can't renew it
/// from under noxx. Signing in to soundcloud.com again in the browser is one tap with Google.
fn phone_bookmarklet() -> String {
    format!(
        "javascript:(()=>{{if(!/(^|\\.)soundcloud\\.com$/.test(location.hostname)){{alert('Open soundcloud.com first, then run this bookmark there.');return}}const c=n=>(document.cookie.match(new RegExp('(?:^|; )'+n+'=([^;]+)'))||[])[1]||'',t=c('oauth_token');if(!t){{alert('No SoundCloud login on this page yet. Turn on Desktop site in the browser menu, sign in, then run this bookmark again.');return}}const p=new URLSearchParams({{t,r:c('oauth_refresh_token'),dd:c('datadome'),ua:navigator.userAgent}});for(const n of ['oauth_token','oauth_refresh_token'])for(const d of ['',';domain=.soundcloud.com',';domain=soundcloud.com'])document.cookie=n+'=;path=/;max-age=0'+d;location.href='http://127.0.0.1:{PORT}/cb#'+p}})()"
    )
}

fn page(body: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>noxx · SoundCloud sign in</title>\
<style>body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#070707;color:#ebebee;font:16px/1.6 system-ui,'Segoe UI',sans-serif}}\
main{{max-width:560px;padding:32px 20px}}h1{{font-size:24px;margin:0 0 18px}}ol{{padding-left:22px}}li{{margin:0 0 16px}}\
a{{color:#ebebee}}.btn{{display:inline-block;padding:10px 18px;border-radius:999px;background:#ebebee;color:#0b0b0b;font-weight:600;text-decoration:none;cursor:grab}}\
.ghost{{background:transparent;color:#ebebee;border:1px solid #333}}.muted{{color:#8d8d94;font-size:14px}}</style></head><body><main>{body}</main></body></html>"
    )
}

fn index_html() -> String {
    page(&format!(
        "<div id=desk><h1>Sign in to noxx with your browser</h1><ol>\
<li><b>Drag this button to your bookmarks bar</b> (Ctrl+Shift+B shows the bar):<br><br><a class=btn href=\"{}\" onclick=\"alert('Drag me to your bookmarks bar first, then click the bookmark on soundcloud.com.');return false\">Send login to noxx</a></li>\
<li>Open a <b>private window</b> (Ctrl+Shift+N), go to <b>soundcloud.com/signin</b> and sign in there.</li>\
<li>On soundcloud.com, click the <b>Send login to noxx</b> bookmark, then close the private window. noxx keeps that login and renews it by itself, so it stays signed in.</li></ol>\
<p class=muted>Why private: noxx and the browser can't share one login's renewals. Signing in for noxx in a private window gives it a login of its own.</p>\
<p class=muted>Your login only goes to noxx on this PC (127.0.0.1). This page stops working after 10 minutes or once you're signed in. You only need to drag the bookmark once.</p></div>\
<div id=phone hidden><h1>Sign in to noxx with Chrome</h1><ol>\
<li><b>Copy the noxx bookmark</b> (once):<br><br><a class=btn href=# id=copy>Copy</a><textarea id=code readonly hidden style=\"width:100%;height:90px;margin-top:12px\">{}</textarea></li>\
<li><b>Make it a bookmark</b> (once): in Chrome's menu tap the star to bookmark this page, tap <b>Edit</b>, name it <b>noxx</b> and replace its URL with what you copied.</li>\
<li>Open <a href=https://soundcloud.com/signin target=_blank>soundcloud.com/signin</a>, turn on <b>Desktop site</b> in Chrome's menu and sign in. <b>Continue with Google</b> uses the Google account already on this phone.</li>\
<li>On soundcloud.com, tap the address bar, type <b>noxx</b> and tap the <b>noxx</b> bookmark in the suggestions.</li></ol>\
<p class=muted>noxx takes over that login and Chrome signs out of SoundCloud, so the two don't renew the same login. Signing in again in Chrome is one tap with Google.</p>\
<p class=muted>Your login only goes to noxx on this phone (127.0.0.1). This page stops working after 10 minutes or once you're signed in.</p></div>\
<script>if(/Android|iPhone|iPad/.test(navigator.userAgent)){{document.getElementById('desk').hidden=true;document.getElementById('phone').hidden=false;\
const b=document.getElementById('copy'),a=document.getElementById('code');b.onclick=e=>{{e.preventDefault();\
(navigator.clipboard?navigator.clipboard.writeText(a.value):Promise.reject()).then(()=>{{b.textContent='Copied';}},()=>{{a.hidden=false;a.select();b.textContent='Copy the text below';}});}};}}</script>",
        bookmarklet().replace('&', "&amp;").replace('"', "&quot;"),
        phone_bookmarklet().replace('&', "&amp;").replace('<', "&lt;"),
    ))
}

fn callback_html() -> String {
    page(
        "<h1 id=t>Signing in…</h1><p id=m class=muted></p><script>\
const raw=location.hash.slice(1),tok=raw.startsWith('t=')?raw:decodeURIComponent(raw);history.replaceState(null,'',location.pathname);\
const t=document.getElementById('t'),m=document.getElementById('m');\
if(!tok){t.textContent='No login found';m.textContent='Click the bookmark while you are on soundcloud.com and signed in.';}\
else fetch('/token',{method:'POST',headers:{'Content-Type':'text/plain'},body:tok}).then(r=>r.text().then(x=>[r.ok,x])).then(([ok,x])=>{\
t.textContent=ok?'You are signed in':'That did not work';m.textContent=ok?('Signed in as '+x+'. You can close this tab and go back to noxx.'):x;\
if(ok&&/Android/.test(navigator.userAgent)){const a=document.createElement('a');a.className='btn';a.href='noxx://signed-in';a.textContent='Back to noxx';m.after(a);}})\
.catch(()=>{t.textContent='noxx is not listening';m.textContent='Start the sign-in from noxx again.';});</script>",
    )
}

/// The cookie value as the browser hands it over: maybe URL-encoded, quoted, or
/// prefixed with "OAuth ".
fn clean_token(raw: &str) -> String {
    let mut t = raw.trim().to_string();
    if t.contains('%') {
        if let Ok(d) = url::form_urlencoded::parse(format!("x={t}").as_bytes()).next().map(|(_, v)| v.into_owned()).ok_or(()) {
            t = d;
        }
    }
    let t = t.trim().trim_matches('"').trim();
    let t = t.strip_prefix("OAuth ").unwrap_or(t).trim();
    t.to_string()
}

/// What `/token` receives: `t=<token>&dd=<DataDome cookie>&ua=<user agent>` from the current
/// bookmark, or the bare token from bookmarks made before it.
fn parse_login(body: &str) -> (String, crate::soundcloud::BrowserContext) {
    let body = body.trim();
    if !body.starts_with("t=") {
        return (clean_token(body), Default::default());
    }
    let mut token = String::new();
    let mut ctx = crate::soundcloud::BrowserContext::default();
    for (k, v) in url::form_urlencoded::parse(body.as_bytes()) {
        match k.as_ref() {
            "t" => token = clean_token(&v),
            "r" => {
                let r = clean_token(&v);
                if r.len() <= 1024 && r.bytes().all(|b| b.is_ascii_graphic()) {
                    ctx.refresh_token = r;
                }
            }
            // A cookie value: printable ASCII, no separators.
            "dd" if v.len() <= 1024 && v.bytes().all(|b| b.is_ascii_graphic() && b != b';' && b != b',') => ctx.datadome = v.into_owned(),
            "ua" if v.len() <= 512 && v.bytes().all(|b| (b' '..=b'~').contains(&b)) => ctx.user_agent = v.trim().to_string(),
            _ => {}
        }
    }
    (token, ctx)
}

/// Length and character classes of a value, for logs (never the value itself).
fn shape(raw: &str) -> String {
    let t = raw.trim();
    let has = |f: fn(&char) -> bool| t.chars().any(|c| f(&c));
    format!(
        "{} chars, digits:{} letters:{} dashes:{} other:{}",
        t.chars().count(),
        has(|c| c.is_ascii_digit()),
        has(|c| c.is_ascii_alphabetic()),
        t.contains('-'),
        has(|c| !c.is_ascii_alphanumeric() && *c != '-'),
    )
}

fn respond(sock: &mut TcpStream, status: &str, ctype: &str, body: &str) {
    let _ = sock.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {ctype}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
}

/// Reads one HTTP request: (method, path, body).
fn read_request(sock: &mut TcpStream) -> Option<(String, String, String)> {
    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::with_capacity(8192);
    let mut chunk = [0u8; 4096];
    loop {
        let n = sock.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).to_string();
            let len = head
                .lines()
                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                .unwrap_or(0)
                .min(16 * 1024);
            while buf.len() < end + 4 + len {
                let n = sock.read(&mut chunk).ok()?;
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let mut first = head.lines().next()?.split_whitespace();
            let method = first.next()?.to_string();
            let path = first.next()?.to_string();
            let body = String::from_utf8_lossy(&buf[end + 4..(end + 4 + len).min(buf.len())]).to_string();
            return Some((method, path, body));
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    }
    None
}

/// Opens the browser page and serves it until a valid login arrives (or 10 minutes pass).
/// Returns the signed-in username.
/// Blocking: run it on a blocking thread (`spawn_blocking`), never on an async worker.
pub fn run(app: AppHandle) -> Result<String, String> {
    use crate::platform::{WebLoginEnd, WebLoginRequest};
    match crate::platform::web_login(&WebLoginRequest {
        url: SIGNIN_URL,
        cookie_urls: COOKIE_URLS,
        cookie: "oauth_token",
        // The desktop site keeps the login in the `oauth_token` cookie (what the bookmark
        // reads); the mobile site (m.soundcloud.com) doesn't.
        desktop: true,
        hand_off: HAND_OFF,
    }) {
        Some(Ok(page)) => return in_app(&app, page),
        Some(Err(WebLoginEnd::Failed(e))) => return Err(e),
        // "Continue with Google" (or Apple / Facebook): on to the browser, signed in there.
        Some(Err(WebLoginEnd::HandOff(host))) => {
            crate::logging::line(&app.data_dir, "info", &format!("in-app sign-in: {host} goes to the browser"));
        }
        None => {}
    }
    let listener = TcpListener::bind(("127.0.0.1", PORT))
        .map_err(|_| format!("Port {PORT} is busy. A browser sign-in may already be open; finish or close it first."))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    crate::platform::open_browser(&format!("http://127.0.0.1:{PORT}/"))?;
    let end = Instant::now() + LIFETIME;
    while Instant::now() < end {
        let mut sock = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(120));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = sock.set_nonblocking(false);
        let Some((method, path, body)) = read_request(&mut sock) else { continue };
        let path = path.split('?').next().unwrap_or("").to_string();
        match (method.as_str(), path.as_str()) {
            ("GET", "/") => respond(&mut sock, "200 OK", "text/html", &index_html()),
            ("GET", "/cb") => respond(&mut sock, "200 OK", "text/html", &callback_html()),
            ("POST", "/token") => {
                let (token, browser) = parse_login(&body);
                if token.is_empty() || token.len() > 1024 || !token.bytes().all(|b| b.is_ascii_graphic()) {
                    // Never log the token itself, only its shape.
                    crate::logging::line(&app.data_dir, "warn", &format!("browser sign-in: rejected login value ({})", shape(&body)));
                    respond(&mut sock, "400 Bad Request", "text/plain", "That doesn't look like a SoundCloud login. Make sure you're signed in on soundcloud.com, then click the bookmark again.");
                    continue;
                }
                // Presence only, never the values.
                crate::logging::line(
                    &app.data_dir,
                    "info",
                    &format!(
                        "browser sign-in: refresh token {}, datadome cookie {}, user agent {}",
                        if browser.refresh_token.is_empty() { "missing" } else { "present" },
                        if browser.datadome.is_empty() { "missing" } else { "present" },
                        if browser.user_agent.is_empty() { "missing" } else { "present" }
                    ),
                );
                let sc = app.sc.clone();
                match app.rt.block_on(sc.login_with_browser_token(&token, browser)) {
                    Ok(status) => {
                        let name = status.username.clone();
                        respond(&mut sock, "200 OK", "text/plain", if name.trim().is_empty() { "your account" } else { &name });
                        return Ok(name);
                    }
                    Err(e) => respond(&mut sock, "401 Unauthorized", "text/plain", &format!("SoundCloud didn't accept that login: {e}")),
                }
            }
            _ => respond(&mut sock, "404 Not Found", "text/plain", "Not found"),
        }
    }
    Err("Browser sign-in timed out. Start it again from noxx.".into())
}

/// SoundCloud's sign-in page, for platforms that show it inside the app (Android).
const SIGNIN_URL: &str = "https://soundcloud.com/signin";
/// Where SoundCloud's web apps keep cookies (the login is on `.soundcloud.com`).
const COOKIE_URLS: &[&str] = &["https://soundcloud.com/", "https://m.soundcloud.com/", "https://secure.soundcloud.com/"];
/// Identity providers whose sign-in refuses embedded pages: these continue in the browser.
const HAND_OFF: &[&str] = &["accounts.google.com", "appleid.apple.com", "www.facebook.com", "m.facebook.com", "facebook.com"];

/// Platforms with an in-app sign-in page (Android) skip the loopback page and the bookmark:
/// the page's cookie jar is noxx's own, so noxx reads the same cookies the bookmark would
/// send (the login, its refresh token, the DataDome cookie) and the page's user agent.
fn in_app(app: &AppHandle, page: crate::platform::WebLogin) -> Result<String, String> {
    let mut form = url::form_urlencoded::Serializer::new(String::new());
    form.append_pair("t", &page.cookie("oauth_token").unwrap_or_default());
    form.append_pair("r", &page.cookie("oauth_refresh_token").unwrap_or_default());
    form.append_pair("dd", &page.cookie("datadome").unwrap_or_default());
    form.append_pair("ua", &page.user_agent);
    let (token, browser) = parse_login(&form.finish());
    if token.is_empty() || token.len() > 1024 || !token.bytes().all(|b| b.is_ascii_graphic()) {
        crate::logging::line(&app.data_dir, "warn", &format!("in-app sign-in: rejected login value ({})", shape(&token)));
        return Err("SoundCloud didn't hand over a usable login. Try signing in again.".into());
    }
    crate::logging::line(
        &app.data_dir,
        "info",
        &format!(
            "in-app sign-in: refresh token {}, datadome cookie {}",
            if browser.refresh_token.is_empty() { "missing" } else { "present" },
            if browser.datadome.is_empty() { "missing" } else { "present" },
        ),
    );
    let status = app
        .rt
        .block_on(app.sc.login_with_browser_token(&token, browser))
        .map_err(|e| format!("SoundCloud didn't accept that login: {e}"))?;
    Ok(status.username)
}

#[cfg(test)]
mod tests {
    #[test]
    fn token_cleanup() {
        let t = "2-312345-123456789-AbCdEfGhIjKlMn";
        assert_eq!(super::clean_token(t), t);
        assert_eq!(super::clean_token(&format!("\"{t}\"")), t);
        assert_eq!(super::clean_token(&format!("OAuth {t}")), t);
        assert_eq!(super::clean_token("2-312345-123%2D456"), "2-312345-123-456");
        assert!(!super::shape(t).contains("Ab"));
    }

    #[test]
    fn bookmarklet_targets_loopback_only() {
        let b = super::bookmarklet();
        assert!(b.starts_with("javascript:"));
        assert!(b.contains("http://127.0.0.1:47231/cb#"));
        assert!(b.contains("oauth_token"));
        assert!(b.contains("datadome") && b.contains("navigator.userAgent"));
    }

    #[test]
    fn phone_bookmarklet_hands_over() {
        let b = super::phone_bookmarklet();
        assert!(b.starts_with("javascript:"));
        assert!(b.contains("http://127.0.0.1:47231/cb#"));
        assert!(b.contains("max-age=0"));
        let page = super::index_html();
        assert!(page.contains("id=phone") && page.contains("id=desk"));
    }

    #[test]
    fn login_with_and_without_browser_context() {
        let t = "2-312345-123456789-AbCdEfGhIjKlMn";
        // Old bookmarks: the bare token.
        let (tok, ctx) = super::parse_login(t);
        assert_eq!(tok, t);
        assert_eq!(ctx, Default::default());
        // The current bookmark (URLSearchParams encoding).
        let body = format!("t={t}&dd=AbC~123_-xyz&ua=Mozilla%2F5.0+%28Windows+NT+10.0%29+Chrome%2F142.0");
        let (tok, ctx) = super::parse_login(&body);
        assert_eq!(tok, t);
        assert_eq!(ctx.datadome, "AbC~123_-xyz");
        assert_eq!(ctx.user_agent, "Mozilla/5.0 (Windows NT 10.0) Chrome/142.0");
        assert_eq!(ctx.refresh_token, "");
        // With the refresh token (current bookmark).
        let (_, ctx) = super::parse_login(&format!("t={t}&r=AbCdEf12345&dd=x&ua=X"));
        assert_eq!(ctx.refresh_token, "AbCdEf12345");
        assert!(super::bookmarklet().contains("oauth_refresh_token"));
        // No cookie, or one that would break the header: left out.
        let (_, ctx) = super::parse_login(&format!("t={t}&dd=&ua=X"));
        assert_eq!(ctx.datadome, "");
        let (_, ctx) = super::parse_login(&format!("t={t}&dd=a%3Bb&ua=X%0AY"));
        assert_eq!((ctx.datadome.as_str(), ctx.user_agent.as_str()), ("", ""));
    }
}
