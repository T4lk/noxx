//! The app's model entity: everything the views show, plus the [`Backend`]
//! that fetches it and plays music. Views read `AppState` and call its
//! methods; only the backend does I/O. The demo backend (`crate::demo`) is
//! the default until `noxx-core` / `noxx-audio` are wired in.

use crate::model::*;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A backend answer. Runtime-agnostic: the real backend can run the work on
/// its own tokio runtime and hand back a oneshot receiver.
pub type Fut<T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'static>>;

/// Pushed by the backend (engine and sync), drained on the UI thread.
#[derive(Clone, Debug)]
pub enum BackendEvent {
    /// Playback position, a few times a second while playing.
    Position { ms: u64, duration_ms: u64 },
    /// Playing / paused / buffering changed.
    State { playing: bool, loading: bool },
    /// The current song finished by itself.
    Ended,
    /// The current song could not be played (`message` is for the user). `stay`: the
    /// trouble isn't the song (no connection), so skipping to the next one won't help.
    Error { key: String, message: String, stay: bool },
    /// Likes or playlists changed (sync, another window): reload the library.
    LibraryChanged,
    /// A download moved on.
    Download(DownloadRow),
    /// Sign-in state changed.
    Account(AccountInfo),
    /// The sign-in window opened, or its login is being taken over.
    SignIn(SignInStep),
    /// Something to tell the user.
    Toast(String),
    /// Something that went wrong (error toast).
    ToastError(String),
    /// The mixes were remade: Home and Discover reload.
    MixesChanged,
    /// Discord Rich Presence connected, dropped or shows another song.
    Discord(crate::integrations::DiscordInfo),
    /// An import read `read` of `total` entries of a long list (0 = unknown).
    ImportReading { job: String, read: usize, total: usize },
    /// An import looked up one more song (`index` into the list being matched).
    ImportStep {
        job: String,
        done: usize,
        #[allow(dead_code)]
        total: usize,
        matched: usize,
        index: usize,
        status: crate::imports::RowStatus,
    },
}

/// What the views need from the rest of noxx. Queries return futures;
/// engine commands return at once and report through [`BackendEvent`]s.
pub trait Backend: 'static {
    /// The event stream (called once at startup).
    fn events(&self) -> flume::Receiver<BackendEvent>;

    // ---- settings and account
    fn load_prefs(&self) -> Prefs;
    fn save_prefs(&self, prefs: &Prefs);
    fn account(&self) -> Fut<AccountInfo>;
    /// Connects SoundCloud in noxx's own sign-in window, or (`browser`) with the bookmark in
    /// the user's browser.
    fn sign_in(&self, browser: bool) -> Fut<AccountInfo>;
    fn has_sign_in_window(&self) -> bool {
        false
    }
    /// Brings an open sign-in window to the front; false when there is none.
    fn show_sign_in_window(&self) -> bool {
        false
    }
    /// Closes the sign-in window and goes on with its login.
    fn finish_sign_in(&self) {}
    /// Ends the sign-in that is going on.
    fn cancel_sign_in(&self) {}
    fn sign_out(&self) -> Fut<AccountInfo>;

    // ---- browsing
    fn home(&self) -> Fut<HomeFeed>;
    fn refresh_mixes(&self) -> Fut<HomeFeed>;
    fn search(&self, source: Source, query: String, offset: usize) -> Fut<SearchPage>;
    fn discover(&self) -> Fut<DiscoverFeed>;
    fn library(&self) -> Fut<LibrarySnapshot>;
    fn playlist(&self, id: String) -> Fut<PlaylistPage>;
    fn album(&self, id: String) -> Fut<PlaylistPage>;
    fn mix(&self, id: String) -> Fut<PlaylistPage>;
    fn artist(&self, id: String) -> Fut<ArtistPage>;
    /// The next page of an artist's uploads (`next` is the cursor from the page before).
    fn artist_tracks(&self, _id: String, _next: String) -> Fut<ArtistTracks> {
        Box::pin(async { Ok(ArtistTracks::default()) })
    }
    fn lyrics(&self, track: TrackRow) -> Fut<Lyrics>;
    /// Lyrics lines translated to `to` (one per line, blank lines kept).
    fn translate_lyrics(&self, _lines: Vec<String>, _to: String) -> Fut<Vec<String>> {
        Box::pin(async { Err(anyhow::anyhow!("Translation isn't available")) })
    }
    /// Songs like `seed`, none of `avoid` (keys).
    fn radio(&self, seed: TrackRow, avoid: Vec<String>) -> Fut<Vec<TrackRow>>;
    /// My Wave.
    fn wave(&self, refresh: bool) -> Fut<Vec<TrackRow>>;
    /// More My Wave songs, none of `avoid` (keys): the carousel never runs out.
    fn wave_more(&self, _avoid: Vec<String>) -> Fut<Vec<TrackRow>> {
        self.wave(true)
    }

    // ---- library changes
    fn set_liked(&self, track: TrackRow, liked: bool) -> Fut<bool>;
    fn create_playlist(&self, name: String) -> Fut<PlaylistCard>;
    fn add_to_playlist(&self, playlist_id: String, track: TrackRow) -> Fut<bool>;
    fn remove_from_playlist(&self, playlist_id: String, track_key: String) -> Fut<()>;
    fn rename_playlist(&self, playlist_id: String, name: String) -> Fut<()>;
    fn delete_playlist(&self, playlist_id: String) -> Fut<()>;
    /// Reads a list to import (`job` tags its `ImportReading` events).
    fn import_fetch(&self, job: String, link: crate::imports::ImportLink) -> Fut<crate::imports::ImportPreview>;
    /// Matches the list `import_fetch` read for `job` and saves it (a new playlist called
    /// `name`, or into `target`), reporting each song with `ImportStep`.
    fn import_run(&self, job: String, name: String, target: Option<String>, prefer: String) -> Fut<crate::imports::ImportResult>;
    /// Stops `import_run` for `job` (its result then says `cancelled`).
    fn import_cancel(&self, job: String);
    fn download(&self, tracks: Vec<TrackRow>) -> Fut<DownloadStart>;
    fn follow(&self, artist_id: String, on: bool) -> Fut<bool>;
    fn clear_history(&self) -> Fut<()>;
    /// Wrapped for the `back`-th period before the current one (0 = this week / month / year).
    fn wrapped(&self, _period: WrapPeriod, _back: u32) -> Fut<Wrapped> {
        Box::pin(async { Err(anyhow::anyhow!("Wrapped isn't available")) })
    }

    // ---- engine
    fn play(&self, track: &TrackRow, start_ms: u64);
    fn pause(&self);
    fn resume(&self);
    fn seek(&self, ms: u64);
    fn stop(&self);
    /// 0..=100 (the engine applies the cubic curve).
    fn set_volume(&self, volume: f32);
    fn set_sound(&self, sound: &SoundPrefs);
    /// The song after the current one, for crossfade and preloading.
    fn preload(&self, next: Option<&TrackRow>, crossfade_secs: f32);
    /// Visualizer bins (64, 0..1) of what is playing now; empty when there is no engine.
    fn spectrum(&self) -> Vec<f32> {
        Vec::new()
    }
    /// The mini player's visualizer levels (48, 0..1, bass to treble); empty when there is no engine.
    fn levels(&self) -> Vec<f32> {
        Vec::new()
    }

    // ---- saved state, storage and tools (crate::prefs_bridge)
    /// Volume, shuffle, repeat, recent searches and the session of the last run.
    fn restore_player(&self) -> Option<crate::prefs_bridge::SavedPlayer> {
        None
    }
    /// Output device names for the device picker. Listing them can take a while
    /// (ALSA probes every card, Android asks the AudioManager), so it runs off the UI thread.
    fn output_devices(&self) -> Fut<Vec<String>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    /// Song cache numbers; `clear` empties the caches first.
    fn cache_info(&self, _clear: bool) -> Fut<crate::prefs_bridge::CacheInfo> {
        Box::pin(async { Err(anyhow::anyhow!("Not available")) })
    }
    /// yt-dlp status; `install` downloads it.
    fn ytdlp(&self, _install: bool) -> Fut<crate::prefs_bridge::ToolsInfo> {
        Box::pin(async { Err(anyhow::anyhow!("Not available")) })
    }
    fn rescan_local(&self) -> Fut<()> {
        Box::pin(async { Ok(()) })
    }
    fn check_update(&self) -> Fut<crate::prefs_bridge::UpdateCheck> {
        Box::pin(async { Err(anyhow::anyhow!("Not available")) })
    }
    /// Downloads and verifies the update; returns the installer / AppImage path.
    fn download_update(&self) -> Fut<std::path::PathBuf> {
        Box::pin(async { Err(anyhow::anyhow!("Not available")) })
    }

    // ---- integrations (crate::integrations)
    /// Spotify sign-in state; `check` asks Spotify whether it still works.
    fn spotify(&self, _check: bool) -> Fut<crate::integrations::SpotifyInfo> {
        Box::pin(async { Err(anyhow::anyhow!("Spotify isn't available")) })
    }
    /// Signs in to Spotify with a pasted `sp_dc` cookie value.
    fn spotify_cookie(&self, _sp_dc: String) -> Fut<crate::integrations::SpotifyInfo> {
        Box::pin(async { Err(anyhow::anyhow!("Spotify isn't available")) })
    }
    fn spotify_sign_out(&self) -> Fut<crate::integrations::SpotifyInfo> {
        Box::pin(async { Err(anyhow::anyhow!("Spotify isn't available")) })
    }
    /// Reads the SoundCloud likes now.
    fn sync_likes(&self) -> Fut<crate::integrations::LikesSync> {
        Box::pin(async { Err(anyhow::anyhow!("Not available")) })
    }
    fn likes_synced_at(&self) -> Option<std::time::SystemTime> {
        None
    }
    /// The Spotify account's Liked songs for the Likes page (cached; `refresh` reads Spotify)
    /// and whether a Spotify account is signed in.
    fn spotify_likes(&self, _refresh: bool) -> Fut<(Vec<TrackRow>, bool)> {
        Box::pin(async { Ok((Vec::new(), false)) })
    }
    /// Discord Rich Presence status and look.
    fn discord(&self) -> Option<(crate::integrations::DiscordInfo, crate::integrations::DiscordConfig)> {
        None
    }
    fn set_discord_config(&self, _cfg: crate::integrations::DiscordConfig) -> Fut<crate::integrations::DiscordConfig> {
        Box::pin(async { Err(anyhow::anyhow!("Not available")) })
    }
}

