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

/// Lower case, Latin letters without accents, words separated by single spaces. Other scripts
/// (Japanese, Korean, Arabic …) stay as they are.
fn words(lower: &str) -> String {
    let mut out = String::with_capacity(lower.len());
    for c in lower.chars() {
        if let Some(t) = translit(c) {
            out.push_str(t);
        } else if c.is_alphanumeric() {
            out.push(c);
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn normalize(s: &str) -> String {
    let lower = s.to_lowercase();
    let no_br = BRACKETS.replace_all(&lower, " ");
    let cut = words(&TAIL.replace(&no_br, " "));
    if !cut.is_empty() {
        return cut;
    }
    // The whole title is "noise": "Video Games", "[untitled]".
    let whole = words(&no_br);
    if whole.is_empty() { words(&lower) } else { whole }
}

pub fn has_cyrillic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

/// Different recordings of the same length: without the word in its title a result can't be
/// told from the original.
const SAME_LENGTH: [&str; 6] = ["cover", "karaoke", "instrumental", "acoustic", "backingtrack", "minusone"];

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
            // One spelling each: "speed up" / "sped-up", "rmx" / "remix".
            match m.as_str().replace([' ', '-'], "").as_str() {
                "covered" => "cover".into(),
                "speedup" => "spedup".into(),
                "rmx" => "remix".into(),
                v => v.into(),
            }
        })
        .collect()
}

/// Noise that says nothing about the song: "(Official Video)", "[Lyrics]", "HD", " - Topic".
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[\(\[][^\)\]]*\b(official|lyrics?|audio|video|visuali[sz]er|hd|hq|4k|mv|m/v|clip|explicit|clean)\b[^\)\]]*[\)\]]|\bofficial (music )?(video|audio)\b|\blyrics?\b|\(\s*\)|\[\s*\]").unwrap()
});
static TOPIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*-\s*topic$|vevo$|\s+official$").unwrap());
/// "with" only in brackets: "Song (with Someone)", but not "Dancing With Myself".
static FEAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:[\(\[]\s*(?:feat|ft|featuring|with)\b|\b(?:feat|ft|featuring)\b)\.?\s*([^\)\]\-]+)[\)\]]?").unwrap());
/// Tags that name the usual release of a song, in brackets or behind a dash: "- Radio Edit",
/// "(Original Mix)", "- 2011 Remaster". The length tells such versions apart.
static EDITION: LazyLock<Regex> = LazyLock::new(|| {
    const TAG: &str = r"(?:radio (?:edit|version|mix)|(?:original|single|album|main|full|mono|stereo) (?:mix|edit|version)|original|edit|mono|stereo|bonus track|deluxe(?: edition| version)?|(?:\d{4} )?(?:digital(?:ly)? )?remaster(?:ed)?(?: \d{4})?(?: version)?)";
    Regex::new(&format!(r"(?i)[\(\[]\s*{TAG}\s*[\)\]]|\s[-–—]\s+{TAG}\s*$")).unwrap()
});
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
    words(&s.to_lowercase())
}

/// One way to read a title and artist field: whose song, and its name.
struct Reading {
    /// The first one is the lead.
    artists: Vec<String>,
    /// The name with what stands in brackets, and without (normalized).
    full: String,
    bare: String,
}

impl Reading {
    /// 1 for the same name, else the share of words the two have in common (both ways: the
    /// result may not add words the song doesn't have, and vice versa).
    fn title_sim(&self, r: &Reading) -> f64 {
        let sim = |a: &str, b: &str| {
            if a.is_empty() || b.is_empty() {
                return 0.0;
            }
            if a == b {
                return 1.0;
            }
            let (a, b): (HashSet<&str>, HashSet<&str>) = (a.split(' ').collect(), b.split(' ').collect());
            let hit = a.intersection(&b).count() as f64;
            (hit / a.len() as f64).min(hit / b.len() as f64)
        };
        sim(&self.full, &r.full).max(sim(&self.bare, &r.bare)).max(sim(&self.full, &r.bare)).max(sim(&self.bare, &r.full))
    }
}

/// A title without noise, edition tags and "feat." parts (the artists named there go to `named`).
fn clean_title(title: &str, named: &mut Vec<String>) -> String {
    let t = NOISE.replace_all(title, " ").to_string();
    let t = EDITION.replace_all(&t, " ").to_string();
    for c in FEAT.captures_iter(&t) {
        named.extend(artists(&c[1]));
    }
    FEAT.replace_all(&t, " ").to_string()
}

