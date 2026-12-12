#![allow(dead_code)]
//! noxx palette and metrics, with the user's appearance applied at runtime.
//!
//! Colours are named by their noxx-dark value (`c(PANEL)`); the active theme,
//! accent and background remap those values when drawn, so a theme switch
//! restyles every view without threading a palette through the code.
//! Lengths go through [`px`] (UI scale), [`tx`] (UI scale × font size) and
//! [`rx`] (UI scale × corner style).

use gpui_kit::{Hsla, Pixels, Rgba, rgb, rgba};
use std::cell::RefCell;
use std::collections::HashMap;

pub const GROUND: u32 = 0x0C0C0D;
pub const PANEL: u32 = 0x121213;
pub const RAISED: u32 = 0x19191B;
pub const FIELD: u32 = 0x151517;
pub const HOVER: u32 = 0x222224;
pub const HIGHEST: u32 = 0x2E2E31;
/// One step above HIGHEST (scrollbar hover, pressed fills on raised).
pub const BRIGHT: u32 = 0x3A3A3D;
pub const BRIGHTER: u32 = 0x46464A;
pub const TEXT: u32 = 0xECECF0;
pub const DIM: u32 = 0x8B8B91;
pub const MUTE: u32 = 0x6A6A70;
/// MUTE for text: the same on desktop; on a phone lifted towards DIM so small grey text
/// reads (MUTE is 3.5:1 on PANEL, this 4.6:1). Follows the theme (see [`set_compact`]).
pub const MUTE_TEXT: u32 = 0x7E7E84;
pub const ACCENT: u32 = 0xE2E2E8;
pub const ACCENT_HOVER: u32 = 0xF2F2F6;
pub const ACCENT_PRESS: u32 = 0xCFCFD6;
/// Text on the accent. Its own value (not GROUND's) so it can be remapped
/// to whatever contrasts with a custom accent.
pub const ON_ACCENT: u32 = 0x0C0C0E;
pub const DANGER: u32 = 0xF07A7A;
pub const WARN: u32 = 0xE8C580;
pub const CLOSE_HOVER: u32 = 0xE81123;
/// Popups: menus, dropdowns (noxx's --nx-pop).
pub const POP: u32 = 0x222225;
/// Community-limited accounts.
pub const LIMITED: u32 = 0xF0A35E;
/// Quiet "all good" (Steam running).
pub const OK: u32 = 0x7FCB9A;
/// Ring on popups: on-surface at 8%.
pub const RING: u32 = 0xECECF014;
/// Modal scrim.
pub const SCRIM: u32 = 0x00000099;
/// Hairline divider: on-surface at 11%.
pub const SEP: u32 = 0xECECF01C;

/// Top bar (window chrome + search).
pub const TOPBAR_H: f32 = 58.0;
pub const CARD_R: f32 = 16.0;
/// The floating playbar tile (cover, transport over a pill seek bar, controls).
pub const NOW_H: f32 = 92.0;
/// The right panel (now playing / queue / lyrics).
pub const RIGHT_W: f32 = 306.0;
/// How narrow and wide dragging its edge makes the right panel.
pub const RIGHT_MIN_W: f32 = 280.0;
pub const RIGHT_MAX_W: f32 = 480.0;
/// The right panel hides below this window width.
pub const RIGHT_MIN_WINDOW: f32 = 1100.0;

// Compact (phone) layout: below COMPACT_MAX_W logical px wide, or NOXX_COMPACT=1.
/// Windows narrower than this use the compact layout.
pub const COMPACT_MAX_W: f32 = 640.0;
/// Compact top bar (search + menu), under the status bar.
pub const COMPACT_TOPBAR_H: f32 = 52.0;
/// Compact mini player (cover, title, play), above the tab bar.
pub const COMPACT_NOW_H: f32 = 64.0;
/// Compact bottom tab bar.
pub const COMPACT_NAV_H: f32 = 68.0;
/// Page side padding: compact, regular.
pub const COMPACT_PAD: f32 = 16.0;
pub const PAGE_PAD: f32 = 28.0;
/// Uniform track row height (64 px row + 4 px gap at 0.9 zoom).
pub const TRACK_ROW_H: f32 = 61.0;
pub const GAP: f32 = 10.0;