#[derive(Clone, Debug)]
pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(v) => Some(v),
            _ => None,
        }
    }

    /// The error of a failed load.
    pub fn failed(&self) -> Option<&str> {
        match self {
            Load::Failed(e) => Some(e),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageKey {
    Playlist(String),
    Album(String),
    Mix(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
}

/// "Connected as …", and how long for when the login doesn't last.
fn connected_text(a: &AccountInfo) -> String {
    let who = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("your account");
    match a.ends_at {
        Some(t) => format!("Connected as {who} until {}", crate::integrations::day_time(t)),
        None => format!("Connected as {who}"),
    }
}

/// Where connecting SoundCloud is, shown until it is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInStep {
    /// The sign-in window is open. `again`: it had closed before the login was there.
    Open { again: bool },
    /// Taking over the login.
    Finishing,
    /// Connected; what to say.
    Done(String),
}

/// Things the shell reacts to (toasts, theme).
#[derive(Clone, Debug)]
pub enum AppEvent {
    Toast(String, ToastKind),
    PrefsChanged,
    TrackChanged,
    /// `AppState::sign_in_step` changed.
    SignIn,
    /// Go to Settings (the tray popup's Settings).
    OpenSettings,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sleep {
    At(Instant),
    EndOfTrack,
}

pub struct AppState {
    backend: Rc<dyn Backend>,
    pub prefs: Prefs,
    pub player: PlayerState,
    pub account: AccountInfo,
    /// Counts sign-ins: only the last one started has a say.
    sign_in_seq: u64,
    /// A sign-in is going on.
    signing_in: bool,
    pub sign_in_step: Option<SignInStep>,
    pub home: Load<HomeFeed>,
    pub discover: Load<DiscoverFeed>,
    /// A "more My Wave" fetch is in flight.
    wave_loading: bool,
    /// Fetches in a row that found nothing new (stops asking after 3).
    wave_dry: u8,
    pub library: Load<LibrarySnapshot>,
    pub search: Option<Load<SearchPage>>,
    pub search_source: Source,
    pub recent_searches: Vec<String>,
    pub pages: HashMap<PageKey, Load<PlaylistPage>>,
    /// Wrapped by period and how many periods back.
    pub wrapped: HashMap<(WrapPeriod, u32), Load<Wrapped>>,
    pub artists: HashMap<String, Load<ArtistPage>>,
    pub lyrics: HashMap<String, Load<Lyrics>>,
    /// Lyrics translations by "track key|language", one entry per lyrics line.
    pub translations: HashMap<String, Load<Vec<String>>>,
    /// Songs whose translation was switched against the Auto-translate setting.
    pub tr_toggled: HashSet<String>,
    /// Keys of liked songs (the truth for every heart in every list).
    pub liked: HashSet<String>,
    /// The combined Likes page (noxx, SoundCloud, Spotify): see [`crate::likes`].
    pub likes_page: crate::likes::LikesState,
    /// What the History, My files, Downloads and Playlists search fields hold.
    pub lib_query: crate::likes::LibQuery,
    pub sleep: Option<Sleep>,
    /// A running preset blend (dropping it stops it) and where it has got to.
    sound_tween: Option<Task<()>>,
    sound_now: Option<SoundPrefs>,
    /// The playlist import running or just finished (`crate::imports`).
    pub import: Option<crate::imports::ImportJob>,
    pub(crate) import_seq: u64,
    /// The import dialog is open (a finished import toasts only when it isn't).
    pub import_visible: bool,
    pub(crate) import_painted: Instant,
    pub(crate) import_paint_due: bool,
    /// Cache, yt-dlp, update and output device info for Settings.
    pub sys: crate::prefs_bridge::SysInfo,
    /// Spotify, Discord and likes-sync state for Settings > Integrations.
    pub integrations: crate::integrations::Integrations,
    /// The song in the bar is not in the engine (the restored session, or playback stopped):
    /// play loads it, from `position_ms`.
    session_pending: bool,
    search_seq: u64,
    /// What the results (or the search in flight) are for.
    search_query: String,
    /// Bumped with every library reload: only the latest snapshot counts.
    library_seq: u64,
    /// Bumped with every heart: a snapshot read before it would flip the heart back.
    like_seq: u64,
    refill: crate::queue::Refill,
    /// Bumped when a list starts or a radio is asked for: only the latest of them plays.
    play_seq: u64,
    error_streak: u32,
}

impl EventEmitter<AppEvent> for AppState {}

impl AppState {
    pub fn new(backend: Rc<dyn Backend>, cx: &mut Context<Self>) -> Self {
        let prefs = backend.load_prefs();
        let mut player = PlayerState::default();
        let mut recent_searches = Vec::new();
        let mut session_pending = false;
        if let Some(saved) = backend.restore_player() {
            session_pending = saved.apply(&mut player);
            recent_searches = saved.recent_searches;
        }
        if cfg!(target_os = "android") {
            // The phone's volume keys drive the system's music volume: noxx's own gain stays
            // at full (a lower one saved before had no slider on the phone to raise it).
            player.volume = 100.0;
            player.last_volume = 100.0;
        }
        backend.set_volume(player.volume);
        backend.set_sound(&prefs.sound);
        player.rng = crate::queue::fresh_seed();
        let mut me = AppState {
            backend,
            prefs,
            player,
            account: AccountInfo::default(),
            sign_in_seq: 0,
            signing_in: false,
            sign_in_step: None,
            home: Load::Loading,
            discover: Load::Loading,
            wave_loading: false,
            wave_dry: 0,
            library: Load::Loading,
            search: None,
            search_source: Source::SoundCloud,
            recent_searches,
            pages: HashMap::new(),
            wrapped: HashMap::new(),
            artists: HashMap::new(),
            lyrics: HashMap::new(),
            translations: HashMap::new(),
            tr_toggled: HashSet::new(),
            liked: HashSet::new(),
            likes_page: Default::default(),
            lib_query: Default::default(),
            sleep: None,
            sound_tween: None,
            sound_now: None,
            import: None,
            import_seq: 0,
            import_visible: false,
            import_painted: Instant::now(),
            import_paint_due: false,
            sys: Default::default(),
            integrations: Default::default(),
            session_pending,
            search_seq: 0,
            search_query: String::new(),
            library_seq: 0,
            like_seq: 0,
            refill: Default::default(),
            play_seq: 0,
            error_streak: 0,
        };
        me.start(cx);
        me
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let rx = self.backend.events();
        cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv_async().await {
                if this.update(cx, |s, cx| s.on_backend(ev, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        self.reload_library(cx);
        self.load_home(cx);
        self.load_discover(cx);
        let f = self.backend.account();
        self.run(f, cx, |s, a, cx| {
            s.account = a;
            cx.notify();
        });
        self.check_spotify_later(cx);
        self.load_spotify_likes(false, cx);
        // Automatic updates: look once, a little after start, and say so only if there is one.
        if self.prefs.updates_auto {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(8)).await;
                let _ = this.update(cx, |s, cx| s.check_update_quietly(cx));
            })
            .detach();
        }
        // Sleep timer ticker.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |s, cx| {
                    if let Some(Sleep::At(at)) = s.sleep {
                        if Instant::now() >= at {
                            s.sleep = None;
                            s.pause(cx);
                            s.toast("Sleep timer: paused", cx);
                        }
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Await `fut` and apply its result on the UI thread (errors → toast).
    fn run<T: Send + 'static>(
        &self,
        fut: Fut<T>,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let r = fut.await;
            let _ = this.update(cx, |s, cx| match r {
                Ok(v) => apply(s, v, cx),
                Err(e) => s.toast_err(format!("{e:#}"), cx),
            });
        })
        .detach();
    }

    /// Like [`run`](Self::run) but the error is handled by `fail`.
    fn run_or<T: Send + 'static>(
        &self,
        fut: Fut<T>,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, anyhow::Result<T>, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let r = fut.await;
            let _ = this.update(cx, |s, cx| apply(s, r, cx));
        })
        .detach();
    }

    pub(crate) fn backend(&self) -> Rc<dyn Backend> {
        self.backend.clone()
    }

    pub fn toast(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        cx.emit(AppEvent::Toast(text.into(), ToastKind::Info));
    }

    pub fn toast_err(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        cx.emit(AppEvent::Toast(text.into(), ToastKind::Error));
    }

    // ------------------------------------------------------------ loading

    pub fn reload_library(&mut self, cx: &mut Context<Self>) {
        self.library_seq += 1;
        let (seq, likes) = (self.library_seq, self.like_seq);
        let f = self.backend.library();
        self.run_or(f, cx, move |s, r, cx| {
            if s.library_seq != seq {
                return;
            }
            if s.like_seq != likes {
                return s.reload_library(cx);
            }
            match r {
                Ok(mut lib) => {
                    if let Load::Ready(old) = &s.library {
                        lib.keep_running_downloads(&old.downloads);
                    }
                    s.library = Load::Ready(lib);
                    s.rebuild_likes();
                }
                Err(e) => s.library = Load::Failed(format!("{e:#}")),
            }
            cx.notify();
        });
    }

    pub fn load_home(&mut self, cx: &mut Context<Self>) {
        let f = self.backend.home();
        self.run_or(f, cx, |s, r, cx| {
            s.home = match r {
                Ok(h) => Load::Ready(h),
                Err(e) => Load::Failed(format!("{e:#}")),
            };
            cx.notify();
        });
    }

    pub fn refresh_mixes(&mut self, cx: &mut Context<Self>) {
        // Show the building state at once (the tile's spinner); the feed brings the real one.
        if let Load::Ready(h) = &mut self.home {
            h.mixes_building = true;
            cx.notify();
        }
        let f = self.backend.refresh_mixes();
        self.run_or(f, cx, |s, r, cx| {
            match r {
                Ok(h) => {
                    let made = !h.made_for_you.is_empty();
                    s.home = Load::Ready(h);
                    if made {
                        s.toast("Your mixes are ready", cx);
                    } else {
                        s.toast("Not enough plays for mixes yet: like and play a few more songs", cx);
                    }
                }
                Err(e) => {
                    if let Load::Ready(h) = &mut s.home {
                        h.mixes_building = false;
                    }
                    s.toast_err(format!("Couldn't make mixes: {e:#}"), cx);
                }
            }
            cx.notify();
        });
    }

    pub fn load_discover(&mut self, cx: &mut Context<Self>) {
        let f = self.backend.discover();
        self.run_or(f, cx, |s, r, cx| {
            s.discover = match r {
                Ok(d) => Load::Ready(d),
                Err(e) => Load::Failed(format!("{e:#}")),
            };
            cx.notify();
        });
    }

    pub fn refresh_wave(&mut self, cx: &mut Context<Self>) {
        self.wave_dry = 0;
        let f = self.backend.wave(true);
        self.run(f, cx, |s, wave, cx| {
            if let Load::Ready(d) = &mut s.discover {
                d.wave = wave;
            }
            cx.notify();
        });
    }

    /// Append more My Wave songs (no repeats). Discover calls it as the
    /// carousel nears its end, so it never runs out.
    pub fn extend_wave(&mut self, cx: &mut Context<Self>) {
        let Load::Ready(d) = &self.discover else { return };
        if self.wave_loading || self.wave_dry >= 3 || d.wave.is_empty() || d.wave.len() >= 600 {
            return;
        }
        self.wave_loading = true;
        let avoid: Vec<String> = d.wave.iter().map(|t| t.key.clone()).collect();
        let f = self.backend.wave_more(avoid);
        cx.spawn(async move |this, cx| {
            let r = f.await;
            let _ = this.update(cx, |s, cx| {
                s.wave_loading = false;
                match r {
                    Ok(more) => {
                        if let Load::Ready(d) = &mut s.discover {
                            let seen: std::collections::HashSet<String> = d.wave.iter().map(|t| t.key.clone()).collect();
                            let before = d.wave.len();
                            d.wave.extend(more.into_iter().filter(|t| !seen.contains(&t.key)));
                            s.wave_dry = if d.wave.len() > before { 0 } else { s.wave_dry + 1 };
                        }
                        cx.notify();
                    }
                    Err(e) => {
                        s.wave_dry += 1;
                        log::warn!("wave: more: {e:#}");
                    }
                }
            });
        })
        .detach();
    }

    /// Search `query` on the current source (results replace the last search).
    pub fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        if self.prefs.search_history {
            self.recent_searches.retain(|r| !r.eq_ignore_ascii_case(&q));
            self.recent_searches.insert(0, q.clone());
            self.recent_searches.truncate(12);
        }
        self.search_seq += 1;
        let seq = self.search_seq;
        self.search = Some(Load::Loading);
        self.search_query = q.clone();
        cx.notify();
        let f = self.backend.search(self.search_source, q, 0);
        self.run_or(f, cx, move |s, r, cx| {
            if s.search_seq != seq {
                return;
            }
            s.search = Some(match r {
                Ok(p) => Load::Ready(p),
                Err(e) => Load::Failed(format!("{e:#}")),
            });
            cx.notify();
        });
    }

    /// Next page of the current search (infinite scroll).
    pub fn search_more(&mut self, cx: &mut Context<Self>) {
        let Some(Load::Ready(p)) = &self.search else {
            return;
        };
        if !p.has_more {
            return;
        }
        let (q, src, off) = (p.query.clone(), p.source, p.tracks.len());
        let seq = self.search_seq;
        if let Some(Load::Ready(p)) = &mut self.search {
            p.has_more = false;
        }
        let f = self.backend.search(src, q, off);
        self.run(f, cx, move |s, more, cx| {
            if s.search_seq != seq {
                return;
            }
            if let Some(Load::Ready(p)) = &mut s.search {
                p.tracks.extend(more.tracks);
                p.has_more = more.has_more;
            }
            cx.notify();
        });
    }

    pub fn set_search_source(&mut self, src: Source, cx: &mut Context<Self>) {
        self.search_source = src;
        // Also while the last search is still loading or failed: its answer is for the old source.
        if self.search.is_some() {
            let q = self.search_query.clone();
            self.search(&q, cx);
        }
        cx.notify();
    }

    pub fn clear_recent_searches(&mut self, cx: &mut Context<Self>) {
        self.recent_searches.clear();
        cx.notify();
    }

    /// A page is opened (again): what failed to load last time gets another try.
    pub fn retry_failed(&mut self, cx: &mut Context<Self>) {
        self.pages.retain(|_, p| !matches!(p, Load::Failed(_)));
        self.artists.retain(|_, a| !matches!(a, Load::Failed(_)));
        if matches!(self.home, Load::Failed(_)) {
            self.home = Load::Loading;
            self.load_home(cx);
        }
        if matches!(self.discover, Load::Failed(_)) {
            self.discover = Load::Loading;
            self.load_discover(cx);
        }
    }

    /// Load a playlist / album / mix page once (cached).
    pub fn ensure_page(&mut self, key: &PageKey, cx: &mut Context<Self>) {
        if self.pages.contains_key(key) {
            return;
        }
        self.pages.insert(key.clone(), Load::Loading);
        let f = match key {
            PageKey::Playlist(id) => self.backend.playlist(id.clone()),
            PageKey::Album(id) => self.backend.album(id.clone()),
            PageKey::Mix(id) => self.backend.mix(id.clone()),
        };
        let k = key.clone();
        self.run_or(f, cx, move |s, r, cx| {
            s.pages.insert(
                k,
                match r {
                    Ok(p) => Load::Ready(p),
                    Err(e) => Load::Failed(format!("{e:#}")),
                },
            );
            cx.notify();
        });
    }

    /// Loads a Wrapped. Shown ones stay up while a fresh one loads (listening changes them).
    pub fn load_wrapped(&mut self, period: WrapPeriod, back: u32, cx: &mut Context<Self>) {
        let key = (period, back);
        if !matches!(self.wrapped.get(&key), Some(Load::Ready(_))) {
            self.wrapped.insert(key, Load::Loading);
        }
        let f = self.backend.wrapped(period, back);
        self.run_or(f, cx, move |s, r, cx| {
            match r {
                Ok(w) => {
                    s.wrapped.insert(key, Load::Ready(w));
                }
                Err(e) => {
                    if !matches!(s.wrapped.get(&key), Some(Load::Ready(_))) {
                        s.wrapped.insert(key, Load::Failed(format!("{e:#}")));
                    }
                }
            }
            cx.notify();
        });
    }

    pub fn ensure_artist(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.artists.contains_key(id) {
            return;
        }
        self.artists.insert(id.to_string(), Load::Loading);
        let f = self.backend.artist(id.to_string());
        let k = id.to_string();
        self.run_or(f, cx, move |s, r, cx| {
            s.artists.insert(
                k,
                match r {
                    Ok(p) => Load::Ready(p),
                    Err(e) => Load::Failed(format!("{e:#}")),
                },
            );
            cx.notify();
        });
    }

    /// Loads the next page of an artist's uploads (infinite scroll of "All tracks").
    pub fn artist_more(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(Load::Ready(a)) = self.artists.get_mut(id) else {
            return;
        };
        let Some(next) = a.tracks_next.clone() else {
            return;
        };
        if a.tracks_loading || a.tracks_failed {
            return;
        }
        a.tracks_loading = true;
        let f = self.backend.artist_tracks(a.artist.id.clone(), next);
        let k = id.to_string();
        self.run_or(f, cx, move |s, r, cx| {
            if let Some(Load::Ready(a)) = s.artists.get_mut(&k) {
                match r {
                    Ok(p) => a.merge_tracks(p.tracks, p.next),
                    Err(e) => {
                        // Stay on this cursor; the next scroll tries again.
                        a.tracks_loading = false;
                        a.tracks_failed = true;
                        s.toast_err(format!("{e:#}"), cx);
                    }
                }
            }
            cx.notify();
        });
    }

    pub fn ensure_lyrics(&mut self, t: &TrackRow, cx: &mut Context<Self>) {
        if self.lyrics.contains_key(&t.key) {
            return;
        }
        self.lyrics.insert(t.key.clone(), Load::Loading);
        let f = self.backend.lyrics(t.clone());
        let k = t.key.clone();
        self.run_or(f, cx, move |s, r, cx| {
            s.lyrics.insert(
                k,
                match r {
                    Ok(l) => Load::Ready(l),
                    Err(e) => Load::Failed(format!("{e:#}")),
                },
            );
            cx.notify();
        });
    }

    /// Whether this song's lyrics show their translation (lyrics.js `trActive`).
    pub fn translation_on(&self, key: &str) -> bool {
        self.prefs.lyrics_translate && (self.prefs.lyrics_auto_translate != self.tr_toggled.contains(key))
    }

    pub fn toggle_translation(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.tr_toggled.remove(key) {
            self.tr_toggled.insert(key.to_string());
        }
        cx.notify();
    }

    /// The translation of a song's lyrics in the chosen language, loaded once.
    pub fn translation(&mut self, key: &str, cx: &mut Context<Self>) -> Option<&Load<Vec<String>>> {
        let tk = format!("{key}|{}", self.prefs.lyrics_lang);
        if !self.translations.contains_key(&tk) {
            let lines: Vec<String> = match self.lyrics.get(key).and_then(|l| l.ready()) {
                Some(l) if l.synced => l.lines.iter().map(|x| x.text.clone()).collect(),
                Some(l) => l.plain.clone(),
                None => return None,
            };
            if lines.iter().all(|l| l.trim().is_empty()) {
                return None;
            }
            self.translations.insert(tk.clone(), Load::Loading);
            let f = self.backend.translate_lyrics(lines, self.prefs.lyrics_lang.clone());
            let k = tk.clone();
            self.run_or(f, cx, move |s, r, cx| {
                let v = match r {
                    Ok(v) => Load::Ready(v),
                    Err(e) => {
                        s.toast_err(format!("Translation failed: {e:#}"), cx);
                        Load::Failed(format!("{e:#}"))
                    }
                };
                s.translations.insert(k, v);
                cx.notify();
            });
        }
        self.translations.get(&tk)
    }

    pub fn toggle_follow(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(Load::Ready(a)) = self.artists.get(id) else {
            return;
        };
        let on = !a.following;
        let f = self.backend.follow(id.to_string(), on);
        let k = id.to_string();
        self.run(f, cx, move |s, on, cx| {
            if let Some(Load::Ready(a)) = s.artists.get_mut(&k) {
                a.following = on;
            }
            cx.notify();
        });
    }

    // ------------------------------------------------------------ library

    pub fn is_liked(&self, key: &str) -> bool {
        self.liked.contains(key)
    }

    pub fn likes(&self) -> &[TrackRow] {
        self.library.ready().map(|l| l.likes.as_slice()).unwrap_or(&[])
    }

    pub fn toggle_like(&mut self, t: &TrackRow, cx: &mut Context<Self>) {
        crate::system::haptic::tick(crate::system::haptic::HapticKind::Toggle);
        let on = !self.is_liked(&t.key);
        if !on && self.unlike_merged(t, cx) {
            return;
        }
        self.set_like(t, on, true, cx);
    }

    /// Likes / unlikes one noxx or SoundCloud entry (`toast`: say so).
    pub(crate) fn set_like(&mut self, t: &TrackRow, on: bool, toast: bool, cx: &mut Context<Self>) {
        // Optimistic: the heart flips at once, the backend confirms.
        self.like_seq += 1;
        let to_sc = self.account.signed_in && mirrored_to_sc(t);
        if on {
            self.liked.insert(t.key.clone());
            if let Load::Ready(lib) = &mut self.library {
                let mut t = t.clone();
                t.liked = true;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .ok();
                // It says "SoundCloud" once SoundCloud has it.
                lib.like_info.insert(t.key.clone(), LikeInfo { source: LikeSource::Noxx, liked_at: now });
                lib.likes.insert(0, t);
            }
        } else {
            self.liked.remove(&t.key);
            if let Load::Ready(lib) = &mut self.library {
                lib.likes.retain(|x| x.key != t.key);
                lib.like_info.remove(&t.key);
            }
        }
        self.rebuild_likes();
        // A heart that goes to SoundCloud too only says something when it can't get there now.
        if toast && let Some(text) = like_text(on, to_sc, &self.account) {
            self.toast(text, cx);
        }
        cx.notify();
        let f = self.backend.set_liked(t.clone(), on);
        let key = t.key.clone();
        self.run_or(f, cx, move |s, r, cx| {
            if let Err(e) = r {
                // Roll back.
                if on {
                    s.liked.remove(&key);
                } else {
                    s.liked.insert(key.clone());
                }
                s.toast_err(format!("Couldn't change the like: {e:#}"), cx);
                s.reload_library(cx);
            }
        });
    }

    pub fn create_playlist(&mut self, name: String, add: Option<TrackRow>, cx: &mut Context<Self>) {
        let f = self.backend.create_playlist(name);
        self.run(f, cx, move |s, card, cx| {
            s.toast(format!("Created “{}”", card.title), cx);
            if let Some(t) = add {
                s.add_to_playlist(&card.id, &card.title.clone(), &t, cx);
            }
            if let Load::Ready(lib) = &mut s.library {
                lib.local_playlists.insert(0, card);
            }
            cx.notify();
        });
    }

    pub fn add_to_playlist(&mut self, id: &str, name: &str, t: &TrackRow, cx: &mut Context<Self>) {
        let f = self.backend.add_to_playlist(id.to_string(), t.clone());
        let name = name.to_string();
        let pid = id.to_string();
        self.run(f, cx, move |s, added, cx| {
            if added {
                s.toast(format!("Added to {name}"), cx);
                s.pages.remove(&PageKey::Playlist(pid.clone()));
                if let Load::Ready(lib) = &mut s.library
                    && let Some(p) = lib.local_playlists.iter_mut().find(|p| p.id == pid)
                {
                    p.track_count += 1;
                }
            } else {
                s.toast(format!("Already in {name}"), cx);
            }
            cx.notify();
        });
    }

    pub fn remove_from_playlist(&mut self, id: &str, key: &str, cx: &mut Context<Self>) {
        let pk = PageKey::Playlist(id.to_string());
        if let Some(Load::Ready(p)) = self.pages.get_mut(&pk) {
            p.tracks.retain(|t| t.key != key);
            p.card.track_count = p.tracks.len();
        }
        if let Load::Ready(lib) = &mut self.library
            && let Some(p) = lib.local_playlists.iter_mut().find(|p| p.id == id)
        {
            p.track_count = p.track_count.saturating_sub(1);
        }
        cx.notify();
        let f = self.backend.remove_from_playlist(id.to_string(), key.to_string());
        self.run(f, cx, |s, _, cx| s.toast("Removed from the playlist", cx));
    }

    pub fn rename_playlist(&mut self, id: &str, name: String, cx: &mut Context<Self>) {
        let pk = PageKey::Playlist(id.to_string());
        if let Some(Load::Ready(p)) = self.pages.get_mut(&pk) {
            p.card.title = name.clone();
        }
        if let Load::Ready(lib) = &mut self.library
            && let Some(p) = lib.local_playlists.iter_mut().find(|p| p.id == id)
        {
            p.title = name.clone();
        }
        cx.notify();
        let f = self.backend.rename_playlist(id.to_string(), name);
        self.run(f, cx, |s, _, cx| s.toast("Playlist renamed", cx));
    }

    pub fn delete_playlist(&mut self, id: &str, cx: &mut Context<Self>) {
        self.pages.remove(&PageKey::Playlist(id.to_string()));
        if let Load::Ready(lib) = &mut self.library {
            lib.local_playlists.retain(|p| p.id != id);
        }
        cx.notify();
        let f = self.backend.delete_playlist(id.to_string());
        self.run(f, cx, |s, _, cx| s.toast("Playlist deleted", cx));
    }

    pub fn download(&mut self, tracks: Vec<TrackRow>, cx: &mut Context<Self>) {
        let f = self.backend.download(tracks);
        self.run(f, cx, |s, r, cx| {
            let (text, bad) = r.text();
            if bad { s.toast_err(text, cx) } else { s.toast(text, cx) }
        });
    }

    pub fn clear_history(&mut self, cx: &mut Context<Self>) {
        let f = self.backend.clear_history();
        self.run(f, cx, |s, _, cx| {
            if let Load::Ready(lib) = &mut s.library {
                lib.history.clear();
            }
            s.toast("History cleared", cx);
            cx.notify();
        });
    }

    /// Connects SoundCloud: in the sign-in window, or with the user's own browser (`browser`,
    /// and wherever that window isn't available).
    pub fn sign_in(&mut self, browser: bool, cx: &mut Context<Self>) {
        if !browser && self.backend.show_sign_in_window() {
            return;
        }
        let browser = browser || !self.backend.has_sign_in_window();
        self.sign_in_seq += 1;
        let seq = self.sign_in_seq;
        self.signing_in = true;
        self.set_sign_in_step(None, cx);
        // Android: the page opens inside noxx, and the outcome is a toast, not the window's card.
        let in_app = noxx_core::platform::has_web_login();
        if browser && !in_app {
            self.toast("Follow the steps in your browser to connect SoundCloud", cx);
        }
        let f = self.backend.sign_in(browser);
        self.run_or(f, cx, move |s, r, cx| {
            // Another sign-in was started meanwhile.
            if s.sign_in_seq != seq {
                return;
            }
            s.signing_in = false;
            match r {
                Ok(a) if in_app => {
                    if a.signed_in {
                        s.toast(connected_text(&a), cx);
                    }
                    s.set_account(a, cx);
                    s.reload_library(cx);
                }
                Ok(a) => {
                    s.set_sign_in_step(a.signed_in.then(|| SignInStep::Done(connected_text(&a))), cx);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(std::time::Duration::from_secs(6)).await;
                        let _ = this.update(cx, |s, cx| {
                            if s.sign_in_seq == seq {
                                s.set_sign_in_step(None, cx);
                            }
                        });
                    })
                    .detach();
                    s.set_account(a, cx);
                    s.reload_library(cx);
                }
                Err(e) => {
                    s.set_sign_in_step(None, cx);
                    s.toast_err(format!("{e:#}"), cx)
                }
            }
        });
    }

    fn set_sign_in_step(&mut self, step: Option<SignInStep>, cx: &mut Context<Self>) {
        if self.sign_in_step != step {
            self.sign_in_step = step;
            cx.emit(AppEvent::SignIn);
            cx.notify();
        }
    }

    /// "Finish": the sign-in window closes and its login is taken over.
    pub fn finish_sign_in(&mut self) {
        self.backend.finish_sign_in();
    }

    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        // What still comes from it is ignored.
        self.sign_in_seq += 1;
        self.signing_in = false;
        self.backend.cancel_sign_in();
        self.set_sign_in_step(None, cx);
    }

    pub fn has_sign_in_window(&self) -> bool {
        self.backend.has_sign_in_window()
    }

    fn set_account(&mut self, a: AccountInfo, cx: &mut Context<Self>) {
        let works = |a: &AccountInfo| a.signed_in && !a.expired;
        let changed = a.signed_in != self.account.signed_in || works(&a) != works(&self.account);
        self.account = a;
        if changed {
            // SoundCloud's mixes, stations and playlists come and go with the account.
            self.load_home(cx);
            self.load_discover(cx);
            self.reload_library(cx);
        }
        cx.notify();
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        let f = self.backend.sign_out();
        self.run(f, cx, |s, a, cx| {
            s.set_account(a, cx);
            s.toast("Disconnected", cx);
        });
    }

    pub fn block(&mut self, b: Blocked, cx: &mut Context<Self>) {
        let msg = match &b {
            Blocked::Song { title, .. } => format!("You won't hear “{title}” again"),
            Blocked::Artist { name } => format!("You won't hear {name} again"),
        };
        self.update_prefs(cx, |p| {
            p.blocked.push(b);
            if p.blocked.len() > 2000 {
                p.blocked.remove(0);
            }
        });
        // It may be the song the engine is about to fade into.
        self.repreload();
        self.toast(msg, cx);
    }

    pub fn is_blocked(&self, t: &TrackRow) -> bool {
        self.prefs.blocked.iter().any(|b| match b {
            Blocked::Song { key, .. } => *key == t.key,
            Blocked::Artist { name } => name.eq_ignore_ascii_case(&t.artist),
        })
    }

    // ------------------------------------------------------------ prefs

    /// Change settings; saves them and tells the engine and the shell.
    pub fn update_prefs(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Prefs)) {
        let before = self.prefs.sound.clone();
        let crossfade = self.prefs.crossfade;
        f(&mut self.prefs);
        if self.prefs.sound != before {
            let preset = self.prefs.sound.preset != before.preset;
            if preset && !self.prefs.sound.preset.is_empty() && self.prefs.sound.smooth_presets {
                self.blend_sound(before, cx);
            } else {
                self.sound_tween = None;
                self.sound_now = None;
                self.backend.set_sound(&self.prefs.sound);
            }
        }
        if self.prefs.crossfade != crossfade {
            self.repreload();
        }
        self.backend.save_prefs(&self.prefs);
        cx.emit(AppEvent::PrefsChanged);
        cx.notify();
    }

    /// "Smooth preset transitions": blend the engine from `from` to the
    /// current sound over 400 ms with a smoothstep (fx.js setAudioSettings).
    /// The sliders show the new values at once; only the sound glides.
    fn blend_sound(&mut self, from: SoundPrefs, cx: &mut Context<Self>) {
        const MS: f32 = 400.0;
        // A blend still running starts from where it got to.
        let from = self.sound_now.take().unwrap_or(from);
        let t0 = Instant::now();
        self.sound_tween = Some(cx.spawn(async move |this, cx| loop {
            let k = (t0.elapsed().as_secs_f32() * 1000.0 / MS).min(1.0);
            let e = k * k * (3.0 - 2.0 * k);
            let alive = this.update(cx, |s, _| {
                let now = SoundPrefs::mix(&from, &s.prefs.sound, e);
                s.backend.set_sound(&now);
                s.sound_now = (k < 1.0).then_some(now);
            });
            if alive.is_err() || k >= 1.0 {
                break;
            }
            cx.background_executor().timer(Duration::from_millis(16)).await;
        }));
    }

    // ------------------------------------------------------------ playback

    fn start_track(&mut self, t: TrackRow, start_ms: u64, cx: &mut Context<Self>) {
        self.session_pending = false;
        self.refill.song_started();
        // Lyrics that couldn't be loaded get another try when the song plays again.
        if matches!(self.lyrics.get(&t.key), Some(Load::Failed(_))) {
            self.lyrics.remove(&t.key);
        }
        let p = &mut self.player;
        p.current = Some(t.clone());
        p.position_ms = start_ms;
        p.position_at = Instant::now();
        p.duration_ms = t.duration_ms;
        p.playing = true;
        p.loading = true;
        self.backend.play(&t, start_ms);
        let next = self.preload_next();
        self.backend.preload(next.as_ref(), self.prefs.crossfade);
        if let Load::Ready(lib) = &mut self.library {
            lib.history.retain(|h| h.key != t.key);
            lib.history.insert(0, t.clone());
            lib.history.truncate(200);
        }
        cx.emit(AppEvent::TrackChanged);
        cx.notify();
        // Keep the queue going before the last song ends (radio / autoplay).
        if self.player.peek_next(|t| self.is_blocked(t)).is_none() && self.player.repeat == crate::model::Repeat::Off {
            self.refill(false, cx);
        }
    }

    /// Play `tracks` from `i`. `shuffle`: Some(true) = Shuffle button.
    pub fn play_list(&mut self, tracks: Vec<TrackRow>, i: usize, shuffle: Option<bool>, cx: &mut Context<Self>) {
        let tracks: Vec<TrackRow> = tracks;
        if tracks.is_empty() {
            return;
        }
        self.play_seq += 1;
        self.refill.new_list();
        if let Some(t) = self.player.play_list(tracks, i, shuffle) {
            self.error_streak = 0;
            self.start_track(t, 0, cx);
        }
    }

    /// Shuffle-play a list (random start).
    pub fn shuffle_list(&mut self, tracks: Vec<TrackRow>, cx: &mut Context<Self>) {
        if tracks.is_empty() {
            return;
        }
        let start = self.player.rand_below(tracks.len());
        self.play_list(tracks, start, Some(true), cx);
    }

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.player.current.is_none() {
            let list = if !self.likes().is_empty() {
                self.likes().to_vec()
            } else {
                self.home
                    .ready()
                    .map(|h| h.trending.clone())
                    .unwrap_or_default()
            };
            self.play_list(list, 0, None, cx);
            return;
        }
        if self.player.playing {
            self.pause(cx);
        } else {
            self.resume(cx);
        }
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.player;
        p.position_ms = p.position_now();
        p.position_at = Instant::now();
        p.playing = false;
        self.backend.pause();
        cx.notify();
    }

    pub fn resume(&mut self, cx: &mut Context<Self>) {
        if self.player.current.is_none() {
            return;
        }
        if self.session_pending {
            // Restored at startup, or playback stopped: load the song now, where the bar shows it.
            if let Some(t) = self.player.current.clone() {
                let at = self.player.position_ms;
                self.error_streak = 0;
                self.start_track(t, at, cx);
            }
            return;
        }
        self.player.position_at = Instant::now();
        self.player.playing = true;
        self.backend.resume();
        cx.notify();
    }

    pub fn next(&mut self, cx: &mut Context<Self>) {
        self.error_streak = 0;
        self.advance(false, cx);
    }

    /// Playback stops, the song stays in the bar at `at_ms`. The engine drops it, so the next
    /// play has to load it again.
    fn stop_at(&mut self, at_ms: u64, cx: &mut Context<Self>) {
        let p = &mut self.player;
        p.playing = false;
        p.loading = false;
        p.position_ms = at_ms;
        p.position_at = Instant::now();
        self.session_pending = true;
        self.backend.stop();
        cx.notify();
    }

    fn advance(&mut self, auto: bool, cx: &mut Context<Self>) {
        if auto && self.sleep == Some(Sleep::EndOfTrack) {
            self.sleep = None;
            self.stop_at(0, cx);
            self.toast("Sleep timer: stopped after the song", cx);
            return;
        }
        let blocked: Vec<Blocked> = self.prefs.blocked.clone();
        let is_blocked = |t: &TrackRow| {
            blocked.iter().any(|b| match b {
                Blocked::Song { key, .. } => *key == t.key,
                Blocked::Artist { name } => name.eq_ignore_ascii_case(&t.artist),
            })
        };
        match self.player.advance(auto, is_blocked) {
            crate::queue::Advance::Play(t) => self.start_track(t, 0, cx),
            crate::queue::Advance::Again => self.seek(0, cx),
            crate::queue::Advance::End => {
                if self.prefs.autoplay || self.player.radio.is_some() {
                    self.refill(true, cx);
                } else {
                    self.stop_at(0, cx);
                    if !auto {
                        self.toast("Nothing more to play right now", cx);
                    }
                }
            }
        }
    }

    /// The queue ran out and the music goes on once more songs are here.
    pub fn next_loading(&self) -> bool {
        self.refill.waiting()
    }

    /// Extend the queue with songs like the last ones (radio / autoplay).
    fn refill(&mut self, play: bool, cx: &mut Context<Self>) {
        let Some(seed) = self.player.current.clone() else {
            return;
        };
        if !self.prefs.autoplay && self.player.radio.is_none() {
            return;
        }
        // While one is on its way it only learns that the queue has run out meanwhile.
        let Some(list) = self.refill.ask(play) else { return };
        let avoid: Vec<String> = self.player.queue.iter().map(|t| t.key.clone()).collect();
        // My Wave goes on as My Wave, not as a radio of the song it happens to end on.
        let f = if self.player.radio.as_deref() == Some("My Wave") {
            self.backend.wave_more(avoid)
        } else {
            self.backend.radio(seed, avoid)
        };
        self.run_or(f, cx, move |s, r, cx| {
            let Some(play) = s.refill.done(list) else { return };
            match r {
                Ok(more) if !more.is_empty() => {
                    s.player.extend_context(more);
                    if play {
                        s.advance(false, cx);
                    } else {
                        let next = s.preload_next();
                        s.backend.preload(next.as_ref(), s.prefs.crossfade);
                    }
                }
                _ => {
                    if play {
                        s.stop_at(0, cx);
                        s.toast("Nothing more to play right now", cx);
                    }
                }
            }
            cx.notify();
        });
    }

    pub fn prev(&mut self, cx: &mut Context<Self>) {
        let pos = self.player.position_now();
        match self.player.step_back(pos) {
            Some(t) => self.start_track(t, 0, cx),
            None => self.seek(0, cx),
        }
    }

    pub fn seek(&mut self, ms: u64, cx: &mut Context<Self>) {
        let p = &mut self.player;
        if p.current.is_none() {
            return;
        }
        let ms = if p.duration_ms > 0 {
            ms.min(p.duration_ms)
        } else {
            ms
        };
        p.position_ms = ms;
        p.position_at = Instant::now();
        if !self.session_pending {
            self.backend.seek(ms);
        }
        cx.notify();
    }

    pub fn seek_by(&mut self, delta_ms: i64, cx: &mut Context<Self>) {
        let now = self.player.position_now() as i64;
        self.seek((now + delta_ms).max(0) as u64, cx);
    }

    pub fn set_volume(&mut self, v: f32, cx: &mut Context<Self>) {
        // Android: full or muted (see `new`); the system volume does the rest.
        let v = if cfg!(target_os = "android") && v > 0.0 { 100.0 } else { v.clamp(0.0, 100.0) };
        self.player.volume = v;
        if v > 0.0 {
            self.player.last_volume = v;
        }
        self.backend.set_volume(v);
        cx.notify();
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let v = if self.player.volume > 0.0 {
            0.0
        } else if self.player.last_volume > 0.0 {
            self.player.last_volume
        } else {
            80.0
        };
        self.set_volume(v, cx);
    }

    pub fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        let on = !self.player.shuffle;
        self.player.set_shuffle(on);
        let next = self.preload_next();
        self.backend.preload(next.as_ref(), self.prefs.crossfade);
        self.toast(if on { "Shuffle on" } else { "Shuffle off" }, cx);
        cx.notify();
    }

    /// The song the engine may crossfade into: none with Repeat one (the song starts over).
    fn preload_next(&self) -> Option<TrackRow> {
        if self.player.repeat == Repeat::One || self.sleep == Some(Sleep::EndOfTrack) {
            return None;
        }
        self.player.peek_next(|t| self.is_blocked(t))
    }

    /// The queue changed: the engine must not crossfade into a song that is no longer next.
    fn repreload(&self) {
        if self.player.current.is_some() {
            let next = self.preload_next();
            self.backend.preload(next.as_ref(), self.prefs.crossfade);
        }
    }

    pub fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        self.player.repeat = self.player.repeat.cycle();
        let next = self.preload_next();
        self.backend.preload(next.as_ref(), self.prefs.crossfade);
        self.toast(
            match self.player.repeat {
                Repeat::Off => "Repeat off",
                Repeat::All => "Repeat all",
                Repeat::One => "Repeat this song",
            },
            cx,
        );
        cx.notify();
    }

    pub fn like_current(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.player.current.clone() {
            self.toggle_like(&t, cx);
        }
    }

    pub fn add_to_queue(&mut self, t: TrackRow, next: bool, cx: &mut Context<Self>) {
        if self.player.current.is_none() {
            self.play_list(vec![t], 0, None, cx);
            return;
        }
        self.player.add_to_queue(t, next);
        self.toast(if next { "Playing next" } else { "Added to queue" }, cx);
        let n = self.preload_next();
        self.backend.preload(n.as_ref(), self.prefs.crossfade);
        cx.notify();
    }

    /// Play upcoming item `ix` now (it jumps the queue).
    pub fn play_upcoming(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(t) = self.player.remove_upcoming(ix) {
            self.player.add_to_queue(t, true);
            self.next(cx);
        }
    }

    pub fn remove_upcoming(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.player.remove_upcoming(ix);
        self.repreload();
        cx.notify();
    }

    pub fn move_upcoming(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.player.move_upcoming(from, to);
        self.repreload();
        cx.notify();
    }

    pub fn clear_user_queue(&mut self, cx: &mut Context<Self>) {
        self.player.user_queue.clear();
        self.repreload();
        cx.notify();
    }

    /// Start a radio from `seed`: it plays now and the queue fills itself.
    pub fn start_radio(&mut self, seed: TrackRow, cx: &mut Context<Self>) {
        let label = format!("{} radio", seed.title);
        let f = self.backend.radio(seed.clone(), vec![seed.key.clone()]);
        self.toast(format!("Starting {label}"), cx);
        self.play_seq += 1;
        let seq = self.play_seq;
        self.run(f, cx, move |s, more, cx| {
            // Something else was started while the radio was being put together: that one stays.
            if s.play_seq != seq {
                return;
            }
            let playing = s.player.current.as_ref().is_some_and(|c| c.key == seed.key);
            if playing && s.player.radio_from_current(more.clone()) {
                // The seed is the song playing: keep it going, only the queue after it changes.
                s.refill.new_list();
                s.repreload();
            } else {
                let mut list = vec![seed];
                list.extend(more);
                s.play_list(list, 0, Some(false), cx);
            }
            s.player.radio = Some(label);
            cx.notify();
        });
    }

    pub fn play_wave(&mut self, cx: &mut Context<Self>) {
        let wave = match &self.discover {
            Load::Ready(d) => d.wave.iter().filter(|t| !self.is_blocked(t)).cloned().collect(),
            _ => Vec::new(),
        };
        match Some(wave).filter(|w| !w.is_empty()) {
            Some(w) => {
                self.play_list(w, 0, Some(false), cx);
                self.player.radio = Some("My Wave".into());
            }
            None => {
                let f = self.backend.wave(false);
                self.play_seq += 1;
                let seq = self.play_seq;
                self.run(f, cx, move |s, w, cx| {
                    if s.play_seq != seq {
                        return;
                    }
                    let w: Vec<TrackRow> = w.into_iter().filter(|t| !s.is_blocked(t)).collect();
                    s.play_list(w, 0, Some(false), cx);
                    s.player.radio = Some("My Wave".into());
                });
            }
        }
    }

    pub fn set_sleep(&mut self, s: Option<Sleep>, cx: &mut Context<Self>) {
        self.sleep = s;
        self.repreload();
        self.toast(
            match s {
                None => "Sleep timer off".to_string(),
                Some(Sleep::EndOfTrack) => "Stopping after this song".to_string(),
                Some(Sleep::At(at)) => {
                    let min = (at.saturating_duration_since(Instant::now()).as_secs() + 30) / 60;
                    format!("Pausing in {min} min")
                }
            },
            cx,
        );
        cx.notify();
    }

    // ------------------------------------------------------------ events

    fn on_backend(&mut self, ev: BackendEvent, cx: &mut Context<Self>) {
        match ev {
            // Sent before the engine heard of the stop: the bar stays where playback stopped.
            BackendEvent::Position { .. } | BackendEvent::State { .. } if self.session_pending => {}
            BackendEvent::Position { ms, duration_ms } => {
                let p = &mut self.player;
                // Moving while playing: not loading, whatever a missed State said.
                if p.playing && p.loading && ms > p.position_ms {
                    p.loading = false;
                }
                p.position_ms = ms;
                p.position_at = Instant::now();
                if duration_ms > 0 {
                    p.duration_ms = duration_ms;
                }
                // Position ticks re-render the bar and lyrics; nothing else
                // changes, so this is one cheap frame a few times a second.
                cx.notify();
            }
            BackendEvent::State { playing, loading } => {
                let p = &mut self.player;
                p.position_ms = p.position_now();
                p.position_at = Instant::now();
                p.playing = playing;
                p.loading = loading;
                if playing && !loading {
                    self.error_streak = 0;
                }
                cx.notify();
            }
            BackendEvent::Ended => self.advance(true, cx),
            BackendEvent::Error { key, message, stay } => {
                // A song the user has already left.
                if self.player.current.as_ref().is_none_or(|t| t.key != key) {
                    return;
                }
                self.error_streak += 1;
                self.toast_err(message, cx);
                if stay || self.error_streak >= 4 {
                    self.stop_at(self.player.position_ms, cx);
                    return;
                }
                // Loading again by then means the user pressed play for another try.
                self.player.loading = false;
                let seq = self.play_seq;
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    // Not if the user moved on meanwhile.
                    let _ = this.update(cx, |s, cx| {
                        if s.play_seq == seq && !s.player.loading && s.player.current.as_ref().is_some_and(|t| t.key == key) {
                            s.advance(false, cx)
                        }
                    });
                })
                .detach();
            }
            BackendEvent::LibraryChanged => self.reload_library(cx),
            BackendEvent::Download(row) => {
                if let Load::Ready(lib) = &mut self.library {
                    match lib.downloads.iter_mut().find(|d| d.track.key == row.track.key) {
                        Some(d) => *d = row,
                        None => lib.downloads.insert(0, row),
                    }
                }
                cx.notify();
            }
            BackendEvent::Account(a) => self.set_account(a, cx),
            BackendEvent::SignIn(step) => {
                // One that was cancelled may still say something.
                if self.signing_in {
                    self.set_sign_in_step(Some(step), cx);
                }
            }
            BackendEvent::Toast(t) => self.toast(t, cx),
            BackendEvent::ToastError(t) => self.toast_err(t, cx),
            BackendEvent::MixesChanged => {
                self.load_home(cx);
                self.load_discover(cx);
            }
            BackendEvent::Discord(d) => self.on_discord(d, cx),
            ev @ (BackendEvent::ImportReading { .. } | BackendEvent::ImportStep { .. }) => self.on_import_event(ev, cx),
        }
    }
}

