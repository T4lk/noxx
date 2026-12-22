//! The event bus: every `app.emit("name", payload)` of the Tauri backend is one
//! `CoreEvent` variant here, sent on a tokio broadcast channel. Receivers are
//! executor-agnostic, so the GPUI side can `recv().await` on its own executor.
//! A lagging receiver gets `RecvError::Lagged`; resync by re-reading state.

use serde::Serialize;
use tokio::sync::broadcast;

use crate::features::{discord, downloads};
use crate::library::SyncResult;
use crate::settings::Settings;
use crate::soundcloud::Status;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MixesBuilt {
    pub built_at: u64,
    pub count: usize,
}

/// What happened to one item of an import (its index in the list sent to `imports.run`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportStep {
    pub index: usize,
    pub outcome: ImportOutcome,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ImportOutcome {
    /// Matched to a playable track (`source`: "soundcloud" | "youtube" | "ytmusic").
    Found { title: String, artist: String, source: String },
    /// Searched fine, nothing close enough.
    NotFound,
    /// Every search for it failed.
    Failed { error: String },
    /// Not searched (the import was stopped first).
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKey {
    PlayPause,
    Play,
    Pause,
    Next,
    Prev,
    Stop,
}

#[derive(Debug, Clone)]
pub enum CoreEvent {
    /// The sign-in window opened, or closed and its login is being taken over.
    SignInWindow(crate::signin_window::Step),
    /// `sc-status`: sign-in state changed (login, logout, renewal, token rejected).
    ScStatus(Status),
    /// `library-changed`: likes synced (with counts) or favorites / playlists changed.
    LibraryChanged(Option<SyncResult>),
    /// `sc-like-error`: mirroring a heart to SoundCloud failed.
    ScLikeError(String),
    /// `audiocache-changed`.
    AudioCacheChanged { count: usize, bytes: u64 },
    /// `download-progress` (throttled to one per 150 ms per job).
    DownloadProgress(downloads::JobView),
    /// `import-progress`: one more item matched (or not). `step` says which and how.
    ImportProgress { job: String, done: usize, total: usize, matched: usize, step: Option<ImportStep> },
    /// Reading a long remote list page by page (`imports.fetch` with a `job`).
    ImportReading { job: String, read: usize, total: usize },
    /// `localfiles-changed`.
    LocalFilesChanged { count: usize },
    /// `mixes:updated`: a rebuild finished (or failed).
    MixesUpdated(Result<MixesBuilt, String>),
    /// `discord-status`.
    DiscordStatus(discord::Status),
    /// `update-progress`: updater download progress in bytes.
    UpdateProgress { done: u64, total: Option<u64> },
    /// `youtube-tools`: yt-dlp install progress `{status, percent, error, ytdlp, target, source}`.
    YoutubeTools(serde_json::Value),
    /// `media-key`: posted by the app's media-key / thumbbar / SMTC integration.
    MediaKey(MediaKey),
    /// `global-shortcut`: posted by the app's global hotkey integration (action id).
    GlobalShortcut(String),
    /// Backend settings (`settings.json`) changed.
    SettingsChanged(Settings),
    /// `prefs.json` changed through `core.prefs().update(..)`.
    PrefsChanged,
}

#[derive(Clone)]
pub struct EventBus(broadcast::Sender<CoreEvent>);

impl Default for EventBus {
    fn default() -> Self {
        EventBus(broadcast::channel(512).0)
    }
}

impl std::fmt::Debug for EventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventBus").field("receivers", &self.0.receiver_count()).finish()
    }
}

impl EventBus {
    pub fn emit(&self, e: CoreEvent) {
        let _ = self.0.send(e);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.0.subscribe()
    }
}
