//! The colour mode: HSL arithmetic on the accent's hue (themes.js `palette()`,
//! docs/port/ui.md §8.2), mapped onto the noxx tokens of [`crate::theme`].
//!
//! Intensity 0 in dark mode is the fixed black-and-white "noxx" palette and
//! produces no overrides at all.

use crate::theme::*;

/// Palette styles: (key, label, secondary hue offset, tertiary offset,
/// primary sat scale, surface sat scale, container sat scale).
pub const STYLES: [(&str, &str, f32, f32, f32, f32, f32); 5] = [
    ("classic", "Classic", 0.0, 0.0, 1.0, 1.0, 1.0),
    ("tonal-spot", "Tonal spot", 0.0, 60.0, 1.0, 0.8, 0.9),
    ("expressive", "Expressive", 60.0, 120.0, 1.25, 1.5, 1.3),
    ("vibrant", "Vibrant", 0.0, 60.0, 1.4, 1.2, 1.4),
    ("neutral", "Neutral", 0.0, 0.0, 0.35, 0.2, 0.25),
];

/// Accent swatches of the Theme tab.
pub const SWATCHES: [(&str, u32); 7] = [
    ("Purple", 0xB69DF8),
    ("Blue", 0x7AA7FF),
    ("Teal", 0x56C5C5),
    ("Green", 0x6DD58C),
    ("Amber", 0xF5B83D),
    ("Red", 0xF28B82),
    ("Pink", 0xF48FB1),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub mono: bool,
    pub light: bool,
    pub bg: u32,
    pub surface: u32,
    pub container: u32,
    pub container_high: u32,
    pub container_highest: u32,
    pub surface_bright: u32,
    pub primary: u32,
    pub on_primary: u32,
    pub primary_container: u32,
    pub secondary: u32,
    pub tertiary: u32,
    pub on_surface: u32,
    pub on_variant: u32,
    pub outline: u32,
    pub outline_variant: u32,
    pub error: u32,
    pub btn_bg: u32,
    pub btn_fg: u32,
    pub btn_hover: u32,
}

fn rgb_of(hex: u32) -> (f32, f32, f32) {
    (
        ((hex >> 16) & 0xFF) as f32,
        ((hex >> 8) & 0xFF) as f32,
        (hex & 0xFF) as f32,
    )
}

fn to_hex(r: f32, g: f32, b: f32) -> u32 {
    let q = |v: f32| (v.round().clamp(0.0, 255.0)) as u32;
    q(r) << 16 | q(g) << 8 | q(b)
}

/// (h 0..360, s 0..100, l 0..100), rounded like themes.js.
pub fn hex_to_hsl(hex: u32) -> (f32, f32, f32) {
    let (r, g, b) = rgb_of(hex);
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let (mut h, mut s) = (0.0, 0.0);
    if max != min {
        let d = max - min;
        s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        h = if max == r {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        } / 6.0;
    }
    (
        (h * 360.0).round() % 360.0,
        (s * 100.0).round(),
        (l * 100.0).round(),
    )
}

pub fn hsl_to_hex(h: f32, s: f32, l: f32) -> u32 {
    let s = s / 100.0;
    let l = l / 100.0;
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).min(1.0).max(-1.0)
    };
    to_hex(f(0.0) * 255.0, f(8.0) * 255.0, f(4.0) * 255.0)
}

pub fn rel_lum(hex: u32) -> f32 {
    let (r, g, b) = rgb_of(hex);
    let f = |v: f32| {
        let v = v / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
}

fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let (ar, ag, ab) = rgb_of(a);
    let (br, bg, bb) = rgb_of(b);
    to_hex(ar + (br - ar) * t, ag + (bg - ag) * t, ab + (bb - ab) * t)
}

/// riff's computeButtonColors: an accent fill with a readable label.
fn button_colors(primary: u32, light: bool, mono: bool) -> (u32, u32, u32) {
    if mono {
        return if light {
            (0x111111, 0xFFFFFF, 0x333333)
        } else {
            (0xFFFFFF, 0x121212, 0xE6E6E6)
        };
    }
    let (h, s, l0) = hex_to_hsl(primary);
    let mut l = if light {
        l0.clamp(32.0, 46.0)
    } else {
        l0.clamp(52.0, 74.0)
    };
    let lum_at = |l: f32| rel_lum(hsl_to_hex(h, s, l));
    while lum_at(l) > 0.42 && l > 26.0 {
        l -= 1.0;
    }
    let mid = lum_at(l);
    if mid > 0.18 && mid < 0.23 {
        while lum_at(l) > 0.18 && l > 22.0 {
            l -= 1.0;
        }
    }
    let bg = hsl_to_hex(h, s, l);
    let bl = rel_lum(bg);
    let dark_text = 0x1B1B1F;
    let fg = if contrast(bl, 1.0) >= contrast(bl, rel_lum(dark_text)) {
        0xFFFFFF
    } else {
        dark_text
    };
    let hover = hsl_to_hex(
        h,
        s,
        (l + if light { -5.0 } else { 5.0 }).clamp(0.0, 100.0),
    );
    (bg, fg, hover)
}

