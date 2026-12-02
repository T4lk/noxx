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
use std::time::Duration;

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

fn toggle_window(window: AnyWindowHandle, sys: &SystemHandle, cx: &mut App) {
    let visible = sys.hwnd().map(system::window::is_visible).unwrap_or(true);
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
    cx: &mut App,
) {
    match ev {
        SystemEvent::SecondInstance(_) => show_window(window, sys, cx),
        SystemEvent::Tray(a) => match a {
            TrayAction::Show => show_window(window, sys, cx),
            TrayAction::ToggleWindow => toggle_window(window, sys, cx),
            TrayAction::PlayPause => state.update(cx, |s, cx| s.toggle_play(cx)),
            TrayAction::Next => state.update(cx, |s, cx| s.next(cx)),
            TrayAction::Previous => state.update(cx, |s, cx| s.prev(cx)),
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
                _ => {}
            }),
        },
        SystemEvent::Hotkey(id) => match shortcut_of(&id) {
            Some(Shortcut::ShowWindow) | None => show_window(window, sys, cx),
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
#[derive(Default, PartialEq)]
struct Pushed {
    key: Option<String>,
    playing: bool,
    duration_ms: u64,
    keep_awake: bool,
}

/// Starts draining `events` and mirrors the player into the OS media session, tray,
/// thumbnail buttons and keep-awake. Call once the main window is open.
pub fn wire(
    state: Entity<AppState>,
    window: AnyWindowHandle,
    sys: SystemHandle,
    events: flume::Receiver<SystemEvent>,
    cx: &mut App,
) {
    // OS -> app
    {
        let (state, sys) = (state.clone(), sys.clone());
        cx.spawn(async move |cx| {
            while let Ok(ev) = events.recv_async().await {
                let (state, sys) = (state.clone(), sys.clone());
                cx.update(|cx| handle(ev, &state, window, &sys, cx));
            }
        })
        .detach();
    }

    // Prefs -> hotkeys, media session on/off
    let apply_prefs = {
        let sys = sys.clone();
        move |p: &Prefs| {
            sys.set_media_enabled(p.media_keys);
            let failed = sys.set_hotkeys(&hotkey_map(p));
            for (action, why) in failed {
                log::warn!("global shortcut {action}: {why}");
            }
        }
    };
    apply_prefs(&state.read(cx).prefs);
    cx.subscribe(&state, move |state, ev: &AppEvent, cx| {
        if matches!(ev, AppEvent::PrefsChanged) {
            apply_prefs(&state.read(cx).prefs);
        }
    })
    .detach();

    // App -> OS
    let pushed = Rc::new(RefCell::new(Pushed::default()));
    cx.observe(&state, move |state, cx| {
        let s = state.read(cx);
        let p = &s.player;
        let mut last = pushed.borrow_mut();
        let key = p.current.as_ref().map(|t| t.key.clone());
        if key != last.key || (p.duration_ms != last.duration_ms && p.duration_ms > 0) {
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
        }
        if key != last.key || p.playing != last.playing {
            let position = Some(Duration::from_millis(p.position_now()));
            sys.set_playback(match (&p.current, p.playing) {
                (None, _) => PlaybackState::Stopped,
                (Some(_), true) => PlaybackState::Playing { position },
                (Some(_), false) => PlaybackState::Paused { position },
            });
        }
        let awake = s.prefs.keep_awake && p.playing;
        if awake != last.keep_awake {
            sys.set_keep_awake(awake);
        }
        *last = Pushed {
            key,
            playing: p.playing,
            duration_ms: p.duration_ms,
            keep_awake: awake,
        };
    })
    .detach();
}
