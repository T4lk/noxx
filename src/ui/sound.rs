//! The sound panel (fx.js's floating Audio card): a popover anchored above the player-bar
//! sound button, with Tauri's six tabs (Enhancer, Speed & Pitch, Audio FX, Equalizer, Sleep,
//! Presets), a summary footer and "Reset audio settings". Settings › Sound shows the same
//! controls as catalog rows (`settings/catalog.rs`, built by `sound_ctls` from the same
//! edit and preset helpers), plus the output device and a button that opens this panel.
//!
//! Presets blend over 400 ms (`AppState::blend_sound`) when "Smooth preset transitions" is
//! on. Moving an Audio slider clears the active preset, like fx.js `edited()`.

use super::expressive::{CLOVER_4, CLOVER_8, COOKIE_9, COOKIE_12, FLOWER, SUNNY, TILE_R, shape_badge};
use super::settings::{Ctl, Ctls};
use super::widgets::{Fill, Kind, Round, probe, tiny};
use super::{Cmd, Layout, NoxxApp};
use crate::app_state::Sleep;
use crate::assets::icon;
use crate::model::*;
use crate::motion;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::time::{Duration, Instant};

/// EQ fader height.
const FADER_H: f32 = 150.0;
/// The panel's size (fx.js anchor(): 720 × up to 560).
const PANEL_W: f32 = 720.0;
const PANEL_H: f32 = 560.0;
const CLOSE_MS: u64 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundTab {
    Enhancer,
    Tempo,
    Effects,
    Eq,
    Sleep,
    Presets,
}

/// fx.js TABS + TAB_SUB, in its order.
pub const TABS: [(SoundTab, &str, &str, IconName); 6] = [
    (SoundTab::Enhancer, "Enhancer", "Clearer vocals, more air, deeper bass", IconName::WandSparkles),
    (SoundTab::Tempo, "Speed & Pitch", "Play faster or slower, higher or lower", IconName::Gauge),
    (SoundTab::Effects, "Audio FX", "Reverb, distortion and echo", IconName::AudioWaveform),
    (SoundTab::Eq, "Equalizer", "Tone controls and a 10-band graphic equalizer", IconName::SlidersVertical),
    (SoundTab::Sleep, "Sleep", "Fade out and pause after a while", IconName::Timer),
    (SoundTab::Presets, "Presets", "Built-in sounds and your own", IconName::Layers),
];

/// Naming a preset in the Presets tab.
#[derive(Clone, Debug, PartialEq)]
pub enum Naming {
    Save,
    Rename(String),
}

/// The popover's state (lives on `NoxxApp`).
pub struct SoundPanel {
    pub open: bool,
    /// Fading out; dropped after `CLOSE_MS`.
    pub closing: bool,
    pub epoch: u64,
    pub tab: SoundTab,
    pub naming: Option<Naming>,
    pub scroll: ScrollHandle,
}

impl Default for SoundPanel {
    fn default() -> Self {
        SoundPanel { open: false, closing: false, epoch: 0, tab: SoundTab::Tempo, naming: None, scroll: ScrollHandle::new() }
    }
}

/// "+3 dB" (whole steps).
fn db1(v: f32) -> String {
    if v == 0.0 { "0 dB".into() } else { format!("{v:+.0} dB") }
}

/// "1 kHz" / "125 Hz".
pub fn hz(f: u32) -> String {
    if f >= 1000 { format!("{}k", f / 1000) } else { f.to_string() }
}

/// The response curve through the band points, as y values 0..1 (0 = +12 dB)
/// sampled across `n` points (cubic smoothstep between neighbouring bands).
pub fn eq_curve(bands: &[f32; 10], n: usize) -> Vec<f32> {
    let to_y = |db: f32| 0.5 - db.clamp(-12.0, 12.0) / 24.0;
    (0..n)
        .map(|i| {
            let x = i as f32 / (n - 1).max(1) as f32 * 9.0;
            let a = (x.floor() as usize).min(9);
            let b = (a + 1).min(9);
            let t = x - a as f32;
            let s = t * t * (3.0 - 2.0 * t);
            to_y(bands[a] + (bands[b] - bands[a]) * s)
        })
        .collect()
}

/// "Pausing in 12:04" / "Stops after this song" / "Off".
pub fn sleep_label(sleep: Option<Sleep>, now: Instant) -> String {
    match sleep {
        Some(Sleep::At(at)) => {
            let s = at.saturating_duration_since(now).as_secs();
            format!("Pausing in {}:{:02}", s / 60, s % 60)
        }
        Some(Sleep::EndOfTrack) => "Stops after this song".into(),
        None => "Off".into(),
    }
}

/// Where the panel goes: (left, top, width, height) in window pixels, above the bar and
/// centred on the sound button, clamped to the window.
pub fn place(vw: f32, k: f32, pill_center: Option<f32>, bar_top: f32) -> (f32, f32, f32, f32) {
    let w = (PANEL_W * k).min(vw - 24.0 * k).max(280.0 * k).min(vw);
    let center = pill_center.unwrap_or(vw - w / 2.0 - 12.0 * k);
    let left = (center - w / 2.0).min(vw - w - 12.0 * k).max(12.0 * k.min(1.0)).max(0.0);
    let room = (bar_top - 8.0 * k - 12.0 * k).max(0.0);
    let h = (PANEL_H * k).min(room);
    (left, bar_top - 8.0 * k - h, w, h)
}

type SetSound = fn(&mut SoundPrefs, f32);

impl NoxxApp {
    // ------------------------------------------------------------ open / close

    pub fn toggle_sound_panel(&mut self, cx: &mut Context<Self>) {
        if self.sound_panel.open && !self.sound_panel.closing {
            self.close_sound_panel(cx);
        } else {
            self.open_sound_panel(None, cx);
        }
    }

