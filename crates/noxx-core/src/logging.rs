//! About / diagnostics: app info, the log file and opening the logs folder.
//!
//! `line()` appends to `<data>/logs/noxx.log` (same file as the Tauri app); the file is
//! started fresh when it grows past 2 MB (the previous one is kept as `noxx.old.log`).
//! `boot_log()` writes the startup trace `<data>/logs/startup.log` (rotates at 256 KB).
//! `install_logger()` routes the `log` crate there too.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

const MAX_LOG: u64 = 2 * 1024 * 1024;
const MAX_BOOT_LOG: u64 = 256 * 1024;
static LOCK: Mutex<()> = Mutex::new(());

pub const APP_NAME: &str = "noxx";

fn log_dir(data: &Path) -> PathBuf {
    data.join("logs")
}

pub fn log_file(data: &Path) -> PathBuf {
    log_dir(data).join("noxx.log")
}

/// Append one line to the log file (also echoed to stderr).
pub fn line(data: &Path, level: &str, message: &str) {
    eprintln!("[{level}] {message}");
    write_line(data, level, message);
}

/// Append one line to the log file only.
pub fn write_line(data: &Path, level: &str, message: &str) {
    let _g = LOCK.lock();
    let path = log_file(data);
    let _ = std::fs::create_dir_all(log_dir(data));
    if std::fs::metadata(&path).map(|m| m.len() > MAX_LOG).unwrap_or(false) {
        let _ = std::fs::rename(&path, log_dir(data).join("noxx.old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{ts} [{level}] {message}");
    }
}

/// Startup trace in `<data>/logs/startup.log`, written straight to disk. If a launch ever
/// stalls, the last line shows where.
pub fn boot_log(data: &Path, step: &str) {
    let dir = log_dir(data);
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("startup.log");
    if std::fs::metadata(&path).map(|m| m.len() > MAX_BOOT_LOG).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = writeln!(f, "{t} pid {} {step}", std::process::id());
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub data_dir: String,
    pub log_file: String,
}

pub fn info(data: &Path, version: &str) -> AppInfo {
    AppInfo {
        name: APP_NAME.into(),
        version: version.into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        data_dir: data.to_string_lossy().into_owned(),
        log_file: log_file(data).to_string_lossy().into_owned(),
    }
}

/// The last `n` lines of the log file (for "Copy diagnostics").
pub fn tail(data: &Path, n: usize) -> String {
    let text = std::fs::read_to_string(log_file(data)).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// The end of the log for sending to someone: at most `lines` lines and `max_bytes` bytes,
/// without anything private (see [`redact`]).
pub fn shareable(data: &Path, lines: usize, max_bytes: usize) -> String {
    let text = redact(&tail(data, lines));
    let mut from = text.len().saturating_sub(max_bytes);
    if from > 0 {
        // Whole lines only.
        while !text.is_char_boundary(from) {
            from += 1;
        }
        from = text[from..].find('\n').map_or(text.len(), |i| from + i + 1);
    }
    text[from..].trim().to_string()
}

/// `text` without logins and other private parts. The log isn't meant to hold any, but an error
/// of a library can carry a whole link. Links keep only their host (paths and queries of stream
/// links are signed, and hold the listener's address); cookies, tokens, keys, e-mail addresses
/// and long random-looking words are hidden.
pub fn redact(text: &str) -> String {
    use regex::{Captures, Regex};
    static RULES: OnceLock<[Regex; 6]> = OnceLock::new();
    let [link, header, bearer, pair, mail, word] = RULES.get_or_init(|| {
        [
            r#"(?i)\b([a-z][a-z0-9+.-]*)://[^\s"'<>]+"#,
            r#"(?im)\b((?:set-)?cookie|(?:proxy-)?authorization)\b["']?[^\S\n]*[=:].*$"#,
            r"(?i)\b(bearer|oauth)\s+[\w.~+/=-]{8,}",
            r#"(?i)\b([\w-]*(?:token|secret|password|sp_dc|sp_key|client_id|api_?key|signature|session_?id|code_verifier|datadome)[\w-]*|sig|code)(["']?\s*=\s*|["']\s*:\s*|\s*:\s+)["']?[^\s"',;&)]+"#,
            r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+",
            r"\beyJ[\w-]+(?:\.[\w-]+)*|\b\d-\d{3,}-\d+-[\w-]+|[\w+=-]{32,}",
        ]
        .map(|r| Regex::new(r).expect("a valid rule"))
    });
    let t = link.replace_all(text, |c: &Captures| {
        let rest = &c[0][c[1].len() + 3..];
        let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
        format!("{}://{}/…", &c[1], host.rsplit('@').next().unwrap_or_default())
    });
    let t = header.replace_all(&t, "$1: [hidden]");
    let t = bearer.replace_all(&t, "$1 [hidden]");
    let t = pair.replace_all(&t, |c: &Captures| {
        // "exit code: 1" is no secret; an OAuth answer's `code=…` is.
        let number = c[0].rsplit([' ', '=', ':']).next().is_some_and(|v| v.len() < 6 && v.bytes().all(|b| b.is_ascii_digit()));
        if number { c[0].to_string() } else { format!("{}=[hidden]", &c[1]) }
    });
    let t = mail.replace_all(&t, "[email]");
    word.replace_all(&t, |c: &Captures| {
        let has = |f: fn(&u8) -> bool| c[0].as_bytes().iter().any(|b| f(b));
        if has(u8::is_ascii_digit) && has(u8::is_ascii_alphabetic) { "[hidden]".to_string() } else { c[0].to_string() }
    })
    .into_owned()
}

pub fn open_logs(data: &Path) -> anyhow::Result<()> {
    let dir = log_dir(data);
    std::fs::create_dir_all(&dir)?;
    opener::open(&dir)?;
    Ok(())
}

struct FileLogger {
    data: PathBuf,
    level: log::LevelFilter,
}

impl log::Log for FileLogger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= self.level
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            let level = r.level().as_str().to_ascii_lowercase();
            line(&self.data, &level, &format!("{}: {}", r.target(), r.args()));
        }
    }
    fn flush(&self) {}
}

