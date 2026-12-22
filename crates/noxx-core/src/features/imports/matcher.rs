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

static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(.*?\)|\[.*?\]|【.*?】").unwrap());
static TAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(feat|ft|remaster(ed)?|remix|version|official|audio|video|lyrics?)\b.*$").unwrap());
/// "- Live at Wembley", "- Recorded at Abbey Road", "- From \"Frozen\"", "- From the Motion
/// Picture Soundtrack": release descriptors that start a " - " part.
static DESCRIPTOR_LEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)^(?:live\s+(?:at|in|from|on|for)\b|(?:re-?)?recorded\b|from\s+(?:the\s+)?["“'(]|from\s+.*\b(?:soundtrack|motion picture|film|movie|series|musical|show)\b)"#).unwrap()
});
/// Words a release descriptor is made of ("2011 Remaster", "Single Version", "Radio Edit").
const DESCRIPTOR_WORDS: &[&str] = &[
    "remaster", "remastered", "remasterd", "version", "edit", "radio", "single", "album", "mono", "stereo", "mix", "original",
    "extended", "live", "acoustic", "demo", "bonus", "track", "deluxe", "anniversary", "edition", "take", "session", "sessions",
    "instrumental", "unplugged", "explicit", "clean", "short", "long", "the", "a", "digital", "digitally", "re", "recorded",
    "rerecorded", "recording", "mtv", "studio", "orchestral", "piano", "vocal", "lp", "ep", "and", "&", "s", "th", "st", "nd", "rd",
];

/// Is the part after a title's last " - " a release descriptor rather than the song?
/// ("2011 Remaster", "Remastered 2009", "Radio Edit", "Live", "Tiësto Remix", "From \"Frozen\"";
/// not "Blinding Lights" of an "Artist - Song" upload, nor "Let It Be Remastered").
fn is_descriptor(tail: &str) -> bool {
    let t = tail.trim();
    if t.is_empty() || t.contains(['(', ')', '[', ']']) {
        return false;
    }
    if DESCRIPTOR_LEAD.is_match(t) {
        return true;
    }
    let lower = t.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '&').filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return false;
    }
    let desc = |w: &&str| DESCRIPTOR_WORDS.contains(w) || (w.len() == 4 && w.chars().all(|c| c.is_ascii_digit())) || w.trim_end_matches(|c: char| c.is_ascii_alphabetic()).chars().all(|c| c.is_ascii_digit()) && w.chars().next().is_some_and(|c| c.is_ascii_digit());
    // Every word a descriptor word (the years too), or a named mix: "Tiësto Remix", "Club Mix".
    words.iter().all(desc) || (words.len() <= 4 && matches!(*words.last().unwrap(), "remix" | "mix" | "rmx" | "edit" | "dub" | "rework" | "bootleg"))
}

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

