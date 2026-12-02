//! Folders and the early `settings.json` the system pieces need before `noxx-core` is up.
//! Same places as the Tauri app (`features/system.rs` `early_data_dir`, lib.rs `portable_dir`),
//! so an existing install keeps its files. noxx-core will own the data dir later; these stay
//! for the decisions that happen before the app exists (single instance, window size).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Tauri bundle identifier: the data folder name.
pub const IDENTIFIER: &str = "dev.noxx.player";
const SETTINGS_FILE: &str = "settings.json";

/// `<exe dir>/data` when a `portable` file sits next to the executable.
pub fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join("portable").is_file().then(|| dir.join("data"))
}

/// `NOXX_DATA_DIR`, else the portable folder, else `%APPDATA%\dev.noxx.player` /
/// `$XDG_DATA_HOME/dev.noxx.player` (`~/.local/share/...`) /
/// `~/Library/Application Support/dev.noxx.player`.
pub fn data_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("NOXX_DATA_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(d));
    }
    if let Some(d) = portable_dir() {
        return Some(d);
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.map(|b| b.join(IDENTIFIER))
}

/// Tauri's `app_config_dir()`, where tauri-plugin-window-state kept `.window-state.json`:
/// `%APPDATA%\dev.noxx.player` on Windows (same as the data dir), `$XDG_CONFIG_HOME`
/// (`~/.config`) on Linux. `NOXX_DATA_DIR` and portable mode use the data dir.
pub fn config_dir() -> Option<PathBuf> {
    if std::env::var_os("NOXX_DATA_DIR").is_some_and(|v| !v.is_empty()) || portable_dir().is_some() {
        return data_dir();
    }
    if cfg!(target_os = "linux") {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join(IDENTIFIER))
    } else {
        data_dir()
    }
}

/// `settings.json` of the Tauri app (system.rs `Settings`): the flags the OS layer needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SystemSettings {
    /// Closing the window hides it to the tray.
    pub tray_on_close: bool,
    /// OS media controls / media keys.
    pub media_keys: bool,
    /// Allow several copies (off: a second launch hands over to the first).
    pub multi_instance: bool,
    /// Tauri "Performance mode" (webview without GPU). Kept so the file round-trips.
    pub no_gpu: bool,
}

impl Default for SystemSettings {
    fn default() -> Self {
        // Linux: many bars (Hyprland, Sway...) have no tray, so closing really closes.
        Self { tray_on_close: !cfg!(target_os = "linux"), media_keys: true, multi_instance: false, no_gpu: false }
    }
}

impl SystemSettings {
    /// Reads `<dir>/settings.json`; defaults when missing or unreadable.
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join(SETTINGS_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Writes `<dir>/settings.json`, keeping keys this struct does not know.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let path = dir.join(SETTINGS_FILE);
        let mut obj = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&b).ok())
            .unwrap_or_default();
        if let serde_json::Value::Object(mine) = serde_json::to_value(self).map_err(std::io::Error::other)? {
            obj.extend(mine);
        }
        std::fs::create_dir_all(dir)?;
        write_atomic(&path, &serde_json::to_vec_pretty(&obj).map_err(std::io::Error::other)?)
    }
}

/// Settings → Advanced → "Allow multiple instances", read before the app starts (the single
/// instance is decided there). The GPUI app keeps it in `gpui-prefs.json` (`multi_instance`);
/// an install that never saved those falls back to the Tauri `settings.json`.
pub fn early_multi_instance() -> bool {
    data_dir().map(|d| multi_instance_in(&d)).unwrap_or(false)
}

fn multi_instance_in(dir: &Path) -> bool {
    let gpui = std::fs::read(dir.join("gpui-prefs.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("multi_instance").and_then(|m| m.as_bool()));
    gpui.unwrap_or_else(|| SystemSettings::load(dir).multi_instance)
}

/// Write to a temp file next to `path`, then rename over it.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_instance_flag() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!multi_instance_in(dir.path()));
        std::fs::write(dir.path().join("settings.json"), r#"{"multiInstance":true}"#).unwrap();
        assert!(multi_instance_in(dir.path()), "Tauri settings when there are no GPUI prefs");
        std::fs::write(dir.path().join("gpui-prefs.json"), r#"{"multi_instance":false,"ui_scale":100.0}"#).unwrap();
        assert!(!multi_instance_in(dir.path()), "GPUI prefs win");
    }

    #[test]
    fn settings_defaults_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(SystemSettings::load(dir.path()), SystemSettings::default());
        std::fs::write(dir.path().join("settings.json"), r#"{"mediaKeys":false,"other":1}"#).unwrap();
        let mut s = SystemSettings::load(dir.path());
        assert!(!s.media_keys && !s.multi_instance);
        s.multi_instance = true;
        s.save(dir.path()).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.path().join("settings.json")).unwrap()).unwrap();
        assert_eq!(raw["other"], 1, "unknown keys survive");
        assert_eq!(raw["multiInstance"], true);
        assert_eq!(SystemSettings::load(dir.path()), s);
    }
}