pub const RAIL_DEFAULT: f32 = 184.0;
pub const RAIL_MIN: f32 = 64.0;
pub const RAIL_MAX: f32 = 280.0;
/// Below this the rail shows icons only.
pub const RAIL_ICONS: f32 = 120.0;
pub const DETAIL_DEFAULT: f32 = 340.0;
pub const DETAIL_MIN: f32 = 300.0;
pub const LIST_MIN: f32 = 440.0;

/// Theme presets: (key, label).
pub const THEMES: [(&str, &str); 3] = [
    ("noxx", "noxx dark"),
    ("oled", "OLED black"),
    ("graphite", "Graphite"),
];

/// Accent presets: (key, label, colour).
pub const ACCENTS: [(&str, &str, u32); 8] = [
    ("noxx", "noxx white", 0xE2E2E8),
    ("blue", "Blue", 0x8AB4F8),
    ("violet", "Violet", 0xB39DFF),
    ("green", "Mint", 0x7FCB9A),
    ("amber", "Amber", 0xE8C580),
    ("rose", "Rose", 0xF28FAD),
    ("coral", "Coral", 0xF49B7A),
    ("cyan", "Cyan", 0x6FD3E0),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Density {
    Compact,
    Comfortable,
    Spacious,
}

#[derive(Clone)]
struct Look {
    map: HashMap<u32, (u32, f32)>,
    scale: f32,
    font: f32,
    radius: f32,
    density: Density,
    /// The compact (phone) layout is drawn: MUTE_TEXT is lifted.
    compact: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            map: HashMap::new(),
            scale: 1.0,
            font: 1.0,
            radius: 1.0,
            density: Density::Comfortable,
            compact: false,
        }
    }
}

thread_local! {
    static LOOK: RefCell<Look> = RefCell::new(Look::default());
}

/// What the user picked, resolved.
pub struct Appearance<'a> {
    pub theme: &'a str,
    pub accent: u32,
    pub scale: f32,
    pub font: f32,
    pub radius: f32,
    pub density: Density,
    /// A background image shows through translucent panels.
    pub see_through: bool,
    /// Panel opacity while see-through (noxx "Card opacity", 0.4..1).
    pub glass: f32,
    /// Colour-mode token overrides ([`crate::palette::overrides`]).
    pub overrides: &'a [(u32, u32)],
}

