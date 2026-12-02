//! Lyrics timing (lyrics.js:199-406): which line is active, how far into it
//! the song is, and how far the karaoke sweep has got across its letters.

use crate::model::LyricsLine;

/// Index of the active line: the last line starting at or before `t_ms`.
pub fn index_at(lines: &[LyricsLine], t_ms: i64) -> Option<usize> {
    if lines.is_empty() || t_ms < lines[0].t_ms as i64 {
        return None;
    }
    let ix = lines.partition_point(|l| (l.t_ms as i64) <= t_ms);
    Some(ix.saturating_sub(1))
}

/// Progress through line `i`, 0..1. A line ends at the next line's start,
/// or 4 s after its own start; lines shorter than 0.5 s count as 0.5 s.
pub fn line_progress(lines: &[LyricsLine], i: usize, t_ms: i64) -> f32 {
    let Some(l) = lines.get(i) else { return 0.0 };
    let start = l.t_ms as i64;
    let end = lines
        .get(i + 1)
        .map(|n| n.t_ms as i64)
        .unwrap_or(start + 4000);
    let span = (end - start).max(500) as f32;
    ((t_ms - start) as f32 / span).clamp(0.0, 1.0)
}

fn weight(c: char) -> f32 {
    if c.is_whitespace() || c.is_ascii_punctuation() {
        return 0.4;
    }
    let u = c as u32;
    let cjk = (0x3040..=0x30FF).contains(&u)
        || (0x3400..=0x9FFF).contains(&u)
        || (0xAC00..=0xD7AF).contains(&u)
        || (0x0300..=0x036F).contains(&u);
    if cjk {
        return 3.0;
    }
    let lc = c.to_lowercase().next().unwrap_or(c);
    if "aeiouyæøœıаеёиоуыэюя".contains(lc) {
        return 3.0;
    }
    1.0
}

/// How much of a line's text (0..1, by characters) the karaoke sweep has
/// covered at progress `tau`: vowels and CJK hold longer, spaces and
/// punctuation pass quickly, the last fifth of the letters is drawn out.
pub fn sweep_k(text: &str, tau: f32) -> f32 {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    if n == 0 {
        return tau.clamp(0.0, 1.0);
    }
    let tail = (n as f32 * 0.8).floor() as usize;
    let weights: Vec<f32> = chars
        .iter()
        .enumerate()
        .map(|(i, c)| weight(*c) * if i >= tail { 1.6 } else { 1.0 })
        .collect();
    let total: f32 = weights.iter().sum();
    let target = tau.clamp(0.0, 1.0) * total;
    let mut acc = 0.0;
    for (i, w) in weights.iter().enumerate() {
        if acc + w >= target {
            let part = if *w > 0.0 { (target - acc) / w } else { 0.0 };
            return ((i as f32 + part) / n as f32).clamp(0.0, 1.0);
        }
        acc += w;
    }
    1.0
}

/// Words mode: the active word index (words evenly timed).
pub fn word_at(text: &str, tau: f32) -> usize {
    let count = text.split_whitespace().count().max(1);
    ((tau.min(0.999)) * count as f32).floor() as usize
}

/// Distance of line `i` from the active line, for fading (lyrics.js `--dist`):
/// before the first line every line counts from the top.
pub fn line_dist(active: Option<usize>, i: usize) -> usize {
    match active {
        Some(a) => a.abs_diff(i),
        None => i + 1,
    }
    .min(6)
}

/// The scroll offset (0 or negative, GPUI style) that centres an item.
/// `item_top` is the item's top inside the scrolled content, i.e. NOT
/// shifted by the current scroll offset (GPUI's `ScrollHandle` child bounds
/// are recorded before the offset is applied). Mixing the current offset in
/// makes the target move with every frame and runs away to the end.
pub fn scroll_target(item_top: f32, item_h: f32, view_h: f32, max: f32) -> f32 {
    -(item_top + item_h / 2.0 - view_h / 2.0).clamp(0.0, max.max(0.0))
}

/// Opacity of a line `dist` lines away from the active one.
pub fn line_opacity(dist: usize) -> f32 {
    (1.0 - dist.min(6) as f32 * 0.22).max(0.22)
}

/// Format an offset like "+0.25 s".
pub fn fmt_offset(ms: i64) -> String {
    let s = ms as f64 / 1000.0;
    if ms > 0 {
        format!("+{s:.2} s")
    } else {
        format!("{s:.2} s")
    }
}

