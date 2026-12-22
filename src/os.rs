//! Glue between the OS services in `crate::system` and the app: media keys / SMTC, tray,
//! thumbnail buttons, global hotkeys, second launches, keep-awake and the window state.
//! `system` itself has no UI code; this is the one place that drives `AppState` from it.

use crate::app_state::{AppEvent, AppState};
use crate::model::{Prefs, Shortcut};
use crate::system::{
    self, MediaAction, NowPlaying, PlaybackState, SystemEvent, SystemHandle, ThumbAction,
    TrayAction,
};
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

const SEEK_STEP_MS: i64 = 5_000;
const VOLUME_STEP: f32 = 5.0;

/// Hotkey action id for a shortcut (the `Debug` name, e.g. `PlayPause`).
fn action_id(s: Shortcut) -> String {
    format!("{s:?}")
}

fn shortcut_of(id: &str) -> Option<Shortcut> {
    Shortcut::ALL.into_iter().find(|s| action_id(*s) == id)
}

fn hotkey_map(p: &Prefs) -> BTreeMap<String, String> {
    p.global_keys
        .iter()
        .filter(|(_, k)| !k.trim().is_empty())
        .map(|(s, k)| (action_id(*s), k.clone()))
        .collect()
}

/// Shows the main window (tray, second launch, `ShowWindow` hotkey, MPRIS Raise).
fn show_window(window: AnyWindowHandle, sys: &SystemHandle, cx: &mut App) {
    let _ = window.update(cx, |_, window, cx| system::window::show(window, cx));
    sys.set_window_visible(true);
}

/// Tray "Show / Hide noxx": a hidden or minimized window comes back, a shown one hides.
fn toggle_window(window: AnyWindowHandle, sys: &SystemHandle, cx: &mut App) {
    let visible = sys
        .hwnd()
        .map(|h| system::window::is_visible(h) && !system::window::is_minimized(h))
        .unwrap_or(true);
    if visible {
        let _ = window.update(cx, |_, window, cx| system::window::hide(window, cx));
        sys.set_window_visible(false);
    } else {
        show_window(window, sys, cx);
    }
}

