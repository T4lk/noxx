//! Settings > Sound (the Audio panel of fx.js as a settings tab): enhancer,
//! speed and pitch, effects, the equalizer with its response curve, the sleep
//! timer and presets. Crossfade lives in Tracks, as in Tauri.

use super::settings::{Ctl, Ctls};
use super::widgets::Kind;
use super::{Cmd, Layout, NoxxApp};
use crate::app_state::Sleep;
use crate::model::*;
use crate::theme::*;
#[allow(unused_imports)]
use crate::theme::{px, rx, tx};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::time::Instant;

/// EQ fader height.
const FADER_H: f32 = 150.0;

/// "+3.0 dB" / "0 dB".
pub fn db(v: f32) -> String {
    if v == 0.0 {
        "0 dB".into()
    } else {
        format!("{v:+.1} dB")
    }
}

/// "1 kHz" / "125 Hz".
pub fn hz(f: u32) -> String {
    if f >= 1000 {
        format!("{}k", f / 1000)
    } else {
        f.to_string()
    }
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

impl NoxxApp {
    /// The Sound tab's controls, by catalog row id. The rows follow the tabs
    /// of Tauri's Audio panel (fx.js: Enhancer, Speed & Pitch, Audio FX,
    /// Equalizer, Sleep, Presets), then the GPUI-only output device.
    pub(super) fn sound_ctls(&mut self, lay: Layout, cx: &mut Context<Self>) -> Ctls {
        let st = self.state.read(cx);
        let s = st.prefs.sound.clone();
        let sleep = st.sleep;
        let mut m = Ctls::new();

        // ---- enhancer
        let engines = [
            (Enhancer::HqMusic3, Enhancer::HqMusic3.label()),
            (Enhancer::Glyphs7B, Enhancer::Glyphs7B.label()),
            (Enhancer::Fyro11, Enhancer::Fyro11.label()),
        ];
        let bipolar = |v: f32| format!("{v:+.0}");
        m.insert("hq", self.sw("hq", |p| p.sound.enhancer_on, |p, v| p.sound.enhancer_on = v, cx));
        m.insert("hq-engine", self.seg("hq-engine", &engines, |p| p.sound.enhancer, |p, v| p.sound.enhancer = v, cx));
        m.insert("hq-vocal", self.slide("hq-vocal", (-50.0, 50.0, 1.0), 0.0, None, |p| p.sound.vocal, |p, v| p.sound.vocal = v, bipolar, false, cx));
        m.insert("hq-air", self.slide("hq-air", (-50.0, 50.0, 1.0), 0.0, None, |p| p.sound.air, |p, v| p.sound.air = v, bipolar, false, cx));
        m.insert("hq-bass", self.slide("hq-bass", (-50.0, 50.0, 1.0), 0.0, None, |p| p.sound.bass, |p, v| p.sound.bass = v, bipolar, false, cx));
        m.insert("normalize", self.sw("normalize", |p| p.sound.normalize, |p, v| p.sound.normalize = v, cx));

        // ---- speed and pitch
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
                    p.sound.pitch = 0.0;
                },
                |v| format!("{v:.2}x"),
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
                },
                |v| format!("{v:.2}x"),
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
                    p.sound.speed = 1.0;
                },
                |v| format!("{v:+.0} st"),
                false,
                cx,
            ),
        );

        // ---- effects
        let pct = |v: f32| format!("{v:.0}%");
        m.insert("fx-reverb", self.slide("fx-reverb", (0.0, 100.0, 1.0), 0.0, None, |p| p.sound.reverb, |p, v| p.sound.reverb = v, pct, false, cx));
        m.insert("fx-dist", self.slide("fx-dist", (0.0, 100.0, 1.0), 0.0, None, |p| p.sound.distortion, |p, v| p.sound.distortion = v, pct, false, cx));
        m.insert("fx-echo", self.slide("fx-echo", (0.0, 100.0, 1.0), 0.0, None, |p| p.sound.echo, |p, v| p.sound.echo = v, pct, false, cx));

        // ---- equalizer: tone + 10 faders over a dB grid with the curve
        m.insert("tone-low", self.slide("tone-low", (-12.0, 12.0, 0.5), 0.0, None, |p| p.sound.tone[0], |p, v| p.sound.tone[0] = v, db, false, cx));
        m.insert("tone-mid", self.slide("tone-mid", (-12.0, 12.0, 0.5), 0.0, None, |p| p.sound.tone[1], |p, v| p.sound.tone[1] = v, db, false, cx));
        m.insert("tone-high", self.slide("tone-high", (-12.0, 12.0, 0.5), 0.0, None, |p| p.sound.tone[2], |p, v| p.sound.tone[2] = v, db, false, cx));
        let eq = self.eq_panel(&s, (lay.content_w() - 260.0).max(320.0), cx);
        m.insert("eq", Ctl::under(eq));

        // ---- sleep
        let mut sleep_chips = div().flex().flex_wrap().gap(px(8.0));
        let left = match sleep {
            Some(Sleep::At(at)) => {
                let s = at.saturating_duration_since(Instant::now()).as_secs();
                format!("Pausing in {}:{:02}", s / 60, s % 60)
            }
            Some(Sleep::EndOfTrack) => "Stopping after this song".into(),
            None => "Off".into(),
        };
        let opts: [(&str, Cmd, bool); 6] = [
            ("15 min", Cmd::Sleep(Some(15)), false),
            ("30 min", Cmd::Sleep(Some(30)), false),
            ("45 min", Cmd::Sleep(Some(45)), false),
            ("60 min", Cmd::Sleep(Some(60)), false),
            ("End of track", Cmd::SleepEnd, sleep == Some(Sleep::EndOfTrack)),
            ("Turn off", Cmd::Sleep(None), sleep.is_none()),
        ];
        for (i, (label, cmd, on)) in opts.into_iter().enumerate() {
            sleep_chips = sleep_chips.child(
                self.button(format!("sleep-{i}"), None, Some(label.into()), if on { Kind::Accent } else { Kind::OnRaised }, 32.0, cx)
                    .on_click(cx.listener(move |this, _, w, cx| this.run(cmd.clone(), w, cx))),
            );
        }
        if matches!(sleep, Some(Sleep::At(_))) {
            // Keep the countdown moving.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        m.insert("sleep", Ctl::under(sleep_chips).desc(left));

        // ---- presets
        let mut chips = div().flex().flex_wrap().gap(px(8.0));
        for (key, label) in SoundPrefs::PRESETS {
            let on = s.preset == key;
            chips = chips.child(
                self.button(format!("preset-{key}"), None, Some(label.into()), if on { Kind::Accent } else { Kind::OnRaised }, 32.0, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_prefs(cx, |p| p.sound.apply_preset(key)))),
            );
        }
        m.insert("presets", Ctl::under(chips).desc(format!("Now: {}", s.summary())));
        let reset = self
            .button("sound-reset", Some(IconName::RotateCcw), Some("Reset".into()), Kind::OnRaised, 32.0, cx)
            .on_click(cx.listener(|this, _, _, cx| this.set_prefs(cx, |p| p.sound.apply_preset("default"))));
        m.insert("sound-reset", Ctl::right(reset));

        // ---- output device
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
        m
    }

    fn eq_panel(&mut self, s: &SoundPrefs, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let bands = s.bands;
        // Grid + curve, drawn under the faders.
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
                let mut path = PathBuilder::stroke(gpui_kit::px(2.0));
                for (i, y) in pts.iter().enumerate() {
                    let p = point(
                        gpui_kit::px(x0 + 14.0 + (w - 28.0) * i as f32 / 63.0),
                        gpui_kit::px(y0 + h * y),
                    );
                    if i == 0 {
                        path.move_to(p);
                    } else {
                        path.line_to(p);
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
        for (i, hz_) in SoundPrefs::BANDS_HZ.iter().enumerate() {
            let v = bands[i];
            faders = faders.child(self.fader(
                &format!("eq-{i}"),
                v,
                -12.0,
                12.0,
                FADER_H,
                move |this, v, cx| this.set_prefs(cx, |p| p.sound.bands[i] = v),
                cx,
            ));
            let _ = hz_;
        }
        let labels = div().flex().justify_between().children(SoundPrefs::BANDS_HZ.iter().enumerate().map(|(i, f)| {
            div()
                .w(px(28.0))
                .flex()
                .flex_col()
                .items_center()
                .child(div().text_size(tx(11.0)).text_color(c(DIM)).child(hz(*f)))
                .child(div().text_size(tx(10.5)).text_color(c(MUTE)).child(format!("{:+.0}", bands[i])))
        }));
        let scale = div()
            .w(px(30.0))
            .h(px(FADER_H))
            .flex()
            .flex_col()
            .justify_between()
            .text_size(tx(10.5))
            .text_color(c(MUTE))
            .children(["+12", "+6", "0", "−6", "−12"].map(|l| div().child(l)));
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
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
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{db, eq_curve, hz};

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
        assert_eq!(db(0.0), "0 dB");
        assert_eq!(db(3.0), "+3.0 dB");
        assert_eq!(hz(16000), "16k");
        assert_eq!(hz(125), "125");
    }
}
