//! "Use my browser": the fallback when noxx can't open its own sign-in window
//! ([`crate::signin_window`]). A small loopback page bridges noxx and the browser.
//!
//! 1. noxx listens on 127.0.0.1:47231 and opens `http://127.0.0.1:47231/` in the default browser.
//! 2. That page links to soundcloud.com and offers a bookmark button ("Connect noxx").
//! 3. Clicked on soundcloud.com, the bookmark reads the login cookie and navigates to
//!    `/cb#t=<token>`. The fragment never reaches any server; the /cb page POSTs it to `/token`.
//! 4. noxx checks the token with /me, saves the session, and the listener stops.
//!
//! Such a login lasts about a day: SoundCloud keeps the part that renews it (the
//! `oauth_refresh_token` cookie) out of reach of page scripts, so no bookmark can bring it
//! along. The pages say so. Only the sign-in window (or Android's in-app page) gives a login
//! that lasts.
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
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::AppHandle;

pub const PORT: u16 = 47231;
const LIFETIME: Duration = Duration::from_secs(600);

/// The sign-in going on. Starting another one ends it, so "Reconnect" always works.
static CURRENT: AtomicU64 = AtomicU64::new(0);

pub(crate) fn begin() -> u64 {
    CURRENT.fetch_add(1, Ordering::SeqCst) + 1
}

pub(crate) fn is_current(id: u64) -> bool {
    CURRENT.load(Ordering::SeqCst) == id
}

/// `no_login`: what to say on soundcloud.com when nobody is signed in there.
fn bookmarklet(no_login: &str) -> String {
    format!(
        "javascript:(()=>{{if(!/(^|\\.)soundcloud\\.com$/.test(location.hostname)){{alert('Open soundcloud.com first, then use this bookmark there.');return}}const t=(document.cookie.match(/(?:^|; )oauth_token=([^;]+)/)||[])[1]||'';if(!t){{alert('{no_login}');return}}location.href='http://127.0.0.1:{PORT}/cb#'+new URLSearchParams({{t}})}})()"
    )
}

/// The button to drag to the bookmarks bar.
fn button() -> String {
    format!(
        "<a class=btn href=\"{}\" onclick=\"alert('Drag me to your bookmarks bar first, then click the bookmark on soundcloud.com.');return false\">Connect noxx</a>",
        bookmarklet("Sign in to SoundCloud first, then click this bookmark again.").replace('&', "&amp;").replace('"', "&quot;")
    )
}

fn phone_bookmarklet() -> String {
    bookmarklet("No SoundCloud login on this page yet. Turn on Desktop site in the browser menu, sign in, then run this bookmark again.")
}