/// Letters and digits of any script (lower case, Cyrillic and accents folded to ASCII),
/// single spaces. Apostrophes and dots join ("Don't" = "Dont", "M.I.A." = "MIA"), other
/// punctuation, quotes and emoji separate.
fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if let Some(t) = translit(c) {
            out.push_str(t);
        } else if matches!(c, '\'' | '’' | '‘' | '`' | '´' | '.') {
            // joined
        } else if c.is_alphanumeric() {
            out.push(c);
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A title without its release descriptor: "Song - 2011 Remaster" -> "Song". Only a last
/// " - " part that names a release is cut, so "Artist - Song" uploads are left alone.
pub fn strip_descriptor(title: &str) -> &str {
    for sep in [" - ", " – ", " — "] {
        if let Some((head, tail)) = title.rsplit_once(sep) {
            if !head.trim().is_empty() && is_descriptor(tail) {
                return head.trim_end();
            }
        }
    }
    title
}

/// Comparable form of a title: no brackets, release descriptor, "feat." part or
/// "official video" tail, folded by [`fold`]. Never empty when the title has letters:
/// a song called "Video Games" or "Official" keeps its name.
pub fn normalize(s: &str) -> String {
    let lower = strip_descriptor(s).to_lowercase();
    let no_br = BRACKETS.replace_all(&lower, " ");
    let base = if fold(&no_br).is_empty() { lower.clone() } else { no_br.into_owned() };
    let cut = fold(&TAIL.replace(&base, " "));
    if cut.is_empty() { fold(&base) } else { cut }
}

pub fn has_cyrillic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

/// A search query for a title: the words of the song without brackets, "feat." parts and
/// release descriptors, in its own script and case ("Song (feat. X) - 2011 Remaster" -> "Song").
pub fn clean_query(title: &str) -> String {
    let t = strip_descriptor(title);
    let t = BRACKETS.replace_all(t, " ");
    let t = FEAT.replace_all(&t, " ");
    let t = if t.trim().is_empty() { title.to_string() } else { t.into_owned() };
    t.split_whitespace().collect::<Vec<_>>().join(" ")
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
    Regex::new(r"(?i)[\(\[][^\)\]]*\b(official|lyrics?|audio|video|visuali[sz]er|hd|hq|4k|mv|m/v|clip|explicit|clean)\b[^\)\]]*[\)\]]|\bofficial (music )?(video|audio)\b|\blyrics? video\b|\(\s*\)|\[\s*\]").unwrap()
});
static TOPIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*-\s*topic$|vevo$|\s+official$").unwrap());
/// A featured artist: "(feat. X)", "[ft X]", "(with X)", or a bare "feat. X" / "ft. X" (a bare
/// "with" is part of titles like "Stay With Me", so it only counts in brackets).
static FEAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[\(\[]\s*(?:feat|ft|featuring|with)\b\.?\s*([^\)\]]+)[\)\]]|\b(?:feat|ft|featuring)\b\.?\s*([^\)\]\-–—]+)").unwrap()
});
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
        .map(normalize_keep)
        .filter(|a| !a.is_empty())
        .collect()
}

/// The first artist of an artist field as written ("A, B & C" -> "A"), for search queries.
pub fn lead_artist(s: &str) -> String {
    let s = TOPIC.replace(s.trim(), "");
    SPLIT.split(&s).map(str::trim).find(|a| !a.is_empty()).unwrap_or("").to_string()
}

/// The first artist, normalized (for "is this the same song" checks).
pub fn lead_artist_key(s: &str) -> String {
    artists(s).into_iter().next().unwrap_or_default()
}

/// [`normalize`] without cutting at "feat"/"remix" (for artist names and noise-free titles).
fn normalize_keep(s: &str) -> String {
    fold(&s.to_lowercase())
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
    /// How much of the wanted name (`self`) and a result's have in common, see [`title_similarity`].
    fn title_sim(&self, r: &Reading) -> f64 {
        let best = |full: &str, bare: &str| {
            [(&self.full, full), (&self.bare, bare), (&self.full, bare), (&self.bare, full)].iter().map(|(a, b)| title_similarity(a, b)).fold(0.0, f64::max)
        };
        let sim = best(&r.full, &r.bare);
        if sim >= 1.0 {
            return sim;
        }
        // "Artist Song" uploads without a dash: the artist's words in the title don't count.
        let own: HashSet<&str> = self.full.split(' ').collect();
        let by: HashSet<&str> = self.artists.iter().flat_map(|a| a.split(' ')).collect();
        let strip = |s: &str| s.split(' ').filter(|w| own.contains(w) || !by.contains(w)).collect::<Vec<_>>().join(" ");
        sim.max(best(&strip(&r.full), &strip(&r.bare)))
    }
}