    /// Opens the panel, on Speed & Pitch like fx.js unless a tab is asked for.
    pub fn open_sound_panel(&mut self, tab: Option<SoundTab>, cx: &mut Context<Self>) {
        let p = &mut self.sound_panel;
        p.epoch += 1;
        p.open = true;
        p.closing = false;
        p.naming = None;
        p.tab = tab.unwrap_or(SoundTab::Tempo);
        p.scroll.set_offset(point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
        self.menu = None;
        cx.notify();
    }

    pub fn close_sound_panel(&mut self, cx: &mut Context<Self>) {
        if !self.sound_panel.open || self.sound_panel.closing {
            return;
        }
        self.sound_panel.closing = true;
        self.sound_panel.naming = None;
        let epoch = self.sound_panel.epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(CLOSE_MS + 10)).await;
            let _ = this.update(cx, |this, cx| {
                if this.sound_panel.epoch == epoch && this.sound_panel.closing {
                    this.sound_panel.open = false;
                    this.sound_panel.closing = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn set_sound_tab(&mut self, tab: SoundTab, cx: &mut Context<Self>) {
        if self.sound_panel.tab != tab {
            self.sound_panel.tab = tab;
            self.sound_panel.naming = None;
            self.sound_panel.scroll.set_offset(point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
            cx.notify();
        }
    }

    // ------------------------------------------------------------ edits

    /// An Audio value changed by hand: the active preset no longer describes the sound.
    fn edit_audio(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut SoundPrefs)) {
        self.set_prefs(cx, |p| {
            f(&mut p.sound);
            p.sound.preset.clear();
        });
    }

    fn apply_builtin(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.set_prefs(cx, |p| p.sound.apply_preset(key));
    }

    fn apply_custom(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_string();
        self.set_prefs(cx, |p| {
            if let Some(x) = p.sound_presets.iter().find(|x| x.id == id).cloned() {
                p.sound.apply_custom(&x);
            }
        });
    }

    fn start_naming(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        let value = match &naming {
            Naming::Rename(id) => self.state.read(cx).prefs.sound_presets.iter().find(|p| &p.id == id).map(|p| p.name.clone()).unwrap_or_default(),
            Naming::Save => String::new(),
        };
        self.sound_panel.naming = Some(naming);
        self.preset_input.update(cx, |s, cx| {
            s.set_value(value, window, cx);
            s.set_placeholder("Preset name…", window, cx);
        });
        let h = self.preset_input.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// Enter / Save in the name field: save the current sound, or rename.
    pub fn finish_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = self.sound_panel.naming.take() else { return };
        let name = self.preset_input.read(cx).value().trim().to_string();
        window.focus(&self.focus, cx);
        if name.is_empty() {
            cx.notify();
            return;
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        match naming {
            Naming::Save => {
                let Some(p) = SoundPreset::new(&name, &self.state.read(cx).prefs.sound, now) else { return };
                let (id, label) = (p.id.clone(), p.name.clone());
                self.set_prefs(cx, |prefs| {
                    prefs.sound_presets.push(p);
                    prefs.sound.preset = id;
                });
                self.info(format!("Saved preset “{label}”"), cx);
            }
            Naming::Rename(id) => {
                let name: String = name.chars().take(SoundPreset::MAX_NAME).collect();
                self.set_prefs(cx, |prefs| {
                    if let Some(x) = prefs.sound_presets.iter_mut().find(|x| x.id == id) {
                        x.name = name;
                    }
                });
            }
        }
        cx.notify();
    }

    fn delete_preset(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_string();
        self.set_prefs(cx, |p| {
            p.sound_presets.retain(|x| x.id != id);
            if p.sound.preset == id {
                p.sound.preset = "default".into();
            }
        });
    }

    // ------------------------------------------------------------ pieces

    /// A tile (fx.js `.fx-card` in the Expressive look): raised, radius 24, rows inside.
    fn fx_card(&self, rows: Vec<AnyElement>) -> AnyElement {
        div()
            .rounded(rx(TILE_R))
            .bg(c(RAISED))
            .px(px(20.0))
            .py(px(18.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .children(rows)
            .into_any_element()
    }

    /// Name and hint on the left, a control on the right.
    fn fx_line(title: &str, hint: Option<&str>, control: AnyElement) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(div().text_size(tx(15.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(title.to_string()))
                    .children(hint.map(|h| div().text_size(tx(12.5)).line_height(tx(17.0)).text_color(c(DIM)).child(h.to_string()))),
            )
            .child(control)
            .into_any_element()
    }

    /// Name and value over a slider (fx.js `.fx-srow`). Double-click resets it.
    #[allow(clippy::too_many_arguments)]
    fn fx_slider(
        &mut self,
        key: String,
        title: &str,
        value: f32,
        range: (f32, f32, f32),
        reset: f32,
        fmt: fn(f32) -> String,
        audio: bool,
        set: SetSound,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (lo, hi, step) = range;
        let changed = (value - reset).abs() > 1e-6;
        let slider = self.slider(
            &key,
            value,
            lo,
            hi,
            step,
            Some(reset),
            None,
            move |this, v, cx| {
                if audio {
                    this.edit_audio(cx, |s| set(s, v));
                } else {
                    this.set_prefs(cx, |p| set(&mut p.sound, v));
                }
            },
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_size(tx(14.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(title.to_string()))
                    .child(
                        div()
                            .h(px(26.0))
                            .px(px(12.0))
                            .rounded(rx(13.0))
                            .bg(if changed { c(ACCENT) } else { c(HIGHEST) })
                            .flex()
                            .items_center()
                            .text_size(tx(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if changed { c(ON_ACCENT) } else { c(DIM) })
                            .child(fmt(value)),
                    ),
            )
            .child(slider)
            .into_any_element()
    }

    fn fx_switch(&mut self, key: String, on: bool, set: fn(&mut SoundPrefs, bool), cx: &mut Context<Self>) -> AnyElement {
        let sw = self.toggle(&key, on);
        div()
            .id(SharedString::from(format!("{key}-hit")))
            .p(px(4.0))
            .cursor_pointer()
            .child(sw)
            .on_click(cx.listener(move |this, _, _, cx| this.set_prefs(cx, |p| set(&mut p.sound, !on))))
            .into_any_element()
    }

    // ------------------------------------------------------------ sections (shared)

    pub(super) fn sound_section(&mut self, tab: SoundTab, pre: &str, width: f32, focused: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match tab {
            SoundTab::Enhancer => self.sec_enhancer(pre, cx),
            SoundTab::Tempo => self.sec_tempo(pre, cx),
            SoundTab::Effects => self.sec_effects(pre, cx),
            SoundTab::Eq => self.sec_eq(pre, width, cx),
            SoundTab::Sleep => self.sec_sleep(pre, cx),
            SoundTab::Presets => self.sec_presets(pre, focused, cx),
        }
    }

    fn sec_enhancer(&mut self, pre: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.state.read(cx).prefs.sound.clone();
        let badge = div()
            .px(px(8.0))
            .py(px(1.0))
            .rounded(rx(8.0))
            .bg(c(HIGHEST))
            .text_size(tx(10.0))
            .font_weight(FontWeight::BOLD)
            .text_color(c(DIM))
            .child("BETA");
        let hq = self.fx_switch(format!("{pre}-hq"), s.enhancer_on, |s, v| s.enhancer_on = v, cx);
        let head = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().text_size(tx(15.0)).font_weight(FontWeight::MEDIUM).child("High Quality"))
                            .child(badge),
                    )
                    .child(div().text_size(tx(12.5)).text_color(c(DIM)).child("Glue compression, shelves and soft saturation")),
            )
            .child(hq)
            .into_any_element();
        let mut rows = vec![head];
        if s.enhancer_on {
            let engines = [
                (Enhancer::HqMusic3, Enhancer::HqMusic3.label()),
                (Enhancer::Glyphs7B, Enhancer::Glyphs7B.label()),
                (Enhancer::Fyro11, Enhancer::Fyro11.label()),
            ];
            let seg = self.segmented(&format!("{pre}-engine"), &engines, s.enhancer, |this, v, _, cx| this.set_prefs(cx, |p| p.sound.enhancer = v), cx);
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(tiny("Enhancement engine"))
                    .child(seg)
                    .with_animation(SharedString::from(format!("{pre}-hq-in")), motion::anim(motion::FADE_MS), |d, t| d.opacity(t))
                    .into_any_element(),
            );
            let pct = |v: f32| if v == 0.0 { "0%".into() } else { format!("{v:+.0}%") };
            rows.push(self.fx_slider(format!("{pre}-vocal"), "Vocal Clarity", s.vocal, (-50.0, 50.0, 1.0), 0.0, pct, false, |s, v| s.vocal = v, cx));
            rows.push(self.fx_slider(format!("{pre}-air"), "High-End Air", s.air, (-50.0, 50.0, 1.0), 0.0, pct, false, |s, v| s.air = v, cx));
            rows.push(self.fx_slider(format!("{pre}-bass"), "Bass Depth", s.bass, (-50.0, 50.0, 1.0), 0.0, pct, false, |s, v| s.bass = v, cx));
        }
        let norm = self.fx_switch(format!("{pre}-norm"), s.normalize, |s, v| s.normalize = v, cx);
        vec![
            self.fx_card(rows),
            self.fx_card(vec![Self::fx_line(
                "Normalize volume",
                Some("Keeps loudness similar between tracks (adjusts live, up to 9 dB)"),
                norm,
            )]),
        ]
    }

    fn sec_tempo(&mut self, pre: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.state.read(cx).prefs.sound.clone();
        let x = |v: f32| format!("{v:.2}x");
        let rows = vec![
            self.fx_slider(format!("{pre}-speed"), "Speed", s.speed, (0.5, 2.0, 0.05), 1.0, x, true, |s, v| {
                s.speed = v;
                s.speed_pitch = 1.0;
            }, cx),
            self.fx_slider(format!("{pre}-speedp"), "Speed (pitch)", s.speed_pitch, (0.5, 2.0, 0.05), 1.0, x, true, |s, v| {
                s.speed_pitch = v;
                s.speed = 1.0;
            }, cx),
            self.fx_slider(format!("{pre}-pitch"), "Pitch", s.pitch, (-12.0, 12.0, 1.0), 0.0, |v| if v == 0.0 { "0 st".into() } else { format!("{v:+.0} st") }, true, |s, v| s.pitch = v, cx),
            self.fx_slider(format!("{pre}-gain"), "Volume gain", s.gain * 100.0, (0.0, 200.0, 1.0), 100.0, |v| format!("{v:.0}%"), true, |s, v| s.gain = v / 100.0, cx),
        ];
        vec![
            self.fx_card(rows),
            div()
                .px(px(4.0))
                .text_size(tx(12.5))
                .line_height(tx(17.0))
                .text_color(c(MUTE_TEXT))
                .child("Speed keeps the pitch. Speed (pitch) and Pitch change it like a tape, and then Speed is ignored.")
                .into_any_element(),
        ]
    }

    fn sec_effects(&mut self, pre: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.state.read(cx).prefs.sound.clone();
        let pct = |v: f32| format!("{v:.0}%");
        let rows = vec![
            self.fx_slider(format!("{pre}-reverb"), "Reverb", s.reverb, (0.0, 100.0, 1.0), 0.0, pct, true, |s, v| s.reverb = v, cx),
            self.fx_slider(format!("{pre}-dist"), "Distortion", s.distortion, (0.0, 100.0, 1.0), 0.0, pct, true, |s, v| s.distortion = v, cx),
            self.fx_slider(format!("{pre}-echo"), "Echo", s.echo, (0.0, 100.0, 1.0), 0.0, pct, true, |s, v| s.echo = v, cx),
        ];
        vec![self.fx_card(rows)]
    }

    fn sec_eq(&mut self, pre: &str, width: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.state.read(cx).prefs.sound.clone();
        let tone = vec![
            self.fx_slider(format!("{pre}-low"), "Low", s.tone[0], (-12.0, 12.0, 1.0), 0.0, db1, true, |s, v| s.tone[0] = v, cx),
            self.fx_slider(format!("{pre}-mid"), "Mid", s.tone[1], (-12.0, 12.0, 1.0), 0.0, db1, true, |s, v| s.tone[1] = v, cx),
            self.fx_slider(format!("{pre}-high"), "High", s.tone[2], (-12.0, 12.0, 1.0), 0.0, db1, true, |s, v| s.tone[2] = v, cx),
        ];
        let reset = self
            .button(format!("{pre}-bands-reset"), Some(IconName::RotateCcw), Some("Reset".into()), Kind::OnRaised, 34.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.edit_audio(cx, |s| s.bands = [0.0; 10])));
        let head = Self::fx_line("10-band equalizer", Some("Drag a band. Double-click resets it."), reset.into_any_element());
        let eq = self.eq_panel(pre, &s, width, cx);
        vec![self.fx_card(tone), self.fx_card(vec![head, eq])]
    }

    fn sec_sleep(&mut self, pre: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sleep = self.state.read(cx).sleep;
        let label = sleep_label(sleep, Instant::now());
        if matches!(sleep, Some(Sleep::At(_))) {
            // Keep the countdown moving (only while it is drawn).
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        let off = self
            .button(format!("{pre}-sleep-off"), None, Some("Turn off".into()), Kind::OnRaised, 36.0, cx)
            .on_click(cx.listener(|this, _, w, cx| this.run(Cmd::Sleep(None), w, cx)));
        let hero = div()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(tiny("Sleep timer"))
                    .child(
                        div()
                            .text_size(tx(26.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if sleep.is_some() { c(TEXT) } else { c(DIM) })
                            .child(label),
                    ),
            )
            .when(sleep.is_some(), |d| d.child(off))
            .into_any_element();
        let mut chips = div().flex().flex_wrap().gap(px(8.0));
        let at_min = |m: u32| matches!(sleep, Some(Sleep::At(_))) && self.state.read(cx).prefs.sleep_minutes == Some(m);
        let opts: [(&str, &str, Cmd, bool); 5] = [
            ("15", "min", Cmd::Sleep(Some(15)), at_min(15)),
            ("30", "min", Cmd::Sleep(Some(30)), at_min(30)),
            ("45", "min", Cmd::Sleep(Some(45)), at_min(45)),
            ("60", "min", Cmd::Sleep(Some(60)), at_min(60)),
            ("End", "of track", Cmd::SleepEnd, sleep == Some(Sleep::EndOfTrack)),
        ];
        for (i, (big, small, cmd, on)) in opts.into_iter().enumerate() {
            let k = format!("{pre}-sleep-{i}");
            let fg = if on { c(ON_ACCENT) } else { c(TEXT) };
            chips = chips.child(
                self.surface(k, if on { c(ACCENT) } else { c(HIGHEST) }, if on { c(ACCENT_HOVER) } else { c(BRIGHT) }, if on { c(ACCENT_PRESS) } else { c(BRIGHTER) }, 22.0, cx)
                    .w(px(88.0))
                    .h(px(72.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(div().text_size(tx(20.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(big))
                    .child(div().text_size(tx(11.5)).text_color(if on { fg } else { c(DIM) }).child(small))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Cmd::Sleep(Some(m)) = &cmd {
                            let m = *m;
                            this.set_prefs(cx, |p| p.sleep_minutes = Some(m));
                        }
                        this.run(cmd.clone(), w, cx)
                    })),
            );
        }
        vec![self.fx_card(vec![
            hero,
            chips.into_any_element(),
            div().text_size(tx(12.5)).text_color(c(MUTE_TEXT)).child("Fades out over 4 seconds and pauses when the timer runs out.").into_any_element(),
        ])]
    }

    fn sec_presets(&mut self, pre: &str, focused: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (s, customs) = {
            let p = &self.state.read(cx).prefs;
            (p.sound.clone(), p.sound_presets.clone())
        };
        let naming = self.sound_panel.naming.clone();
        let save = self
            .button(format!("{pre}-save"), Some(IconName::Plus), Some("Save current".into()), Kind::OnRaised, 36.0, cx)
            .on_click(cx.listener(|this, _, w, cx| {
                if !this.sound_panel.open {
                    this.open_sound_panel(Some(SoundTab::Presets), cx);
                }
                this.start_naming(Naming::Save, w, cx)
            }));
        let head = Self::fx_line(
            "Audio presets",
            Some(if s.smooth_presets { "Applying one blends over smoothly" } else { "Applying one switches at once (Smooth preset transitions is off)" }),
            save.into_any_element(),
        );
        let mut rows = vec![head];
        // The name field: only in the panel (the Settings copy opens the panel to name one).
        if let Some(n) = naming.filter(|_| pre == "sp") {
            let ok = self
                .button(format!("{pre}-name-ok"), None, Some(if n == Naming::Save { "Save" } else { "Rename" }.into()), Kind::Accent, 36.0, cx)
                .on_click(cx.listener(|this, _, w, cx| this.finish_naming(w, cx)));
            let cancel = self
                .button(format!("{pre}-name-x"), None, Some("Cancel".into()), Kind::OnRaised, 36.0, cx)
                .on_click(cx.listener(|this, _, w, cx| {
                    this.sound_panel.naming = None;
                    w.focus(&this.focus, cx);
                    cx.notify();
                }));
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .key_context("NoxxInput")
                            .flex_1()
                            .h(px(36.0))
                            .px(px(16.0))
                            .rounded(rx(18.0))
                            .bg(c(FIELD))
                            .shadow(vec![BoxShadow {
                                color: if focused { c(ACCENT).opacity(0.5) } else { ca(RING) },
                                offset: point(px(0.0), px(0.0)),
                                blur_radius: px(0.0),
                                spread_radius: px(1.0),
                                inset: true,
                            }])
                            .flex()
                            .items_center()
                            .text_size(tx(13.5))
                            .child(gpui_kit::component::input::Input::new(&self.preset_input).appearance(false)),
                    )
                    .child(cancel)
                    .child(ok)
                    .with_animation(SharedString::from(format!("{pre}-naming")), motion::anim(motion::FADE_MS), |d, t| d.opacity(t))
                    .into_any_element(),
            );
        }
        let mut chips = div().flex().flex_wrap().gap(px(8.0));
        for (key, label) in SoundPrefs::PRESETS {
            let on = s.preset == key;
            chips = chips.child(
                self.button(format!("{pre}-preset-{key}"), None, Some(label.into()), if on { Kind::Accent } else { Kind::OnRaised }, 36.0, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.apply_builtin(key, cx))),
            );
        }
        for p in &customs {
            let on = s.preset == p.id;
            let (id1, id2, id3) = (p.id.clone(), p.id.clone(), p.id.clone());
            let k = format!("{pre}-cp-{}", p.id);
            let fg = if on { c(ON_ACCENT) } else { c(TEXT) };
            let small = |this: &mut Self, key: String, glyph: IconName, cx: &mut Context<Self>| {
                let hovered = this.is_hover(&key);
                this.surface(key, c(PANEL).opacity(0.0), if on { c(ACCENT_PRESS) } else { c(BRIGHT) }, c(BRIGHTER), 13.0, cx)
                    .size(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon(glyph, 12.0, if hovered || on { fg } else { c(DIM) }))
            };
            let rename = small(self, format!("{k}-ren"), IconName::Pencil, cx)
                .tooltip(super::widgets::tip("Rename"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    if !this.sound_panel.open {
                        this.open_sound_panel(Some(SoundTab::Presets), cx);
                    }
                    this.start_naming(Naming::Rename(id2.clone()), w, cx);
                }));
            let del = small(self, format!("{k}-del"), IconName::X, cx)
                .tooltip(super::widgets::tip("Delete"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.delete_preset(&id3, cx);
                }));
            chips = chips.child(
                self.surface(k, if on { c(ACCENT) } else { c(HOVER) }, if on { c(ACCENT_HOVER) } else { c(HIGHEST) }, if on { c(ACCENT_PRESS) } else { c(BRIGHT) }, 18.0, cx)
                    .h(px(36.0))
                    .pl(px(16.0))
                    .pr(px(5.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .child(div().mr(px(4.0)).text_size(tx(13.5)).font_weight(FontWeight::MEDIUM).text_color(fg).child(p.name.clone()))
                    .child(rename)
                    .child(del)
                    .on_click(cx.listener(move |this, _, _, cx| this.apply_custom(&id1, cx))),
            );
        }
        rows.push(chips.into_any_element());
        if customs.is_empty() {
            rows.push(
                div()
                    .text_size(tx(12.5))
                    .text_color(c(MUTE_TEXT))
                    .child("Shape a sound in the other tabs, then Save current to keep it here.")
                    .into_any_element(),
            );
        }
        vec![self.fx_card(rows)]
    }

    fn eq_panel(&mut self, pre: &str, s: &SoundPrefs, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let bands = s.bands;
        // Grid + curve (and a soft fill under it), drawn under the faders.
        let curve = canvas(
            move |_, _, _| (),
            move |b, _, window, _| {
                let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
                let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                for k in 0..5 {
                    let y = y0 + h * k as f32 / 4.0;
                    window.paint_quad(fill(
                        Bounds::new(point(gpui_kit::px(x0), gpui_kit::px(y)), size(gpui_kit::px(w), gpui_kit::px(1.0))),
                        c(TEXT).opacity(if k == 2 { 0.16 } else { 0.06 }),
                    ));
                }
                let pts = eq_curve(&bands, 64);
                let at = |i: usize, y: f32| point(gpui_kit::px(x0 + 14.0 + (w - 28.0) * i as f32 / 63.0), gpui_kit::px(y0 + h * y));
                let mut area = PathBuilder::fill();
                area.move_to(at(0, 0.5));
                for (i, y) in pts.iter().enumerate() {
                    area.line_to(at(i, *y));
                }
                area.line_to(at(63, 0.5));
                area.close();
                if let Ok(p) = area.build() {
                    window.paint_path(p, c(ACCENT).opacity(0.08));
                }
                let mut path = PathBuilder::stroke(gpui_kit::px(2.0));
                for (i, y) in pts.iter().enumerate() {
                    if i == 0 {
                        path.move_to(at(i, *y));
                    } else {
                        path.line_to(at(i, *y));
                    }
                }
                if let Ok(p) = path.build() {
                    window.paint_path(p, c(ACCENT).opacity(0.55));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let mut faders = div().relative().flex().justify_between().h(px(FADER_H));
        for i in 0..SoundPrefs::BANDS_HZ.len() {
            faders = faders.child(self.fader(
                &format!("{pre}-eq-{i}"),
                bands[i],
                -12.0,
                12.0,
                FADER_H,
                move |this, v, cx| this.edit_audio(cx, |s| s.bands[i] = v),
                cx,
            ));
        }
        let labels = div().flex().justify_between().children(SoundPrefs::BANDS_HZ.iter().enumerate().map(|(i, f)| {
            div()
                .w(px(28.0))
                .flex()
                .flex_col()
                .items_center()
                .child(div().text_size(tx(10.5)).text_color(if bands[i] != 0.0 { c(TEXT) } else { c(MUTE_TEXT) }).child(format!("{:+.0}", bands[i])))
                .child(div().text_size(tx(11.0)).text_color(c(DIM)).child(hz(*f)))
        }));
        let scale = div()
            .w(px(26.0))
            .h(px(FADER_H))
            .flex()
            .flex_col()
            .justify_between()
            .text_size(tx(10.5))
            .text_color(c(MUTE_TEXT))
            .children(["+12", "+6", "0", "−6", "−12"].map(|l| div().child(l)));
        div()
            .flex()
            .gap(px(8.0))
            .child(scale)
            .child(
                div()
                    .max_w(px(width))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(div().relative().child(curve).child(faders))
                    .child(labels),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------ the popover

    pub(super) fn sound_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.sound_panel.open {
            return None;
        }
        let k = crate::theme::scale();
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let pill = self.cell("pb-sound-anchor").get();
        let pill_center = (f32::from(pill.size.width) > 0.0).then(|| f32::from(pill.origin.x) + f32::from(pill.size.width) / 2.0);
        let bar_top = vh - (NOW_H + 12.0) * k;
        // Compact: a full-width sheet up from the bottom edge, below the status bar.
        let compact = super::frame_layout().compact;
        let (inset_top, inset_bottom) = crate::system::insets();
        let (left, top, w, h) = if compact {
            let h = (vh - (inset_top + 24.0) * k).min(640.0 * k).max(0.0);
            (0.0, vh - h, vw, h)
        } else {
            place(vw, k, pill_center, bar_top)
        };
        let narrow = w < 560.0 * k;
        let (epoch, tab, closing) = (self.sound_panel.epoch, self.sound_panel.tab, self.sound_panel.closing);

        // ---- rail: six tabs with one sliding pill
        let sel = format!("sr-{}", TABS.iter().position(|t| t.0 == tab).unwrap_or(1));
        let (pill_el, grp) = self.group_pill("sound-rail", Some(&sel), c(ACCENT), 22.0, motion::Path::Slide, motion::FADE_MS);
        let mut rail = div()
            .relative()
            .flex()
            .gap(px(4.0))
            .flex_none()
            .child(pill_el);
        rail = if compact {
            rail.w_full().justify_between().px(px(16.0)).pt(px(14.0))
        } else {
            rail.flex_col().p(px(10.0)).w(px(if narrow { 64.0 } else { 188.0 }))
        };
        for (i, (t, label, _, glyph)) in TABS.into_iter().enumerate() {
            let key = format!("sr-{i}");
            let on = t == tab;
            let hovered = self.is_hover(&key);
            let fg = if on { c(ON_ACCENT) } else if hovered { c(TEXT) } else { c(DIM) };
            let probe_el = self.pill_probe(&grp, &key);
            let clear = c(PANEL).opacity(0.0);
            let mut b = self
                .surface(key, clear, if on { clear } else { c(HOVER) }, if on { clear } else { c(HIGHEST) }, 22.0, cx)
                .child(probe_el)
                .h(px(44.0))
                .flex()
                .items_center()
                .gap(px(11.0))
                .cursor_pointer()
                .child(icon(glyph, 17.0, fg))
                .on_click(cx.listener(move |this, _, _, cx| this.set_sound_tab(t, cx)));
            b = if narrow || compact {
                b.w(px(44.0)).justify_center().tooltip(super::widgets::tip(label))
            } else {
                b.px(px(16.0)).child(
                    div()
                        .text_size(tx(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(label),
                )
            };
            rail = rail.child(b);
        }

        // ---- header, body, footer
        let (_, title, sub, glyph) = TABS.iter().copied().find(|t| t.0 == tab).unwrap_or(TABS[1]);
        let close = self
            .round_btn("sp-close", IconName::X, Round::new(36.0, 17.0).fill(Fill::quiet()), cx)
            .tooltip(super::widgets::tip("Close (Esc)"))
            .on_click(cx.listener(|this, _, _, cx| this.close_sound_panel(cx)));
        const SHAPES: [(usize, usize); 6] = [(COOKIE_12, SUNNY), (COOKIE_9, FLOWER), (CLOVER_8, COOKIE_9), (FLOWER, CLOVER_4), (SUNNY, CLOVER_8), (CLOVER_4, COOKIE_12)];
        let (sa, sb) = SHAPES[TABS.iter().position(|t| t.0 == tab).unwrap_or(1)];
        let header = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .pl(px(20.0))
            .pr(px(14.0))
            .pt(px(18.0))
            .pb(px(12.0))
            .child(shape_badge(("sp-badge", tab as u64), sa, sb, 46.0, c(ACCENT), glyph, c(ON_ACCENT), 20.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(div().text_size(tx(20.0)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(title))
                    .child(div().text_size(tx(12.5)).text_color(c(DIM)).child(sub)),
            )
            .child(close);
        let rail_w = if compact {
            0.0
        } else if narrow {
            64.0
        } else {
            188.0
        };
        let content_w = w / k - rail_w - 40.0 - 40.0 - 40.0;
        let focused = self.preset_input.read(cx).focus_handle(cx).is_focused(window);
        let sections = self.sound_section(tab, "sp", content_w.max(240.0), focused, cx);
        let body = div()
            .id("sp-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll().restrict_scroll_to_axis()
            .track_scroll(&self.sound_panel.scroll)
            .px(px(20.0))
            .pb(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .children(sections)
                    .with_animation(("sp-tab", tab as u64 + epoch * 8), motion::anim(motion::PAGE_MS), |d, t| d.opacity(t).mt(px(4.0 * (1.0 - t)))),
            );
        let summary = self.state.read(cx).prefs.sound.summary();
        let modified = summary != "Default sound";
        let reset = self
            .button("sp-reset", Some(IconName::RotateCcw), Some("Reset audio settings".into()), Kind::OnRaised, 36.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.set_prefs(cx, |p| p.sound.reset_all())));
        let footer = div()
            .m(px(12.0))
            .mt(px(0.0))
            .when(compact, |d| d.mb(px(12.0 + inset_bottom)))
            .flex()
            .items_center()
            .gap(px(12.0))
            .pl(px(18.0))
            .pr(px(6.0))
            .py(px(6.0))
            .rounded(rx(24.0))
            .bg(c(RAISED))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().size(px(8.0)).rounded_full().bg(if modified { c(ACCENT) } else { c(BRIGHT) }))
                    .child(
                        div()
                            .truncate()
                            .text_size(tx(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if modified { c(TEXT) } else { c(DIM) })
                            .child(summary),
                    ),
            )
            .child(reset);
        let main = div().flex_1().min_w_0().h_full().flex().flex_col().child(header).child(body).child(footer);

        let p = gpui_kit::px;
        let panel = div()
            .id("sound-panel")
            .absolute()
            .left(p(left))
            .w(p(w))
            .h(p(h))
            .map(|d| if compact { d.rounded_t(rx(28.0)).flex_col() } else { d.rounded(rx(28.0)) })
            .bg(crate::theme::solid(PANEL))
            .shadow(vec![
                BoxShadow { color: ca(RING), offset: point(px(0.0), px(0.0)), blur_radius: px(0.0), spread_radius: px(1.0), inset: true },
                BoxShadow { color: ca(0x000000A6), offset: point(px(0.0), px(20.0)), blur_radius: px(60.0), spread_radius: px(0.0), inset: false },
            ])
            .overflow_hidden()
            .flex()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(rail)
            .child(main);
        // Rises 10 px out of the bar while fading in; sinks back fading out (≤ 200 ms).
        // The compact sheet slides further.
        let (rise, sink) = if compact { (48.0, 32.0) } else { (18.0, 8.0) };
        let panel = if closing {
            panel
                .with_animation(("sp-out", epoch), motion::anim(CLOSE_MS), move |d, t| d.opacity(1.0 - t).top(p(top + sink * k * t)))
                .into_any_element()
        } else {
            panel
                .with_animation(("sp-in", epoch), motion::anim(motion::MODAL_MS + 40), move |d, t| d.opacity((t * 1.4).min(1.0)).top(p(top + rise * k * (1.0 - t))))
                .into_any_element()
        };
        Some(
            div()
                .id("sound-layer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .when(compact && !closing, |d| d.bg(c(0x000000).opacity(0.35)))
                .when(!closing, |d| {
                    d.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            // The sound button toggles the panel itself.
                            if !this.cell("pb-sound-anchor").get().contains(&ev.position) {
                                this.close_sound_panel(cx)
                            }
                        }),
                    )
                        .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| this.close_sound_panel(cx)))
                })
                .child(panel)
                .into_any_element(),
        )
    }

    /// The anchor probe for the player-bar button (put inside it).
    pub(super) fn sound_anchor(&mut self) -> AnyElement {
        let cell = self.cell("pb-sound-anchor");
        probe(&cell).into_any_element()
    }

    // ------------------------------------------------------------ Settings › Sound

    /// The Sound tab's controls, by catalog row id: the panel's tabs in fx.js
    /// order (Enhancer, Speed & Pitch, Audio FX, Equalizer, Sleep, Presets),
    /// then the output device and a button that opens the panel. Hand edits of
    /// Audio values clear the active preset, as in the panel.
    pub(super) fn sound_ctls(&mut self, lay: Layout, cx: &mut Context<Self>) -> Ctls {
        let (s, customs, sleep, sleep_min) = {
            let st = self.state.read(cx);
            (st.prefs.sound.clone(), st.prefs.sound_presets.clone(), st.sleep, st.prefs.sleep_minutes)
        };
        let mut m = Ctls::new();

        // ---- enhancer
        let engines = [
            (Enhancer::HqMusic3, Enhancer::HqMusic3.label()),
            (Enhancer::Glyphs7B, Enhancer::Glyphs7B.label()),
            (Enhancer::Fyro11, Enhancer::Fyro11.label()),
        ];
        let bipolar = |v: f32| if v == 0.0 { "0%".into() } else { format!("{v:+.0}%") };
        m.insert("hq", self.sw("hq", |p| p.sound.enhancer_on, |p, v| p.sound.enhancer_on = v, cx));
        m.insert("hq-engine", self.seg("hq-engine", &engines, |p| p.sound.enhancer, |p, v| p.sound.enhancer = v, cx));
        m.insert("hq-vocal", self.slide("hq-vocal", (-50.0, 50.0, 1.0), 0.0, None, |p| p.sound.vocal, |p, v| p.sound.vocal = v, bipolar, false, cx));
        m.insert("hq-air", self.slide("hq-air", (-50.0, 50.0, 1.0), 0.0, None, |p| p.sound.air, |p, v| p.sound.air = v, bipolar, false, cx));
        m.insert("hq-bass", self.slide("hq-bass", (-50.0, 50.0, 1.0), 0.0, None, |p| p.sound.bass, |p, v| p.sound.bass = v, bipolar, false, cx));
        m.insert("normalize", self.sw("normalize", |p| p.sound.normalize, |p, v| p.sound.normalize = v, cx));

        // ---- speed and pitch (Audio values: an edit clears the preset)
        let x = |v: f32| format!("{v:.2}x");
        m.insert(
            "speed",
            self.slide(
                "speed",
                (0.5, 2.0, 0.05),
                1.0,
                Some(("0.5x", "2x")),
                |p| p.sound.speed,
                |p, v| {
                    p.sound.speed = v;
                    p.sound.speed_pitch = 1.0;
                    p.sound.preset.clear();
                },
                x,
                false,
                cx,
            ),
        );
        m.insert(
            "speed-pitch",
            self.slide(
                "speed-pitch",
                (0.5, 2.0, 0.05),
                1.0,
                Some(("0.5x", "2x")),
                |p| p.sound.speed_pitch,
                |p, v| {
                    p.sound.speed_pitch = v;
                    p.sound.speed = 1.0;
                    p.sound.preset.clear();
                },
                x,
                false,
                cx,
            ),
        );
        m.insert(
            "pitch",
            self.slide(
                "pitch",
                (-12.0, 12.0, 1.0),
                0.0,
                Some(("−12", "+12")),
                |p| p.sound.pitch,
                |p, v| {
                    p.sound.pitch = v;
                    p.sound.preset.clear();
                },
                |v| if v == 0.0 { "0 st".into() } else { format!("{v:+.0} st") },
                false,
                cx,
            ),
        );
        m.insert(
            "gain",
            self.slide(
                "gain",
                (0.0, 200.0, 1.0),
                100.0,
                Some(("0%", "200%")),
                |p| p.sound.gain * 100.0,
                |p, v| {
                    p.sound.gain = v / 100.0;
                    p.sound.preset.clear();
                },
                |v| format!("{v:.0}%"),
                false,
                cx,
            ),
        );

        // ---- effects
        let pct = |v: f32| format!("{v:.0}%");
        m.insert(
            "fx-reverb",
            self.slide("fx-reverb", (0.0, 100.0, 1.0), 0.0, None, |p| p.sound.reverb, |p, v| { p.sound.reverb = v; p.sound.preset.clear(); }, pct, false, cx),
        );
        m.insert(
            "fx-dist",
            self.slide("fx-dist", (0.0, 100.0, 1.0), 0.0, None, |p| p.sound.distortion, |p, v| { p.sound.distortion = v; p.sound.preset.clear(); }, pct, false, cx),
        );
        m.insert(
            "fx-echo",
            self.slide("fx-echo", (0.0, 100.0, 1.0), 0.0, None, |p| p.sound.echo, |p, v| { p.sound.echo = v; p.sound.preset.clear(); }, pct, false, cx),
        );

        // ---- equalizer: tone, then the 10 faders over a dB grid with the curve
        m.insert(
            "tone-low",
            self.slide("tone-low", (-12.0, 12.0, 1.0), 0.0, None, |p| p.sound.tone[0], |p, v| { p.sound.tone[0] = v; p.sound.preset.clear(); }, db1, false, cx),
        );
        m.insert(
            "tone-mid",
            self.slide("tone-mid", (-12.0, 12.0, 1.0), 0.0, None, |p| p.sound.tone[1], |p, v| { p.sound.tone[1] = v; p.sound.preset.clear(); }, db1, false, cx),
        );
        m.insert(
            "tone-high",
            self.slide("tone-high", (-12.0, 12.0, 1.0), 0.0, None, |p| p.sound.tone[2], |p, v| { p.sound.tone[2] = v; p.sound.preset.clear(); }, db1, false, cx),
        );
        {
            let eq = self.eq_panel("st", &s, (lay.content_w() - 260.0).max(320.0), cx);
            let flat = s.bands.iter().all(|b| *b == 0.0);
            let reset = (!flat).then(|| {
                self.button("st-bands-reset", Some(IconName::RotateCcw), Some("Reset bands".into()), Kind::OnRaised, 36.0, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.edit_audio(cx, |s| s.bands = [0.0; 10])))
            });
            m.insert("eq", Ctl::under(div().flex().flex_col().gap(px(8.0)).child(eq).children(reset.map(|r| div().flex().justify_end().child(r)))));
        }

        // ---- sleep
        {
            if matches!(sleep, Some(Sleep::At(_))) {
                // Keep the countdown moving.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            let at_min = |n: u32| matches!(sleep, Some(Sleep::At(_))) && sleep_min == Some(n);
            let opts: [(&str, Cmd, bool); 6] = [
                ("15 min", Cmd::Sleep(Some(15)), at_min(15)),
                ("30 min", Cmd::Sleep(Some(30)), at_min(30)),
                ("45 min", Cmd::Sleep(Some(45)), at_min(45)),
                ("60 min", Cmd::Sleep(Some(60)), at_min(60)),
                ("End of track", Cmd::SleepEnd, sleep == Some(Sleep::EndOfTrack)),
                ("Turn off", Cmd::Sleep(None), sleep.is_none()),
            ];
            let mut chips = div().flex().flex_wrap().gap(px(8.0));
            for (i, (label, cmd, on)) in opts.into_iter().enumerate() {
                chips = chips.child(
                    self.button(format!("sleep-{i}"), None, Some(label.into()), if on { Kind::Accent } else { Kind::OnRaised }, 36.0, cx)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Cmd::Sleep(Some(n)) = &cmd {
                                let n = *n;
                                this.set_prefs(cx, |p| p.sleep_minutes = Some(n));
                            }
                            this.run(cmd.clone(), w, cx)
                        })),
                );
            }
            m.insert("sleep", Ctl::under(chips).desc(sleep_label(sleep, Instant::now())));
        }

        // ---- presets: built-in, then your own
        {
            let mut chips = div().flex().flex_wrap().gap(px(8.0));
            for (key, label) in SoundPrefs::PRESETS {
                let on = s.preset == key;
                chips = chips.child(
                    self.button(format!("preset-{key}"), None, Some(label.into()), if on { Kind::Accent } else { Kind::OnRaised }, 36.0, cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.apply_builtin(key, cx))),
                );
            }
            m.insert("presets", Ctl::under(chips).desc(format!("Now: {}", s.summary())));
        }
        {
            // Naming happens in the panel's name field: Save and Rename open it.
            let save = self
                .button("st-preset-save", Some(IconName::Plus), Some("Save current".into()), Kind::OnRaised, 36.0, cx)
                .on_click(cx.listener(|this, _, w, cx| {
                    this.open_sound_panel(Some(SoundTab::Presets), cx);
                    this.start_naming(Naming::Save, w, cx)
                }));
            let mut ctl = Ctl::right(save);
            if customs.is_empty() {
                ctl = ctl.desc("None yet. Shape a sound, then Save current to keep it here.");
            } else {
                let mut list = div().flex().flex_col().gap(px(2.0));
                for p in &customs {
                    let on = s.preset == p.id;
                    let (id1, id2, id3) = (p.id.clone(), p.id.clone(), p.id.clone());
                    let k = format!("st-cp-{}", p.id);
                    let use_ = self
                        .button(format!("{k}-use"), None, Some(if on { "In use" } else { "Use" }.into()), if on { Kind::Accent } else { Kind::OnRaised }, 28.0, cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.apply_custom(&id1, cx)));
                    let rename = self
                        .button(format!("{k}-ren"), Some(IconName::Pencil), None, Kind::OnRaised, 28.0, cx)
                        .tooltip(super::widgets::tip("Rename"))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.open_sound_panel(Some(SoundTab::Presets), cx);
                            this.start_naming(Naming::Rename(id2.clone()), w, cx);
                        }));
                    let del = self
                        .button(format!("{k}-del"), Some(IconName::X), None, Kind::OnRaised, 28.0, cx)
                        .tooltip(super::widgets::tip("Delete"))
                        .on_click(cx.listener(move |this, _, _, cx| this.delete_preset(&id3, cx)));
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .py(px(3.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(tx(13.0))
                                    .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                                    .text_color(c(TEXT))
                                    .child(p.name.clone()),
                            )
                            .child(div().flex().flex_none().gap(px(6.0)).child(use_).child(rename).child(del)),
                    );
                }
                let n = customs.len();
                ctl = ctl.desc(format!("{n} saved {}.", if n == 1 { "preset" } else { "presets" })).extra(list);
            }
            m.insert("custom-presets", ctl);
        }
        let reset = self
            .button("sound-reset", Some(IconName::RotateCcw), Some("Reset".into()), Kind::OnRaised, 36.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.set_prefs(cx, |p| p.sound.reset_all())));
        m.insert("sound-reset", Ctl::right(reset));

        // ---- output
        let (devices, current) = {
            let st = self.state.read(cx);
            (st.sys.devices.clone(), st.prefs.output_device.clone())
        };
        let mut choices: Vec<(String, Cmd)> = vec![("System default".to_string(), Cmd::Prefs(std::rc::Rc::new(|p: &mut Prefs| p.output_device = None)))];
        for d in &devices {
            let name = d.clone();
            choices.push((d.clone(), Cmd::Prefs(std::rc::Rc::new(move |p: &mut Prefs| p.output_device = Some(name.clone())))));
        }
        let label = match &current {
            Some(d) if !devices.is_empty() && !devices.contains(d) => format!("{d} (not connected)"),
            Some(d) => d.clone(),
            None => "System default".to_string(),
        };
        m.insert("out-device", Ctl::right(self.dropdown("out-device", label, choices, 240.0, cx)));
        m.insert("open-panel", self.btn("st-open-panel", "Open sound panel", |this, _, cx| this.open_sound_panel(None, cx), cx));
        m
    }
}