/// The palette for an accent. `intensity` and `brightness` are 0..100.
pub fn palette(accent: u32, light: bool, intensity: f32, brightness: f32, style: &str) -> Palette {
    let st = STYLES
        .iter()
        .find(|s| s.0 == style)
        .copied()
        .unwrap_or(STYLES[0]);
    let (h, _, _) = hex_to_hsl(accent);
    let h_sec = (h + st.2) % 360.0;
    let h_tert = (h + st.3) % 360.0;
    let k = intensity.clamp(0.0, 100.0) / 100.0;
    let br = brightness.clamp(0.0, 100.0) / 100.0;
    let mono = k < 0.08;
    let sat = |base: f32, scale: f32| (base * k * scale).round().min(100.0);
    let sf = k * st.5;
    let (pri, cont) = (st.4, st.6);
    let mut p;
    if light {
        let lv = |v: f32| (v + (br - 0.5) * 24.0).round().clamp(0.0, 100.0);
        let surf = |s: f32, l: f32| {
            hsl_to_hex(
                if mono { 0.0 } else { h },
                if mono { 0.0 } else { (s * sf).round() },
                lv(l),
            )
        };
        p = Palette {
            mono,
            light,
            bg: surf(5.0, 99.0),
            surface: surf(5.0, 96.0),
            container: surf(6.0, 94.0),
            container_high: surf(5.0, 92.0),
            container_highest: surf(5.0, 88.0),
            surface_bright: surf(5.0, 99.0),
            primary: 0x111111,
            on_primary: 0xFFFFFF,
            primary_container: hsl_to_hex(0.0, 0.0, lv(90.0)),
            secondary: 0x444444,
            tertiary: 0x444444,
            on_surface: 0x111111,
            on_variant: 0x444444,
            outline: 0x777777,
            outline_variant: 0xCFCFCF,
            error: 0xB3261E,
            btn_bg: 0,
            btn_fg: 0,
            btn_hover: 0,
        };
        if !mono {
            p.primary = hsl_to_hex(h, sat(48.0, pri), 40.0);
            p.on_primary = 0xFEFBFF;
            p.primary_container = hsl_to_hex(h, sat(80.0, cont), lv(90.0));
            p.secondary = hsl_to_hex(h_sec, sat(30.0, cont), 45.0);
            p.tertiary = hsl_to_hex(h_tert, sat(30.0, cont), 45.0);
            p.on_surface = 0x1C1B1F;
            p.on_variant = 0x49454F;
            p.outline = 0x79747E;
            p.outline_variant = 0xCAC4D0;
        }
    } else {
        let bv = |v: f32| (v * br * 2.0).round().clamp(0.0, 100.0);
        let surf = |s: f32, l: f32| {
            hsl_to_hex(
                if mono { 0.0 } else { h },
                if mono { 0.0 } else { (s * sf).round() },
                bv(l),
            )
        };
        p = Palette {
            mono,
            light,
            bg: surf(5.0, 7.0),
            surface: surf(5.0, 10.0),
            container: surf(6.0, 13.0),
            container_high: surf(5.0, 17.0),
            container_highest: surf(5.0, 24.0),
            surface_bright: surf(5.0, 22.0),
            primary: 0xFFFFFF,
            on_primary: 0x121212,
            primary_container: hsl_to_hex(0.0, 0.0, bv(24.0)),
            secondary: 0xD0D0D0,
            tertiary: 0xD0D0D0,
            on_surface: 0xFFFFFF,
            on_variant: 0xCFCFCF,
            outline: 0x8F8F8F,
            outline_variant: 0x3A3A3A,
            error: 0xF2B8B5,
            btn_bg: 0,
            btn_fg: 0,
            btn_hover: 0,
        };
        if !mono {
            p.primary = hsl_to_hex(h, sat(60.0, pri), 75.0);
            p.on_primary = hsl_to_hex(h, sat(50.0, pri), 20.0);
            p.primary_container = hsl_to_hex(h, sat(60.0, cont), bv(24.0));
            p.secondary = hsl_to_hex(h_sec, sat(30.0, cont), 75.0);
            p.tertiary = hsl_to_hex(h_tert, sat(30.0, cont), 75.0);
            p.on_surface = 0xE2E2E9;
            p.on_variant = 0xC4C6D0;
            p.outline = 0x8E9099;
            p.outline_variant = 0x282A33;
        }
    }
    let (b, f, hv) = button_colors(p.primary, light, mono);
    p.btn_bg = b;
    p.btn_fg = f;
    p.btn_hover = hv;
    p
}