fn lum(hex: u32) -> f32 {
    let ch = |s: u32| {
        let v = ((hex >> s) & 0xFF) as f32 / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
}

fn mix_hex(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let x = ((a >> s) & 0xFF) as f32;
        let y = ((b >> s) & 0xFF) as f32;
        ((x + (y - x) * t).round() as u32) & 0xFF
    };
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// Text colour that reads on `accent` (WCAG contrast, dark preferred).
pub fn on_accent(accent: u32) -> u32 {
    let l = lum(accent);
    let dark = (l + 0.05) / (lum(0x0C0C0D) + 0.05);
    let light = (1.05) / (l + 0.05);
    if dark >= light { 0x0C0C0D } else { 0xFFFFFF }
}

/// Install the look. Called whenever an appearance setting changes.
pub fn apply(a: &Appearance<'_>) {
    let base: [(u32, u32); 11] = match a.theme {
        "oled" => [
            (GROUND, 0x000000),
            (PANEL, 0x0A0A0B),
            (RAISED, 0x141416),
            (FIELD, 0x0F0F10),
            (HOVER, 0x1C1C1F),
            (POP, 0x1C1C1F),
            (HIGHEST, 0x28282C),
            (BRIGHT, 0x343439),
            (BRIGHTER, 0x404046),
            (DIM, 0x8B8B91),
            (MUTE, 0x66666C),
        ],
        "graphite" => [
            (GROUND, 0x1A1B1E),
            (PANEL, 0x222327),
            (RAISED, 0x2A2B30),
            (FIELD, 0x25262A),
            (HOVER, 0x33343A),
            (POP, 0x2E2F35),
            (HIGHEST, 0x3E3F46),
            (BRIGHT, 0x4A4B53),
            (BRIGHTER, 0x56575F),
            (DIM, 0x9C9DA6),
            (MUTE, 0x7A7B84),
        ],
        _ => [
            (GROUND, GROUND),
            (PANEL, PANEL),
            (RAISED, RAISED),
            (FIELD, FIELD),
            (HOVER, HOVER),
            (POP, POP),
            (HIGHEST, HIGHEST),
            (BRIGHT, BRIGHT),
            (BRIGHTER, BRIGHTER),
            (DIM, DIM),
            (MUTE, MUTE),
        ],
    };
    let mut map: HashMap<u32, (u32, f32)> = base.iter().map(|&(k, v)| (k, (v, 1.0))).collect();
    if a.theme == "graphite" {
        map.insert(TEXT, (0xE8E9EE, 1.0));
    }
    let on = on_accent(a.accent);
    map.insert(ACCENT, (a.accent, 1.0));
    map.insert(ACCENT_HOVER, (mix_hex(a.accent, 0xFFFFFF, 0.3), 1.0));
    map.insert(ACCENT_PRESS, (mix_hex(a.accent, 0x000000, 0.1), 1.0));
    map.insert(ON_ACCENT, (on, 1.0));
    for &(k, v) in a.overrides {
        map.insert(k, (v, 1.0));
    }
    // 60% of the way from MUTE to DIM, in whatever the theme made of them.
    let (mute, dim) = (map.get(&MUTE).map_or(MUTE, |m| m.0), map.get(&DIM).map_or(DIM, |m| m.0));
    map.insert(MUTE_TEXT, (mix_hex(mute, dim, 0.6), 1.0));
    if a.see_through {
        let g = a.glass.clamp(0.2, 1.0);
        for (k, alpha) in [(PANEL, g), (FIELD, (g + 0.06).min(1.0)), (RAISED, (g + 0.08).min(1.0))] {
            if let Some(e) = map.get_mut(&k) {
                e.1 = alpha;
            }
        }
    }
    LOOK.with(|l| {
        let compact = l.borrow().compact;
        *l.borrow_mut() = Look {
            compact,
            map,
            scale: a.scale.clamp(0.8, 1.3),
            // The Text size slider's whole range (80–130 %): a narrower clamp left its
            // ends doing nothing.
            font: a.font.clamp(0.8, 1.3),
            radius: a.radius,
            density: a.density,
        }
    });
}

fn mapped(hex: u32) -> (u32, f32) {
    LOOK.with(|l| {
        let l = l.borrow();
        let hex = if hex == MUTE_TEXT && !l.compact { MUTE } else { hex };
        l.map.get(&hex).copied().unwrap_or((hex, 1.0))
    })
}

/// Whether the compact (phone) layout is being drawn (set each frame): MUTE_TEXT is
/// MUTE on desktop and lifted on a phone.
pub fn set_compact(on: bool) {
    LOOK.with(|l| l.borrow_mut().compact = on);
}

pub fn c(hex: u32) -> Hsla {
    let (v, a) = mapped(hex);
    let mut col: Rgba = rgb(v);
    col.a = a;
    col.into()
}

pub fn ca(hex_rgba: u32) -> Hsla {
    let (v, a) = mapped(hex_rgba >> 8);
    let mut col: Rgba = rgba(v << 8 | (hex_rgba & 0xFF));
    col.a *= a;
    col.into()
}

/// A theme colour at full opacity, even while see-through panels are on: for popovers,
/// which Tauri kept readable with a backdrop blur GPUI does not have.
pub fn solid(hex: u32) -> Hsla {
    rgb(mapped(hex).0).into()
}

/// Two theme colours mixed (`t` of `b` into `a`), opaque: a tinted surface such as an
/// error toast (the danger colour washed into a raised fill) on any theme.
pub fn blend(a: u32, b: u32, t: f32) -> Hsla {
    rgb(mix_hex(mapped(a).0, mapped(b).0, t)).into()
}

/// The theme's ground, as a plain value.
pub fn ground_hex() -> u32 {
    mapped(GROUND).0
}

/// The current accent, as a plain value (for the settings preview).
pub fn accent_hex() -> u32 {
    mapped(ACCENT).0
}

/// The current accent as (hue 0..360, saturation 0..100, lightness 0..100). Saturation
/// is 0 for a grey accent (the black-and-white look, theme intensity ~0).
pub fn accent_hsl() -> (f32, f32, f32) {
    let a = accent_hex();
    let (h, s, l) = crate::palette::hex_to_hsl(a);
    let ch = |s: u32| (a >> s) & 0xFF;
    let chroma = ch(16).max(ch(8)).max(ch(0)) - ch(16).min(ch(8)).min(ch(0));
    (h, if chroma < 16 { 0.0 } else { s }, l)
}

/// The black-and-white look: the accent is a grey.
pub fn is_mono() -> bool {
    accent_hsl().1 == 0.0
}

/// A colour of the accent's family: its hue turned by `turn` degrees, at lightness `l`
/// (0..100; the accent's own when None), with the accent's saturation (so a low theme
/// intensity gives soft colours and the black-and-white look gives greys).
pub fn family(turn: f32, l: Option<f32>) -> u32 {
    let (h, s, l0) = accent_hsl();
    crate::palette::hsl_to_hex((h + turn).rem_euclid(360.0), s, l.unwrap_or(l0))
}

/// [`family`] as a colour, and the text that reads on it.
pub fn family_fill(turn: f32) -> (Hsla, Hsla) {
    if turn == 0.0 {
        return (c(ACCENT), c(ON_ACCENT));
    }
    let f = family(turn, None);
    (rgb(f).into(), rgb(on_accent(f)).into())
}

/// Two glow colours following the theme: the accent and its hue + 40° (the mesh's
/// second colour), greys for the black-and-white look.
pub fn accent_pair() -> (u32, u32) {
    if is_mono() { (0x9E9E9E, 0x757575) } else { (accent_hex(), family(40.0, None)) }
}

pub fn scale() -> f32 {
    LOOK.with(|l| l.borrow().scale)
}

/// A length, at the user's UI scale.
pub fn px(v: f32) -> Pixels {
    gpui_kit::px(v * scale())
}

/// A text size: UI scale × font size.
pub fn tx(v: f32) -> Pixels {
    LOOK.with(|l| {
        let l = l.borrow();
        gpui_kit::px(v * l.scale * l.font)
    })
}

/// A corner radius: UI scale × corner style.
pub fn rx(v: f32) -> Pixels {
    LOOK.with(|l| {
        let l = l.borrow();
        gpui_kit::px(v * l.scale * l.radius)
    })
}

pub fn density() -> Density {
    LOOK.with(|l| l.borrow().density)
}

/// List row height (unscaled; pass through [`px`]).
pub fn row_h() -> f32 {
    match density() {
        Density::Compact => 46.0,
        Density::Comfortable => 58.0,
        Density::Spacious => 68.0,
    }
}

/// List avatar size and its corner radius (unscaled).
pub fn row_avatar() -> (f32, f32) {
    match density() {
        Density::Compact => (34.0, 9.0),
        Density::Comfortable => (44.0, 12.0),
        Density::Spacious => (52.0, 14.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_picks_readable_text() {
        assert_eq!(on_accent(0xE2E2E8), 0x0C0C0D);
        assert_eq!(on_accent(0x1E3A8A), 0xFFFFFF);
        assert_eq!(on_accent(0xE8C580), 0x0C0C0D);
    }

    fn look(overrides: &[(u32, u32)]) {
        apply(&Appearance {
            theme: "noxx",
            accent: 0xE2E2E8,
            scale: 1.0,
            font: 1.0,
            radius: 1.0,
            density: Density::Comfortable,
            see_through: false,
            glass: 1.0,
            overrides,
        });
    }

    #[test]
    fn family_follows_the_accent() {
        // The black-and-white look: greys only.
        look(&[]);
        assert!(is_mono());
        let (_, s, _) = crate::palette::hex_to_hsl(family(30.0, Some(40.0)));
        assert_eq!(s, 0.0);
        assert_eq!(accent_pair(), (0x9E9E9E, 0x757575));
        // A red accent: a red family, the turn moving the hue.
        let red = crate::palette::hsl_to_hex(0.0, 70.0, 60.0);
        look(&[(ACCENT, red)]);
        assert!(!is_mono());
        let (h, s, l) = crate::palette::hex_to_hsl(family(20.0, None));
        assert!((h - 20.0).abs() <= 1.0 && (s - 70.0).abs() <= 1.0 && (l - 60.0).abs() <= 1.0, "{h} {s} {l}");
        assert!((crate::palette::hex_to_hsl(family(-30.0, None)).0 - 330.0).abs() <= 1.0);
        assert_eq!(accent_pair().0, red);
        look(&[]);
    }

    #[test]
    fn mute_text_is_lifted_only_on_a_phone() {
        look(&[]);
        set_compact(false);
        assert_eq!(c(MUTE_TEXT), c(MUTE));
        set_compact(true);
        assert_eq!(mapped(MUTE_TEXT).0, 0x7E7E84);
        // Contrast on PANEL: at least 4.5:1.
        let ratio = (lum(0x7E7E84) + 0.05) / (lum(PANEL) + 0.05);
        assert!(ratio >= 4.5, "{ratio}");
        set_compact(false);
    }
}
