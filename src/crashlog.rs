//! noxx's log file and crash reports, kept in `<data dir>/logs`.
//!
//! The `log` crate goes to `noxx.log` through noxx-core's logger (the same file the core
//! writes, so there is one writer and one rotation), and to stderr for terminal runs.
//! A panic writes `crash-<time>.log` with the message, place and backtrace. Native crashes
//! (access violations) can't be caught here, but the log up to that point stays on disk.

use std::fs;
use std::path::{Path, PathBuf};

/// How many crash reports to keep.
const KEEP_CRASHES: usize = 10;

pub fn logs_dir() -> Option<PathBuf> {
    crate::system::paths::data_dir().map(|d| d.join("logs"))
}

/// Starts logging and installs the panic hook.
pub fn init() {
    let data = crate::system::paths::data_dir();
    // Android: noxx-android already sent `log` to logcat.
    let filed = cfg!(target_os = "android") || data.as_deref().is_some_and(noxx_core::logging::install_logger);
    if !filed {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    }
    log::info!("noxx {} starting ({} {})", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);

    let dir = logs_dir();
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        let msg = panic_message(info.payload());
        let place = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_else(|| "unknown".into());
        let trace = std::backtrace::Backtrace::force_capture();
        log::error!("panic on thread '{name}' at {place}: {msg}");
        if let Some(d) = dir.as_deref().filter(|d| fs::create_dir_all(d).is_ok()) {
            let now = chrono::Local::now();
            let report = format!(
                "noxx {} crash report\ntime: {}\nos: {} {}\nthread: {name}\nat: {place}\n\n{msg}\n\nbacktrace:\n{trace}\n",
                env!("CARGO_PKG_VERSION"),
                now.format("%Y-%m-%d %H:%M:%S %z"),
                std::env::consts::OS,
                std::env::consts::ARCH,
            );
            let path = d.join(format!("crash-{}.log", now.format("%Y%m%d-%H%M%S")));
            if fs::write(&path, report).is_ok() {
                prune_crashes(d, KEEP_CRASHES);
            }
        }
        default(info);
    }));
}

fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic with a non-text payload".into())
}

/// Deletes the oldest `crash-*.log` files past the newest `keep`.
/// The names sort by time, so name order is age order.
pub fn prune_crashes(dir: &Path, keep: usize) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut crashes: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("crash-") && n.ends_with(".log")))
        .collect();
    crashes.sort();
    let extra = crashes.len().saturating_sub(keep);
    for p in &crashes[..extra] {
        let _ = fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_keeps_newest_crashes_only() {
        let dir = std::env::temp_dir().join(format!("noxx-crash-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for i in 0..5 {
            fs::write(dir.join(format!("crash-2026120{i}-120000.log")), "x").unwrap();
        }
        fs::write(dir.join("noxx.log"), "keep me").unwrap();
        prune_crashes(&dir, 2);
        let mut left: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["crash-20261203-120000.log", "crash-20261204-120000.log", "noxx.log"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn panic_message_reads_str_and_string() {
        let a: Box<dyn std::any::Any + Send> = Box::new("boom");
        let b: Box<dyn std::any::Any + Send> = Box::new(String::from("bang"));
        assert_eq!(panic_message(a.as_ref()), "boom");
        assert_eq!(panic_message(b.as_ref()), "bang");
    }
}