/// The palette as token overrides (look-noxx.css's mapping of the theme
/// tokens onto `--nx-*`). `None` = the fixed noxx palette.
pub fn token_map(p: &Palette) -> Vec<(u32, u32)> {
    let field = mix(p.surface, p.container, 0.45);
    vec![
        (GROUND, p.bg),
        (PANEL, p.surface),
        (RAISED, p.container),
        (FIELD, field),
        (HOVER, p.container_high),
        (POP, p.container_high),
        (HIGHEST, p.container_highest),
        (BRIGHT, p.surface_bright),
        (BRIGHTER, mix(p.surface_bright, p.on_surface, 0.08)),
        (TEXT, p.on_surface),
        (DIM, p.on_variant),
        (MUTE, p.outline),
        (ACCENT, p.primary),
        (ACCENT_HOVER, mix(p.primary, p.on_surface, 0.12)),
        (ACCENT_PRESS, mix(p.primary, 0x000000, 0.1)),
        (ON_ACCENT, p.on_primary),
        (DANGER, p.error),
    ]
}

/// The overrides for the user's colour settings, or none for the noxx look.
pub fn overrides(accent: u32, light: bool, intensity: f32, brightness: f32, style: &str) -> Vec<(u32, u32)> {
    if !light && intensity <= 0.0 {
        return Vec::new();
    }
    token_map(&palette(accent, light, intensity, brightness, style))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_round_trips() {
        for hex in [0xB69DF8u32, 0x7AA7FF, 0x56C5C5, 0x000000, 0xFFFFFF, 0x808080] {
            let (h, s, l) = hex_to_hsl(hex);
            let back = hsl_to_hex(h, s, l);
            let (a, b) = (rgb_of(hex), rgb_of(back));
            assert!((a.0 - b.0).abs() <= 3.0 && (a.1 - b.1).abs() <= 3.0 && (a.2 - b.2).abs() <= 3.0);
        }
    }

    #[test]
    fn mono_dark_matches_stock_greys() {
        // At brightness 50 the mono dark palette is the core's grey look.
        let p = palette(0x6750A4, false, 0.0, 50.0, "classic");
        assert!(p.mono);
        assert_eq!(p.bg, 0x121212);
        assert_eq!(p.surface, 0x1A1A1A);
        assert_eq!(p.container, 0x212121);
        assert_eq!(p.container_high, 0x2B2B2B);
        assert_eq!(p.container_highest, 0x3D3D3D);
        assert_eq!(p.btn_bg, 0xFFFFFF);
    }

    #[test]
    fn noxx_default_has_no_overrides() {
        assert!(overrides(0xB69DF8, false, 0.0, 50.0, "classic").is_empty());
        assert!(!overrides(0xB69DF8, false, 40.0, 50.0, "classic").is_empty());
    }

    #[test]
    fn colour_mode_tints_surfaces_with_the_hue() {
        let p = palette(0xB69DF8, false, 60.0, 50.0, "classic");
        assert!(!p.mono);
        let (h, s, _) = hex_to_hsl(p.surface);
        assert!(s > 0.0);
        // A 3 %-saturated, 10 %-light surface only keeps the hue roughly
        // after rounding to 8-bit channels.
        assert!((h - hex_to_hsl(0xB69DF8).0).abs() < 30.0, "hue {h}");
        // Primary is a light tint of the accent; text on it is dark.
        assert!(rel_lum(p.primary) > rel_lum(p.on_primary));
        // Button label is readable.
        assert!(contrast(rel_lum(p.btn_bg), rel_lum(p.btn_fg)) > 3.0);
    }

    #[test]
    fn light_mode_is_light() {
        let p = palette(0x7AA7FF, true, 50.0, 50.0, "vibrant");
        assert!(rel_lum(p.bg) > 0.8);
        assert!(rel_lum(p.on_surface) < 0.05);
    }
}
