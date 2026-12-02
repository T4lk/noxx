//! Live timing of the play path, from "play" to audio the engine could start: resolve →
//! open_stream → decoder probe → first decoded audio. Headless: nothing is played, no window.
//! Real SoundCloud / YouTube, an isolated data folder (`NOXX_DATA_DIR`).
//!
//! `cargo test --release --test playback_timing -- --ignored --nocapture`

use noxx_audio::{Input, first_audio};
use noxx_core::stream::ResolvedStream;
use noxx_core::{Core, Paths, TrackInfo, YtSource};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn kind(s: &ResolvedStream) -> &'static str {
    match s {
        ResolvedStream::File(_) => "file",
        ResolvedStream::Http { .. } => "progressive",
        ResolvedStream::Hls { .. } => "hls",
    }
}

#[derive(Default)]
struct Row {
    resolve: Duration,
    resolve_again: Duration,
    open: Duration,
    probe: Duration,
    probe_kb: u64,
    first: Duration,
    total: Duration,
}

/// One full cold play of `info`. `None` when the track can't be resolved at all.
fn time_one(core: &Arc<Core>, info: &TrackInfo) -> Option<(&'static str, Row)> {
    let t0 = Instant::now();
    let res = match core.rt.block_on(core.resolve(info, false)) {
        Ok(r) => r,
        Err(e) => {
            println!("  {} \"{}\": resolve failed: {e:#}", info.id, info.title);
            return None;
        }
    };
    let resolve = t0.elapsed();
    let t = Instant::now();
    let _ = core.rt.block_on(core.resolve(info, false));
    let resolve_again = t.elapsed();
    let k = kind(&res.stream);
    let t = Instant::now();
    let s = match core.open_stream(&res.stream) {
        Ok(s) => s,
        Err(e) => {
            println!("  {} [{k} {}]: open failed: {e:#}", info.id, res.detail);
            return None;
        }
    };
    let open = t.elapsed();
    let input = Input::Stream { reader: Box::new(s.reader), len: s.len, ext_hint: s.ext_hint, seekable: s.seekable };
    let fa = match first_audio(input, 0.5) {
        Ok(f) => f,
        Err(e) => {
            println!("  {} [{k} {}]: decode failed: {e}", info.id, res.detail);
            return None;
        }
    };
    let row = Row {
        resolve,
        resolve_again,
        open,
        probe: fa.probe,
        probe_kb: fa.probe_bytes / 1024,
        first: fa.decoded,
        total: t0.elapsed(),
    };
    println!(
        "  {:<14} {:<11} {:<16} resolve {:>5}ms (again {:>4}ms)  open {:>5}ms  probe {:>4}ms ({:>4} KiB)  0.5s decoded {:>4}ms  TOTAL {:>5}ms  \"{}\"",
        info.id,
        k,
        res.detail.chars().take(16).collect::<String>(),
        row.resolve.as_millis(),
        row.resolve_again.as_millis(),
        row.open.as_millis(),
        row.probe.as_millis(),
        row.probe_kb,
        row.first.as_millis(),
        row.total.as_millis(),
        info.title.chars().take(30).collect::<String>(),
    );
    Some((k, row))
}

fn summary(name: &str, rows: &[Row]) {
    if rows.is_empty() {
        println!("{name}: no samples");
        return;
    }
    let avg = |f: &dyn Fn(&Row) -> Duration| rows.iter().map(f).sum::<Duration>().as_millis() / rows.len() as u128;
    println!(
        "{name:<12} n={}  resolve {}ms  open {}ms  probe {}ms  first-audio {}ms  total {}ms (cached resolve {}ms)",
        rows.len(),
        avg(&|r| r.resolve),
        avg(&|r| r.open),
        avg(&|r| r.probe),
        avg(&|r| r.first),
        avg(&|r| r.total),
        avg(&|r| r.resolve_again),
    );
}