/// lyrics.js:33-41 `EASES`: the "Lyrics animation" curves.
pub fn lyric_ease(e: crate::model::LyricsEase, t: f32) -> f32 {
    use crate::model::LyricsEase::*;
    let t = t.clamp(0.0, 1.0);
    match e {
        InOut => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
            }
        }
        Quad => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
            }
        }
        Sine => -((std::f32::consts::PI * t).cos() - 1.0) / 2.0,
        OutQuart => 1.0 - (1.0 - t).powi(4),
        OutSine => (t * std::f32::consts::PI / 2.0).sin(),
        Expo => {
            if t >= 1.0 {
                1.0
            } else {
                1.0 - 2f32.powf(-10.0 * t)
            }
        }
        Linear => t,
    }
}

/// The 200 ms cap on UI transitions over Tauri's longest lyric motion (the 750 ms
/// autoscroll ceiling): every Tauri lyric duration is scaled by this.
const LYRIC_SCALE: f32 = 200.0 / 750.0;

/// Line opacity / scale / colour transition (lyrics.css:3 `--lyric-duration:
/// calc(.45s / speed)`), scaled under the 200 ms cap like the autoscroll so the two
/// keep Tauri's proportions.
pub fn line_ms(speed: f32) -> u64 {
    ((450.0 * LYRIC_SCALE / speed.max(0.1)).round() as u64).min(200)
}

/// Autoscroll length for a jump of `delta` px (lyrics.js:396: `max(120,
/// clamp(|Δ|·1.2, 420, 750) / speed)` ms), scaled under the 200 ms cap.
pub fn scroll_ms(delta: f32, speed: f32) -> u64 {
    let tauri = ((delta.abs() * 1.2).clamp(420.0, 750.0) / speed.max(0.1)).max(120.0);
    ((tauri * LYRIC_SCALE).round() as u64).clamp(1, 200)
}