/// How `title` by `artist` can be read: as it stands, and as "Artist - Title" (YouTube videos,
/// re-uploads on SoundCloud). Which one is right shows when a result matches it.
fn readings(title: &str, artist: &str) -> Vec<Reading> {
    let mut named = Vec::new();
    let clean = clean_title(title, &mut named);
    let name = |t: &str| {
        // The variant ("slowed", "remix") is compared on its own.
        let plain = VARIANT.replace_all(&t.to_lowercase(), " ").to_string();
        let full = normalize_keep(&plain);
        if full.is_empty() { (normalize_keep(t), normalize_keep(t)) } else { (full, normalize(&plain)) }
    };
    let by = artists(artist);
    let (full, bare) = name(&clean);
    let mut out = vec![Reading { artists: by.iter().chain(&named).cloned().collect(), full, bare }];
    // Only the first dash splits.
    let split = [" - ", " – ", " — "].iter().find_map(|d| clean.split_once(d));
    if let Some((head, rest)) = split.filter(|(h, r)| !h.trim().is_empty() && !r.trim().is_empty()) {
        let head = artists(head);
        // "Artist - Title" by that artist: the artist field has the lead right.
        let own = head.iter().any(|h| artist_hit(h, &by));
        let (full, bare) = name(rest);
        let list = if own { by.iter().chain(&head).chain(&named).cloned().collect() } else { head.iter().chain(&by).chain(&named).cloned().collect() };
        out.push(Reading { artists: list, full, bare });
    }
    out
}

/// A search for the song itself: lead artist and title without noise, edition tags and
/// "feat." parts (search engines trip over those).
pub fn query(title: &str, artist: &str) -> String {
    let title = clean_title(title, &mut Vec::new()).replace(" - ", " ");
    let lead = SPLIT.split(TOPIC.replace(artist.trim(), "").as_ref()).map(str::trim).find(|a| !a.is_empty()).unwrap_or("").to_string();
    format!("{lead} {title}").split_whitespace().filter(|w| !matches!(*w, "()" | "[]")).collect::<Vec<_>>().join(" ")
}

