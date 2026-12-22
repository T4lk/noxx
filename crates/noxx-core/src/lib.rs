//! noxx's backend without Tauri: SoundCloud, YouTube, library, imports, lyrics, mixes,
//! downloads, cache and settings. Ported from `src-tauri/src` (see docs/PARITY.md).
//!
//! `Core::start(Paths::detect()?)` loads everything from the same data folder the Tauri app
//! used, starts a multi-thread tokio runtime and the background tasks (likes sync, mixes,
//! local files rescan, discord). The UI talks to it through typed facades
//! (`core.soundcloud()`, `core.library()`, `core.youtube()`, ...), listens on `core.events`,
//! and hands `core.resolve_stream()` / `core.open_stream()` results to the audio engine.

pub mod api;
pub mod browser_login;
pub mod events;
pub(crate) mod features;
pub mod hls;
pub mod library;
pub(crate) mod likes_outbox;
pub mod logging;
pub mod paths;
pub mod platform;
pub mod prefs;
pub(crate) mod sc_session;
pub mod signin_window;
pub mod settings;
pub mod soundcloud;
pub mod store;
pub mod stream;
#[cfg(test)]
pub(crate) mod test_http;
pub mod track;

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

pub use api::*;
pub use events::{CoreEvent, EventBus, ImportOutcome, ImportStep, MediaKey, MixesBuilt};
pub use features::discord::{Config as DiscordConfig, Presence as DiscordPresence, Status as DiscordStatus};
pub use features::downloads::JobView;
pub use library::{LibraryData, LocalPlaylist, SyncResult};
pub use likes_outbox::LikesWaiting;
pub use paths::Paths;
pub use prefs::{Prefs, Session as PlaySession};
pub use settings::Settings;
pub use soundcloud::{PlaylistSummary, ScError, Status as ScStatus, StreamInfo, Track};
pub use stream::{CoreStream, ReadSeek, ResolvedStream};
pub use track::{Source, TrackInfo};

use library::Library;
use soundcloud::SoundCloud;

/// Inside the crate the old `AppHandle` is simply the shared core.
pub(crate) type AppHandle = Arc<Core>;

const LIKES_SYNC_EVERY: Duration = Duration::from_secs(30 * 60);
const MAX_LIKES: usize = 5000;
/// Waits after a failed likes sync (right after a restart the network is often not up yet).
const LIKES_RETRY: [u64; 5] = [10, 30, 60, 180, 600];
/// Pause between two hearts sent to SoundCloud, and how many go out in one go.
const LIKE_GAP: Duration = Duration::from_millis(1200);
const LIKE_BURST: usize = 40;
/// How often waiting hearts are looked at again.
const LIKES_CHECK: Duration = Duration::from_secs(60);

/// Lazily created module state (what used to be `OnceLock` singletons initialized from the
/// Tauri `AppHandle`).
#[derive(Default)]
pub(crate) struct Slots {
    pub audiocache: std::sync::OnceLock<Arc<Mutex<features::audiocache::Cache>>>,
    pub downloads: std::sync::OnceLock<Arc<features::downloads::Dl>>,
    pub history: std::sync::OnceLock<features::history::Store>,
    pub localfiles: features::localfiles::State,
    pub mixes: features::mixes::State,
    pub wrapped: std::sync::OnceLock<features::wrapped::Store>,
}

pub struct Core {
    pub paths: Paths,
    /// The app's version, for updates, logs and diagnostics. This crate has a version of its own
    /// that says nothing about the app's, so the app passes it in.
    pub version: String,
    /// The core's tokio runtime. Every async API runs on it; reqwest needs it.
    pub rt: tokio::runtime::Handle,
    pub events: EventBus,
    runtime: Mutex<Option<tokio::runtime::Runtime>>,
    me: Weak<Core>,
    pub(crate) data_dir: PathBuf,
    pub(crate) sc: Arc<SoundCloud>,
    pub(crate) lib: Mutex<Library>,
    pub(crate) sync_lock: tokio::sync::Mutex<()>,
    /// Hearts on their way to SoundCloud, sent one at a time.
    pub(crate) outbox: likes_outbox::Outbox,
    outbox_lock: tokio::sync::Mutex<()>,
    /// When the SoundCloud likes were last read (unix ms; 0 = not yet this run).
    pub(crate) likes_synced_at: std::sync::atomic::AtomicU64,
    pub(crate) settings: settings::SettingsState,
    pub(crate) prefs: prefs::PrefsState,
    pub(crate) yt: &'static features::youtube::Yt,
    pub(crate) slots: Slots,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core").field("data_dir", &self.data_dir).finish_non_exhaustive()
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if let Some(rt) = self.runtime.get_mut().ok().and_then(Option::take) {
            rt.shutdown_background();
        }
    }
}

