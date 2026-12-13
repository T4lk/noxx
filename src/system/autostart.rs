//! Start with Windows: the per-user Run value (Windows) or an XDG autostart entry (Linux).
//! `--tray` on that command line starts noxx hidden in the tray, with no window.

use std::io;
use std::path::{Path, PathBuf};

pub const TRAY_ARG: &str = "--tray";

/// True when the command line asks for a start in the tray.
pub fn wants_tray(args: &[String]) -> bool {
    args.iter().any(|a| a == TRAY_ARG || a == "-tray")
}

/// `"C:\path\noxx.exe" --tray`, or without the flag when the window should open.
pub fn command(exe: &Path, tray: bool) -> String {
    if tray { format!("\"{}\" {TRAY_ARG}", exe.display()) } else { format!("\"{}\"", exe.display()) }
}

/// The program a registered command starts.
fn exe_of(command: &str) -> Option<PathBuf> {
    let rest = command.trim().strip_prefix('"')?;
    Some(PathBuf::from(&rest[..rest.find('"')?]))
}

fn this_exe() -> io::Result<PathBuf> {
    // An AppImage runs from a mount that is gone once it exits: register the image itself.
    match std::env::var_os("APPIMAGE") {
        Some(p) if cfg!(target_os = "linux") => Ok(p.into()),
        _ => std::env::current_exe(),
    }
}

/// Registers this noxx to start at sign-in (`tray`: hidden in the tray), or removes that.
/// Does nothing in an isolated dev run.
pub fn set(enabled: bool, tray: bool) -> io::Result<()> {
    if !super::is_real() {
        return Ok(());
    }
    if enabled { platform::write(&command(&this_exe()?, tray)) } else { platform::remove() }
}

/// At startup: registers again when the setting is on but the registered program is gone
/// (noxx was moved) or the entry is missing. An entry that still works is left alone.
pub fn repair(enabled: bool, tray: bool) {
    if !enabled || !super::is_real() {
        return;
    }
    let works = platform::read().and_then(|c| exe_of(&c)).is_some_and(|p| p.exists());
    if !works {
        if let Err(e) = set(true, tray) {
            log::warn!("[system] autostart: {e}");
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::io;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};

    use super::super::win::{wide, win32_error};

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "noxx";

    pub fn write(command: &str) -> io::Result<()> {
        let (key, name, data) = (wide(RUN_KEY), wide(NAME), wide(command));
        let rc = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) };
        if rc == 0 { Ok(()) } else { Err(win32_error(rc)) }
    }

    pub fn remove() -> io::Result<()> {
        let (key, name) = (wide(RUN_KEY), wide(NAME));
        let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        if rc == 0 || rc == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(win32_error(rc)) }
    }

    pub fn read() -> Option<String> {
        let (key, name) = (wide(RUN_KEY), wide(NAME));
        let mut bytes: u32 = 0;
        let rc = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), &mut bytes) };
        if rc != 0 {
            return None;
        }
        let mut buf = vec![0u16; bytes as usize / 2 + 1];
        let mut bytes = (buf.len() * 2) as u32;
        let rc = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr().cast(), &mut bytes) };
        if rc != 0 {
            return None;
        }
        let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::io;
    use std::path::PathBuf;

    fn file() -> io::Result<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .ok_or_else(|| io::Error::other("no config folder"))?;
        Ok(base.join("autostart").join("noxx.desktop"))
    }

    pub fn write(command: &str) -> io::Result<()> {
        let path = file()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, format!("[Desktop Entry]\nType=Application\nName=noxx\nExec={command}\nX-GNOME-Autostart-enabled=true\n"))
    }

    pub fn remove() -> io::Result<()> {
        match std::fs::remove_file(file()?) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn read() -> Option<String> {
        let text = std::fs::read_to_string(file().ok()?).ok()?;
        text.lines().find_map(|l| l.strip_prefix("Exec=")).map(str::to_string)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use std::io;

    pub fn write(_: &str) -> io::Result<()> {
        Ok(())
    }
    pub fn remove() -> io::Result<()> {
        Ok(())
    }
    pub fn read() -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_and_flag() {
        let exe = Path::new(r"C:\Program Files\noxx\noxx.exe");
        assert_eq!(command(exe, true), r#""C:\Program Files\noxx\noxx.exe" --tray"#);
        assert_eq!(command(exe, false), r#""C:\Program Files\noxx\noxx.exe""#);
        assert_eq!(exe_of(&command(exe, true)).as_deref(), Some(exe));
        assert_eq!(exe_of(&command(exe, false)).as_deref(), Some(exe));
        assert_eq!(exe_of("noxx.exe"), None);
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(wants_tray(&args(&["noxx.exe", "--tray"])));
        assert!(!wants_tray(&args(&["noxx.exe"])));
    }
}
