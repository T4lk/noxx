//! The JSON files in the data folder. A save never leaves half a file, and a file that can't be
//! read (a power cut can leave one empty or full of zeros) isn't taken for "nothing saved yet":
//! the copy from the last start is used, and the damaged file is kept next to it.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Serialize;

fn beside(path: &Path, ext: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(ext);
    path.with_file_name(name)
}

/// Writes a file next to `path`, then puts it in its place.
pub fn save_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = beside(path, ".tmp");
    std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Saves `value`; a failure (full disk) keeps the old file and goes to the log.
pub fn save_json<T: Serialize>(path: &Path, value: &T) {
    let done = serde_json::to_vec(value).map_err(io::Error::other).and_then(|b| save_bytes(path, &b));
    if let Err(e) = done {
        log::warn!("couldn't save {}: {e}", path.display());
    }
}

/// What `path` holds; `None` when there is no such file.
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bak = beside(path, ".bak");
    let mut tries = 0;
    let read = loop {
        match std::fs::read(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            // A virus scanner or a backup program may hold it for a moment.
            Err(_) if tries < 5 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(40));
            }
            r => break r,
        }
    };
    let why = match read {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(v) => {
                if let Err(e) = save_bytes(&bak, &bytes) {
                    log::warn!("couldn't back up {}: {e}", path.display());
                }
                return Some(v);
            }
            Err(e) => e.to_string(),
        },
        Err(e) => e.to_string(),
    };
    // Out of the way of the next save, and there to be looked at.
    let _ = std::fs::rename(path, beside(path, ".damaged"));
    let old = std::fs::read(&bak).ok().and_then(|b| serde_json::from_slice(&b).ok());
    log::warn!("{} can't be read ({why}); {}", path.display(), if old.is_some() { "using the last good copy" } else { "there is no copy of it" });
    old
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("noxx-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_damaged_file_falls_back_to_the_last_good_copy() {
        for bad in [&b""[..], &[0u8; 64], b"[1,2"] {
            let dir = folder("bad");
            let f = dir.join("list.json");
            assert_eq!(load_json::<Vec<u32>>(&f), None);
            save_json(&f, &vec![1, 2, 3]);
            assert_eq!(load_json::<Vec<u32>>(&f), Some(vec![1, 2, 3]));
            std::fs::write(&f, bad).unwrap();
            assert_eq!(load_json::<Vec<u32>>(&f), Some(vec![1, 2, 3]));
            assert_eq!(std::fs::read(dir.join("list.json.damaged")).unwrap(), bad);
            // The next save works as usual.
            save_json(&f, &vec![4]);
            assert_eq!(load_json::<Vec<u32>>(&f), Some(vec![4]));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_failed_save_keeps_the_old_file() {
        let dir = folder("full");
        let f = dir.join("list.json");
        save_json(&f, &vec![1]);
        // The temp file can't be written, as on a full disk.
        std::fs::create_dir(dir.join("list.json.tmp")).unwrap();
        save_json(&f, &vec![2]);
        assert_eq!(std::fs::read(&f).unwrap(), b"[1]");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deleted_file_stays_deleted() {
        let dir = folder("gone");
        let f = dir.join("list.json");
        save_json(&f, &vec![1]);
        assert!(load_json::<Vec<u32>>(&f).is_some());
        std::fs::remove_file(&f).unwrap();
        assert_eq!(load_json::<Vec<u32>>(&f), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