impl Core {
    /// Loads state from `paths.data_dir` and starts the runtime and the background tasks.
    /// `version` is the app's (its own `CARGO_PKG_VERSION`).
    pub fn start(paths: Paths, version: &str) -> anyhow::Result<Arc<Core>> {
        Self::build(paths, version, true)
    }

    /// Like `start` but without background tasks (likes sync, mixes loop, rescans, discord).
    /// For tests and tools.
    pub fn start_quiet(paths: Paths) -> anyhow::Result<Arc<Core>> {
        Self::build(paths, "0.0.0", false)
    }

    fn build(paths: Paths, version: &str, background: bool) -> anyhow::Result<Arc<Core>> {
        let data_dir = paths.data_dir.clone();
        std::fs::create_dir_all(&data_dir)?;
        logging::boot_log(&data_dir, &format!("start {}", std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("noxx-core")
            .worker_threads(4)
            .build()?;
        let rt = runtime.handle().clone();
        let core = Arc::new_cyclic(|me| Core {
            rt,
            events: EventBus::default(),
            runtime: Mutex::new(Some(runtime)),
            me: me.clone(),
            sc: Arc::new(SoundCloud::new(data_dir.clone())),
            lib: Mutex::new(Library::load(&data_dir)),
            sync_lock: tokio::sync::Mutex::new(()),
            outbox: likes_outbox::Outbox::load(&data_dir),
            outbox_lock: tokio::sync::Mutex::new(()),
            likes_synced_at: Default::default(),
            settings: settings::SettingsState::load(&data_dir),
            prefs: prefs::PrefsState::load(&data_dir),
            yt: features::youtube::Yt::global(),
            slots: Slots::default(),
            data_dir,
            paths,
            version: version.to_string(),
        });
        {
            let f = |n: &str| match std::fs::read(core.data_dir.join(n)) {
                Ok(b) => format!("{n} {} bytes", b.len()),
                Err(e) => format!("{n} unreadable ({e})"),
            };
            logging::boot_log(&core.data_dir, &format!("setup: data dir {} | {} | {}", core.data_dir.display(), f("soundcloud-session.json"), f("library.json")));
        }
        let weak = Arc::downgrade(&core);
        core.sc.set_on_expired(move || {
            if let Some(core) = weak.upgrade() {
                // Over and not renewable: the UI offers to sign in again. Renewed: back to
                // signed in, and hearts that waited for the login go out.
                core.events.emit(CoreEvent::ScStatus(core.sc.status()));
                if core.sc.token().is_some() {
                    let c = core.clone();
                    core.rt.spawn(async move { c.send_likes().await });
                }
            }
        });
        {
            let _g = core.rt.enter();
            features::setup(&core, background);
            if background {
                // Likes sync on launch, then every 30 minutes.
                let c = core.clone();
                core.rt.spawn(async move {
                    let mut failed = 0usize;
                    loop {
                        let wait = match c.sync_likes_inner().await {
                            Err(e) if !matches!(e, ScError::NotLoggedIn) && failed < LIKES_RETRY.len() => {
                                failed += 1;
                                Duration::from_secs(LIKES_RETRY[failed - 1])
                            }
                            _ => {
                                failed = 0;
                                LIKES_SYNC_EVERY
                            }
                        };
                        tokio::time::sleep(wait).await;
                    }
                });
                // The login is renewed ahead of time, at launch and while noxx is open.
                let c = core.clone();
                core.rt.spawn(async move {
                    loop {
                        let next = c.sc.keep_login().await;
                        tokio::time::sleep(next).await;
                    }
                });
                // Hearts that couldn't be sent yet.
                let c = core.clone();
                core.rt.spawn(async move {
                    loop {
                        c.send_likes().await;
                        tokio::time::sleep(LIKES_CHECK).await;
                    }
                });
                let paths = core.paths.clone();
                std::thread::spawn(move || signin_window::clean_up(&paths));
            }
        }
        logging::boot_log(&core.data_dir, "setup: features ready");
        Ok(core)
    }

    /// The core as an `Arc` (for spawning tasks from `&self`).
    pub fn arc(&self) -> Arc<Core> {
        self.me.upgrade().expect("core alive")
    }

    /// `app.state::<AppState>()` of the Tauri code.
    pub(crate) fn st(&self) -> &Core {
        self
    }

    pub fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    /// Spawns a task on the core runtime.
    pub fn spawn<F>(&self, fut: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.rt.spawn(fut)
    }

    /// Runs `fut` on the core runtime and awaits it from any executor (GPUI's included).
    pub(crate) async fn run<T: Send + 'static>(&self, fut: impl Future<Output = T> + Send + 'static) -> T {
        match self.rt.spawn(fut).await {
            Ok(v) => v,
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(e) => panic!("core task cancelled: {e}"),
        }
    }

    /// Stops the runtime (background tasks end). The core must not be used afterwards.
    pub fn shutdown(&self) {
        self.prefs.flush(&self.data_dir);
        signin_window::close();
        // Dropping a renewal in flight would lose the login.
        self.sc.close();
        if let Some(rt) = self.runtime.lock().ok().and_then(|mut g| g.take()) {
            rt.shutdown_background();
        }
    }

    // ------------------------------------------------------------------ SoundCloud account glue

    pub(crate) fn after_login(self: &Arc<Self>) {
        self.outbox.restart(&self.sc.user_id().unwrap_or_default());
        self.events.emit(CoreEvent::ScStatus(self.sc.status()));
        let c = self.clone();
        self.rt.spawn(async move {
            c.send_likes().await;
            let _ = c.sync_likes_inner().await;
        });
    }

    /// Sends the hearts that wait for SoundCloud, one after the other.
    pub(crate) async fn send_likes(self: &Arc<Self>) {
        let _one = self.outbox_lock.lock().await;
        let before = self.likes_waiting();
        for n in 0..LIKE_BURST {
            // Without a working login they simply wait.
            let (Ok(user), Some(_)) = (self.sc.user_id(), self.sc.token()) else { break };
            if n > 0 {
                tokio::time::sleep(LIKE_GAP).await;
            }
            let Some((id, on)) = self.outbox.next(&user) else { break };
            let r = self.sc.push_like(&id, on).await;
            match &r {
                Ok(()) => {
                    self.outbox.done(&id, on);
                    let mut lib = self.lib.lock().unwrap();
                    // Unhearted here while the like was on its way: the next one takes it back.
                    lib.mark_synced_like(&id, on);
                    drop(lib);
                    self.events.emit(CoreEvent::LibraryChanged(None));
                }
                Err(why) => {
                    logging::line(&self.data_dir, "info", &format!("soundcloud: a {} wasn't taken: {}", if on { "like" } else { "unlike" }, why.text()));
                    let what = if on { "Liked in noxx only" } else { "Unliked in noxx only" };
                    match self.outbox.failed(&id, on, why) {
                        likes_outbox::Tell::Nothing => {}
                        likes_outbox::Tell::Blocked => self.events.emit(CoreEvent::ScLikeError(format!(
                            "{what}: SoundCloud isn't taking likes from noxx right now. To change it there, right-click the song and choose Open on SoundCloud."
                        ))),
                        likes_outbox::Tell::Refused => self.events.emit(CoreEvent::ScLikeError(format!("{what}. {}", why.text()))),
                    }
                    self.events.emit(CoreEvent::LibraryChanged(None));
                    // Trouble that isn't about this song: the others would only meet it too.
                    if !matches!(why, soundcloud::LikeFail::Refused(_)) {
                        break;
                    }
                }
            }
        }
        if self.likes_waiting() != before {
            self.events.emit(CoreEvent::ScStatus(self.sc.status()));
        }
    }

    pub(crate) fn likes_waiting(&self) -> LikesWaiting {
        match self.sc.login.session() {
            Some(s) => self.outbox.waiting(&s.user_id),
            None => LikesWaiting::default(),
        }
    }

    pub(crate) async fn sync_likes_inner(self: &Arc<Self>) -> soundcloud::Result<SyncResult> {
        if !self.sc.is_logged_in() {
            return Err(ScError::NotLoggedIn);
        }
        let _guard = self.sync_lock.lock().await;
        let since = std::time::Instant::now();
        let mut liked = self.sc.liked_tracks(MAX_LIKES).await?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.likes_synced_at.store(now, std::sync::atomic::Ordering::Relaxed);
        if liked.is_empty() {
            // Never wipe synced likes on an empty answer.
            return Ok(SyncResult { added: 0, removed: 0, changed: false });
        }
        let result = {
            let mut lib = self.lib.lock().unwrap();
            let user = self.sc.user_id().unwrap_or_default();
            let fresh = self.outbox.fit(&user, &mut liked, since);
            lib.apply_likes_with(liked, &fresh)
        };
        if result.changed {
            self.events.emit(CoreEvent::LibraryChanged(Some(result)));
        }
        Ok(result)
    }

    pub(crate) fn reset_marker(&self) -> PathBuf {
        self.data_dir.join("sc-login-reset")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::{jwt, session, Mock, Tmp};
    use std::sync::atomic::{AtomicU16, Ordering};

    fn song(id: &str) -> Track {
        serde_json::from_value(serde_json::json!({ "id": id, "title": id, "artist": "a", "duration": 1, "artwork": "", "url": "" })).unwrap()
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        for _ in 0..400 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("timed out: {what}");
    }

    /// From the heart to SoundCloud: refused by the bot check, kept over a restart, sent after
    /// reconnecting; an unlike doesn't come back with a sync.
    /// The app's version, not this crate's: that one made every noxx look out of date.
    #[test]
    fn the_version_is_the_apps() {
        let dir = Tmp::new("core-version");
        let c = Core::build(Paths::at(dir.0.clone(), false), "98.7.6", false).unwrap();
        assert_eq!(c.about().info().version, "98.7.6");
        assert!(logging::tail(&dir.0, 20).contains("noxx 98.7.6 started"));
    }

    #[test]
    fn a_heart_reaches_soundcloud_in_the_end() {
        let dir = Tmp::new("core-likes");
        std::fs::write(dir.0.join("soundcloud-session.json"), serde_json::to_vec(&session(&jwt("t", 86400), "r0")).unwrap()).unwrap();
        std::fs::write(dir.0.join("soundcloud-client.json"), format!(r#"{{"client_id":"cid","at":{}}}"#, soundcloud::now_secs())).unwrap();
        let answer = Arc::new(AtomicU16::new(403));
        let a = answer.clone();
        let m = Mock::start(move |r| match r.what.as_str() {
            "GET /me" => (200, "", r#"{"id":1,"username":"u"}"#.into()),
            "GET /versions.json" => (200, "", r#"{"app":"1"}"#.into()),
            "GET /users/1/track_likes" => (200, "", r#"{"collection":[{"track":{"id":5,"kind":"track","title":"x","user":{}}},{"track":{"id":8,"kind":"track","title":"x","user":{}}}]}"#.into()),
            _ => (a.load(Ordering::SeqCst), "", r#"{"url":"https://geo.captcha-delivery.com/"}"#.into()),
        });
        let open = || {
            let c = Core::start_quiet(Paths::at(dir.0.clone(), false)).unwrap();
            c.sc.use_test_server(&m.base);
            c
        };
        let c = open();
        assert!(c.library().toggle_favorite(song("5")));
        until("the refusal", || c.likes_waiting() == LikesWaiting { count: 1, blocked: true });
        assert!(!c.lib.lock().unwrap().is_synced_like("5"));
        assert!(!c.sc.status().expired, "a refused like isn't a dead login");
        // While it is blocked nothing more is sent.
        c.library().toggle_favorite(song("6"));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(m.count("PUT"), 1);
        c.shutdown();

        let c = open();
        assert_eq!(c.likes_waiting().count, 2);
        answer.store(200, Ordering::SeqCst);
        c.rt.block_on(c.sc.login_with_token(&jwt("t2", 86400))).unwrap();
        c.after_login();
        until("both likes", || c.likes_waiting().count == 0 && m.count("PUT /users/1/track_likes/6") == 1);
        assert!(c.lib.lock().unwrap().is_synced_like("5"));

        // SoundCloud's list still has 8: unliked here while the server has trouble, it stays away.
        c.rt.block_on(c.sync_likes_inner()).unwrap();
        assert!(c.lib.lock().unwrap().is_favorite("8"));
        answer.store(429, Ordering::SeqCst);
        c.library().toggle_favorite(song("8"));
        until("the unlike was tried", || m.count("DELETE") == 1);
        c.rt.block_on(c.sync_likes_inner()).unwrap();
        assert!(!c.lib.lock().unwrap().is_favorite("8"));
        assert_eq!(c.likes_waiting().count, 1);
        c.shutdown();
    }

    /// Hearts made while the login is over are kept too.
    #[test]
    fn a_heart_during_a_dead_login_waits() {
        let dir = Tmp::new("core-dead");
        let t = jwt("t", -60);
        std::fs::write(dir.0.join("soundcloud-session.json"), serde_json::to_vec(&session(&t, "")).unwrap()).unwrap();
        let c = Core::start_quiet(Paths::at(dir.0.clone(), false)).unwrap();
        c.sc.use_test_server("http://127.0.0.1:1");
        c.sc.login.reject(&t);
        assert!(c.sc.status().expired);
        c.library().toggle_favorite(song("5"));
        c.library().toggle_favorite(song("yt:abc"));
        assert_eq!(c.likes_waiting(), LikesWaiting { count: 1, blocked: false });
        c.library().toggle_favorite(song("5"));
        assert_eq!(c.likes_waiting().count, 0);
        c.shutdown();
    }
}
