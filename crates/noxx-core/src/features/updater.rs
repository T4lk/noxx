//! Self-update check and download, against the same signed `latest.json` the Tauri app's
//! updater (tauri-plugin-updater) used. Installing is OS-specific and left to the app: `download`
//! verifies the minisign signature and returns the path of the downloaded installer / AppImage.
//! The portable zip and the .deb can't replace themselves, so they get `manual: true`.
//!
//! Commands (`core.call("updater.<cmd>")`):
//!   check    -> { available, version?, current, notes?, manual, url? }
//!   download -> { path, version }  ("update-progress" events { done, total })

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::AppHandle;

pub const ENDPOINT: &str = "https://github.com/T4lk/noxx/releases/latest/download/latest.json";
/// minisign public key from tauri.conf.json (base64 of the key file).
pub const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDk1RTE4MjhDQTMxNUFGRjgKUldUNHJ4V2pqSUxobGZGYzFWdFhySmw5TEVwVWZQOEZvK2dCOVErbDl2VkxQSTlkL0Y3WGlRYnMK";

/// Can this copy replace itself?
pub fn self_updatable() -> bool {
    if crate::paths::portable_dir().is_some() {
        return false;
    }
    if cfg!(target_os = "linux") {
        // Only the AppImage can; the .deb is updated by the package manager.
        return std::env::var_os("APPIMAGE").is_some();
    }
    true
}

#[derive(Debug, Clone, Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    platforms: std::collections::HashMap<String, PlatformEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct PlatformEntry {
    signature: String,
    url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub current: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// This copy can't update itself: offer the download page instead.
    pub manual: bool,
}

/// `{os}-{arch}` as tauri's updater names targets.
fn target() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        o => o,
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

/// "0.1.24" < "0.2.0"; a pre-release suffix is ignored.
pub fn newer(remote: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim().trim_start_matches('v').split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect()
    };
    let (a, b) = (parse(remote), parse(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(crate::soundcloud::USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(60))
        .build()
        .unwrap_or_default()
}

async fn manifest() -> Result<Manifest, String> {
    let res = http().get(ENDPOINT).send().await.map_err(|e| format!("update check failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("update server answered {}", res.status().as_u16()));
    }
    res.json().await.map_err(|e| format!("bad latest.json: {e}"))
}

fn entry<'a>(m: &'a Manifest) -> Option<&'a PlatformEntry> {
    let t = target();
    m.platforms.get(&t).or_else(|| {
        let mut keys: Vec<&String> = m.platforms.keys().filter(|k| k.starts_with(&format!("{t}-"))).collect();
        keys.sort();
        keys.first().and_then(|k| m.platforms.get(*k))
    })
}

pub async fn check(current: &str) -> Result<UpdateInfo, String> {
    Ok(offer(&manifest().await?, current))
}

/// What `current` is told about the published version.
fn offer(m: &Manifest, current: &str) -> UpdateInfo {
    let available = newer(&m.version, current);
    UpdateInfo {
        available,
        version: available.then(|| m.version.clone()),
        current: current.into(),
        notes: (available && !m.notes.is_empty()).then(|| m.notes.clone()),
        manual: !self_updatable() || entry(m).is_none(),
    }
}

/// Checks `data` against a tauri-updater signature (base64 of a minisign `.sig` file).
pub fn verify(data: &[u8], signature_b64: &str, pubkey_b64: &str) -> Result<(), String> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let key_text = String::from_utf8(b64.decode(pubkey_b64.trim()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let sig_text = String::from_utf8(b64.decode(signature_b64.trim()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let pk = minisign_verify::PublicKey::decode(&key_text).map_err(|e| format!("bad public key: {e}"))?;
    let sig = minisign_verify::Signature::decode(&sig_text).map_err(|e| format!("bad signature: {e}"))?;
    pk.verify(data, &sig, true).map_err(|e| format!("signature check failed: {e}"))
}

/// Downloads the update for this platform into `<data>/updates/`, verifies it, returns the path.
pub async fn download(app: &AppHandle, current: &str) -> Result<(PathBuf, String), String> {
    if !self_updatable() {
        return Err("This copy of noxx can't update itself; download the new version instead.".into());
    }
    let m = manifest().await?;
    if !newer(&m.version, current) {
        return Err("Already up to date".into());
    }
    let e = entry(&m).ok_or("No update for this platform.")?.clone();
    let mut res = http().get(&e.url).send().await.map_err(|e| format!("update download failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("update server answered {}", res.status().as_u16()));
    }
    let total = res.content_length();
    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    while let Some(chunk) = res.chunk().await.map_err(|e| format!("update download interrupted: {e}"))? {
        bytes.extend_from_slice(&chunk);
        app.events.emit(crate::CoreEvent::UpdateProgress { done: bytes.len() as u64, total });
    }
    verify(&bytes, &e.signature, PUBKEY)?;
    let name = url::Url::parse(&e.url)
        .ok()
        .and_then(|u| u.path_segments().and_then(|mut s| s.next_back().map(str::to_string)))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| format!("noxx-{}-update", m.version));
    let dir = app.data_dir.join("updates");
    let path = dir.join(name);
    let p = path.clone();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")))?;
        std::fs::write(&p, bytes)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    crate::logging::line(&app.data_dir, "info", &format!("downloaded update {current} -> {} to {}", m.version, path.display()));
    Ok((path, m.version))
}

pub async fn handle(app: &AppHandle, cmd: &str, _args: Value) -> super::Out {
    let current = app.version.as_str();
    match cmd {
        "check" => Ok(json!(check(current).await?)),
        "download" | "install" => {
            let (path, version) = download(app, current).await?;
            Ok(json!({ "path": path.to_string_lossy(), "version": version }))
        }
        _ => Err(format!("unknown updater command {cmd}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert!(newer("0.1.25", "0.1.24"));
        assert!(newer("0.2.0", "0.1.24"));
        assert!(!newer("0.1.24", "0.2.0-gpui"));
        assert!(!newer("0.2.0", "0.2.0-gpui"));
        assert!(newer("v1.0.0", "0.9.9"));
    }

    #[test]
    fn the_installed_version_is_not_offered_again() {
        let m = Manifest { version: "0.4.3".into(), notes: "news".into(), platforms: Default::default() };
        for current in ["0.4.3", "0.4.4", "v0.4.3", "1.0.0"] {
            let u = offer(&m, current);
            assert!(!u.available && u.version.is_none() && u.notes.is_none(), "{current}");
            assert_eq!(u.current, current);
        }
        let u = offer(&m, "0.4.2");
        assert!(u.available);
        assert_eq!(u.version.as_deref(), Some("0.4.3"));
    }

    #[test]
    fn public_key_decodes() {
        let b64 = base64::engine::general_purpose::STANDARD;
        let text = String::from_utf8(b64.decode(PUBKEY).unwrap()).unwrap();
        assert!(minisign_verify::PublicKey::decode(&text).is_ok());
        assert!(verify(b"x", "bm9wZQ==", PUBKEY).is_err());
    }
}