/// lyrics.css:79-86 gradient sweep: `linear-gradient(90deg, on-surface A, dim B)` with
/// `fw = feather/100`, `B = k·(1+fw)`, `A = B − fw`, sampled at a character centred at
/// `u` (0..1 of the line): 1 lit, 0 dim, a ramp inside the feather.
pub fn sweep_t(u: f32, k: f32, fw: f32) -> f32 {
    let b = k * (1.0 + fw);
    if fw <= 1e-4 {
        return if u <= b { 1.0 } else { 0.0 };
    }
    ((b - u) / fw).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines() -> Vec<LyricsLine> {
        [(1000, "one"), (3000, "two"), (5000, ""), (9000, "four")]
            .iter()
            .map(|(t, s)| LyricsLine {
                t_ms: *t,
                text: s.to_string(),
            })
            .collect()
    }

    #[test]
    fn active_line() {
        let l = lines();
        assert_eq!(index_at(&l, 500), None);
        assert_eq!(index_at(&l, 1000), Some(0));
        assert_eq!(index_at(&l, 2999), Some(0));
        assert_eq!(index_at(&l, 3000), Some(1));
        assert_eq!(index_at(&l, 60_000), Some(3));
    }

    #[test]
    fn progress_through_a_line() {
        let l = lines();
        assert_eq!(line_progress(&l, 0, 2000), 0.5);
        assert_eq!(line_progress(&l, 3, 11_000), 0.5); // last line: 4 s long
        assert_eq!(line_progress(&l, 0, 0), 0.0);
    }

    #[test]
    fn sweep_is_monotone_and_complete() {
        let text = "Like an angel, touch me";
        let mut prev = 0.0;
        for i in 0..=50 {
            let k = sweep_k(text, i as f32 / 50.0);
            assert!(k >= prev - 1e-5);
            prev = k;
        }
        assert_eq!(sweep_k(text, 0.0), 0.0);
        assert!((sweep_k(text, 1.0) - 1.0).abs() < 1e-5);
        // Vowels weigh more, so halfway in time is not halfway in letters
        // exactly; but it stays in the middle region.
        let mid = sweep_k(text, 0.5);
        assert!(mid > 0.3 && mid < 0.7);
    }

    #[test]
    fn fading_before_the_first_line() {
        assert_eq!(line_dist(Some(4), 2), 2);
        assert_eq!(line_dist(Some(4), 40), 6);
        assert_eq!(line_dist(None, 0), 1);
        assert_eq!(line_dist(None, 9), 6);
    }

    #[test]
    fn scroll_target_centres_and_is_stable() {
        // View 300 high, item at 1000 (40 high) in 3000 of content (max 2700).
        let t = scroll_target(1000.0, 40.0, 300.0, 2700.0);
        assert_eq!(t, -870.0);
        // Easing toward it converges: the target does not depend on where we are.
        let mut cur = 0.0f32;
        for _ in 0..200 {
            cur += (scroll_target(1000.0, 40.0, 300.0, 2700.0) - cur) * 0.2;
        }
        assert!((cur - t).abs() < 0.5);
        // Near the top / bottom it clamps.
        assert_eq!(scroll_target(10.0, 40.0, 300.0, 2700.0), 0.0);
        assert_eq!(scroll_target(2990.0, 40.0, 300.0, 2700.0), -2700.0);
    }

    #[test]
    fn real_lrclib_timing() {
        // lrclib lines are in seconds; the backend stores ms. 1:05 in the song is line 2.
        let l: Vec<LyricsLine> = [12.0, 14.36, 15.46, 70.0]
            .iter()
            .map(|t: &f64| LyricsLine { t_ms: (t * 1000.0) as u64, text: "x".into() })
            .collect();
        assert_eq!(index_at(&l, 65_000), Some(2));
        assert_eq!(index_at(&l, 11_000), None);
    }

    #[test]
    fn words_and_offsets() {
        assert_eq!(word_at("a b c d", 0.0), 0);
        assert_eq!(word_at("a b c d", 0.6), 2);
        assert_eq!(word_at("a b c d", 1.0), 3);
        assert_eq!(fmt_offset(250), "+0.25 s");
        assert_eq!(fmt_offset(-500), "-0.50 s");
        assert_eq!(line_opacity(0), 1.0);
        assert_eq!(line_opacity(9), 0.22);
    }

    #[test]
    fn eases_match_lyrics_js() {
        use crate::model::LyricsEase::*;
        for e in [InOut, Quad, Sine, OutQuart, OutSine, Expo, Linear] {
            assert!(lyric_ease(e, 0.0).abs() < 1e-3, "{e:?}");
            assert!((lyric_ease(e, 1.0) - 1.0).abs() < 1e-6, "{e:?}");
        }
        assert!((lyric_ease(InOut, 0.25) - 4.0 * 0.25f32.powi(3)).abs() < 1e-6);
        assert!((lyric_ease(Quad, 0.75) - (1.0 - 0.5f32.powi(2) / 2.0)).abs() < 1e-6);
        assert!((lyric_ease(Sine, 0.5) - 0.5).abs() < 1e-6);
        assert!((lyric_ease(OutQuart, 0.5) - (1.0 - 0.5f32.powi(4))).abs() < 1e-6);
        assert!((lyric_ease(Expo, 0.5) - (1.0 - 2f32.powf(-5.0))).abs() < 1e-6);
        assert_eq!(lyric_ease(Linear, 0.3), 0.3);
    }

    #[test]
    fn lyric_durations_keep_tauri_proportions_under_200_ms() {
        assert_eq!(line_ms(1.0), 120);
        assert_eq!(line_ms(2.0), 60);
        assert_eq!(line_ms(0.5), 200);
        // Short jumps take the 420 ms floor, long ones the 750 ms ceiling.
        assert_eq!(scroll_ms(10.0, 1.0), 112);
        assert_eq!(scroll_ms(5000.0, 1.0), 200);
        assert_eq!(scroll_ms(5000.0, 0.5), 200);
        // Fast: the 120 ms floor.
        assert_eq!(scroll_ms(10.0, 10.0), 32);
    }

    #[test]
    fn sweep_gradient_feathers() {
        // No feather: a hard edge at k.
        assert_eq!(sweep_t(0.4, 0.5, 0.0), 1.0);
        assert_eq!(sweep_t(0.6, 0.5, 0.0), 0.0);
        // Feather .2 at k = .5: B = .6, A = .4.
        assert_eq!(sweep_t(0.3, 0.5, 0.2), 1.0);
        assert!((sweep_t(0.5, 0.5, 0.2) - 0.5).abs() < 1e-5);
        assert_eq!(sweep_t(0.7, 0.5, 0.2), 0.0);
        // k = 1 lights the whole line; k = 0 none of it.
        assert_eq!(sweep_t(0.99, 1.0, 0.2), 1.0);
        assert_eq!(sweep_t(0.01, 0.0, 0.2), 0.0);
    }
}
