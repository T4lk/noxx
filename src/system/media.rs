//! OS media controls through `souvlaki`: SMTC on Windows (needs the main window's HWND, so it
//! starts at `SystemHandle::attach_window`), MPRIS on Linux (D-Bus via zbus, starts right
//! away, bus name `org.mpris.MediaPlayer2.noxx`). They also deliver the hardware media keys,
//! which the Tauri app grabbed as global shortcuts (X11 only); this works on Wayland too.
//!
//! The controls live on their own thread ("noxx-media"); the handle sends it commands.

#[cfg(not(target_os = "android"))]
use std::sync::Arc;
#[cfg(not(target_os = "android"))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_os = "android"))]
use std::sync::mpsc;
use std::time::Duration;

#[cfg(not(target_os = "android"))]
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};

use super::SystemEvent;

/// What the OS asks the player to do.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaAction {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    /// Seek by an unspecified step (SMTC fast-forward / rewind); `true` = forward.
    /// The Tauri app's seek step was 5 s.
    Seek { forward: bool },
    /// Seek by an amount (MPRIS `Seek`).
    SeekBy { forward: bool, by: Duration },
    /// Jump to a position (SMTC timeline, MPRIS `SetPosition`).
    SetPosition(Duration),
    /// MPRIS volume 0.0..=1.0.
    SetVolume(f64),
    /// MPRIS `OpenUri`.
    OpenUri(String),
    /// Bring the window to the front (MPRIS `Raise`).
    Raise,
    /// MPRIS `Quit`.
    Quit,
    /// Android player's heart: like / unlike the current track.
    ToggleLike,
    /// Android player's shuffle button.
    ToggleShuffle,
    /// Android: the player card was tapped; open noxx on Now Playing.
    ShowNowPlaying,
}

#[cfg(not(target_os = "android"))]
impl MediaAction {
    fn from_souvlaki(e: MediaControlEvent) -> Option<Self> {
        Some(match e {
            MediaControlEvent::Play => Self::Play,
            MediaControlEvent::Pause => Self::Pause,
            MediaControlEvent::Toggle => Self::Toggle,
            MediaControlEvent::Next => Self::Next,
            MediaControlEvent::Previous => Self::Previous,
            MediaControlEvent::Stop => Self::Stop,
            MediaControlEvent::Seek(d) => Self::Seek { forward: d == SeekDirection::Forward },
            MediaControlEvent::SeekBy(d, by) => Self::SeekBy { forward: d == SeekDirection::Forward, by },
            MediaControlEvent::SetPosition(MediaPosition(p)) => Self::SetPosition(p),
            MediaControlEvent::SetVolume(v) => Self::SetVolume(v),
            MediaControlEvent::OpenUri(u) => Self::OpenUri(u),
            MediaControlEvent::Raise => Self::Raise,
            MediaControlEvent::Quit => Self::Quit,
            _ => return None,
        })
    }
}

/// Track info for the OS overlay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    /// `http(s)://` URL or a local file path (converted with [`cover_url`]).
    pub cover: Option<String>,
    pub duration: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaybackState {
    Stopped,
    Paused { position: Option<Duration> },
    Playing { position: Option<Duration> },
}

#[cfg(not(target_os = "android"))]
impl PlaybackState {
    fn to_souvlaki(self) -> MediaPlayback {
        match self {
            Self::Stopped => MediaPlayback::Stopped,
            Self::Paused { position } => MediaPlayback::Paused { progress: position.map(MediaPosition) },
            Self::Playing { position } => MediaPlayback::Playing { progress: position.map(MediaPosition) },
        }
    }
}

/// A cover for souvlaki, or `None` when there is nothing it can load. `http(s)://` URLs pass
/// through; local files (a plain path, `file://`, or the Tauri `asset://localhost/<path>` /
/// `http(s)://asset.localhost/<path>` form old library entries carry) become `file://` URLs
/// in the form each backend reads (Windows strips `file://` and opens the rest as a path;
/// MPRIS wants a URI). A missing local file gives `None`: on Windows a cover that fails to
/// load makes the whole metadata update fail.
pub fn cover_url(cover: &str) -> Option<String> {
    match cover_source(cover.trim())? {
        Ok(url) => Some(url),
        Err(path) => std::path::Path::new(&path).is_file().then(|| file_url(&path)),
    }
}

