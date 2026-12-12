//! File dialogs via `rfd` (replaces tauri-plugin-dialog) and opening links / files / folders
//! via `opener` (replaces tauri-plugin-opener).
//!
//! The dialogs are async and runtime-agnostic: await them inside `cx.spawn`. On Linux they go
//! through the XDG desktop portal (no gtk); on Windows they run on their own thread. Pass the
//! GPUI window as `parent` so the dialog is modal to it.

use std::path::{Path, PathBuf};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

/// Audio files My files accepts (ui/features/localfiles.js `EXTS`).
pub const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "flac", "ogg", "opus", "wav"];
/// Banner / background images and videos (ui/features/themes.js).
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "avif", "bmp"];
pub const MEDIA_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "mp4", "webm"];

type Parent<'a> = Option<&'a (dyn ParentWindow + 'a)>;

/// Anything that can parent a dialog (a GPUI `Window` does).
pub trait ParentWindow: HasWindowHandle + HasDisplayHandle {}
impl<T: HasWindowHandle + HasDisplayHandle + ?Sized> ParentWindow for T {}

/// The platform's in-app sign-in page (Android: a WebView over the app, see
/// `noxx_core::platform`), run on a thread of its own and awaited from the UI. `None` where
/// there is none (the desktop), so callers fall back to their pasted-value flow.
pub fn web_login(
    url: &'static str,
    cookie_urls: &'static [&'static str],
    cookie: &'static str,
) -> Option<impl Future<Output = Result<noxx_core::platform::WebLogin, String>> + 'static> {
    if !noxx_core::platform::has_web_login() {
        return None;
    }
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::Builder::new()
        .name("noxx-web-login".into())
        .spawn(move || {
            let req = noxx_core::platform::WebLoginRequest { url, cookie_urls, cookie, desktop: false, hand_off: &[] };
            let r = match noxx_core::platform::web_login(&req) {
                Some(r) => r.map_err(|e| e.to_string()),
                None => Err("No sign-in page on this device.".into()),
            };
            let _ = tx.send(r);
        })
        .ok()?;
    Some(async move { rx.await.unwrap_or_else(|_| Err("The sign-in page closed unexpectedly.".into())) })
}

#[cfg(not(target_os = "android"))]
pub use desktop::*;
#[cfg(target_os = "android")]
pub use android::*;

#[cfg(not(target_os = "android"))]
mod desktop {
    use super::*;
    use rfd::AsyncFileDialog;

    fn dialog(title: &str, parent: Parent) -> AsyncFileDialog {
        let d = AsyncFileDialog::new().set_title(title);
        match parent {
            Some(p) => d.set_parent(p),
            None => d,
        }
    }

    fn paths(v: Option<Vec<rfd::FileHandle>>) -> Vec<PathBuf> {
        v.unwrap_or_default().into_iter().map(|h| h.path().to_path_buf()).collect()
    }