/// A title without noise, release descriptors and "feat." parts (the artists named there go to
/// `named`). A named version ("- Someone Remix", "- Live at Wembley") stays: it tells two
/// versions apart.
fn clean_title(title: &str, named: &mut Vec<String>) -> String {
    let t = NOISE.replace_all(title, " ").to_string();
    let t = EDITION.replace_all(t.trim(), " ").to_string();
    let t = t.trim();
    let plain = strip_descriptor(t);
    let t = if VARIANT.is_match(&t[plain.len()..].to_lowercase()) { t } else { plain };
    for c in FEAT.captures_iter(t) {
        if let Some(m) = c.get(1).or(c.get(2)) {
            named.extend(artists(m.as_str()));
        }
    }
    FEAT.replace_all(t, " ").to_string()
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
    let lead = lead_artist(artist);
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

/// Letters in a Latin alphabet (ASCII, or accented ones the fold knows).
fn latin(c: char) -> bool {
    c.is_ascii_alphabetic() || (translit(c).is_some() && !has_cyrillic(&c.to_string()))
}

/// One name is written in a non-Latin script and the other only in Latin letters
/// ("米津玄師" / "Kenshi Yonezu", "BTS" / "방탄소년단"): the same artist can't be recognised by
/// spelling.
fn scripts_differ(a: &str, b: &str) -> bool {
    let non_latin = |s: &str| s.chars().any(|c| c.is_alphabetic() && !latin(c));
    let only_latin = |s: &str| s.chars().any(|c| c.is_alphabetic()) && s.chars().filter(|c| c.is_alphabetic()).all(latin);
    (non_latin(a) && only_latin(b)) || (only_latin(a) && non_latin(b))
}

/// Similarity of two normalized titles: shared words over the longer word count (both ways,
/// so neither side may add words the other doesn't have).
fn title_similarity(want: &str, have: &str) -> f64 {
    if want.is_empty() || have.is_empty() {
        return 0.0;
    }
    if want == have || want.replace(' ', "") == have.replace(' ', "") {
        return 1.0;
    }
    let a: HashSet<&str> = want.split(' ').collect();
    let b: HashSet<&str> = have.split(' ').collect();
    let hit = a.iter().filter(|t| b.contains(*t)).count() as f64;
    (hit / a.len() as f64).min(hit / b.len() as f64)
}

/// How well one search result matches the wanted song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Score {
    pub score: f64,
    /// Title and lead artist match and the length agrees to 2 s: stop searching.
    pub exact: bool,
}

/// Why a search result isn't the wanted song (for the "not found" reason).
#[derive(Debug, Clone, PartialEq)]
pub enum Reject {
    /// A cover / remix / live / sped up... upload of it.
    Variant(String),
    /// None of the song's artists.
    Artist,
    /// Another title.
    Title,
    /// Same title and artist, another length (seconds, result minus wanted).
    Length(i64),
}

impl Reject {
    /// How near a miss this is: a same title and artist at a close length first, then a
    /// cover / remix, then another artist's upload.
    pub fn rank(&self) -> i64 {
        match self {
            Reject::Length(d) => 4_000 - d.unsigned_abs().min(3_999) as i64,
            Reject::Variant(_) => 2,
            Reject::Artist => 1,
            Reject::Title => 0,
        }
    }
}

/// Scores one candidate, or None when it isn't the same recording.
pub fn score(title: &str, artist: &str, duration: u64, r: &Track) -> Option<Score> {
    judge(title, artist, duration, r).ok()
}