#[cfg(test)]
mod tests {
    use super::{db1, eq_curve, hz, place, sleep_label};
    use crate::app_state::Sleep;
    use std::time::{Duration, Instant};

    #[test]
    fn flat_eq_is_a_straight_line() {
        let c = eq_curve(&[0.0; 10], 16);
        assert!(c.iter().all(|y| (*y - 0.5).abs() < 1e-6));
    }

    #[test]
    fn curve_passes_through_the_bands() {
        let mut b = [0.0; 10];
        b[0] = 12.0;
        b[9] = -12.0;
        let c = eq_curve(&b, 10);
        assert!((c[0] - 0.0).abs() < 1e-6);
        assert!((c[9] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn labels() {
        assert_eq!(db1(0.0), "0 dB");
        assert_eq!(db1(3.0), "+3 dB");
        assert_eq!(hz(16000), "16k");
        assert_eq!(hz(125), "125");
        let now = Instant::now();
        assert_eq!(sleep_label(Some(Sleep::At(now + Duration::from_secs(125))), now), "Pausing in 2:05");
        assert_eq!(sleep_label(None, now), "Off");
    }

    #[test]
    fn panel_sits_above_the_bar_on_the_button() {
        // 1400×900 window, button at x 1100, bar top at 812.
        let (l, t, w, h) = place(1400.0, 1.0, Some(1100.0), 812.0);
        assert_eq!((w, h), (720.0, 560.0));
        assert!((t + h - (812.0 - 8.0)).abs() < 1e-3, "bottom 8 px above the bar");
        assert!(l + w <= 1400.0 - 12.0 && l >= 12.0);
        assert!((l + w / 2.0 - 1100.0).abs() < 1e-3 || l + w == 1400.0 - 12.0);
        // Small window: narrower and shorter, still inside.
        let (l, t, w, h) = place(600.0, 1.0, Some(500.0), 412.0);
        assert!(w <= 576.0 && l >= 0.0 && l + w <= 600.0);
        assert!(t >= 0.0 && h <= 412.0);
    }
}