    /// "Add files to My files": several audio files. Empty when cancelled.
    pub fn pick_audio_files(parent: Parent) -> impl Future<Output = Vec<PathBuf>> + 'static {
        let f = dialog("Add files to My files", parent).add_filter("Audio", AUDIO_EXTENSIONS).pick_files();
        async move { paths(f.await) }
    }

    /// "Add folders to My files": several folders.
    pub fn pick_folders(title: &str, parent: Parent) -> impl Future<Output = Vec<PathBuf>> + 'static {
        let f = dialog(title, parent).pick_folders();
        async move { paths(f.await) }
    }

    /// One folder (download folder), starting in `start` when given.
    pub fn pick_folder(title: &str, start: Option<&Path>, parent: Parent) -> impl Future<Output = Option<PathBuf>> + 'static {
        let mut d = dialog(title, parent);
        if let Some(s) = start {
            d = d.set_directory(s);
        }
        let f = d.pick_folder();
        async move { f.await.map(|h| h.path().to_path_buf()) }
    }

    /// One image (banner / background); `with_video` also allows mp4/webm.
    pub fn pick_image(title: &str, with_video: bool, parent: Parent) -> impl Future<Output = Option<PathBuf>> + 'static {
        let (name, exts) = if with_video { ("Images and videos", MEDIA_EXTENSIONS) } else { ("Images", IMAGE_EXTENSIONS) };
        let f = dialog(title, parent).add_filter(name, exts).pick_file();
        async move { f.await.map(|h| h.path().to_path_buf()) }
    }

    /// Any files with one filter (themes: `("CSS theme", &["css"])`).
    pub fn pick_files(title: &str, filter: Option<(&str, &[&str])>, parent: Parent) -> impl Future<Output = Vec<PathBuf>> + 'static {
        let mut d = dialog(title, parent);
        if let Some((name, exts)) = filter {
            d = d.add_filter(name, exts);
        }
        let f = d.pick_files();
        async move { paths(f.await) }
    }

    /// Save dialog with a suggested file name and optional filter.
    pub fn save_file(title: &str, file_name: &str, filter: Option<(&str, &[&str])>, parent: Parent) -> impl Future<Output = Option<PathBuf>> + 'static {
        let mut d = dialog(title, parent).set_file_name(file_name);
        if let Some((name, exts)) = filter {
            d = d.add_filter(name, exts);
        }
        let f = d.save_file();
        async move { f.await.map(|h| h.path().to_path_buf()) }
    }

    /// Opens an http(s) link in the default browser.
    pub fn open_url(url: &str) -> Result<(), String> {
        opener::open_browser(url).map_err(|e| e.to_string())
    }

    /// Opens a file or folder with its default program (logs folder, download folder).
    pub fn open_path(path: &Path) -> Result<(), String> {
        opener::open(path).map_err(|e| e.to_string())
    }

    /// Shows a file in its folder (Explorer / the file manager), selected where supported.
    pub fn reveal(path: &Path) -> Result<(), String> {
        opener::reveal(path).map_err(|e| e.to_string())
    }
}

/// Android: no system pickers or file launchers wired yet (they go through Intents); pickers
/// come back empty, as if cancelled, and the file openers say why they did nothing. Links
/// open in the browser.
#[cfg(target_os = "android")]
mod android {
    use super::*;

    const NOT_YET: &str = "not available on Android yet";

    pub fn pick_audio_files(_parent: Parent) -> impl Future<Output = Vec<PathBuf>> + 'static {
        async { Vec::new() }
    }
    pub fn pick_folders(_title: &str, _parent: Parent) -> impl Future<Output = Vec<PathBuf>> + 'static {
        async { Vec::new() }
    }
    pub fn pick_folder(_title: &str, _start: Option<&Path>, _parent: Parent) -> impl Future<Output = Option<PathBuf>> + 'static {
        async { None }
    }
    pub fn pick_image(_title: &str, _with_video: bool, _parent: Parent) -> impl Future<Output = Option<PathBuf>> + 'static {
        async { None }
    }
    pub fn pick_files(_title: &str, _filter: Option<(&str, &[&str])>, _parent: Parent) -> impl Future<Output = Vec<PathBuf>> + 'static {
        async { Vec::new() }
    }
    pub fn save_file(
        _title: &str,
        _file_name: &str,
        _filter: Option<(&str, &[&str])>,
        _parent: Parent,
    ) -> impl Future<Output = Option<PathBuf>> + 'static {
        async { None }
    }
    /// Through the Intent `noxx-android` registers with `noxx_core::platform`.
    pub fn open_url(url: &str) -> Result<(), String> {
        noxx_core::platform::open_browser(url)
    }
    pub fn open_path(_path: &Path) -> Result<(), String> {
        Err(NOT_YET.into())
    }
    pub fn reveal(_path: &Path) -> Result<(), String> {
        Err(NOT_YET.into())
    }
}
