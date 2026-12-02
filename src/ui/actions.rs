//! Keyboard shortcuts (docs/port/ui.md §6) as GPUI actions. The rebindable
//! ones come from `Prefs::keys`; the root view handles them all and passes
//! each to `AppState` (and so to the backend).
//!
//! Context: the root is "Noxx"; text fields sit in a "NoxxInput" wrapper,
//! so shortcuts that must not fire while typing bind to
//! `Noxx && !NoxxInput`.

use super::{NoxxApp, RightMode, Route};
use crate::model::{Prefs, Shortcut};
use gpui_kit::*;
use std::cell::RefCell;

gpui_kit::actions!(
    noxx,
    [
        PlayPause,
        NextTrack,
        PrevTrack,
        SeekForward,
        SeekBackward,
        VolumeUp,
        VolumeDown,
        Mute,
        LikeCurrent,
        ToggleShuffle,
        CycleRepeat,
        FocusSearch,
        GoBack,
        GoForward,
        ShowWindow,
        MiniPlayer,
        ToggleTv,
        ToggleLyrics,
        Escape,
    ]
);

const TYPING: &str = "Noxx";
const NOT_TYPING: &str = "Noxx && !NoxxInput";

thread_local! {
    /// Combos bound last time, so a rebind can switch the old ones off.
    static BOUND: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn binding(sc: Shortcut, combo: &str, cx: &App) -> Option<KeyBinding> {
    let ctx = if sc.while_typing() { TYPING } else { NOT_TYPING };
    let pred = KeyBindingContextPredicate::parse(ctx).ok().map(std::rc::Rc::new);
    let action: Box<dyn Action> = match sc {
        Shortcut::PlayPause => Box::new(PlayPause),
        Shortcut::Next => Box::new(NextTrack),
        Shortcut::Prev => Box::new(PrevTrack),
        Shortcut::SeekFwd => Box::new(SeekForward),
        Shortcut::SeekBack => Box::new(SeekBackward),
        Shortcut::VolUp => Box::new(VolumeUp),
        Shortcut::VolDown => Box::new(VolumeDown),
        Shortcut::Mute => Box::new(Mute),
        Shortcut::Like => Box::new(LikeCurrent),
        Shortcut::Shuffle => Box::new(ToggleShuffle),
        Shortcut::Repeat => Box::new(CycleRepeat),
        Shortcut::Search => Box::new(FocusSearch),
        Shortcut::Back => Box::new(GoBack),
        Shortcut::Forward => Box::new(GoForward),
        Shortcut::ShowWindow => Box::new(ShowWindow),
        Shortcut::MiniPlayer => Box::new(MiniPlayer),
    };
    // A bad combo in the prefs must not panic: `load` reports it.
    KeyBinding::load(combo, action, pred, false, None, cx).ok()
}

/// (Re)bind the shortcuts from the prefs. Later bindings win in GPUI, so a
/// rebind adds the new set and switches the dropped combos off.
pub fn bind_keys(prefs: &Prefs, cx: &mut App) {
    let mut list = Vec::new();
    let mut combos = Vec::new();
    for sc in Shortcut::ALL {
        let keys = prefs
            .keys
            .get(&sc)
            .cloned()
            .unwrap_or_else(|| sc.default_keys().iter().map(|s| s.to_string()).collect());
        for k in keys {
            if let Some(b) = binding(sc, &k, cx) {
                list.push(b);
                combos.push(k);
            }
        }
    }
    BOUND.with(|b| {
        let mut b = b.borrow_mut();
        let pred = KeyBindingContextPredicate::parse(TYPING).ok().map(std::rc::Rc::new);
        let dropped: Vec<KeyBinding> = b
            .iter()
            .filter(|k| !combos.contains(k))
            .filter_map(|k| KeyBinding::load(k, Box::new(NoAction), pred.clone(), false, None, cx).ok())
            .collect();
        cx.bind_keys(dropped);
        *b = combos;
    });
    // Fixed keys.
    list.push(KeyBinding::new("escape", Escape, Some(TYPING)));
    list.push(KeyBinding::new("f", ToggleTv, Some(NOT_TYPING)));
    cx.bind_keys(list);
}

/// The GPUI spelling of a pressed combo ("ctrl-shift-m").
pub fn combo_of(k: &Keystroke) -> String {
    let m = k.modifiers;
    let mut s = String::new();
    if m.control {
        s.push_str("ctrl-");
    }
    if m.alt {
        s.push_str("alt-");
    }
    if m.shift {
        s.push_str("shift-");
    }
    if m.platform {
        s.push_str("super-");
    }
    s.push_str(&k.key);
    s
}

/// A combo as people read it ("Ctrl+→").
pub fn combo_label(combo: &str) -> String {
    combo
        .split('-')
        .map(|p| match p {
            "ctrl" => "Ctrl".to_string(),
            "alt" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            "super" | "cmd" => "Win".to_string(),
            "left" => "←".to_string(),
            "right" => "→".to_string(),
            "up" => "↑".to_string(),
            "down" => "↓".to_string(),
            "space" => "Space".to_string(),
            "escape" => "Esc".to_string(),
            k if k.chars().count() == 1 => k.to_uppercase(),
            k => {
                let mut c = k.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Wire every action to the root.
pub fn on_actions(d: Stateful<Div>, cx: &mut Context<NoxxApp>) -> Stateful<Div> {
    d.on_action(cx.listener(|this, _: &PlayPause, _, cx| {
        this.state.update(cx, |s, cx| s.toggle_play(cx))
    }))
    .on_action(cx.listener(|this, _: &NextTrack, _, cx| this.state.update(cx, |s, cx| s.next(cx))))
    .on_action(cx.listener(|this, _: &PrevTrack, _, cx| this.state.update(cx, |s, cx| s.prev(cx))))
    .on_action(cx.listener(|this, _: &SeekForward, _, cx| {
        this.state.update(cx, |s, cx| s.seek_by(5000, cx))
    }))
    .on_action(cx.listener(|this, _: &SeekBackward, _, cx| {
        this.state.update(cx, |s, cx| s.seek_by(-5000, cx))
    }))
    .on_action(cx.listener(|this, _: &VolumeUp, _, cx| {
        this.state.update(cx, |s, cx| {
            let v = s.player.volume + 5.0;
            s.set_volume(v, cx)
        })
    }))
    .on_action(cx.listener(|this, _: &VolumeDown, _, cx| {
        this.state.update(cx, |s, cx| {
            let v = s.player.volume - 5.0;
            s.set_volume(v, cx)
        })
    }))
    .on_action(cx.listener(|this, _: &Mute, _, cx| this.state.update(cx, |s, cx| s.toggle_mute(cx))))
    .on_action(cx.listener(|this, _: &LikeCurrent, _, cx| {
        this.state.update(cx, |s, cx| s.like_current(cx))
    }))
    .on_action(cx.listener(|this, _: &ToggleShuffle, _, cx| {
        this.state.update(cx, |s, cx| s.toggle_shuffle(cx))
    }))
    .on_action(cx.listener(|this, _: &CycleRepeat, _, cx| {
        this.state.update(cx, |s, cx| s.cycle_repeat(cx))
    }))
    .on_action(cx.listener(|this, _: &FocusSearch, window, cx| this.focus_search(window, cx)))
    .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go_back(cx)))
    .on_action(cx.listener(|this, _: &GoForward, _, cx| this.go_forward(cx)))
    .on_action(cx.listener(|_, _: &ShowWindow, window, cx| {
        window.activate_window();
        cx.activate(true);
    }))
    .on_action(cx.listener(|this, _: &MiniPlayer, _, cx| {
        this.info("The mini player comes with the system integration", cx)
    }))
    .on_action(cx.listener(|this, _: &ToggleTv, window, cx| {
        let on = !this.tv;
        this.set_tv(on, window, cx)
    }))
    .on_action(cx.listener(|this, _: &ToggleLyrics, _, cx| this.set_right(RightMode::Lyrics, cx)))
    .on_action(cx.listener(|this, _: &Escape, window, cx| this.escape(window, cx)))
}

impl NoxxApp {
    /// Open the now-playing page (or leave it).
    pub fn toggle_now_playing(&mut self, cx: &mut Context<Self>) {
        if self.route == Route::NowPlaying {
            self.go_back(cx);
        } else {
            self.go(Route::NowPlaying, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::combo_label;
    use crate::model::Shortcut;
    use gpui_kit::Keystroke;

    #[test]
    fn labels_read_like_the_web_app() {
        assert_eq!(combo_label("ctrl-right"), "Ctrl+→");
        assert_eq!(combo_label("space"), "Space");
        assert_eq!(combo_label("alt-left"), "Alt+←");
        assert_eq!(combo_label("m"), "M");
        assert_eq!(combo_label("ctrl-shift-f5"), "Ctrl+Shift+F5");
    }

    #[test]
    fn default_combos_parse() {
        for sc in Shortcut::ALL {
            for k in sc.default_keys() {
                assert!(Keystroke::parse(k).is_ok(), "{k}");
            }
        }
    }
}
