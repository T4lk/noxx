//! OS media controls through `souvlaki`: SMTC on Windows (needs the main window's HWND, so it
//! starts at `SystemHandle::attach_window`), MPRIS on Linux (D-Bus via zbus, starts right
//! away, bus name `org.mpris.MediaPlayer2.noxx`). They also deliver the hardware media keys,
//! which the Tauri app grabbed as global shortcuts (X11 only); this works on Wayland too.
//!
//! The controls live on their own thread ("noxx-media"); the handle sends it commands.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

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
}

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

impl PlaybackState {
    fn to_souvlaki(self) -> MediaPlayback {
        match self {
            Self::Stopped => MediaPlayback::Stopped,
            Self::Paused { position } => MediaPlayback::Paused { progress: position.map(MediaPosition) },
            Self::Playing { position } => MediaPlayback::Playing { progress: position.map(MediaPosition) },
        }
    }
}

/// A cover for souvlaki: URLs pass through, local paths become `file://` URLs in the form each
/// backend reads (Windows strips `file://` and opens the rest as a path; MPRIS wants a URI).
pub fn cover_url(cover: &str) -> String {
    if cover.contains("://") {
        return cover.to_string();
    }
    if cfg!(windows) {
        format!("file://{cover}")
    } else {
        let mut out = String::from("file://");
        for b in cover.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
        out
    }
}

enum Cmd {
    /// Windows: controls created for the main window on the UI thread.
    #[cfg_attr(not(windows), allow(dead_code))]
    Controls(MediaControls),
    NowPlaying(NowPlaying),
    Playback(PlaybackState),
    Enabled(bool),
    Shutdown,
}

pub(crate) struct MediaService {
    tx: mpsc::Sender<Cmd>,
}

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
    pub fn shutdown(&self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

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
        let cover = np.cover.as_deref().filter(|c| !c.is_empty()).map(cover_url);
        let md = MediaMetadata {
            title: Some(&np.title),
            artist: Some(&np.artist),
            album: np.album.as_deref(),
            cover_url: cover.as_deref(),
            duration: np.duration,
        };
        if let Err(e) = c.set_metadata(md) {
            log::warn!("[system] media metadata: {e:?}");
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_urls() {
        assert_eq!(cover_url("https://i1.sndcdn.com/a-t500x500.jpg"), "https://i1.sndcdn.com/a-t500x500.jpg");
        if cfg!(windows) {
            assert_eq!(cover_url(r"C:\covers\a b.jpg"), r"file://C:\covers\a b.jpg");
        } else {
            assert_eq!(cover_url("/home/u/covers/a b#1.jpg"), "file:///home/u/covers/a%20b%231.jpg");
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
