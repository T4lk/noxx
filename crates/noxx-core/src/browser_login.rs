//! "Sign in with your browser": the way in when noxx can't open its own sign-in window
//! ([`crate::signin_window`]). A small loopback page bridges noxx and the browser.
//!
//! 1. noxx listens on 127.0.0.1:47231 and opens `http://127.0.0.1:47231/` in the default browser.
//! 2. That page links to soundcloud.com and offers a bookmark button ("Connect noxx").
//! 3. Clicked on soundcloud.com, the bookmark reads the login cookies and navigates to
//!    `/cb#v=<version>&t=<token>&r=<refresh token>`. The fragment never reaches any server; the
//!    /cb page POSTs it to `/token`.
//! 4. noxx checks the token with /me, saves the session, and the listener stops.
//!
//! Without the refresh token a login lasts a day. Bookmarks made by older noxx versions don't
//! send it, so an outdated bookmark or a login without it is never taken silently: the page
//! says so, shows the new button and asks before connecting for one day.
//!
//! The token only ever travels between the browser and this PC. The listener runs for at most
//! 10 minutes and only while a sign-in is in progress.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::AppHandle;

pub const PORT: u16 = 47231;
const LIFETIME: Duration = Duration::from_secs(600);

/// Raise this when the bookmark changes in a way that matters: older ones are then replaced
/// on the next sign-in. (Before versions: 0.)
const BOOKMARK_VERSION: u32 = 2;

/// The sign-in going on. Starting another one ends it, so "Reconnect" always works.
static CURRENT: AtomicU64 = AtomicU64::new(0);

pub(crate) fn begin() -> u64 {
    CURRENT.fetch_add(1, Ordering::SeqCst) + 1
}

pub(crate) fn is_current(id: u64) -> bool {
    CURRENT.load(Ordering::SeqCst) == id
}

fn bookmarklet() -> String {
    format!(
        "javascript:(()=>{{if(!/(^|\\.)soundcloud\\.com$/.test(location.hostname)){{alert('Open soundcloud.com first, then click this bookmark there.');return}}const c=n=>(document.cookie.match(new RegExp('(?:^|; )'+n+'=([^;]+)'))||[])[1]||'',t=c('oauth_token');if(!t){{alert('Sign in to SoundCloud first, then click this bookmark again.');return}}location.href='http://127.0.0.1:{PORT}/cb#'+new URLSearchParams({{v:{BOOKMARK_VERSION},t,r:c('oauth_refresh_token')}})}})()"
    )
}

