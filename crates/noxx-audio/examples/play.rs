//! Manual listening test for the engine.
//!
//! ```text
//! cargo run -p noxx-audio --example play -- <file> [more files …] [options]
//!   --eq 0,0,3,…        10 band gains in dB (32 Hz … 16 kHz), fewer values = the rest 0
//!   --tone low,mid,high 3-band tone in dB
//!   --speed 1.35        tempo, pitch kept        --tape 0.82   speed + pitch (tape)
//!   --pitch -3          semitones (tape mode)    --preset nightcore (fx.js preset name or id)
//!   --reverb 0..100  --echo 0..100  --dist 0..100  --fxvol 0..2
//!   --hq [engine]       enhancer on (hqmusic-3, glyphs-7B, fyro1.1)    --norm   normalizer on
//!   --volume 0..1       player slider (cubed)    --crossfade 4    --start 30 (seconds)
//!   --stream            feed the files as non-seekable `Input::Stream`s
//!   --device "name"     output device (see --list)                   --list   list devices
//! ```
//! Several files play as a queue (preloaded on `NeedNext`, crossfaded or gapless).

use noxx_audio::{DspSettings, Engine, EngineConfig, EngineEvent, Input, builtin_presets};
use std::time::Duration;

fn floats(s: &str) -> Vec<f32> {
    s.split(',').filter_map(|v| v.trim().parse().ok()).collect()
}

fn main() -> anyhow::Result<()> {
    env_logger_lite();
    let mut files = vec![];
    let mut dsp = DspSettings::default();
    let mut cfg = EngineConfig::default();
    let mut start = 0.0f64;
    let mut stream = false;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(a) = args.next() {
        let mut val = || args.next().ok_or_else(|| anyhow::anyhow!("{a} needs a value"));
        match a.as_str() {
            "--list" => {
                for d in Engine::output_devices() {
                    println!("{d}");
                }
                return Ok(());
            }
            "--eq" => {
                for (i, v) in floats(&val()?).into_iter().take(10).enumerate() {
                    dsp.audio.eq_bands[i] = v;
                }
            }
            "--tone" => {
                let v = floats(&val()?);
                dsp.audio.eq.low = v.first().copied().unwrap_or(0.0);
                dsp.audio.eq.mid = v.get(1).copied().unwrap_or(0.0);
                dsp.audio.eq.high = v.get(2).copied().unwrap_or(0.0);
            }
            "--speed" => dsp.audio.speed = val()?.parse()?,
            "--tape" => dsp.audio.speed_pitch = val()?.parse()?,
            "--pitch" => dsp.audio.pitch = val()?.parse()?,
            "--reverb" => dsp.audio.reverb = val()?.parse()?,
            "--echo" => dsp.audio.echo = val()?.parse()?,
            "--dist" => dsp.audio.distortion = val()?.parse()?,
            "--fxvol" => dsp.audio.volume = val()?.parse()?,
            "--preset" => {
                let name = val()?;
                let p = builtin_presets()
                    .into_iter()
                    .find(|p| p.name == name || p.id == name || p.id == format!("p_{name}"))
                    .ok_or_else(|| anyhow::anyhow!("unknown preset {name}"))?;
                dsp.audio = p.settings;
            }
            "--hq" => {
                dsp.hq_on = true;
                if let Some(e) = args.next_if(|n| !n.starts_with("--")) {
                    dsp.hq.engine = e;
                }
            }
            "--norm" => dsp.normalize = true,
            "--volume" => cfg.volume = val()?.parse()?,
            "--crossfade" => cfg.crossfade = val()?.parse()?,
            "--start" => start = val()?.parse()?,
            "--stream" => stream = true,
            "--device" => cfg.device = Some(val()?),
            _ if a.starts_with("--") => anyhow::bail!("unknown option {a}"),
            _ => files.push(a),
        }
    }
    anyhow::ensure!(!files.is_empty(), "usage: play <file> [more files] [--eq ..] [--speed ..] (see the source)");
    cfg.dsp = dsp;
    let (engine, events) = Engine::start(cfg)?;
    println!("output: {}", engine.current_device().unwrap_or_else(|| "none".into()));

    let input = |path: &str| -> anyhow::Result<Input> {
        if stream {
            let f = std::fs::File::open(path)?;
            let len = f.metadata()?.len();
            let ext_hint = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().into_owned());
            Ok(Input::Stream { reader: Box::new(f), len: Some(len), ext_hint, seekable: false })
        } else {
            Ok(Input::File(path.into()))
        }
    };
    engine.load(0, input(&files[0])?, Duration::from_secs_f64(start), true);
    let mut playing = 0usize;
    let mut last_print = std::time::Instant::now();
    loop {
        match events.recv_timeout(Duration::from_millis(250)) {
            Ok(ev) => {
                println!("{ev:?}");
                match ev {
                    EngineEvent::NeedNext(id) => {
                        let next = id as usize + 1;
                        if next < files.len() {
                            engine.preload(next as u64, input(&files[next])?);
                        }
                    }
                    EngineEvent::TrackStarted(id) => playing = id as usize,
                    EngineEvent::Ended(id) if id as usize + 1 >= files.len() => break,
                    EngineEvent::Error(id, _) if id as usize == playing => break,
                    _ => {}
                }
            }
            Err(flume::RecvTimeoutError::Disconnected) => break,
            Err(flume::RecvTimeoutError::Timeout) => {}
        }
        if last_print.elapsed() > Duration::from_secs(1) {
            last_print = std::time::Instant::now();
            let bars: String = engine
                .spectrum()
                .chunks(4)
                .map(|c| {
                    let v = c.iter().sum::<f32>() / c.len() as f32;
                    [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][(v * 8.0).round().clamp(0.0, 8.0) as usize]
                })
                .collect();
            let dur = engine.duration().map(|d| format!("{:.1}", d.as_secs_f64())).unwrap_or_else(|| "?".into());
            println!("[{}] {:.1}/{dur} s  {:?}  |{bars}|", files[playing], engine.position().as_secs_f64(), engine.state());
        }
    }
    // let the effect tails ring out
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

/// `RUST_LOG`-less logging to stderr for warnings and errors from the engine.
fn env_logger_lite() {
    struct L;
    impl log::Log for L {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() <= log::Level::Info
        }
        fn log(&self, r: &log::Record) {
            if self.enabled(r.metadata()) {
                eprintln!("{} {}: {}", r.level(), r.target(), r.args());
            }
        }
        fn flush(&self) {}
    }
    static LOGGER: L = L;
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Info));
}
