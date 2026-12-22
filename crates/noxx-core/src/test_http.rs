//! A tiny local HTTP server for tests of SoundCloud's answers.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub struct Req {
    /// "PUT /users/1/track_likes/5" (no query).
    pub what: String,
    pub auth: String,
    pub body: String,
}

/// Status, extra header lines, body.
pub type Answer = (u16, &'static str, String);

pub struct Mock {
    pub base: String,
    pub seen: Arc<Mutex<Vec<String>>>,
}

impl Mock {
    pub fn start(f: impl Fn(&Req) -> Answer + Send + Sync + 'static) -> Mock {
        Self::on(TcpListener::bind("127.0.0.1:0").unwrap(), f)
    }

    pub fn on(l: TcpListener, f: impl Fn(&Req) -> Answer + Send + Sync + 'static) -> Mock {
        let base = format!("http://{}", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, f) = (seen.clone(), Arc::new(f));
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (log, f) = (log.clone(), f.clone());
                std::thread::spawn(move || {
                    let _ = serve(s, &log, &*f);
                });
            }
        });
        Mock { base, seen }
    }

    pub fn count(&self, what: &str) -> usize {
        self.seen.lock().unwrap().iter().filter(|s| s.starts_with(what)).count()
    }
}

fn serve(mut s: TcpStream, log: &Mutex<Vec<String>>, f: &dyn Fn(&Req) -> Answer) -> Option<()> {
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
    let end = loop {
        let n = s.read(&mut chunk).ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let header = |n: &str| head.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
    let len: usize = header("content-length").parse().unwrap_or(0);
    while buf.len() < end + 4 + len {
        let n = s.read(&mut chunk).ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
    }
    let mut first = head.split_whitespace();
    let (method, target) = (first.next()?, first.next()?);
    let req = Req {
        what: format!("{method} {}", target.split('?').next()?),
        auth: header("authorization"),
        body: String::from_utf8_lossy(&buf[end + 4..]).to_string(),
    };
    log.lock().unwrap().push(req.what.clone());
    let (status, extra, body) = f(&req);
    write!(s, "HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).ok()
}

/// A fresh folder, deleted at the end of the test.
pub struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new(name: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("noxx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A JWT-shaped access token (unsigned) that expires `secs` from now.
pub fn jwt(name: &str, secs: i64) -> String {
    use base64::Engine as _;
    let exp = crate::soundcloud::now_secs() as i64 + secs;
    let b = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!(r#"{{"client_id":"web","exp":{exp},"jti":"{name}"}}"#));
    format!("h.{b}.s")
}

pub fn session(token: &str, refresh: &str) -> crate::soundcloud::Session {
    serde_json::from_value(serde_json::json!({ "oauth_token": token, "user_id": "1", "username": "u", "avatar": "", "refresh_token": refresh })).unwrap()
}
