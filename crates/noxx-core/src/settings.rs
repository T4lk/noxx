//! Backend settings (`settings.json`, same file and keys as the Tauri app) plus the
//! storage helpers of the old `system` module: cache size / clearing and memory usage.
//!
//! Window/tray/global-shortcut/mini-player/thumbbar/keep-awake code lived here in the Tauri
//! app; in the GPUI port that belongs to the app crate. The flags it needs stay here.
//! (`noGpu` was the webview's performance mode; it is kept only so the file round-trips.)

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

const SETTINGS_FILE: &str = "settings.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub tray_on_close: bool,
    pub media_keys: bool,
    pub multi_instance: bool,
    /// Performance mode of the webview app (unused by the GPUI app, kept for the file).
    pub no_gpu: bool,
}

impl Default for Settings {
    fn default() -> Self {
        // Linux: many bars (Hyprland, Sway...) have no tray, so closing really closes.
        Settings { tray_on_close: !cfg!(target_os = "linux"), media_keys: true, multi_instance: false, no_gpu: false }
    }
}

/// One key of `settings.json` (what `system.set {key, value}` took).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKey {
    TrayOnClose,
    MediaKeys,
    MultiInstance,
    NoGpu,
}

impl SettingKey {
    pub fn parse(key: &str) -> Option<SettingKey> {
        Some(match key {
            "trayOnClose" => SettingKey::TrayOnClose,
            "mediaKeys" => SettingKey::MediaKeys,
            "multiInstance" => SettingKey::MultiInstance,
            "noGpu" => SettingKey::NoGpu,
            _ => return None,
        })
    }
}

pub(crate) struct SettingsState {
    cur: Mutex<Settings>,
}

pub fn read_settings(dir: &Path) -> Settings {
    crate::store::load_json(&dir.join(SETTINGS_FILE)).unwrap_or_default()
}

/// Settings read before the core exists (single-instance has to be decided before the
/// window opens). Same folder as `Paths::detect()`.
pub fn early_settings() -> Settings {
    crate::Paths::detect().map(|p| read_settings(&p.data_dir)).unwrap_or_default()
}

impl SettingsState {
    pub(crate) fn load(dir: &Path) -> Self {
        SettingsState { cur: Mutex::new(read_settings(dir)) }
    }

    pub(crate) fn get(&self) -> Settings {
        self.cur.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn set(&self, dir: &Path, key: SettingKey, on: bool) -> Settings {
        let s = {
            let mut g = self.cur.lock().unwrap_or_else(|e| e.into_inner());
            match key {
                SettingKey::TrayOnClose => g.tray_on_close = on,
                SettingKey::MediaKeys => g.media_keys = on,
                SettingKey::MultiInstance => g.multi_instance = on,
                SettingKey::NoGpu => g.no_gpu = on,
            }
            g.clone()
        };
        if let Ok(b) = serde_json::to_vec_pretty(&s) {
            if let Err(e) = crate::store::save_bytes(&dir.join(SETTINGS_FILE), &b) {
                log::warn!("couldn't save {SETTINGS_FILE}: {e}");
            }
        }
        s
    }
}

// ------------------------------------------------------------------ cache

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct CacheSize {
    /// Lyrics cache and leftover partial downloads (the song cache has its own numbers).
    pub audio: u64,
}

fn dir_size(p: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(p) else { return 0 };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

fn audio_cache_dirs(data: &Path) -> Vec<PathBuf> {
    vec![data.join("dl-tmp"), data.join("lyrics")]
}

pub(crate) async fn cache_size(data: &Path) -> CacheSize {
    let dirs = audio_cache_dirs(data);
    tokio::task::spawn_blocking(move || CacheSize { audio: dirs.iter().map(|p| dir_size(p)).sum() }).await.unwrap_or_default()
}

/// Settings → Clear cache (Audio & Art): lyrics cache (memory + disk), stream links,
/// client_id, leftover partial downloads.
pub(crate) async fn clear_cache(app: &crate::AppHandle) -> CacheSize {
    let _ = crate::features::lyrics::handle(app, "clear_cache", serde_json::Value::Null).await;
    app.sc.clear_caches().await;
    let tmp = app.data_dir.join("dl-tmp");
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(rd) = std::fs::read_dir(&tmp) {
            for e in rd.flatten() {
                let _ = std::fs::remove_file(e.path()); // in-use .part files just stay
            }
        }
    })
    .await;
    cache_size(&app.data_dir).await
}

// ------------------------------------------------------------------ memory

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct MemoryUsage {
    /// noxx plus every process under it (yt-dlp...), bytes.
    pub total: u64,
    /// noxx alone.
    pub app: u64,
    pub processes: usize,
}

pub fn memory_usage() -> MemoryUsage {
    mem::usage()
}

/// Private working set (what Task Manager's Memory column shows) of noxx and
/// every process under it.
#[cfg(windows)]
mod mem {
    use std::collections::HashMap;
    use std::ffi::c_void;

    #[repr(C)]
    struct ProcessEntry32W {
        size: u32,
        usage: u32,
        pid: u32,
        heap_id: usize,
        module_id: u32,
        threads: u32,
        parent: u32,
        pri_base: i32,
        flags: u32,
        exe: [u16; 260],
    }