/// Applies one OS event to the player / window.
fn handle(
    ev: SystemEvent,
    state: &Entity<AppState>,
    window: AnyWindowHandle,
    sys: &SystemHandle,
    show_now_playing: &dyn Fn(&mut App),
    cx: &mut App,
) {
    match ev {
        // Like the Tauri app (tauri-plugin-single-instance -> show_main): bring the window
        // back. It never opened files or links from the command line, so the arguments are
        // only logged.
        SystemEvent::SecondInstance(args) => {
            if !args.is_empty() {
                log::info!("second launch with {args:?}");
            }
            // A tray start that found noxx already running leaves the window alone.
            if !system::autostart::wants_tray(&args) {
                show_window(window, sys, cx)
            }
        }
        SystemEvent::Tray(a) => match a {
            TrayAction::Show => show_window(window, sys, cx),
            TrayAction::ToggleWindow => toggle_window(window, sys, cx),
            TrayAction::PlayPause => state.update(cx, |s, cx| s.toggle_play(cx)),
            TrayAction::Next => state.update(cx, |s, cx| s.next(cx)),
            TrayAction::Previous => state.update(cx, |s, cx| s.prev(cx)),
            TrayAction::MiniPlayer => crate::ui::mini::toggle(state, cx),
            TrayAction::Settings => {
                show_window(window, sys, cx);
                state.update(cx, |_, cx| cx.emit(AppEvent::OpenSettings));
            }
            TrayAction::Popup { x, y, work } => crate::ui::tray_popup::open(state.clone(), sys.clone(), x, y, work, cx),
            TrayAction::Quit => cx.quit(),
        },
        SystemEvent::Thumb(a) => state.update(cx, |s, cx| match a {
            ThumbAction::Previous => s.prev(cx),
            ThumbAction::PlayPause => s.toggle_play(cx),
            ThumbAction::Next => s.next(cx),
        }),
        SystemEvent::Media(a) => match a {
            MediaAction::Raise => show_window(window, sys, cx),
            MediaAction::Quit => cx.quit(),
            MediaAction::ShowNowPlaying => {
                show_window(window, sys, cx);
                show_now_playing(cx);
            }
            a => state.update(cx, |s, cx| match a {
                MediaAction::Play => {
                    if !s.player.playing {
                        s.toggle_play(cx)
                    }
                }
                MediaAction::Pause | MediaAction::Stop => s.pause(cx),
                MediaAction::Toggle => s.toggle_play(cx),
                MediaAction::Next => s.next(cx),
                MediaAction::Previous => s.prev(cx),
                MediaAction::Seek { forward } => {
                    s.seek_by(if forward { SEEK_STEP_MS } else { -SEEK_STEP_MS }, cx)
                }
                MediaAction::SeekBy { forward, by } => {
                    let ms = by.as_millis() as i64;
                    s.seek_by(if forward { ms } else { -ms }, cx)
                }
                MediaAction::SetPosition(d) => s.seek(d.as_millis() as u64, cx),
                MediaAction::SetVolume(v) => s.set_volume((v as f32 * 100.0).clamp(0.0, 100.0), cx),
                MediaAction::ToggleLike => s.like_current(cx),
                MediaAction::ToggleShuffle => s.toggle_shuffle(cx),
                _ => {}
            }),
        },
        SystemEvent::Hotkey(id) => match shortcut_of(&id) {
            None => log::warn!("unknown global shortcut action {id}"),
            // Window things: bring noxx up (the Tauri app emitted these to the page, which
            // only acted on them while it was visible).
            Some(Shortcut::ShowWindow | Shortcut::Search) => show_window(window, sys, cx),
            Some(Shortcut::MiniPlayer) => crate::ui::mini::toggle(state, cx),
            Some(sc) => state.update(cx, |s, cx| match sc {
                Shortcut::PlayPause => s.toggle_play(cx),
                Shortcut::Next => s.next(cx),
                Shortcut::Prev => s.prev(cx),
                Shortcut::SeekFwd => s.seek_by(SEEK_STEP_MS, cx),
                Shortcut::SeekBack => s.seek_by(-SEEK_STEP_MS, cx),
                Shortcut::VolUp => s.set_volume(s.player.volume + VOLUME_STEP, cx),
                Shortcut::VolDown => s.set_volume(s.player.volume - VOLUME_STEP, cx),
                Shortcut::Mute => s.toggle_mute(cx),
                Shortcut::Like => s.like_current(cx),
                Shortcut::Shuffle => s.toggle_shuffle(cx),
                Shortcut::Repeat => s.cycle_repeat(cx),
                _ => {}
            }),
        },
    }
}

/// What was last pushed to the OS, so position ticks don't re-send everything.
struct Pushed {
    key: Option<String>,
    playing: bool,
    duration_ms: u64,
    keep_awake: bool,
    /// Liked / shuffle last sent (the Android player's buttons).
    flags: Option<(bool, bool)>,
    /// More songs are on their way to play on (for Android's wake lock).
    next_loading: bool,
    /// Position sent with the last playback state, and when.
    position_ms: u64,
    position_at: Instant,
}

impl Default for Pushed {
    fn default() -> Self {
        Self {
            key: None,
            playing: false,
            duration_ms: 0,
            keep_awake: false,
            flags: None,
            next_loading: false,
            position_ms: 0,
            position_at: Instant::now(),
        }
    }
}

/// A position this far from where the OS thinks playback is means a seek (or a stall).
const DRIFT_MS: u64 = 1_500;
/// While playing, the position is re-sent this often so the OS timeline stays right.
const REFRESH: Duration = Duration::from_secs(5);

/// What the OS media session needs re-sending.
#[derive(Debug, Default, PartialEq, Eq)]
struct ToSync {
    metadata: bool,
    playback: bool,
}

