//! Picks the playable track that is the same recording as an imported title/artist.
//! The artist has to be there (lead or featured, "feat."/"x"/"&" split), the title has to
//! match after dropping noise ("(Official Video)", "[Lyrics]", "Artist - "), the length has to
//! agree within a few seconds, and covers / remixes / nightcore / sped up / live / karaoke /
//! instrumental uploads are refused unless the wanted title is that version too.
//! YouTube Music songs and "- Topic" uploads score higher than videos.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::soundcloud::Track;

static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(.*?\)|\[.*?\]").unwrap());
static TAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(feat|ft|remaster(ed)?|remix|version|official|audio|video|lyrics?)\b.*$").unwrap());

fn translit(c: char) -> Option<&'static str> {
    Some(match c {
        'а' => "a", 'б' => "b", 'в' => "v", 'г' => "g", 'д' => "d", 'е' | 'ё' | 'э' => "e", 'ж' => "zh",
        'з' => "z", 'и' | 'і' => "i", 'й' | 'ы' => "y", 'к' => "k", 'л' => "l", 'м' => "m", 'н' => "n",
        'о' => "o", 'п' => "p", 'р' => "r", 'с' => "s", 'т' => "t", 'у' => "u", 'ф' => "f", 'х' => "h",
        'ц' => "ts", 'ч' => "ch", 'ш' => "sh", 'щ' => "sch", 'ъ' | 'ь' => "", 'ю' => "yu", 'я' => "ya",
        'ї' => "yi", 'є' => "ye", 'ґ' => "g",
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'č' => "c", 'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => "i", 'ł' => "l", 'ñ' | 'ń' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o", 'ř' => "r", 'ś' | 'š' | 'ş' => "s", 'ß' => "ss",
        'ť' | 'ţ' => "t", 'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => "u", 'ý' | 'ÿ' => "y", 'ź' | 'ż' | 'ž' => "z",
        'æ' => "ae", 'œ' => "oe", '$' => "s", '&' => " and ",
        _ => return None,
    })
}

pub fn normalize(s: &str) -> String {
    let lower = s.to_lowercase();
    let no_br = BRACKETS.replace_all(&lower, " ");
    let cut = TAIL.replace(&no_br, " ");
    let mut out = String::with_capacity(cut.len());
    for c in cut.chars() {
        if let Some(t) = translit(c) {
            out.push_str(t);
        } else if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn has_cyrillic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

fn tokens(s: &str) -> HashSet<String> {
    normalize(s).split(' ').filter(|t| !t.is_empty()).map(str::to_string).collect()
}

/// Uploads that are a different rendition of the song. A result carrying one of these words
/// is never picked unless the wanted title has the same word ("Song (Live)" may match a live
/// upload, "Song" never matches "Song (Nightcore)").
static VARIANT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(slowed|reverb|sped[ -]?up|speed[ -]?up|nightcore|daycore|8d|cover(ed)?|karaoke|instrumental|remix|rmx|vip|live|bootleg|flip|mashup|acoustic|1 hour|10 hours|extended|loop|reverse|bass ?boosted|tribute|in the style of|originally performed|made famous|piano version|lofi|lo-fi|chipmunk|backing track|minus one)\b").unwrap()
});

fn variants(s: &str) -> HashSet<String> {
    VARIANT
        .find_iter(&s.to_lowercase())
        .map(|m| {
            let v = m.as_str().replace([' ', '-'], "");
            if v == "covered" { "cover".into() } else { v }
        })
        .collect()
}

/// Noise that says nothing about the song: "(Official Video)", "[Lyrics]", "HD", " - Topic".
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[\(\[][^\)\]]*\b(official|lyrics?|audio|video|visuali[sz]er|hd|hq|4k|mv|m/v|clip|explicit|clean)\b[^\)\]]*[\)\]]|\bofficial (music )?(video|audio)\b|\blyrics?\b|\(\s*\)|\[\s*\]").unwrap()
});
static TOPIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*-\s*topic$|vevo$|\s+official$").unwrap());
static FEAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[\(\[]?\b(?:feat|ft|featuring|with)\b\.?\s*([^\)\]\-]+)[\)\]]?").unwrap());
static SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*(?:,|&|\+|/|;|\bx\b|\band\b|\bfeat\b\.?|\bft\b\.?|\bfeaturing\b|\bwith\b|\bvs\b\.?)\s*").unwrap());

/// The artists named in an artist field: "A, B & C feat. D" -> [a, b, c, d] (normalized).
pub fn artists(s: &str) -> Vec<String> {
    let s = TOPIC.replace(s.trim(), "");
    SPLIT
        .split(&s)
        .map(|a| normalize_keep(a))
        .filter(|a| !a.is_empty())
        .collect()
}

