//! System-wide shortcuts via the `global-hotkey` crate (what tauri-plugin-global-shortcut
//! wraps). The map is action id -> accelerator in the format the Tauri UI stored in
//! `prefs.globalKeys` (`comboOf` in ui/app.js): modifiers `Ctrl`, `Alt`, `Shift`, `Super`
//! then one key: `A`..`Z`, `0`..`9`, `Num0`..`Num9`, `ArrowLeft`.., `Space`, `F1`..`F24`,
//! `Home`, `End`, `PageUp`, `PageDown`, `Insert`, `Delete`, `Backspace`, `Enter`, `Tab`,
//! `Media*`, or a punctuation character (`/`, `,`, `.`, `;`, `'`, `[`, `]`, `-`, `=`, `` ` ``, `\`).
//!
//! Windows: RegisterHotKey on a hidden window, so the manager lives on its own thread with a
//! message loop. Linux: X11 key grabs; on Wayland compositors don't allow grabbing keys, so
//! (like the Tauri app) every shortcut reports "not available on Wayland". Media keys alone
//! are not grabbed: the OS media controls (`media` module) deliver them.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use super::SystemEvent;

/// Parses an accelerator in the UI's format (`"Ctrl+Alt+ArrowRight"`, `"Super+1"`, `"Ctrl+/"`).
pub fn parse_accelerator(combo: &str) -> Result<HotKey, String> {
    let combo = combo.trim();
    if combo.is_empty() {
        return Err("empty shortcut".into());
    }
    // The GPUI keystroke spelling the in-app shortcuts use ("ctrl-alt-m", "ctrl--") is
    // accepted too: no "+" but a "-" between parts.
    let sep = if !combo.contains('+') && combo.len() > 1 && combo.contains('-') { '-' } else { '+' };
    let double = if sep == '-' { "--" } else { "++" };
    // "Ctrl++" / "ctrl--" style: a trailing separator is the key itself.
    let (mods_part, key) = match combo.strip_suffix(double) {
        Some(rest) => (rest, &double[1..]),
        None if combo.len() == 1 => ("", combo),
        None => match combo.rsplit_once(sep) {
            Some((m, k)) => (m, k),
            None => ("", combo),
        },
    };
    let mut mods = Modifiers::empty();
    for m in mods_part.split(sep).filter(|m| !m.is_empty()) {
        mods |= match m.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Modifiers::CONTROL,
            "alt" | "option" => Modifiers::ALT,
            "shift" => Modifiers::SHIFT,
            "super" | "meta" | "win" | "cmd" | "command" | "platform" => Modifiers::META,
            _ => return Err(format!("{combo}: unknown modifier \"{m}\"")),
        };
    }
    let code = key_code(key.trim()).ok_or_else(|| format!("{combo}: unknown key \"{key}\""))?;
    Ok(HotKey::new((!mods.is_empty()).then_some(mods), code))
}

fn key_code(k: &str) -> Option<Code> {
    use Code::*;
    let mut chars = k.chars();
    if let (Some(c), None) = (chars.next(), chars.clone().next()) {
        let c = c.to_ascii_uppercase();
        if c.is_ascii_uppercase() {
            return format!("Key{c}").parse().ok();
        }
        if c.is_ascii_digit() {
            return format!("Digit{c}").parse().ok();
        }
        return Some(match c {
            '/' => Slash,
            '\\' => Backslash,
            ',' => Comma,
            '.' => Period,
            ';' => Semicolon,
            '\'' => Quote,
            '[' => BracketLeft,
            ']' => BracketRight,
            '-' => Minus,
            '=' | '+' => Equal,
            '`' => Backquote,
            _ => return None,
        });
    }
    if let Some(n) = k.strip_prefix("Num").filter(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit())) {
        return format!("Numpad{n}").parse().ok();
    }
    if let Some(n) = k.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u8>().ok()) {
        return (1..=24).contains(&n).then(|| format!("F{n}").parse().ok()).flatten();
    }
    // "MediaPlayPause", "MediaTrackNext", "MediaTrackPrevious", "MediaStop"...
    if k.starts_with("Media") || k.starts_with("AudioVolume") {
        return k.parse().ok();
    }
    // Named keys in the UI's spelling ("ArrowLeft", "PageUp") or GPUI's ("left", "pageup").
    let named = match k.to_ascii_lowercase().as_str() {
        "arrowleft" | "left" => "ArrowLeft",
        "arrowright" | "right" => "ArrowRight",
        "arrowup" | "up" => "ArrowUp",
        "arrowdown" | "down" => "ArrowDown",
        "space" => "Space",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "insert" => "Insert",
        "delete" | "del" => "Delete",
        "backspace" => "Backspace",
        "enter" | "return" => "Enter",
        "tab" => "Tab",
        "escape" | "esc" => "Escape",
        _ => return None,
    };
    named.parse().ok()
}