fn page(body: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>noxx · SoundCloud sign in</title>\
<style>body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#070707;color:#ebebee;font:16px/1.6 system-ui,'Segoe UI',sans-serif}}\
main{{max-width:560px;padding:32px 20px}}h1{{font-size:24px;margin:0 0 18px}}ol{{padding-left:22px}}li{{margin:0 0 16px}}\
a{{color:#ebebee}}.btn{{display:inline-block;padding:10px 18px;border-radius:999px;background:#ebebee;color:#0b0b0b;font-weight:600;text-decoration:none;cursor:grab}}\
.ghost{{background:transparent;color:#ebebee;border:1px solid #333;font:inherit;cursor:pointer}}[hidden]{{display:none}}.muted{{color:#8d8d94;font-size:14px}}</style></head><body><main>{body}</main></body></html>"
    )
}

/// Where to get a login that lasts, as HTML.
fn lasting() -> &'static str {
    if crate::platform::has_web_login() {
        "For a login that lasts, tap <b>Connect</b> in noxx and sign in with your email on the page inside noxx."
    } else if crate::signin_window::available() {
        "For a login that lasts, click <b>Connect</b> in noxx and choose <b>Open sign-in window</b>."
    } else {
        "On a PC with Edge, Chrome or Brave, noxx can open its own sign-in window for a login that lasts."
    }
}

fn index_html() -> String {
    let day = format!("<p><b>This connects noxx for about a day.</b> SoundCloud doesn't let a bookmark pass on the part that renews a login. {}</p>", lasting());
    page(&format!(
        "<div id=desk><h1>Connect noxx for a day</h1>{day}<ol>\
<li><b>Drag this button to your bookmarks bar</b> (Ctrl+Shift+B shows the bar):<br><br>{}</li>\
<li>Go to <a href=https://soundcloud.com/signin target=_blank>soundcloud.com/signin</a> and sign in, if you aren't already.</li>\
<li>On soundcloud.com, click the <b>Connect noxx</b> bookmark.</li></ol>\
<p class=muted>Your login only goes to noxx on this PC (127.0.0.1). This page stops working after 10 minutes or once you're signed in.</p></div>\
<div id=phone hidden><h1>Connect noxx with Chrome for a day</h1>{day}<ol>\
<li><b>Copy the noxx bookmark</b> (once):<br><br><a class=btn href=# id=copy>Copy</a><textarea id=code readonly hidden style=\"width:100%;height:90px;margin-top:12px\">{}</textarea></li>\
<li><b>Make it a bookmark</b> (once): in Chrome's menu tap the star to bookmark this page, tap <b>Edit</b>, name it <b>noxx</b> and replace its URL with what you copied.</li>\
<li>Open <a href=https://soundcloud.com/signin target=_blank>soundcloud.com/signin</a>, turn on <b>Desktop site</b> in Chrome's menu and sign in. <b>Continue with Google</b> uses the Google account already on this phone.</li>\
<li>On soundcloud.com, tap the address bar, type <b>noxx</b> and tap the <b>noxx</b> bookmark in the suggestions.</li></ol>\
<p class=muted>Your login only goes to noxx on this phone (127.0.0.1). This page stops working after 10 minutes or once you're signed in.</p></div>\
<script>if(/Android|iPhone|iPad/.test(navigator.userAgent)){{document.getElementById('desk').hidden=true;document.getElementById('phone').hidden=false;\
const b=document.getElementById('copy'),a=document.getElementById('code');b.onclick=e=>{{e.preventDefault();\
(navigator.clipboard?navigator.clipboard.writeText(a.value):Promise.reject()).then(()=>{{b.textContent='Copied';}},()=>{{a.hidden=false;a.select();b.textContent='Copy the text below';}});}};}}</script>",
        button(),
        phone_bookmarklet().replace('&', "&amp;").replace('<', "&lt;"),
    ))
}

/// Where the bookmark lands.
fn callback_html() -> String {
    page(&format!(
        "<h1 id=t>Signing in…</h1><p id=m class=muted></p><p id=day hidden>noxx stays connected for about a day. {}</p><script>\
const raw=location.hash.slice(1),tok=/^[a-z]+=/.test(raw)?raw:decodeURIComponent(raw);history.replaceState(null,'',location.pathname);\
const e=i=>document.getElementById(i),t=e('t'),m=e('m');\
if(!tok){{t.textContent='No login found';m.textContent='Use the bookmark while you are on soundcloud.com and signed in.';}}\
else fetch('/token',{{method:'POST',headers:{{'Content-Type':'text/plain'}},body:tok}}).then(r=>r.text().then(x=>[r.ok,x])).then(([ok,x])=>{{\
t.textContent=ok?'You are signed in':'That did not work';m.textContent=ok?('Signed in as '+x+'. You can close this tab and go back to noxx.'):x;e('day').hidden=!ok;\
if(ok&&/Android/.test(navigator.userAgent)){{const a=document.createElement('a');a.className='btn';a.href='noxx://signed-in';a.textContent='Back to noxx';e('day').after(a);}}}})\
.catch(()=>{{t.textContent='noxx is not listening';m.textContent='Start the sign-in from noxx again.';}});</script>",
        lasting()
    ))
}

/// The cookie value as the browser hands it over: maybe URL-encoded, quoted, or
/// prefixed with "OAuth ".
pub(crate) fn clean_token(raw: &str) -> String {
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

/// A value that can be a login token at all (also safe to put in a header).
pub(crate) fn plausible(t: &str) -> bool {
    !t.is_empty() && t.len() <= 4096 && t.bytes().all(|b| b.is_ascii_graphic())
}

/// The token in what `/token` receives: `t=<token>` among other fields, or (the first
/// bookmarks) the bare token.
fn token_in(body: &str) -> String {
    let body = body.trim();
    if !["t=", "v="].iter().any(|p| body.starts_with(p)) {
        return clean_token(body);
    }
    url::form_urlencoded::parse(body.as_bytes()).find(|(k, _)| k == "t").map(|(_, v)| clean_token(&v)).unwrap_or_default()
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

struct Request {
    method: String,
    path: String,
    /// Sent by noxx's own page (or not by a page at all): another website can't hand noxx a
    /// login, and a foreign host name pointed at this PC doesn't get the page.
    ours: bool,
    body: String,
}

/// Reads one HTTP request.
fn read_request(sock: &mut TcpStream) -> Option<Request> {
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
            let path = first.next()?.split('?').next()?.to_string();
            let header = |name: &str| head.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim());
            let host = format!("127.0.0.1:{PORT}");
            let ours = header("host") == Some(host.as_str()) && header("origin").is_none_or(|o| o == format!("http://{host}"));
            let body = String::from_utf8_lossy(&buf[end + 4..(end + 4 + len).min(buf.len())]).to_string();
            return Some(Request { method, path, ours, body });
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
    let mine = begin();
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
    let listener = listen()?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    crate::platform::open_browser(&format!("http://127.0.0.1:{PORT}/"))?;
    let end = Instant::now() + LIFETIME;
    while Instant::now() < end {
        if !is_current(mine) {
            return Err("Sign-in was started again.".into());
        }
        let mut sock = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(120));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = sock.set_nonblocking(false);
        let Some(req) = read_request(&mut sock) else { continue };
        if !req.ours {
            respond(&mut sock, "403 Forbidden", "text/plain", "Not allowed");
            continue;
        }
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/") => respond(&mut sock, "200 OK", "text/html", &index_html()),
            ("GET", "/cb") => respond(&mut sock, "200 OK", "text/html", &callback_html()),
            ("POST", "/token") => {
                let token = token_in(&req.body);
                if !plausible(&token) {
                    // Never log the token itself, only its shape.
                    crate::logging::line(&app.data_dir, "warn", &format!("browser sign-in: rejected login value ({})", shape(&req.body)));
                    respond(&mut sock, "400 Bad Request", "text/plain", "That doesn't look like a SoundCloud login. Make sure you're signed in on soundcloud.com, then click the bookmark again.");
                    continue;
                }
                crate::logging::line(&app.data_dir, "info", "browser sign-in: a one-day login from the bookmark");
                let sc = app.sc.clone();
                match app.rt.block_on(sc.login_with_browser_token(&token, Default::default())) {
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

/// The port, waiting a moment for a sign-in that was just replaced to let go of it.
fn listen() -> Result<TcpListener, String> {
    for _ in 0..30 {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", PORT)) {
            return Ok(l);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("Another program is using port {PORT}, which the browser sign-in needs. Close it and try again."))
}

/// SoundCloud's sign-in page, for platforms that show it inside the app (Android).
const SIGNIN_URL: &str = "https://soundcloud.com/signin";
/// Where SoundCloud's web apps keep cookies (the login is on `.soundcloud.com`).
const COOKIE_URLS: &[&str] = &["https://soundcloud.com/", "https://m.soundcloud.com/", "https://secure.soundcloud.com/"];
/// Identity providers whose sign-in refuses embedded pages: these continue in the browser.
const HAND_OFF: &[&str] = &["accounts.google.com", "appleid.apple.com", "www.facebook.com", "m.facebook.com", "facebook.com"];

/// Platforms with an in-app sign-in page (Android) skip the loopback page and the bookmark:
/// the page's cookie jar is noxx's own, so noxx reads the whole login there, including the
/// refresh token that page scripts can't see.
fn in_app(app: &AppHandle, page: crate::platform::WebLogin) -> Result<String, String> {
    let (token, browser) = login_in(&page);
    if !plausible(&token) {
        crate::logging::line(&app.data_dir, "warn", &format!("in-app sign-in: rejected login value ({})", shape(&token)));
        return Err("SoundCloud didn't hand over a usable login. Try signing in again.".into());
    }
    let refresh = if browser.refresh_token.is_empty() { "missing" } else { "present" };
    crate::logging::line(&app.data_dir, "info", &format!("in-app sign-in: refresh token {refresh}"));
    let status = app
        .rt
        .block_on(app.sc.login_with_browser_token(&token, browser))
        .map_err(|e| format!("SoundCloud didn't accept that login: {e}"))?;
    Ok(status.username)
}

/// The login an in-app page ended with.
fn login_in(page: &crate::platform::WebLogin) -> (String, crate::soundcloud::BrowserContext) {
    let get = |n: &str| page.cookie(n).map(|v| clean_token(&v)).unwrap_or_default();
    let refresh_token = Some(get("oauth_refresh_token")).filter(|r| plausible(r)).unwrap_or_default();
    (get("oauth_token"), crate::soundcloud::BrowserContext { refresh_token, ..Default::default() })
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
    fn bookmarks_go_to_loopback_only() {
        for b in [super::bookmarklet("Sign in first."), super::phone_bookmarklet()] {
            assert!(b.starts_with("javascript:"));
            assert!(b.contains("http://127.0.0.1:47231/cb#"));
            assert!(b.contains("oauth_token"));
            // Out of a script's reach, so not asked for; and nothing about the browser.
            assert!(!b.contains("refresh") && !b.contains("datadome") && !b.contains("userAgent"));
        }
    }

    #[test]
    fn tokens_from_every_bookmark() {
        let t = "2-312345-123456789-AbCdEfGhIjKlMn";
        for body in [t.to_string(), format!("t={t}"), format!("t={t}&r=&dd=AbC&ua=Mozilla%2F5.0"), format!("v=2&t={t}&r=")] {
            assert_eq!(super::token_in(&body), t, "{body}");
        }
        assert!(!super::plausible(&super::token_in("v=2&r=x")));
    }

    #[test]
    fn the_in_app_page_brings_the_refresh_token() {
        let page = |c: &str| crate::platform::WebLogin { cookies: c.into(), user_agent: "UA".into() };
        let (t, ctx) = super::login_in(&page("a=1; oauth_token=2-1-1-abc; datadome=dd; oauth_refresh_token=RRR"));
        assert_eq!((t.as_str(), ctx.refresh_token.as_str()), ("2-1-1-abc", "RRR"));
        assert_eq!((ctx.datadome.as_str(), ctx.user_agent.as_str()), ("", ""));
        assert_eq!(super::login_in(&page("oauth_token=2-1-1-abc")).1.refresh_token, "");
    }

    /// A bookmark can't bring a login that lasts, so no page may promise one.
    #[test]
    fn the_pages_promise_one_day_only() {
        let (index, cb) = (super::index_html(), super::callback_html());
        for p in [&index, &cb] {
            assert!(p.contains("about a day") && p.contains("For a login that lasts") | p.contains("for a login that lasts"));
            assert!(!p.contains("renews it by itself") && !p.contains("stays signed in"));
        }
        assert!(index.contains("id=phone") && index.contains("id=desk") && index.contains("Connect noxx</a>"));
    }

    fn request(raw: String) -> super::Request {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        std::io::Write::write_all(&mut c, raw.as_bytes()).unwrap();
        super::read_request(&mut l.accept().unwrap().0).unwrap()
    }

    #[test]
    fn only_noxxs_own_page_can_hand_over_a_login() {
        let post = |host: &str, origin: &str| request(format!("POST /token?x=1 HTTP/1.1\r\nHost: {host}\r\n{origin}Content-Length: 3\r\n\r\nabc"));
        let r = post("127.0.0.1:47231", "Origin: http://127.0.0.1:47231\r\n");
        assert!(r.ours);
        assert_eq!((r.method.as_str(), r.path.as_str(), r.body.as_str()), ("POST", "/token", "abc"));
        assert!(!post("127.0.0.1:47231", "Origin: https://example.com\r\n").ours);
        assert!(!post("example.com:47231", "").ours);
    }

    #[test]
    fn a_new_sign_in_replaces_the_one_going_on() {
        let a = super::begin();
        let b = super::begin();
        assert!(!super::is_current(a) || a == b);
    }
}