/// `Ok(url)` for a web URL, `Err(path)` for a local file, `None` for anything else
/// (`data:` URLs, relative paths, unknown schemes).
fn cover_source(cover: &str) -> Option<Result<String, String>> {
    let lower = cover.to_ascii_lowercase();
    for prefix in ["asset://localhost/", "http://asset.localhost/", "https://asset.localhost/"] {
        if lower.starts_with(prefix) {
            let decoded = percent_decode(&cover[prefix.len()..]);
            // Unix paths lose their leading "/" in this form.
            let path = if drive_path(&decoded) || decoded.starts_with('/') { decoded } else { format!("/{decoded}") };
            return Some(Err(native_path(&path)));
        }
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(Ok(cover.to_string()));
    }
    if lower.starts_with("file://") {
        let rest = percent_decode(&cover["file://".len()..]);
        // file:///C:/x -> C:/x ; file:///home/x -> /home/x ; file://C:\x -> C:\x
        let rest = match rest.strip_prefix('/') {
            Some(r) if drive_path(r) => r.to_string(),
            _ => rest,
        };
        return Some(Err(native_path(&rest)));
    }
    if cover.contains("://") || lower.starts_with("data:") {
        return None;
    }
    (cover.starts_with('/') || drive_path(cover)).then(|| Err(native_path(cover)))
}