/// [`normalize`] without cutting at "feat"/"remix" (for artist names and noise-free titles).
fn normalize_keep(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    for c in lower.chars() {
        if let Some(t) = translit(c) {
            out.push_str(t);
        } else if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A result title without noise, its "Artist - " prefix and its "feat." part:
/// (clean title, artists named in the title).
fn split_title(title: &str) -> (String, Vec<String>) {
    let t = NOISE.replace_all(title, " ").to_string();
    let mut named = Vec::new();
    for c in FEAT.captures_iter(&t) {
        named.extend(artists(&c[1]));
    }
    let t = FEAT.replace_all(&t, " ").to_string();
    // "Artist - Title" (YouTube uploads). Only the first " - " splits.
    let (head, rest) = match t.split_once(" - ").or_else(|| t.split_once(" – ")).or_else(|| t.split_once(" — ")) {
        Some((a, b)) if !b.trim().is_empty() => (Some(a.to_string()), b.to_string()),
        _ => (None, t.clone()),
    };
    if let Some(h) = head {
        named.extend(artists(&h));
    }
    (normalize(&rest), named)
}

/// Does one of `want` (normalized artist names) appear among `have`? Token-subset match, so
/// "the weeknd" matches "weeknd" and "beyonce" matches "beyonce knowles".
fn artist_hit(want: &str, have: &[String]) -> bool {
    let w: Vec<&str> = want.split(' ').filter(|t| !t.is_empty() && *t != "the").collect();
    if w.is_empty() {
        return false;
    }
    have.iter().any(|h| {
        let ht: HashSet<&str> = h.split(' ').filter(|t| *t != "the").collect();
        w.iter().all(|t| ht.contains(t)) || (!ht.is_empty() && ht.iter().all(|t| w.contains(t)) && ht.len() * 2 >= w.len()) || h.replace(' ', "") == want.replace(' ', "")
    })
}

/// How well one search result matches the wanted song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Score {
    pub score: f64,
    /// Title and lead artist match and the length agrees to 2 s: stop searching.
    pub exact: bool,
}

/// Scores one candidate, or None when it isn't the same recording.
pub fn score(title: &str, artist: &str, duration: u64, r: &Track) -> Option<Score> {
    let want_title = NOISE.replace_all(title, " ").to_string();
    let want_v = variants(&format!("{title} {artist}"));
    if variants(&format!("{} {}", r.title, r.artist)).iter().any(|v| !want_v.contains(v)) {
        return None;
    }
    let want_artists = artists(artist);
    let (r_title, mut r_named) = split_title(&r.title);
    let mut have = artists(&r.artist);
    have.append(&mut r_named);
    // An artist has to be there: a song under someone else's name is a cover or a re-upload.
    let lead_ok = want_artists.first().is_some_and(|a| artist_hit(a, &have));
    let any_ok = lead_ok || want_artists.iter().any(|a| artist_hit(a, &have));
    if !want_artists.is_empty() && !any_ok {
        return None;
    }
    let wt = normalize(&want_title);
    let title_sim = if wt.is_empty() || r_title.is_empty() {
        0.0
    } else if wt == r_title {
        1.0
    } else {
        let (a, b) = (tokens(&wt), tokens(&r_title));
        let hit = a.iter().filter(|t| b.contains(*t)).count() as f64;
        // Both ways: the result may not add words the song doesn't have, and vice versa.
        (hit / a.len() as f64).min(hit / b.len() as f64)
    };
    if title_sim < 0.6 {
        return None;
    }
    let known = duration > 0 && r.duration > 0;
    let diff = if known { duration.abs_diff(r.duration) } else { 0 };
    // Another length is another recording (a radio edit, a live take, an extended mix).
    let dur_ok = match diff {
        _ if !known => title_sim >= 0.9 && lead_ok,
        0..=5 => true,
        6..=12 => title_sim >= 0.99 && lead_ok,
        _ => false,
    };
    if !dur_ok {
        return None;
    }
    let src = r.source.as_str();
    // YouTube Music "song" results are the label's audio; prefer them over videos and uploads.
    let official = matches!(src, "ytm" | "ytmusic") || TOPIC.is_match(r.artist.trim());
    let score = title_sim * 1.0
        + if lead_ok { 0.6 } else { 0.3 }
        + match diff {
            _ if !known => 0.0,
            0..=2 => 0.6,
            3..=5 => 0.4,
            _ => 0.1,
        }
        + if official { 0.15 } else { 0.0 };
    Some(Score { score, exact: title_sim >= 0.99 && lead_ok && known && diff <= 2 })
}

/// Best candidate, or None when nothing is close enough.
#[cfg(test)]
pub fn pick<'a>(title: &str, artist: &str, duration: u64, results: &'a [Track]) -> Option<&'a Track> {
    pick_scored(title, artist, duration, results).map(|(t, _, _)| t)
}

