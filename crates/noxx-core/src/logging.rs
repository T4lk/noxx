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
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn log_dir(data: &Path) -> PathBuf {
    data.join("logs")
}

pub fn log_file(data: &Path) -> PathBuf {
    log_dir(data).join("noxx.log")
}

/// Append one line to the log file (also echoed to stderr).
pub fn line(data: &Path, level: &str, message: &str) {
    eprintln!("[{level}] {message}");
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

pub fn info(data: &Path) -> AppInfo {
    AppInfo {
        name: APP_NAME.into(),
        version: VERSION.into(),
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
