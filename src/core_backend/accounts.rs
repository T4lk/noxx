//! Settings > Integrations on the real core: Spotify sign-in (`sp_dc`), Spotify Liked
//! songs import, SoundCloud likes sync and the Discord status look.

use super::{local_card, s};
use crate::integrations::{DiscordConfig, DiscordInfo, LikesSync, SpotifyInfo};
use crate::model::PlaylistCard;
use anyhow::anyhow;
use noxx_core::Core;
use std::sync::Arc;

async fn spotify_info(c: &Arc<Core>, v: serde_json::Value) -> SpotifyInfo {
    // The developer app (PKCE) only changes what the import rows say.
    let app = c
        .imports()
        .spotify_status()
        .await
        .map(|s| s["connected"].as_bool() == Some(true))
        .unwrap_or(false);
    SpotifyInfo::from_json(&v, app)
}

pub async fn spotify(c: Arc<Core>, check: bool) -> anyhow::Result<SpotifyInfo> {
    let v = c.imports().spotify_web_status(check).await?;
    Ok(spotify_info(&c, v).await)
}

pub async fn spotify_cookie(c: Arc<Core>, sp_dc: String) -> anyhow::Result<SpotifyInfo> {
    let v = c.imports().spotify_web_cookie(&sp_dc).await?;
    Ok(spotify_info(&c, v).await)
}

pub async fn spotify_sign_out(c: Arc<Core>) -> anyhow::Result<SpotifyInfo> {
    let v = c.imports().spotify_web_logout().await?;
    Ok(spotify_info(&c, v).await)
}

/// Same as the Tauri import dialog's "Liked songs" tab: one new playlist, "Liked songs (Spotify)".
pub async fn import_spotify_likes(c: Arc<Core>) -> anyhow::Result<PlaylistCard> {
    let r = c.imports().spotify_web_likes().await?;
    let items = r["likes"].clone();
    if items.as_array().is_none_or(|a| a.is_empty()) {
        return Err(anyhow!("Your Liked songs on Spotify look empty."));
    }
    let job = format!(
        "import-sp-likes-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let out = c.imports().run(&job, "Liked songs (Spotify)", items, None, "soundcloud").await?;
    let id = s(&out, "playlistId");
    let data = c.library().get();
    let p = data
        .playlists
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| anyhow!("None of your Liked songs could be found"))?;
    Ok(local_card(p))
}

pub async fn sync_likes(c: Arc<Core>) -> anyhow::Result<LikesSync> {
    let r = c.soundcloud().sync_likes().await?;
    Ok(LikesSync { added: r.added, removed: r.removed, changed: r.changed })
}

pub fn discord(c: &Arc<Core>) -> (DiscordInfo, DiscordConfig) {
    let d = c.discord();
    (DiscordInfo::from(&d.status()), d.config())
}

pub async fn set_discord_config(c: Arc<Core>, cfg: DiscordConfig) -> anyhow::Result<DiscordConfig> {
    c.discord().set_config(&cfg).await
}