/// Does one of `want` (normalized artist names) appear among `have`? Token-subset match, so
/// "the weeknd" matches "weeknd" and "beyonce" matches "beyonce knowles".
fn artist_hit(want: &str, have: &[String]) -> bool {
    let w: Vec<&str> = want.split(' ').filter(|t| !t.is_empty() && *t != "the").collect();
    if w.is_empty() {
        // The band "The The".
        return !want.is_empty() && have.iter().any(|h| h == want);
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
    let want_v = variants(&format!("{title} {artist}"));
    let got_v = variants(&format!("{} {}", r.title, r.artist));
    if got_v.iter().any(|v| !want_v.contains(v)) {
        return None;
    }
    // The wanted version isn't named in the result.
    let unnamed: Vec<&String> = want_v.difference(&got_v).collect();
    if unnamed.iter().any(|v| SAME_LENGTH.contains(&v.as_str())) {
        return None;
    }
    // The best pair of readings. An artist has to be there: a song under someone else's name
    // is a cover or a re-upload.
    let got = readings(&r.title, &r.artist);
    let mut best: Option<(f64, bool, bool)> = None;
    for w in readings(title, artist) {
        for g in &got {
            let lead_ok = w.artists.first().is_some_and(|a| artist_hit(a, &g.artists));
            if !w.artists.is_empty() && !lead_ok && !w.artists.iter().any(|a| artist_hit(a, &g.artists)) {
                continue;
            }
            let found = (w.title_sim(g), lead_ok, w.full == g.full);
            if best.is_none_or(|b| found > b) {
                best = Some(found);
            }
        }
    }
    let (title_sim, lead_ok, same_name) = best?;
    if title_sim < 0.6 {
        return None;
    }
    let known = duration > 0 && r.duration > 0;
    let diff = if known { duration.abs_diff(r.duration) } else { 0 };
    // A slowed / remixed / live take under the plain title: only the length can tell.
    if !unnamed.is_empty() && (!known || diff > 2) {
        return None;
    }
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
        + if official { 0.15 } else { 0.0 }
        + if same_name { 0.1 } else { 0.0 }
        - if unnamed.is_empty() { 0.0 } else { 0.5 };
    // Of two remixes only the one with the same name is sure.
    let sure = unnamed.is_empty() && (want_v.is_empty() || same_name);
    Some(Score { score, exact: title_sim >= 0.99 && lead_ok && known && diff <= 2 && sure })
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

    /// Songs that could not match even their own upload.
    #[test]
    fn a_song_matches_itself() {
        for (title, artist) in [
            ("カワキヲアメク", "美波"),
            ("恋愛サーキュレーション", "千石撫子(CV:花澤香菜)"),
            ("좋은 날", "아이유"),
            ("I Wish - Radio Edit", "Infernal"),
            ("Headlock - 1shot Jersey Club", "Some DJ"),
            ("Flying High - Frenchcore RMX", "Some DJ"),
            ("Song Name - Slowed", "Someone"),
            ("Video Games", "Lana Del Rey"),
            ("Video Killed the Radio Star", "The Buggles"),
            ("[untitled]", "Someone"),
            ("Dancing With Myself", "Billy Idol"),
            ("Die With A Smile", "Lady Gaga, Bruno Mars"),
            ("This Is the Day", "The The"),
            ("Live", "Someone"),
        ] {
            let s = score(title, artist, 200, &t(title, artist, 200));
            assert!(s.is_some_and(|s| s.exact), "{title}: {s:?}");
        }
    }

    #[test]
    fn edition_tags_and_spellings_do_not_matter() {
        for (want, got) in [
            ("I Wish - Radio Edit", "I Wish"),
            ("I Wish", "Infernal - I Wish (Original Mix)"),
            ("I Wish - 2011 Remaster", "I Wish (Remastered 2011)"),
            ("I Wish (speed up)", "I Wish - Sped Up"),
            ("I Wish - Someone RMX", "I Wish (Someone Remix)"),
            ("I Wish (with Someone)", "I Wish"),
        ] {
            assert!(score(want, "Infernal", 200, &t(got, "Infernal", 201)).is_some(), "{want} / {got}");
        }
        // The edit is as long as an edit.
        assert!(score("I Wish - Radio Edit", "Infernal", 200, &t("I Wish (Extended Mix)", "Infernal", 200)).is_none());
        assert!(score("I Wish - Radio Edit", "Infernal", 200, &t("I Wish", "Infernal", 340)).is_none());
    }

    /// A SoundCloud upload named "Artist - Title" by a label or a fan channel, against the
    /// artist's own upload.
    #[test]
    fn reuploads_match_the_artist() {
        let own = src(t("Bangarang (feat. Sirah)", "Skrillex", 215), "ytm");
        assert!(score("Skrillex - Bangarang", "Some Label", 215, &own).is_some_and(|s| s.exact));
        assert!(score("Someone Else - Bangarang", "Some Label", 215, &own).is_none());
        assert!(score("Skrillex - Kyoto", "Some Label", 215, &own).is_none());
    }

    #[test]
    fn a_version_under_the_plain_title_needs_the_right_length() {
        let plain = |d| t("Song Name", "Band", d);
        let s = score("Song Name (Slowed)", "Band", 240, &plain(241)).unwrap();
        assert!(!s.exact);
        assert!(score("Song Name (Slowed)", "Band", 240, &plain(244)).is_none());
        assert!(score("Song Name (Slowed)", "Band", 0, &plain(240)).is_none());
        assert!(score("Song Name (Instrumental)", "Band", 240, &plain(240)).is_none());
        // Named beats unnamed; the right remix beats another one.
        let named = t("Song Name - Slowed", "Band", 242);
        assert!(score("Song Name (Slowed)", "Band", 240, &named).unwrap().score > s.score);
        let list = vec![t("Song Name (Other Remix)", "Band", 240), t("Song Name (Good Remix)", "Band", 240)];
        assert_eq!(pick("Song Name - Good Remix", "Band", 240, &list).unwrap().title, "Song Name (Good Remix)");
    }

    #[test]
    fn queries_leave_the_extras_out() {
        assert_eq!(query("I Wish - Radio Edit", "Infernal, Someone"), "Infernal I Wish");
        assert_eq!(query("Get Lucky (feat. Pharrell Williams) [Official Video]", "Daft Punk"), "Daft Punk Get Lucky");
        assert_eq!(query("カワキヲアメク", "美波"), "美波 カワキヲアメク");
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