/// Pure decision for [`sync`]: `now_ms` is the player's position now, `since_push` the time
/// since the last playback state went out.
fn what_to_sync(
    last: &Pushed,
    key: &Option<String>,
    playing: bool,
    duration_ms: u64,
    now_ms: u64,
    since_push: Duration,
) -> ToSync {
    let metadata = *key != last.key || (duration_ms != last.duration_ms && duration_ms > 0);
    let expected = if last.playing {
        last.position_ms + since_push.as_millis() as u64
    } else {
        last.position_ms
    };
    let drift = now_ms.abs_diff(expected) > DRIFT_MS;
    let refresh = playing && since_push >= REFRESH;
    ToSync {
        metadata,
        playback: metadata || playing != last.playing || drift || refresh,
    }
}

/// Mirrors the player into the OS media session, thumbnail buttons, tray and keep-awake.
fn sync(state: &Entity<AppState>, sys: &SystemHandle, last: &mut Pushed, cx: &App) {
    let s = state.read(cx);
    let p = &s.player;
    let key = p.current.as_ref().map(|t| t.key.clone());
    let now_ms = p.position_now();
    let todo = what_to_sync(last, &key, p.playing, p.duration_ms, now_ms, last.position_at.elapsed());
    if todo.metadata {
        match &p.current {
            Some(t) => {
                sys.set_now_playing(NowPlaying {
                    title: t.title.clone(),
                    artist: t.artist.clone(),
                    album: t.album.clone(),
                    cover: t.artwork.clone(),
                    duration: (p.duration_ms > 0).then(|| Duration::from_millis(p.duration_ms)),
                });
                sys.set_tray_tooltip(&format!("{} — {}", t.title, t.artist));
            }
            None => sys.set_tray_tooltip("noxx"),
        }
        last.key = key;
        last.duration_ms = p.duration_ms;
    }
    // Before the state: Android lets go of its wake lock when the music stops.
    let next_loading = s.next_loading();
    if next_loading != last.next_loading {
        sys.set_media_loading(next_loading);
        last.next_loading = next_loading;
    }
    if todo.playback {
        let position = Some(Duration::from_millis(now_ms));
        sys.set_playback(match (&p.current, p.playing) {
            (None, _) => PlaybackState::Stopped,
            (Some(_), true) => PlaybackState::Playing { position },
            (Some(_), false) => PlaybackState::Paused { position },
        });
        last.playing = p.playing;
        last.position_ms = now_ms;
        last.position_at = Instant::now();
    }
    let flags = (p.current.as_ref().is_some_and(|t| s.is_liked(&t.key)), p.shuffle);
    if last.flags != Some(flags) {
        sys.set_media_flags(flags.0, flags.1);
        last.flags = Some(flags);
    }
    let awake = s.prefs.keep_awake && p.playing;
    if awake != last.keep_awake {
        sys.set_keep_awake(awake);
        last.keep_awake = awake;
    }
}

/// Starts draining `events` and mirrors the player into the OS media session, tray,
/// thumbnail buttons and keep-awake. Call once the main window is open.
/// `show_now_playing` opens the Now Playing page (the Android player card was tapped).
pub fn wire(
    state: Entity<AppState>,
    window: AnyWindowHandle,
    sys: SystemHandle,
    events: flume::Receiver<SystemEvent>,
    show_now_playing: Rc<dyn Fn(&mut App)>,
    cx: &mut App,
) {
    // OS -> app
    {
        let (state, sys) = (state.clone(), sys.clone());
        cx.spawn(async move |cx| {
            while let Ok(ev) = events.recv_async().await {
                let (state, sys) = (state.clone(), sys.clone());
                cx.update(|cx| handle(ev, &state, window, &sys, &*show_now_playing, cx));
            }
        })
        .detach();
    }

    // Prefs -> hotkeys, media session on/off (only when they change: registering blocks
    // on the hotkey thread).
    let applied: Rc<RefCell<Option<(bool, BTreeMap<String, String>)>>> = Rc::default();
    let apply_prefs = {
        let sys = sys.clone();
        move |p: &Prefs| {
            let want = (p.media_keys, hotkey_map(p));
            let mut applied = applied.borrow_mut();
            if applied.as_ref() == Some(&want) {
                return;
            }
            if applied.as_ref().map(|a| a.0) != Some(want.0) {
                sys.set_media_enabled(want.0);
            }
            if applied.as_ref().map(|a| &a.1) != Some(&want.1) {
                for (action, why) in sys.set_hotkeys(&want.1) {
                    log::warn!("global shortcut {action}: {why}");
                }
            }
            *applied = Some(want);
        }
    };
    apply_prefs(&state.read(cx).prefs);
    cx.subscribe(&state, move |state, ev: &AppEvent, cx| {
        if matches!(ev, AppEvent::PrefsChanged) {
            apply_prefs(&state.read(cx).prefs);
        }
    })
    .detach();

    // App -> OS: on every change, plus a tick that catches seeks and keeps the OS timeline
    // in step while playing.
    let pushed = Rc::new(RefCell::new(Pushed::default()));
    {
        let (pushed, sys) = (pushed.clone(), sys.clone());
        cx.observe(&state, move |state, cx| sync(&state, &sys, &mut pushed.borrow_mut(), cx))
            .detach();
    }
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        cx.update(|cx| sync(&state, &sys, &mut pushed.borrow_mut(), cx));
    })
    .detach();
}