/// Media keys without modifiers belong to the OS media session.
fn is_bare_media_key(hk: &HotKey) -> bool {
    hk.mods.is_empty() && matches!(hk.key, Code::MediaPlayPause | Code::MediaTrackNext | Code::MediaTrackPrevious | Code::MediaStop)
}

/// True on a Wayland session, where key grabs don't exist.
fn wayland() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

type Reply = flume::Sender<BTreeMap<String, String>>;

enum Cmd {
    Set(BTreeMap<String, String>, Reply),
}

/// Hotkey id -> action id, read by the global event handler.
static ACTIONS: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());
static EVENTS: OnceLock<Mutex<Option<flume::Sender<SystemEvent>>>> = OnceLock::new();

pub(crate) struct HotkeyService {
    tx: std::sync::mpsc::Sender<Cmd>,
    #[cfg(windows)]
    thread_id: u32,
}

impl HotkeyService {
    pub fn start(events: flume::Sender<SystemEvent>) -> Result<Self, String> {
        if wayland() {
            return Err("system-wide shortcuts are not available on Wayland".into());
        }
        *EVENTS.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner()) = Some(events);
        // The handler is process-global and can be set once; it routes through EVENTS.
        GlobalHotKeyEvent::set_event_handler(Some(|e: GlobalHotKeyEvent| {
            if e.state != HotKeyState::Pressed {
                return;
            }
            let action = ACTIONS.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(id, _)| *id == e.id).map(|(_, a)| a.clone());
            let tx = EVENTS.get().and_then(|m| m.lock().unwrap_or_else(|p| p.into_inner()).clone());
            if let (Some(action), Some(tx)) = (action, tx) {
                let _ = tx.send(SystemEvent::Hotkey(action));
            }
        }));
        let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u32, String>>();
        std::thread::Builder::new()
            .name("noxx-hotkeys".into())
            .spawn(move || {
                let manager = match GlobalHotKeyManager::new() {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(current_thread_id()));
                let mut registered: Vec<HotKey> = Vec::new();
                platform_loop(&rx, |cmd| match cmd {
                    Cmd::Set(map, reply) => {
                        let failed = apply(&manager, &mut registered, &map);
                        let _ = reply.send(failed);
                    }
                });
                let _ = manager.unregister_all(&registered);
            })
            .map_err(|e| e.to_string())?;
        #[cfg_attr(not(windows), allow(unused_variables))]
        let thread_id = ready_rx.recv().map_err(|_| "hotkey thread died".to_string())??;
        Ok(Self {
            tx,
            #[cfg(windows)]
            thread_id,
        })
    }

    /// Replaces all shortcuts; returns action -> reason for the ones that failed.
    pub fn set(&self, map: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let (reply_tx, reply_rx) = flume::bounded(1);
        if self.tx.send(Cmd::Set(map.clone(), reply_tx)).is_err() {
            return map.keys().map(|k| (k.clone(), "hotkey service stopped".into())).collect();
        }
        #[cfg(windows)]
        wake(self.thread_id);
        reply_rx
            .recv_timeout(Duration::from_secs(3))
            .unwrap_or_else(|_| map.keys().map(|k| (k.clone(), "hotkey service did not answer".into())).collect())
    }
}

fn apply(manager: &GlobalHotKeyManager, registered: &mut Vec<HotKey>, map: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    for hk in registered.drain(..) {
        let _ = manager.unregister(hk);
    }
    let mut actions = Vec::new();
    let mut failed = BTreeMap::new();
    for (action, combo) in map {
        if combo.trim().is_empty() {
            continue;
        }
        match parse_accelerator(combo) {
            Ok(hk) if is_bare_media_key(&hk) => {
                failed.insert(action.clone(), "media keys are already handled".into());
            }
            Ok(hk) if registered.contains(&hk) => {
                failed.insert(action.clone(), "used by another action".into());
            }
            Ok(hk) => match manager.register(hk) {
                Ok(()) => {
                    registered.push(hk);
                    actions.push((hk.id(), action.clone()));
                }
                Err(e) => {
                    failed.insert(action.clone(), e.to_string());
                }
            },
            Err(e) => {
                failed.insert(action.clone(), e);
            }
        }
    }
    *ACTIONS.lock().unwrap_or_else(|e| e.into_inner()) = actions;
    failed
}

#[cfg(windows)]
fn current_thread_id() -> u32 {
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}
#[cfg(not(windows))]
fn current_thread_id() -> u32 {
    0
}

#[cfg(windows)]
const WM_WAKE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 0x4e;

#[cfg(windows)]
fn wake(thread_id: u32) {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(thread_id, WM_WAKE, 0, 0) };
}