/// The button to drag to the bookmarks bar.
fn button() -> String {
    format!(
        "<a class=btn href=\"{}\" onclick=\"alert('Drag me to your bookmarks bar first, then click the bookmark on soundcloud.com.');return false\">Connect noxx</a>",
        bookmarklet().replace('&', "&amp;").replace('"', "&quot;")
    )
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

fn index_html() -> String {
    page(&format!(
        "<h1>Connect SoundCloud to noxx</h1><ol>\
<li><b>Drag this button to your bookmarks bar</b> (Ctrl+Shift+B shows the bar):<br><br>{}</li>\
<li>Open a <b>private window</b> (Ctrl+Shift+N), go to <b>soundcloud.com/signin</b> and sign in there.</li>\
<li>On soundcloud.com, click the <b>Connect noxx</b> bookmark, then close the private window without signing out. noxx keeps that login and renews it by itself.</li></ol>\
<p><b>Is there an older bookmark called “Send login to noxx”?</b> Delete it. It only connects noxx for one day.</p>\
<p class=muted>Why private: noxx and the browser can't share one login's renewals. Signing in for noxx in a private window gives it a login of its own.</p>\
<p class=muted>Your login only goes to noxx on this PC (127.0.0.1). This page stops working after 10 minutes or once you're signed in.</p>",
        button()
    ))
}

/// Where the bookmark lands. An answer that starts with `old` or `short` (see [`Handover`])
/// shows what to do instead of connecting.
fn callback_html() -> String {
    let better = if crate::signin_window::available() {
        "For a login that lasts, go back to noxx, click <b>Connect</b> and choose <b>Open sign-in window</b>."
    } else {
        "Signing in again in a new private window may bring a login that lasts."
    };
    page(&format!(
        "<h1 id=t>Signing in…</h1><p id=m class=muted></p>\
<div id=old hidden><p>This bookmark was made by an older noxx. It leaves out the part of the login that noxx needs to stay connected, so you would have to reconnect every day.</p>\
<ol><li>Delete the old bookmark (right-click it, Delete).</li><li>Drag this new one to your bookmarks bar:<br><br>{}</li>\
<li>Go back to soundcloud.com and click <b>Connect noxx</b>.</li></ol></div>\
<div id=short hidden><p>SoundCloud didn't pass on the part of the login that keeps noxx connected. {better}</p></div>\
<p id=day hidden><button class=\"btn ghost\" onclick=\"send(1)\">Connect for one day only</button></p><script>\
const raw=location.hash.slice(1),tok=/^[a-z]+=/.test(raw)?raw:decodeURIComponent(raw);history.replaceState(null,'',location.pathname);\
const e=i=>document.getElementById(i),t=e('t'),m=e('m'),show=k=>['old','short','day'].forEach(i=>e(i).hidden=!(i==k||i=='day'&&k));\
function send(day){{show('');t.textContent='Signing in…';m.textContent='';\
fetch('/token'+(day?'?day=1':''),{{method:'POST',headers:{{'Content-Type':'text/plain'}},body:tok}}).then(r=>r.text().then(x=>[r.status,x])).then(([s,x])=>{{\
if(s==409){{show(x);t.textContent=x=='old'?'Replace your noxx bookmark':'This login only lasts one day';return}}\
t.textContent=s==200?'You are signed in':'That did not work';m.textContent=s==200?('Signed in as '+x+(day?'. noxx stays connected for about a day.':'. You can close this tab and go back to noxx.')):x;}})\
.catch(()=>{{t.textContent='noxx is not listening';m.textContent='Start the sign-in from noxx again.';}});}}\
if(tok)send(0);else{{t.textContent='No login found';m.textContent='Click the bookmark while you are on soundcloud.com and signed in.';}}</script>",
        button()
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

/// What the bookmark handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handover {
    /// Everything noxx needs to stay connected.
    Lasting,
    /// Only a day's login, because the bookmark is an old one.
    OldBookmark,
    /// Only a day's login, although the bookmark is current.
    OneDay,
}

/// What `/token` receives: `v=<version>&t=<token>&r=<refresh token>` from the current
/// bookmark, the same without `v` or the bare token from older ones.
fn parse_login(body: &str) -> (String, crate::soundcloud::BrowserContext, Handover) {
    let body = body.trim();
    let mut ctx = crate::soundcloud::BrowserContext::default();
    if !["t=", "v="].iter().any(|p| body.starts_with(p)) {
        return (clean_token(body), ctx, Handover::OldBookmark);
    }
    let mut token = String::new();
    let mut version = 0u32;
    for (k, v) in url::form_urlencoded::parse(body.as_bytes()) {
        match k.as_ref() {
            "v" => version = v.parse().unwrap_or(0),
            "t" => token = clean_token(&v),
            "r" => ctx.refresh_token = Some(clean_token(&v)).filter(|r| plausible(r)).unwrap_or_default(),
            _ => {}
        }
    }
    let kind = if !ctx.refresh_token.is_empty() {
        Handover::Lasting
    } else if version < BOOKMARK_VERSION {
        Handover::OldBookmark
    } else {
        Handover::OneDay
    };
    (token, ctx, kind)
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
    query: String,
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
            let (path, query) = first.next().map(|p| p.split_once('?').unwrap_or((p, "")))?;
            let (path, query) = (path.to_string(), query.to_string());
            let header = |name: &str| head.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim());
            let host = format!("127.0.0.1:{PORT}");
            let ours = header("host") == Some(host.as_str()) && header("origin").is_none_or(|o| o == format!("http://{host}"));
            let body = String::from_utf8_lossy(&buf[end + 4..(end + 4 + len).min(buf.len())]).to_string();
            return Some(Request { method, path, query, ours, body });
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
    let mine = begin();
    let listener = listen()?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    opener::open_browser(format!("http://127.0.0.1:{PORT}/")).map_err(|e| e.to_string())?;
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
                let (token, browser, kind) = parse_login(&req.body);
                if !plausible(&token) {
                    // Never log the token itself, only its shape.
                    crate::logging::line(&app.data_dir, "warn", &format!("browser sign-in: rejected login value ({})", shape(&req.body)));
                    respond(&mut sock, "400 Bad Request", "text/plain", "That doesn't look like a SoundCloud login. Make sure you're signed in on soundcloud.com, then click the bookmark again.");
                    continue;
                }
                let day = req.query == "day=1";
                let (what, code) = match kind {
                    Handover::Lasting => ("complete", None),
                    Handover::OldBookmark => ("no refresh token, outdated bookmark", Some("old")),
                    Handover::OneDay => ("no refresh token, current bookmark", Some("short")),
                };
                let asked = if code.is_some() && day { ", user chose to connect for one day" } else { "" };
                crate::logging::line(&app.data_dir, "info", &format!("browser sign-in: {what}{asked}"));
                if let Some(code) = code.filter(|_| !day) {
                    respond(&mut sock, "409 Conflict", "text/plain", code);
                    continue;
                }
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
        assert!(b.contains("oauth_refresh_token") && b.contains("v:2"));
        // Only the login, nothing about the browser.
        assert!(!b.contains("datadome") && !b.contains("userAgent"));
    }

    #[test]
    fn outdated_and_incomplete_logins_are_told_apart() {
        use super::{parse_login, Handover};
        let t = "2-312345-123456789-AbCdEfGhIjKlMn";
        // The first bookmarks: the bare token.
        let (tok, ctx, kind) = parse_login(t);
        assert_eq!((tok.as_str(), kind), (t, Handover::OldBookmark));
        assert_eq!(ctx, Default::default());
        // The one after: no version. Complete when it did bring the refresh token.
        let (tok, ctx, kind) = parse_login(&format!("t={t}&r=&dd=AbC&ua=Mozilla%2F5.0"));
        assert_eq!((tok.as_str(), kind), (t, Handover::OldBookmark));
        assert_eq!(ctx, Default::default());
        assert_eq!(parse_login(&format!("t={t}&r=AbCdEf12345&dd=x&ua=X")).2, Handover::Lasting);
        // The current one.
        let (tok, ctx, kind) = parse_login(&format!("v=2&t={t}&r=AbCdEf12345"));
        assert_eq!((tok.as_str(), ctx.refresh_token.as_str(), kind), (t, "AbCdEf12345", Handover::Lasting));
        assert_eq!(parse_login(&format!("v=2&t={t}&r=")).2, Handover::OneDay);
        // A value that can't be a token counts as missing.
        assert_eq!(parse_login(&format!("v=2&t={t}&r=a%20b")).2, Handover::OneDay);
    }

    #[test]
    fn the_page_offers_the_new_button_to_old_bookmarks() {
        let cb = super::callback_html();
        assert!(cb.contains("id=old hidden") && cb.contains("Connect noxx</a>") && cb.contains("javascript:"));
        assert!(cb.contains("Connect for one day only") && cb.contains("?day=1"));
        assert!(super::index_html().contains("Send login to noxx"));
    }

    fn request(raw: String) -> super::Request {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        std::io::Write::write_all(&mut c, raw.as_bytes()).unwrap();
        super::read_request(&mut l.accept().unwrap().0).unwrap()
    }

    #[test]
    fn only_noxxs_own_page_can_hand_over_a_login() {
        let post = |host: &str, origin: &str| request(format!("POST /token?day=1 HTTP/1.1\r\nHost: {host}\r\n{origin}Content-Length: 3\r\n\r\nabc"));
        let r = post("127.0.0.1:47231", "Origin: http://127.0.0.1:47231\r\n");
        assert!(r.ours);
        assert_eq!((r.method.as_str(), r.path.as_str(), r.query.as_str(), r.body.as_str()), ("POST", "/token", "day=1", "abc"));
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