#[cfg(test)]
mod tests {
    // Not `super::*`: the gpui glob brings a `test` macro that shadows the built-in one.
    use super::{Prefs, Pushed, Shortcut, ToSync, action_id, hotkey_map, shortcut_of, what_to_sync};
    use std::time::Duration;

    #[test]
    fn hotkey_action_ids_round_trip() {
        for s in Shortcut::ALL {
            assert_eq!(shortcut_of(&action_id(s)), Some(s));
        }
        assert_eq!(shortcut_of("nope"), None);
    }

    #[test]
    fn hotkey_map_skips_empty_and_parses() {
        let mut p = Prefs::default();
        p.global_keys.insert(Shortcut::PlayPause, "Ctrl+Alt+P".into());
        p.global_keys.insert(Shortcut::Next, "ctrl-alt-right".into());
        p.global_keys.insert(Shortcut::Prev, "  ".into());
        let m = hotkey_map(&p);
        assert_eq!(m.len(), 2);
        for (id, combo) in &m {
            assert!(shortcut_of(id).is_some(), "{id}");
            assert!(crate::system::hotkeys::parse_accelerator(combo).is_ok(), "{combo}");
        }
    }

    fn pushed(key: &str, playing: bool, pos: u64) -> Pushed {
        Pushed {
            key: Some(key.into()),
            playing,
            duration_ms: 200_000,
            position_ms: pos,
            ..Default::default()
        }
    }

    #[test]
    fn sync_decisions() {
        let k = Some("a".to_string());
        let s = Duration::from_secs;
        // Nothing changed, playing along as expected.
        let last = pushed("a", true, 10_000);
        assert_eq!(what_to_sync(&last, &k, true, 200_000, 12_000, s(2)), ToSync::default());
        // A seek while playing.
        let t = what_to_sync(&last, &k, true, 200_000, 90_000, s(2));
        assert_eq!(t, ToSync { metadata: false, playback: true });
        // A seek while paused.
        let paused = pushed("a", false, 10_000);
        assert!(what_to_sync(&paused, &k, false, 200_000, 50_000, s(30)).playback);
        assert_eq!(what_to_sync(&paused, &k, false, 200_000, 10_000, s(30)), ToSync::default());
        // Pause / resume.
        assert!(what_to_sync(&last, &k, false, 200_000, 12_000, s(2)).playback);
        // Song change, and the duration arriving later.
        assert_eq!(
            what_to_sync(&last, &Some("b".into()), true, 0, 0, s(2)),
            ToSync { metadata: true, playback: true }
        );
        assert!(what_to_sync(&last, &k, true, 180_000, 12_000, s(2)).metadata);
        // Periodic refresh while playing.
        assert!(what_to_sync(&last, &k, true, 200_000, 15_000, s(5)).playback);
    }
}