#[test]
#[ignore]
fn play_path_timing() {
    let dir = std::env::temp_dir().join(format!("noxx-timing-{}", std::process::id()));
    // SAFETY: set before any other thread reads the environment.
    unsafe { std::env::set_var("NOXX_DATA_DIR", &dir) };
    let core = Core::start_quiet(Paths::detect().unwrap()).expect("core");
    let api = core.soundcloud();
    let mut prog = Vec::new();
    let mut hls = Vec::new();
    let mut yt = Vec::new();
    println!("SoundCloud:");
    'q: for q in ["daft punk", "lofi hip hop", "drum and bass", "fred again"] {
        let tracks = core.rt.block_on(api.search(q, 0)).unwrap_or_default();
        for t in tracks.iter().take(6) {
            if let Some((k, r)) = time_one(&core, &TrackInfo::from(t)) {
                match k {
                    "hls" => hls.push(r),
                    _ => prog.push(r),
                }
            }
            if prog.len() + hls.len() >= 8 {
                break 'q;
            }
        }
    }
    println!("YouTube Music:");
    let tracks = core.rt.block_on(core.youtube().search(YtSource::Music, "daft punk", 0)).unwrap_or_default();
    for t in tracks.iter().take(4) {
        if let Some((_, r)) = time_one(&core, &TrackInfo::from(t)) {
            yt.push(r);
        }
    }
    println!();
    summary("SC progr.", &prog);
    summary("SC HLS", &hls);
    summary("YouTube", &yt);
    core.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!prog.is_empty() || !hls.is_empty(), "no SoundCloud track played");
    assert!(!yt.is_empty(), "no YouTube track played");
}

/// Working set of this process (Windows), in MiB.
#[cfg(windows)]
fn working_set_mib() -> f64 {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_ws: usize,
        ws: usize,
        a: usize,
        b: usize,
        c: usize,
        d: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(p: isize, c: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
    // SAFETY: plain Win32 call with a correctly sized struct.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    c.ws as f64 / (1024.0 * 1024.0)
}
#[cfg(not(windows))]
fn working_set_mib() -> f64 {
    0.0
}

/// Skips through songs: open, decode a few seconds, drop, next. Memory must stay flat (every
/// reader, its chunks / segments and its background fetches go away with the song).
/// `cargo test --release --test playback_timing skipping_memory -- --ignored --nocapture`
#[test]
#[ignore]
fn skipping_memory() {
    let dir = std::env::temp_dir().join(format!("noxx-mem-{}", std::process::id()));
    // SAFETY: set before any other thread reads the environment.
    unsafe { std::env::set_var("NOXX_DATA_DIR", &dir) };
    let core = Core::start_quiet(Paths::detect().unwrap()).expect("core");
    let mut tracks: Vec<TrackInfo> = Vec::new();
    for q in ["house", "indie rock", "jazz"] {
        tracks.extend(core.rt.block_on(core.soundcloud().search(q, 0)).unwrap_or_default().iter().take(6).map(TrackInfo::from));
    }
    tracks.extend(core.rt.block_on(core.youtube().search(YtSource::Music, "lofi", 0)).unwrap_or_default().iter().take(6).map(TrackInfo::from));
    let mut samples = Vec::new();
    let mut played = 0;
    for (i, info) in tracks.iter().enumerate() {
        let Ok(res) = core.rt.block_on(core.resolve(info, false)) else { continue };
        let Ok(s) = core.open_stream(&res.stream) else { continue };
        let input = Input::Stream { reader: Box::new(s.reader), len: s.len, ext_hint: s.ext_hint, seekable: s.seekable };
        if first_audio(input, 8.0).is_err() {
            continue;
        }
        played += 1;
        // Background fetches of the dropped reader end.
        std::thread::sleep(Duration::from_millis(300));
        let ws = working_set_mib();
        println!("song {i:>2} {:<12} working set {ws:6.1} MiB", kind(&res.stream));
        samples.push(ws);
    }
    core.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(played >= 6, "only {played} songs played");
    // After the first few (allocator, TLS, HTTP pools warm up) it must not keep growing.
    let warm = samples[2];
    let last = *samples.last().unwrap();
    println!("after 3 songs {warm:.1} MiB, after {played}: {last:.1} MiB");
    assert!(last - warm < 40.0, "memory grew {:.1} MiB while skipping", last - warm);
}
