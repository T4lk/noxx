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
pub mod logging;
pub mod paths;
pub mod platform;
pub mod prefs;
pub mod settings;
pub mod soundcloud;
pub mod stream;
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
    /// The core's tokio runtime. Every async API runs on it; reqwest needs it.
    pub rt: tokio::runtime::Handle,
    pub events: EventBus,
    runtime: Mutex<Option<tokio::runtime::Runtime>>,
    me: Weak<Core>,
    pub(crate) data_dir: PathBuf,
    pub(crate) sc: Arc<SoundCloud>,
    pub(crate) lib: Mutex<Library>,
    pub(crate) sync_lock: tokio::sync::Mutex<()>,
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
    pub fn start(paths: Paths) -> anyhow::Result<Arc<Core>> {
        Self::build(paths, true)
    }

    /// Like `start` but without background tasks (likes sync, mixes loop, rescans, discord).
    /// For tests and tools.
    pub fn start_quiet(paths: Paths) -> anyhow::Result<Arc<Core>> {
        Self::build(paths, false)
    }

    fn build(paths: Paths, background: bool) -> anyhow::Result<Arc<Core>> {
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
            likes_synced_at: Default::default(),
            settings: settings::SettingsState::load(&data_dir),
            prefs: prefs::PrefsState::load(&data_dir),
            yt: features::youtube::Yt::global(),
            slots: Slots::default(),
            data_dir,
            paths,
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
                core.events.emit(CoreEvent::ScStatus(core.sc.status()));
                // Rejected with no refresh token to renew it: the UI shows "session
                // expired" and offers to sign in again. Renewed: back to signed in.
            }
        });
        {
            let _g = core.rt.enter();
            features::setup(&core, background);
            if background {
                // Likes sync on launch, then every 30 minutes.
                let c = core.clone();
                core.rt.spawn(async move {
                    loop {
                        let _ = c.sync_likes_inner().await;
                        tokio::time::sleep(LIKES_SYNC_EVERY).await;
                    }
                });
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
        if let Some(rt) = self.runtime.lock().ok().and_then(|mut g| g.take()) {
            rt.shutdown_background();
        }
    }

    // ------------------------------------------------------------------ SoundCloud account glue

    pub(crate) fn after_login(self: &Arc<Self>) {
        self.events.emit(CoreEvent::ScStatus(self.sc.status()));
        let c = self.clone();
        self.rt.spawn(async move {
            let _ = c.sync_likes_inner().await;
        });
    }

    pub(crate) async fn sync_likes_inner(self: &Arc<Self>) -> soundcloud::Result<SyncResult> {
        if !self.sc.is_logged_in() {
            return Err(ScError::NotLoggedIn);
        }
        let _guard = self.sync_lock.lock().await;
        let liked = self.sc.liked_tracks(MAX_LIKES).await?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.likes_synced_at.store(now, std::sync::atomic::Ordering::Relaxed);
        if liked.is_empty() {
            // Never wipe synced likes on an empty answer.
            return Ok(SyncResult { added: 0, removed: 0, changed: false });
        }
        let result = self.lib.lock().unwrap().apply_likes(liked);
        if result.changed {
            self.events.emit(CoreEvent::LibraryChanged(Some(result)));
        }
        Ok(result)
    }

    pub(crate) fn reset_marker(&self) -> PathBuf {
        self.data_dir.join("sc-login-reset")
    }
}