/// Routes the `log` crate (info and up) to `noxx.log`. Optional: the app may install its own
/// logger instead. Returns false when a logger was already set.
pub fn install_logger(data: &Path) -> bool {
    static SET: OnceLock<()> = OnceLock::new();
    if SET.get().is_some() {
        return false;
    }
    let logger = Box::new(FileLogger { data: data.to_path_buf(), level: log::LevelFilter::Info });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        let _ = SET.set(());
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made-up secrets in the shapes the services use.
    #[test]
    fn a_shared_log_has_no_logins() {
        let secrets = [
            "2-312345-123456789-AbCdEfGhIjKlMn",
            "AQDx9_zQ-1yKp0sVbN3mWq7RtEu5LhGf2JcXa8",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NSJ9.c2lnbmF0dXJlMTIz",
            "s3cr3tValue",
            "203.0.113.7",
            "someone@example.com",
        ];
        let [sc, sp, jwt, short, ip, mail] = secrets;
        let log = [
            format!("1 [warn] noxx: open 5: error sending request for url (https://api-v2.soundcloud.com/me?oauth_token={sc}&client_id={short})"),
            format!("2 [warn] noxx: https://rr3.googlevideo.com/videoplayback?ip={ip}&sig={short} answered 403"),
            format!("3 [warn] x: https://cf-hls-media.sndcdn.com/media/{sp}/0/1.mp3"),
            format!("4 [warn] x: Cookie: a=1; oauth_token={sc}; sp_dc={sp}"),
            format!("5 [warn] x: Authorization: OAuth {sc}"),
            format!("6 [warn] x: sent OAuth {sc} and bearer {jwt}"),
            format!("7 [warn] x: {{\"access_token\":\"{short}\",\"refresh_token\": \"{short}\"}}"),
            format!("8 [warn] x: refresh_token={short}; sp_dc={short}"),
            format!("9 [info] x: noxx://callback?code={short}"),
            format!("10 [info] x: {mail} {sc} {sp} {jwt}"),
            format!("11 [info] x: https://user:{short}@example.com/x?code={short}"),
            format!("12 [info] x: BrowserContext {{ refresh_token: \"{short}\", client_secret: {short} }}"),
            format!("13 [warn] x: {{\"cookie\": \"sp_dc={sp}; b={short}\"}}"),
        ]
        .join("\n");
        let out = redact(&log);
        for s in secrets {
            assert!(!out.contains(s), "{s} in\n{out}");
        }
        assert_eq!(out.lines().count(), 13, "nothing swallows the next line");
        for keep in ["https://api-v2.soundcloud.com/…", "https://rr3.googlevideo.com/… answered 403", "https://example.com/…"] {
            assert!(out.contains(keep), "{keep} in\n{out}");
        }
    }

    #[test]
    fn ordinary_lines_stay_readable() {
        for l in [
            "1765000000 [info] noxx: noxx 0.4.3 starting (android aarch64)",
            "[info] noxx_android::media: media session: Pause",
            "[info] soundcloud login: renewed (same refresh token)",
            "[info] in-app sign-in: refresh token present",
            "[error] noxx: panic on thread 'gpui-main' at crates/noxx-core/src/features/youtube.rs:867:9: boom",
            "[warn] x: yt-dlp exited with exit code: 1",
            "[warn] track 12: unsupported or unreadable audio: end of stream",
        ] {
            assert_eq!(redact(l), l);
        }
    }

    #[test]
    fn the_shared_part_is_the_end_in_whole_lines() {
        let dir = std::env::temp_dir().join(format!("noxx-share-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(shareable(&dir, 10, 1000), "", "no log yet");
        for i in 0..50 {
            write_line(&dir, "info", &format!("línea {i} token=abc{i}"));
        }
        let all = shareable(&dir, 10, 100_000);
        assert_eq!(all.lines().count(), 10);
        assert!(all.ends_with("línea 49 token=[hidden]"), "{all}");
        let cut = shareable(&dir, 10, 120);
        assert!(cut.len() <= 120 && all.ends_with(&cut) && !cut.is_empty());
        assert!(all.lines().any(|l| Some(l) == cut.lines().next()), "{cut}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
