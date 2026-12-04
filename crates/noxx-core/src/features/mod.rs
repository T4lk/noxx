//! Feature modules, ported from the Tauri app. Each keeps its JSON `handle(app, cmd, args)`
//! entry (the old `riff.call('module.cmd', args)`), reachable through `Core::call`; the
//! typed facades in `crate::api` wrap them.

use serde_json::Value;

use crate::AppHandle;

pub mod audiocache;
pub mod discord;
pub mod discover;
pub mod downloads;
pub mod history;
pub mod imports;
pub mod localfiles;
pub mod lyrics;
pub mod mixes;
pub mod updater;
pub mod wrapped;
pub mod youtube;

pub type Out = Result<Value, String>;

pub async fn dispatch(app: &AppHandle, name: &str, args: Value) -> Out {
    let (module, cmd) = name.split_once('.').ok_or_else(|| format!("bad feature call: {name}"))?;
    match module {
        "audiocache" => audiocache::handle(app, cmd, args).await,
        "discord" => discord::handle(app, cmd, args).await,
        "discover" => discover::handle(app, cmd, args).await,
        "downloads" => downloads::handle(app, cmd, args).await,
        "history" => history::handle(app, cmd, args).await,
        "imports" => imports::handle(app, cmd, args).await,
        "localfiles" => localfiles::handle(app, cmd, args).await,
        "lyrics" => lyrics::handle(app, cmd, args).await,
        "mixes" => mixes::handle(app, cmd, args).await,
        "updater" => updater::handle(app, cmd, args).await,
        "wrapped" => wrapped::handle(app, cmd, args).await,
        "youtube" => youtube::handle(app, cmd, args).await,
        _ => Err(format!("unknown feature: {module}")),
    }
}

/// Runs once in `Core::start`, inside the runtime. `background` false skips the long-running
/// tasks (tests / tools).
pub fn setup(app: &AppHandle, background: bool) {
    crate::logging::line(&app.data_dir, "info", &format!("noxx {} started", crate::logging::VERSION));
    audiocache::setup(app);
    history::setup(app);
    wrapped::setup(app);
    youtube::setup(app, background);
    if background {
        discord::setup(app);
        localfiles::setup(app);
        mixes::setup(app);
    }
}