/// What to say after a heart (`to_sc`: it should reach SoundCloud too); None when it is on its
/// way there as usual.
fn like_text(on: bool, to_sc: bool, a: &AccountInfo) -> Option<&'static str> {
    match (to_sc, on) {
        (false, true) => Some("Added to your likes"),
        (false, false) => Some("Removed from your likes"),
        (true, true) if a.expired => Some("Liked in noxx. It goes to SoundCloud once you reconnect"),
        (true, false) if a.expired => Some("Unliked in noxx. SoundCloud follows once you reconnect"),
        (true, true) if a.likes_blocked => Some("Liked in noxx only. SoundCloud isn't taking likes from noxx right now"),
        (true, false) if a.likes_blocked => Some("Unliked in noxx only. SoundCloud isn't taking changes from noxx right now"),
        _ => None,
    }
}

/// A heart on this row is also sent to SoundCloud (the core's rule: a SoundCloud track id).
pub(crate) fn mirrored_to_sc(t: &TrackRow) -> bool {
    t.source == Source::SoundCloud && t.key.strip_prefix("sc:").is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::{AccountInfo, like_text};

    #[test]
    fn a_heart_says_when_soundcloud_doesnt_get_it() {
        let ok = AccountInfo { signed_in: true, ..Default::default() };
        assert_eq!(like_text(true, false, &ok), Some("Added to your likes"));
        assert_eq!(like_text(true, true, &ok), None);
        let over = AccountInfo { expired: true, ..ok.clone() };
        assert!(like_text(true, true, &over).unwrap().contains("reconnect"));
        let blocked = AccountInfo { likes_blocked: true, ..ok };
        assert!(like_text(true, true, &blocked).unwrap().contains("noxx only"));
        assert!(like_text(false, true, &blocked).unwrap().starts_with("Unliked"));
    }
}