/// Windows: pump messages (RegisterHotKey's hidden window lives on this thread); a posted
/// WM_WAKE means commands are waiting. The loop ends when the service is dropped.
#[cfg(windows)]
fn platform_loop(rx: &std::sync::mpsc::Receiver<Cmd>, mut handle: impl FnMut(Cmd)) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, TranslateMessage};
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        if msg.hwnd.is_null() && msg.message == WM_WAKE {
            loop {
                match rx.try_recv() {
                    Ok(cmd) => handle(cmd),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                }
            }
            continue;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Elsewhere the crate runs its own event thread; this one only applies commands.
#[cfg(not(windows))]
fn platform_loop(rx: &std::sync::mpsc::Receiver<Cmd>, mut handle: impl FnMut(Cmd)) {
    while let Ok(cmd) = rx.recv() {
        handle(cmd);
    }
}

#[cfg(windows)]
impl Drop for HotkeyService {
    fn drop(&mut self) {
        // Closes the channel first (fields drop after this), then wakes the loop to see it.
        let (dead_tx, _) = std::sync::mpsc::channel();
        drop(std::mem::replace(&mut self.tx, dead_tx));
        wake(self.thread_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hk(m: Option<Modifiers>, c: Code) -> HotKey {
        HotKey::new(m, c)
    }

    #[test]
    fn ui_combos_parse() {
        assert_eq!(parse_accelerator("Ctrl+Alt+M").unwrap(), hk(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyM));
        assert_eq!(parse_accelerator("Ctrl+Shift+ArrowRight").unwrap(), hk(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::ArrowRight));
        assert_eq!(parse_accelerator("Super+1").unwrap(), hk(Some(Modifiers::META), Code::Digit1));
        assert_eq!(parse_accelerator("Alt+Space").unwrap(), hk(Some(Modifiers::ALT), Code::Space));
        assert_eq!(parse_accelerator("F9").unwrap(), hk(None, Code::F9));
        assert_eq!(parse_accelerator("Ctrl+/").unwrap(), hk(Some(Modifiers::CONTROL), Code::Slash));
        assert_eq!(parse_accelerator("Ctrl+Alt+Shift+F11").unwrap(), hk(Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT), Code::F11));
        assert_eq!(parse_accelerator("Ctrl+Alt+MediaPlayPause").unwrap(), hk(Some(Modifiers::CONTROL | Modifiers::ALT), Code::MediaPlayPause));
        assert_eq!(parse_accelerator("Ctrl+Num5").unwrap(), hk(Some(Modifiers::CONTROL), Code::Numpad5));
        assert_eq!(parse_accelerator("Ctrl+PageDown").unwrap(), hk(Some(Modifiers::CONTROL), Code::PageDown));
        assert_eq!(parse_accelerator("Alt+,").unwrap(), hk(Some(Modifiers::ALT), Code::Comma));
        assert_eq!(parse_accelerator("Ctrl++").unwrap(), hk(Some(Modifiers::CONTROL), Code::Equal));
        // Same ids as global-hotkey's own string format, which the Tauri plugin used.
        assert_eq!(parse_accelerator("Ctrl+Alt+M").unwrap().id(), "control+alt+KeyM".parse::<HotKey>().unwrap().id());
    }

    #[test]
    fn gpui_spelling_parses_the_same() {
        for (ui, gpui) in [
            ("Ctrl+Alt+M", "ctrl-alt-m"),
            ("Ctrl+Shift+ArrowRight", "ctrl-shift-right"),
            ("Super+1", "super-1"),
            ("Alt+Space", "alt-space"),
            ("Ctrl+PageDown", "ctrl-pagedown"),
            ("Ctrl+Shift+F5", "ctrl-shift-f5"),
            ("Ctrl+-", "ctrl--"),
            ("Ctrl+/", "ctrl-/"),
        ] {
            assert_eq!(parse_accelerator(ui).unwrap(), parse_accelerator(gpui).unwrap(), "{ui} / {gpui}");
        }
        assert_eq!(parse_accelerator("-").unwrap(), hk(None, Code::Minus));
        assert_eq!(parse_accelerator("Ctrl+-").unwrap(), hk(Some(Modifiers::CONTROL), Code::Minus));
        // Every in-app default works as a system-wide one too.
        for sc in crate::model::Shortcut::ALL {
            for k in sc.default_keys() {
                assert!(parse_accelerator(k).is_ok(), "{k}");
            }
        }
    }

    #[test]
    fn bad_combos_fail() {
        for c in ["", "Ctrl+Nope", "Hyper+A", "F25", "Ctrl+", "Ctrl+Alt+€"] {
            assert!(parse_accelerator(c).is_err(), "{c} should fail");
        }
    }

    #[test]
    fn bare_media_keys_are_left_to_the_media_session() {
        assert!(is_bare_media_key(&parse_accelerator("MediaPlayPause").unwrap()));
        assert!(!is_bare_media_key(&parse_accelerator("Ctrl+MediaPlayPause").unwrap()));
        assert!(!is_bare_media_key(&parse_accelerator("F9").unwrap()));
    }
}