/// `C:\...` or `C:/...`.
fn drive_path(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn native_path(p: &str) -> String {
    if cfg!(windows) { p.replace('/', "\\") } else { p.to_string() }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn file_url(path: &str) -> String {
    if cfg!(windows) {
        format!("file://{path}")
    } else {
        let mut out = String::from("file://");
        for b in path.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
        out
    }
}

#[cfg(not(target_os = "android"))]
enum Cmd {
    /// Windows: controls created for the main window on the UI thread.
    #[cfg_attr(not(windows), allow(dead_code))]
    Controls(MediaControls),
    NowPlaying(NowPlaying),
    Playback(PlaybackState),
    Enabled(bool),
    Shutdown,
}

#[cfg(not(target_os = "android"))]
pub(crate) struct MediaService {
    tx: mpsc::Sender<Cmd>,
}

#[cfg(not(target_os = "android"))]
impl MediaService {
    pub fn start(events: flume::Sender<SystemEvent>) -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new().name("noxx-media".into()).spawn(move || run(rx, events));
        Self { tx }
    }

    /// Windows: SMTC is per window; `GetForWindow` is called here, on the UI thread that owns
    /// the window (as souvlaki's own examples do), then the controls move to the media thread.
    /// No-op elsewhere (MPRIS starts with the service).
    pub fn attach_window(&self, hwnd: Option<isize>) {
        #[cfg(windows)]
        if let Some(h) = hwnd {
            let cfg = PlatformConfig { display_name: "noxx", dbus_name: super::APP_NAME, hwnd: Some(h as *mut std::ffi::c_void) };
            match MediaControls::new(cfg) {
                Ok(c) => {
                    let _ = self.tx.send(Cmd::Controls(c));
                }
                Err(e) => log::warn!("[system] media controls: {e:?}"),
            }
        }
        #[cfg(not(windows))]
        let _ = hwnd;
    }
    pub fn set_now_playing(&self, np: NowPlaying) {
        let _ = self.tx.send(Cmd::NowPlaying(np));
    }
    pub fn set_playback(&self, s: PlaybackState) {
        let _ = self.tx.send(Cmd::Playback(s));
    }
    pub fn set_enabled(&self, on: bool) {
        let _ = self.tx.send(Cmd::Enabled(on));
    }
    /// Android only (its player has like / shuffle buttons).
    pub fn set_flags(&self, _liked: bool, _shuffle: bool) {}
    /// Android only (the wake lock is there).
    pub fn set_loading(&self, _on: bool) {}
    pub fn shutdown(&self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

#[cfg(not(target_os = "android"))]
struct State {
    controls: Option<MediaControls>,
    attached: bool,
    enabled: bool,
    now: Option<NowPlaying>,
    playback: PlaybackState,
    events: flume::Sender<SystemEvent>,
    /// Bumped on every attach/detach; a handler only forwards while its generation is current
    /// (SMTC keeps the position handler after `detach`, so a re-attach would double it).
    generation: Arc<AtomicU64>,
}

#[cfg(not(target_os = "android"))]
fn run(rx: mpsc::Receiver<Cmd>, events: flume::Sender<SystemEvent>) {
    let mut st = State {
        controls: None,
        attached: false,
        enabled: true,
        now: None,
        playback: PlaybackState::Stopped,
        events,
        generation: Arc::new(AtomicU64::new(0)),
    };
    st.enable();
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Controls(c) => {
                st.disable();
                st.controls = Some(c);
                st.enable();
            }
            Cmd::NowPlaying(np) => {
                st.now = Some(np);
                st.push_metadata();
            }
            Cmd::Playback(p) => {
                st.playback = p;
                st.push_playback();
            }
            Cmd::Enabled(on) => {
                st.enabled = on;
                if on { st.enable() } else { st.disable() }
            }
            Cmd::Shutdown => {
                st.disable();
                st.controls = None;
                break;
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
impl State {
    fn enable(&mut self) {
        if !self.enabled || self.attached {
            return;
        }
        // MPRIS: create the session here (no window needed). The plain bus name first; a
        // second copy (multiInstance) takes the per-process one (MPRIS convention).
        if !cfg!(windows) && self.controls.is_none() {
            let pid_name = format!("{}.instance{}", super::APP_NAME, std::process::id());
            for dbus_name in [super::APP_NAME, pid_name.as_str()] {
                match MediaControls::new(PlatformConfig { display_name: "noxx", dbus_name, hwnd: None }) {
                    Ok(c) => {
                        self.controls = Some(c);
                        if self.attach() {
                            return;
                        }
                        self.controls = None;
                    }
                    Err(e) => log::warn!("[system] media controls ({dbus_name}): {e:?}"),
                }
            }
            return;
        }
        // SMTC: the controls came from `attach_window`.
        self.attach();
    }

    fn attach(&mut self) -> bool {
        let Some(c) = self.controls.as_mut() else { return false };
        let my_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let generation = self.generation.clone();
        let tx = self.events.clone();
        let res = c.attach(move |e| {
            if generation.load(Ordering::SeqCst) != my_gen {
                return;
            }
            if let Some(a) = MediaAction::from_souvlaki(e) {
                let _ = tx.send(SystemEvent::Media(a));
            }
        });
        match res {
            Ok(()) => {
                self.attached = true;
                self.push_metadata();
                self.push_playback();
                true
            }
            Err(e) => {
                log::warn!("[system] media controls attach: {e:?}");
                false
            }
        }
    }

    fn disable(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if self.attached {
            if let Some(c) = self.controls.as_mut() {
                let _ = c.detach();
            }
            self.attached = false;
        }
        // MPRIS: drop the session so the bus name goes away; SMTC keeps the window's object.
        if !cfg!(windows) {
            self.controls = None;
        }
    }

    fn push_metadata(&mut self) {
        if !self.attached {
            return;
        }
        let (Some(c), Some(np)) = (self.controls.as_mut(), self.now.as_ref()) else { return };
        let cover = np.cover.as_deref().and_then(cover_url);
        // SMTC keeps fields that are not set, so an album-less track would show the last
        // track's album: always send one.
        fn md<'a>(np: &'a NowPlaying, cover: Option<&'a str>) -> MediaMetadata<'a> {
            MediaMetadata {
                title: Some(&np.title),
                artist: Some(&np.artist),
                album: Some(np.album.as_deref().unwrap_or("")),
                cover_url: cover,
                duration: np.duration,
            }
        }
        if let Err(e) = c.set_metadata(md(np, cover.as_deref())) {
            log::warn!("[system] media metadata: {e:?}");
            // Windows fails the whole update when the cover can't be loaded (bad URL, file
            // gone, offline): send the rest without it.
            if cover.is_some() {
                if let Err(e) = c.set_metadata(md(np, None)) {
                    log::warn!("[system] media metadata (no cover): {e:?}");
                }
            }
        }
        // `set_metadata` re-sends the timeline with the last position it was given; the
        // position that goes with this track follows in `push_playback`.
    }

    fn push_playback(&mut self) {
        if !self.attached {
            return;
        }
        let Some(c) = self.controls.as_mut() else { return };
        if let Err(e) = c.set_playback(self.playback.to_souvlaki()) {
            log::warn!("[system] media playback: {e:?}");
        }
    }
}

/// Android: the session lives on the Java side (`dev.noxx.NoxxMedia`: a MediaSession, its
/// MediaStyle notification and the foreground service that keeps playback alive while the
/// phone is locked). `noxx-android` owns the JNI and plugs in with [`android::set_sink`]; the
/// session's buttons come back through [`android::action`] as [`SystemEvent::Media`], the
/// same path the desktop's media keys take.
#[cfg(target_os = "android")]
pub mod android {
    use std::sync::{Mutex, OnceLock};

    pub use super::{MediaAction, NowPlaying, PlaybackState};
    use super::SystemEvent;

    /// What the app tells the Java session.
    #[derive(Debug, Clone, PartialEq)]
    pub enum Update {
        /// The current track; `cover` is already an `http(s)://` or `file://` URL (or `None`).
        NowPlaying(NowPlaying),
        Playback(PlaybackState),
        /// The current track is liked / shuffle is on (the player's custom buttons).
        Flags { liked: bool, shuffle: bool },
        /// The queue ran out and more songs are being fetched to play on.
        Loading(bool),
        /// The "media keys" setting: off removes the session and its notification.
        Enabled(bool),
        Shutdown,
    }

    pub type Sink = Box<dyn Fn(Update) + Send + Sync>;

    static SINK: OnceLock<Sink> = OnceLock::new();
    static EVENTS: Mutex<Option<flume::Sender<SystemEvent>>> = Mutex::new(None);

    /// Installs the Java bridge. Call before `noxx::run`; a second call is ignored.
    pub fn set_sink(sink: Sink) {
        let _ = SINK.set(sink);
    }

    /// A button on the lock screen / notification / headset. Dropped until the app is up.
    pub fn action(a: MediaAction) {
        if let Some(tx) = EVENTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(SystemEvent::Media(a));
        }
    }

    pub(super) fn set_events(tx: Option<flume::Sender<SystemEvent>>) {
        *EVENTS.lock().unwrap_or_else(|e| e.into_inner()) = tx;
    }

    pub(super) fn send(u: Update) {
        if let Some(sink) = SINK.get() {
            sink(u);
        }
    }
}

/// Android: forwards to [`android`]'s sink on a thread of its own ("noxx-media"), so JNI calls
/// never run on the UI thread.
#[cfg(target_os = "android")]
pub(crate) struct MediaService {
    tx: std::sync::mpsc::Sender<android::Update>,
}

#[cfg(target_os = "android")]
impl MediaService {
    pub fn start(events: flume::Sender<SystemEvent>) -> Self {
        android::set_events(Some(events));
        let (tx, rx) = std::sync::mpsc::channel::<android::Update>();
        let _ = std::thread::Builder::new().name("noxx-media".into()).spawn(move || {
            while let Ok(u) = rx.recv() {
                let last = u == android::Update::Shutdown;
                android::send(u);
                if last {
                    break;
                }
            }
        });
        Self { tx }
    }
    pub fn attach_window(&self, _hwnd: Option<isize>) {}
    pub fn set_now_playing(&self, mut np: NowPlaying) {
        np.cover = np.cover.as_deref().and_then(cover_url);
        let _ = self.tx.send(android::Update::NowPlaying(np));
    }
    pub fn set_playback(&self, s: PlaybackState) {
        let _ = self.tx.send(android::Update::Playback(s));
    }
    pub fn set_enabled(&self, on: bool) {
        let _ = self.tx.send(android::Update::Enabled(on));
    }
    pub fn set_flags(&self, liked: bool, shuffle: bool) {
        let _ = self.tx.send(android::Update::Flags { liked, shuffle });
    }
    pub fn set_loading(&self, on: bool) {
        let _ = self.tx.send(android::Update::Loading(on));
    }
    pub fn shutdown(&self) {
        android::set_events(None);
        let _ = self.tx.send(android::Update::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_urls() {
        let web = "https://i1.sndcdn.com/a-t500x500.jpg";
        assert_eq!(cover_url(web).as_deref(), Some(web));
        assert_eq!(cover_url(""), None);
        assert_eq!(cover_url("data:image/png;base64,AAAA"), None);
        assert_eq!(cover_url("covers/a.jpg"), None, "relative");
        assert_eq!(cover_url("noxx-cover://x"), None);
        // A local file that is gone must not break the metadata.
        assert_eq!(cover_url("/definitely/not/here.jpg"), None);
        assert_eq!(cover_url("asset://localhost/C%3A/definitely/not/here.jpg"), None);

        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a b#1.jpg");
        std::fs::write(&f, b"x").unwrap();
        let p = f.to_string_lossy().into_owned();
        let fwd = p.replace('\\', "/");
        let enc: String = fwd
            .bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect();
        let want = if cfg!(windows) { format!("file://{p}") } else { file_url(&p) };
        assert_eq!(cover_url(&p).as_deref(), Some(want.as_str()), "plain path");
        let asset = format!("asset://localhost/{}", enc.trim_start_matches('/'));
        assert_eq!(cover_url(&asset).as_deref(), Some(want.as_str()), "{asset}");
        let asset_http = format!("http://asset.localhost/{}", enc.trim_start_matches('/'));
        assert_eq!(cover_url(&asset_http).as_deref(), Some(want.as_str()));
        let file = format!("file:///{}", enc.trim_start_matches('/'));
        assert_eq!(cover_url(&file).as_deref(), Some(want.as_str()), "{file}");
        if !cfg!(windows) {
            assert_eq!(file_url("/home/u/covers/a b#1.jpg"), "file:///home/u/covers/a%20b%231.jpg");
        }
    }

    #[test]
    fn events_map() {
        assert_eq!(MediaAction::from_souvlaki(MediaControlEvent::Toggle), Some(MediaAction::Toggle));
        assert_eq!(
            MediaAction::from_souvlaki(MediaControlEvent::SetPosition(MediaPosition(Duration::from_secs(42)))),
            Some(MediaAction::SetPosition(Duration::from_secs(42)))
        );
        assert_eq!(
            MediaAction::from_souvlaki(MediaControlEvent::Seek(SeekDirection::Backward)),
            Some(MediaAction::Seek { forward: false })
        );
    }
}

/// The controls are created on the UI thread and moved to the media thread.
#[cfg(windows)]
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<MediaControls>();
};