/// [`score`], saying why a candidate was refused.
pub fn judge(title: &str, artist: &str, duration: u64, r: &Track) -> Result<Score, Reject> {
    let want_v = variants(&format!("{title} {artist}"));
    let got_v = variants(&format!("{} {}", r.title, r.artist));
    if let Some(v) = got_v.iter().find(|v| !want_v.contains(*v)) {
        return Err(Reject::Variant(v.clone()));
    }
    // The wanted version isn't named in the result.
    let unnamed: Vec<&String> = want_v.difference(&got_v).collect();
    if unnamed.iter().any(|v| SAME_LENGTH.contains(&v.as_str())) {
        return Err(Reject::Title);
    }
    // The best pair of readings. An artist has to be there: a song under someone else's name
    // is a cover or a re-upload.
    let (want, got) = (readings(title, artist), readings(&r.title, &r.artist));
    let mut best: Option<(f64, bool, bool)> = None;
    for w in &want {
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
    // The artist written in another script than the result's ("米津玄師" / "Kenshi Yonezu"):
    // allowed only for the very same title at the very same length (checked below).
    let other_script = best.is_none() && scripts_differ(artist, &TOPIC.replace(r.artist.trim(), ""));
    if other_script {
        best = Some((same_title(&want, &got), false, false));
    }
    let (title_sim, lead_ok, same_name) = best.ok_or(Reject::Artist)?;
    if title_sim < 0.6 {
        return Err(Reject::Title);
    }
    let known = duration > 0 && r.duration > 0;
    let diff = if known { duration.abs_diff(r.duration) } else { 0 };
    let off = Reject::Length(r.duration as i64 - duration as i64);
    let src = r.source.as_str();
    // YouTube Music "song" results are the label's audio; prefer them over videos and uploads.
    let official = matches!(src, "ytm" | "ytmusic") || TOPIC.is_match(r.artist.trim());
    if other_script && !(title_sim >= 0.99 && known && diff <= 2) {
        return Err(if title_sim >= 0.99 && known { off } else { Reject::Artist });
    }
    // A slowed / remixed / live take under the plain title: only the length can tell.
    if !unnamed.is_empty() && (!known || diff > 2) {
        return Err(if known { off } else { Reject::Title });
    }
    // Another length is another recording (a radio edit, a live take, an extended mix). A
    // music video may run a little longer than the song (an intro, an outro).
    let dur_ok = match diff {
        _ if !known => title_sim >= 0.9 && lead_ok,
        0..=5 => true,
        6..=12 => title_sim >= 0.99 && lead_ok,
        13..=20 => title_sim >= 0.99 && lead_ok && !official,
        _ => false,
    };
    if !dur_ok {
        return Err(if known { off } else { Reject::Artist });
    }
    let score = title_sim * 1.0
        + if lead_ok { 0.6 } else if !other_script { 0.3 } else { 0.1 }
        + match diff {
            _ if !known => 0.0,
            0..=2 => 0.6,
            3..=5 => 0.4,
            6..=12 => 0.1,
            _ => 0.0,
        }
        + if official { 0.15 } else { 0.0 }
        + if same_name { 0.1 } else { 0.0 }
        - if unnamed.is_empty() { 0.0 } else { 0.5 };
    // Of two remixes only the one with the same name is sure.
    let sure = unnamed.is_empty() && (want_v.is_empty() || same_name);
    Ok(Score { score, exact: title_sim >= 0.99 && lead_ok && known && diff <= 2 && sure })
}

/// The best title match of any two readings, whoever the artists are.
fn same_title(want: &[Reading], got: &[Reading]) -> f64 {
    want.iter().flat_map(|w| got.iter().map(|g| w.title_sim(g))).fold(0.0, f64::max)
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

/// The closest refused result, for the "not found" reason: a same title and artist at
/// another length first, then a cover / remix, then another artist's upload.
pub fn near_miss(title: &str, artist: &str, duration: u64, results: &[Track]) -> Option<(Track, Reject)> {
    results
        .iter()
        .filter_map(|r| judge(title, artist, duration, r).err().map(|e| (r.clone(), e)))
        .filter(|(r, e)| match e {
            // A refusal by title is only near when the title is about the same.
            Reject::Title => false,
            Reject::Artist => same_title(&readings(title, artist), &readings(&r.title, &r.artist)) >= 0.99,
            _ => true,
        })
        .max_by_key(|(_, e)| e.rank())
}

/// "Not found" with the closest refused result, when there was one.
pub fn miss_reason(near: Option<&(Track, Reject)>) -> String {
    let Some((t, why)) = near else { return "No search result was the same song".into() };
    let who = if t.artist.trim().is_empty() { format!("“{}”", t.title) } else { format!("“{}” by {}", t.title, t.artist.trim()) };
    match why {
        Reject::Length(d) if *d > 0 => format!("Closest was {who}, {d} s longer (another version?)"),
        Reject::Length(d) => format!("Closest was {who}, {} s shorter (another version?)", -d),
        Reject::Variant(v) => format!("Only found other versions ({v}), e.g. {who}"),
        Reject::Artist => format!("Only found it by other artists, e.g. {who}"),
        Reject::Title => "No search result was the same song".into(),
    }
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

    fn ytm(title: &str, artist: &str, duration: u64) -> Track {
        src(t(title, artist, duration), "ytm")
    }

    #[test]
    fn titles_made_of_noise_words_keep_their_name() {
        // "Video Games" used to normalize to "" and could never match.
        assert_eq!(normalize("Video Games"), "video games");
        assert_eq!(normalize("Official"), "official");
        assert!(pick("Video Games", "Lana Del Rey", 281, &[ytm("Video Games", "Lana Del Rey", 281)]).is_some());
        assert!(pick("Video Games", "Lana Del Rey", 281, &[t("Lana Del Rey - Video Games (Official Music Video)", "LanaDelReyVEVO", 285)]).is_some());
        assert!(pick("Video Games", "Lana Del Rey", 281, &[t("Video Games (Slowed + Reverb)", "Lana Del Rey", 320)]).is_none());
    }

    #[test]
    fn with_in_a_title_is_not_a_featured_artist() {
        // "With Me" used to be cut off the result as "feat. Me".
        assert!(pick("Stay With Me", "Sam Smith", 172, &[t("Sam Smith - Stay With Me (Official Video)", "Sam Smith", 174)]).is_some());
        assert!(pick("With or Without You", "U2", 296, &[ytm("With or Without You", "U2", 296)]).is_some());
        // In brackets it still is one.
        assert!(pick("Under Pressure (with David Bowie)", "Queen", 248, &[ytm("Under Pressure", "Queen", 248)]).is_some());
        assert!(pick("Song feat. Someone", "Band", 200, &[t("Band - Song ft. Someone", "Band", 201)]).is_some());
    }

    #[test]
    fn spotify_release_descriptors() {
        assert_eq!(strip_descriptor("Bohemian Rhapsody - Remastered 2011"), "Bohemian Rhapsody");
        assert_eq!(strip_descriptor("Get Back - 2009 Remaster"), "Get Back");
        assert_eq!(strip_descriptor("Song - Radio Edit"), "Song");
        assert_eq!(strip_descriptor("Song - Single Version"), "Song");
        assert_eq!(strip_descriptor("Song - Live at Wembley Stadium"), "Song");
        assert_eq!(strip_descriptor("Let It Go - From \"Frozen\""), "Let It Go");
        assert_eq!(strip_descriptor("Song - Tiësto Remix"), "Song");
        assert_eq!(strip_descriptor("Song - 50th Anniversary Edition"), "Song");
        // Not descriptors: an "Artist - Song" upload keeps both halves.
        assert_eq!(strip_descriptor("Hozier - From Eden"), "Hozier - From Eden");
        assert_eq!(strip_descriptor("Oasis - Live Forever"), "Oasis - Live Forever");
        assert_eq!(strip_descriptor("The Beatles - Let It Be Remastered"), "The Beatles - Let It Be Remastered");
        assert_eq!(strip_descriptor("Song (Radio Edit)"), "Song (Radio Edit)");

        // "- 2011 Remaster" used to leave "song 2011" against a plain "Song" result (no match),
        // and a YouTube Music result titled the Spotify way lost its title to the "Artist - " split.
        assert!(pick("Song Two - 2011 Remaster", "Band", 200, &[ytm("Song Two", "Band", 200)]).is_some());
        assert!(pick("Get Back - Remastered 2009", "The Beatles", 191, &[ytm("Get Back - Remastered 2009", "The Beatles", 191)]).is_some());
        assert!(pick("Get Back", "The Beatles", 191, &[ytm("Get Back - Remastered 2009", "The Beatles", 191)]).is_some());
        assert!(pick("Bohemian Rhapsody - Remastered 2011", "Queen", 355, &[t("Queen - Bohemian Rhapsody (Official Video Remastered)", "Queen Official", 359)]).is_some());
        // A live take wanted may match the live upload; a studio song never matches it.
        assert!(pick("Song - Live at Wembley", "Band", 260, &[t("Song (Live at Wembley)", "Band", 261)]).is_some());
        assert!(pick("Song", "Band", 260, &[t("Song (Live at Wembley)", "Band", 261)]).is_none());
        assert_eq!(clean_query("Get Lucky (feat. Pharrell Williams) - Radio Edit"), "Get Lucky");
        assert_eq!(clean_query("[Untitled]"), "[Untitled]");
    }

    #[test]
    fn non_latin_titles_and_artists() {
        // Japanese / Korean / Greek letters used to be dropped, leaving nothing to compare.
        assert_eq!(normalize("夜に駆ける"), "夜に駆ける");
        assert!(pick("夜に駆ける", "YOASOBI", 261, &[ytm("夜に駆ける", "YOASOBI", 261)]).is_some());
        assert!(pick("봄날", "BTS", 274, &[ytm("봄날", "BTS", 274)]).is_some());
        assert!(pick("Σ' αγαπώ", "Άννα Βίσση", 230, &[ytm("Σ' αγαπώ", "Άννα Βίσση", 230)]).is_some());
        // "Artist Song" uploads without a dash.
        assert!(pick("夜に駆ける", "YOASOBI", 261, &[t("YOASOBI「夜に駆ける」 Official Music Video", "Ayase / YOASOBI", 262)]).is_some());
        // The artist in another script: only the same title at the same length.
        assert!(pick("Lemon", "米津玄師", 255, &[ytm("Lemon", "Kenshi Yonezu", 255)]).is_some());
        assert!(pick("Lemon", "米津玄師", 255, &[ytm("Lemon", "Kenshi Yonezu", 280)]).is_none());
        assert!(pick("Lemon", "米津玄師", 255, &[ytm("Lemonade", "Someone", 255)]).is_none());
        // Cyrillic still folds to Latin both ways.
        assert!(pick("Группа крови", "Кино", 286, &[t("Kino - Gruppa Krovi", "Kino", 287)]).is_some());
    }

    #[test]
    fn punctuation_quotes_and_emoji() {
        assert_eq!(normalize("Don't Stop Me Now"), normalize("Dont Stop Me Now"));
        assert!(pick("Don't Stop Me Now", "Queen", 209, &[ytm("Dont Stop Me Now", "Queen", 209)]).is_some());
        assert!(pick("Don’t Start Now", "Dua Lipa", 183, &[ytm("Don't Start Now", "Dua Lipa", 183)]).is_some());
        assert!(pick("Paper Planes", "M.I.A.", 204, &[ytm("Paper Planes", "MIA", 204)]).is_some());
        assert!(pick("🔥 Fire 🔥", "Band", 200, &[ytm("Fire", "Band", 200)]).is_some());
        assert_eq!(lead_artist("Daft Punk, Pharrell Williams"), "Daft Punk");
        assert_eq!(lead_artist_key("The Weeknd & Daft Punk"), "the weeknd");
    }

    #[test]
    fn videos_may_run_a_little_longer() {
        // An official video with a short intro: 15 s longer still matches...
        assert!(pick("Song", "Band", 200, &[t("Band - Song (Official Video)", "Band", 215)]).is_some());
        // ...but a YouTube Music song is the audio itself, so 15 s is another version.
        assert!(pick("Song", "Band", 200, &[ytm("Song", "Band", 215)]).is_none());
        assert!(pick("Song", "Band", 200, &[t("Band - Song (Official Video)", "Band", 240)]).is_none());
    }

    #[test]
    fn near_misses_say_why() {
        let list = vec![t("Song", "Band", 240), t("Song (Cover)", "Someone", 200), t("Song", "Someone Else", 200)];
        let n = near_miss("Song", "Band", 200, &list).unwrap();
        assert_eq!(n.1, Reject::Length(40));
        assert!(miss_reason(Some(&n)).contains("40 s longer"), "{}", miss_reason(Some(&n)));
        let n = near_miss("Song", "Band", 200, &list[1..]).unwrap();
        assert!(matches!(n.1, Reject::Variant(_)));
        let n = near_miss("Song", "Band", 200, &list[2..]).unwrap();
        assert_eq!(n.1, Reject::Artist);
        assert!(miss_reason(Some(&n)).contains("other artists"));
        assert!(near_miss("Song", "Band", 200, &[t("Something Else", "Band", 200)]).is_none());
        assert_eq!(miss_reason(None), "No search result was the same song");
    }
}