    /// PROCESS_MEMORY_COUNTERS_EX2.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
        private_usage: usize,
        private_working_set: usize,
        shared_commit: u64,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        fn Process32FirstW(snap: *mut c_void, e: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snap: *mut c_void, e: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(h: *mut c_void) -> i32;
        fn K32GetProcessMemoryInfo(h: *mut c_void, c: *mut Counters, cb: u32) -> i32;
    }

    const TH32CS_SNAPPROCESS: u32 = 2;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const INVALID: *mut c_void = -1isize as *mut c_void;

    /// (pid, exe) of this process and all its descendants.
    fn tree() -> Vec<(u32, String)> {
        let me = std::process::id();
        let mut kids: HashMap<u32, Vec<(u32, String)>> = HashMap::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if !snap.is_null() && snap != INVALID {
                let mut e: ProcessEntry32W = std::mem::zeroed();
                e.size = std::mem::size_of::<ProcessEntry32W>() as u32;
                let mut ok = Process32FirstW(snap, &mut e);
                while ok != 0 {
                    let n = e.exe.iter().position(|&c| c == 0).unwrap_or(e.exe.len());
                    // Idle/System list themselves as parents; skip those loops.
                    if e.pid != e.parent && e.pid > 4 {
                        kids.entry(e.parent).or_default().push((e.pid, String::from_utf16_lossy(&e.exe[..n])));
                    }
                    ok = Process32NextW(snap, &mut e);
                }
                CloseHandle(snap);
            }
        }
        let mut out = vec![(me, "noxx.exe".to_string())];
        let mut i = 0;
        while i < out.len() && out.len() < 256 {
            if let Some(k) = kids.remove(&out[i].0) {
                out.extend(k);
            }
            i += 1;
        }
        out
    }

    fn private_ws(pid: u32) -> u64 {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return 0;
            }
            let mut c = Counters::default();
            let full = std::mem::size_of::<Counters>() as u32;
            c.cb = full;
            let v = if K32GetProcessMemoryInfo(h, &mut c, full) != 0 {
                c.private_working_set as u64
            } else {
                // Before Windows 10 1809 there's no private working set; use the plain one.
                let base = (8 + 8 * std::mem::size_of::<usize>()) as u32; // PROCESS_MEMORY_COUNTERS
                c = Counters { cb: base, ..Default::default() };
                if K32GetProcessMemoryInfo(h, &mut c, base) != 0 { c.working_set as u64 } else { 0 }
            };
            CloseHandle(h);
            v
        }
    }

    pub fn usage() -> super::MemoryUsage {
        let (mut app, mut other, mut n) = (0u64, 0u64, 0usize);
        for (pid, _exe) in tree() {
            let b = private_ws(pid);
            if pid == std::process::id() { app += b } else { other += b }
            n += 1;
        }
        super::MemoryUsage { total: app + other, app, processes: n }
    }
}

/// Linux: proportional set size (Pss, shared pages split fairly) of noxx and its WebKit
/// child processes, from /proc.
#[cfg(target_os = "linux")]
mod mem {
    fn pss(pid: u32) -> u64 {
        std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
            .ok()
            .and_then(|s| s.lines().find(|l| l.starts_with("Pss:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()))
            .map(|kb| kb * 1024)
            .unwrap_or(0)
    }
    fn parent(pid: u32) -> Option<u32> {
        let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        s.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
    }
    pub fn usage() -> super::MemoryUsage {
        let me = std::process::id();
        let mut tree = vec![me];
        let pids: Vec<u32> = std::fs::read_dir("/proc")
            .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect())
            .unwrap_or_default();
        // children, grandchildren... (yt-dlp and other helpers)
        let mut grew = true;
        while grew {
            grew = false;
            for &p in &pids {
                if !tree.contains(&p) && parent(p).is_some_and(|pp| tree.contains(&pp)) {
                    tree.push(p);
                    grew = true;
                }
            }
        }
        let app = pss(me);
        let other: u64 = tree.iter().skip(1).map(|&p| pss(p)).sum();
        super::MemoryUsage { total: app + other, app, processes: tree.len() }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod mem {
    pub fn usage() -> super::MemoryUsage {
        super::MemoryUsage { total: 0, app: 0, processes: 1 }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_settings_defaults() {
        let s: Settings = serde_json::from_str("{\"mediaKeys\":false}").unwrap();
        assert!(s.tray_on_close == !cfg!(target_os = "linux") && !s.media_keys && !s.multi_instance);
        assert_eq!(SettingKey::parse("trayOnClose"), Some(SettingKey::TrayOnClose));
        assert_eq!(SettingKey::parse("nope"), None);
    }

    #[test]
    fn system_memory_counts_self() {
        let m = mem::usage();
        assert!(m.processes >= 1);
        if cfg!(windows) {
            assert!(m.total > 0);
            // A child process is counted too.
            let mut c = std::process::Command::new("cmd").args(["/c", "ping -n 5 127.0.0.1 >nul"]).spawn().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            let m2 = mem::usage();
            let _ = c.kill();
            assert!(m2.processes > m.processes, "{m2:?}");
        }
    }
}