/// Best candidate with its score and whether it is an exact match. None when no result is
/// confidently the same recording: the import then lists the song as not found instead of
/// saving a cover, a remix or someone else's song.
pub fn pick_scored<'a>(title: &str, artist: &str, duration: u64, results: &'a [Track]) -> Option<(&'a Track, f64, bool)> {
    let mut best: Option<(&Track, f64, bool)> = None;
    for r in results {
        if let Some(s) = score(title, artist, duration, r) {
            if best.map_or(true, |(_, b, _)| s.score > b) {
                best = Some((r, s.score, s.exact));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(title: &str, artist: &str, duration: u64) -> Track {
        Track {
            id: title.into(),
            title: title.into(),
            artist: artist.into(),
            duration,
            artwork: String::new(),
            url: String::new(),
            artist_id: String::new(),
            artist_url: String::new(),
            genre: String::new(),
            style: String::new(),
            source: String::new(),
            path: String::new(),
        }
    }

    #[test]
    fn normalizes() {
        assert_eq!(normalize("Café del Mar (Remastered 2010) [Live]"), "cafe del mar");
        assert_eq!(normalize("Song feat. Someone"), "song");
        assert_eq!(normalize("Кино - Группа крови"), "kino gruppa krovi");
    }

    fn src(mut x: Track, s: &str) -> Track {
        x.source = s.into();
        x
    }

    #[test]
    fn splits_artists() {
        assert_eq!(artists("KAROL G, Judeline"), vec!["karol g", "judeline"]);
        assert_eq!(artists("Calvin Harris & Dua Lipa feat. Young Thug"), vec!["calvin harris", "dua lipa", "young thug"]);
        assert_eq!(artists("Skrillex x Fred again.."), vec!["skrillex", "fred again"]);
        assert_eq!(artists("Daft Punk - Topic"), vec!["daft punk"]);
    }

    #[test]
    fn original_beats_cover_remix_and_rerenditions() {
        let want = ("Blinding Lights", "The Weeknd", 200);
        let list = vec![
            t("Blinding Lights (Cover)", "Some Singer", 201),
            t("Blinding Lights", "Some Singer", 200),
            t("The Weeknd - Blinding Lights (Remix)", "dj someone", 200),
            t("Blinding Lights (Nightcore)", "The Weeknd", 160),
            t("Blinding Lights (Sped Up)", "The Weeknd", 170),
            t("The Weeknd - Blinding Lights (Live at the Grammys)", "The Weeknd", 260),
            t("The Weeknd - Blinding Lights (Official Video)", "TheWeekndVEVO", 263),
            src(t("Blinding Lights", "The Weeknd", 200), "ytm"),
        ];
        let p = pick(want.0, want.1, want.2, &list).unwrap();
        assert_eq!((p.artist.as_str(), p.source.as_str()), ("The Weeknd", "ytm"));
        // Covers, remixes, nightcore and someone else's upload alone: not found.
        for i in 0..6 {
            assert!(pick(want.0, want.1, want.2, &list[i..=i]).is_none(), "picked {:?}", list[i].title);
        }
    }

    #[test]
    fn noise_and_uploads_still_match() {
        let up = t("Daft Punk - Get Lucky (Official Audio) ft. Pharrell Williams, Nile Rodgers", "Daft Punk", 369);
        assert!(pick("Get Lucky (feat. Pharrell Williams & Nile Rodgers)", "Daft Punk, Pharrell Williams, Nile Rodgers", 367, std::slice::from_ref(&up)).is_some());
        let topic = t("Get Lucky", "Daft Punk - Topic", 369);
        let s = score("Get Lucky", "Daft Punk", 369, &topic).unwrap();
        assert!(s.exact);
        // A wanted variant may match that variant.
        let live = t("Song Name (Live)", "Band", 240);
        assert!(pick("Song Name - Live", "Band", 241, std::slice::from_ref(&live)).is_some());
        // Too far in length is another recording.
        assert!(pick("Song Name", "Band", 180, &[t("Song Name", "Band", 240)]).is_none());
    }

    #[test]
    fn picks_by_duration_and_text() {
        let list = vec![t("Get Lucky (Radio Edit)", "Daft Punk", 248), t("Get Lucky", "Daft Punk", 369), t("Lucky", "Britney", 206)];
        assert_eq!(pick("Get Lucky", "Daft Punk, Pharrell Williams", 369, &list).unwrap().duration, 369);
        assert!(pick("Totally Different", "Nobody", 100, &list).is_none());
        let rem = vec![t("BbY WOW (slowed and reverb)", "clouclou", 260), t("BbY WOW", "KAROL G", 226)];
        assert_eq!(pick("BbY WOW", "KAROL G, Judeline", 226, &rem).unwrap().artist, "KAROL G");
        assert!(pick("BbY WOW", "KAROL G", 226, &rem[..1]).is_none());
    }
}
