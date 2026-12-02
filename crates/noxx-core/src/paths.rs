//! Where noxx keeps its data. Same folders as the Tauri app, so an existing library,
//! login and cache keep working:
//!
//! 1. `NOXX_DATA_DIR` (dev / tests: never touch the real data folder),
//! 2. portable mode: a file named `portable` next to the exe keeps everything in `<exe dir>/data`,
//! 3. `%APPDATA%\dev.noxx.player`, `~/Library/Application Support/dev.noxx.player`, or
//!    `$XDG_DATA_HOME/dev.noxx.player` (`~/.local/share/dev.noxx.player`).

use std::path::PathBuf;

pub const IDENTIFIER: &str = "dev.noxx.player";

#[derive(Debug, Clone)]
pub struct Paths {
    /// Every JSON file, the caches and the logs live here.
    pub data_dir: PathBuf,
    /// True when the data folder sits next to the exe (portable mode).
    pub portable: bool,
    /// Default download folder: `<Music>/noxx` (or `<Downloads>/noxx` without a Music folder).
    pub default_download_dir: PathBuf,
}

impl Paths {
    /// The data folder the Tauri app used, with the env override and portable mode.
    pub fn detect() -> anyhow::Result<Paths> {
        if let Some(dir) = std::env::var_os("NOXX_DATA_DIR").filter(|v| !v.is_empty()) {
            return Ok(Paths::at(PathBuf::from(dir), false));
        }
        if let Some(dir) = portable_dir() {
            return Ok(Paths::at(dir, true));
        }
        let dir = early_data_dir().ok_or_else(|| anyhow::anyhow!("no home / app data folder"))?;
        Ok(Paths::at(dir, false))
    }

    /// Paths rooted at an explicit data folder (tests, tools).
    pub fn at(data_dir: PathBuf, portable: bool) -> Paths {
        Paths { data_dir, portable, default_download_dir: default_download_dir() }
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }
}

/// Portable mode: a file named `portable` next to the exe keeps every bit of app data
/// (library, login, settings) in a `data` folder beside it.
pub fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join("portable").is_file().then(|| dir.join("data"))
}

/// Tauri's `app_data_dir()`: %APPDATA% on Windows, $XDG_DATA_HOME (or ~/.local/share) on
/// Linux, ~/Library/Application Support on macOS, plus the app identifier.
pub fn early_data_dir() -> Option<PathBuf> {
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

/// Tauri's `audio_dir()` (else `download_dir()`) + `noxx`.
fn default_download_dir() -> PathBuf {
    dirs::audio_dir()
        .or_else(dirs::download_dir)
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("noxx")
}

#[cfg(test)]
mod tests {
    #[test]
    fn data_dir_ends_with_identifier() {
        if let Some(d) = super::early_data_dir() {
            assert!(d.ends_with(super::IDENTIFIER));
        }
    }
}
