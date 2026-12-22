//! What a playback error means: whether another try can help, and what to tell the user.

use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Trouble {
    /// No connection (or the service can't be reached).
    Offline,
    /// The file on disk is gone.
    FileGone,
    /// Neither SoundCloud nor YouTube has the song.
    NoMatch,
    /// SoundCloud doesn't hand it out, and YouTube doesn't have it.
    Refused,
    /// YouTube wants to know the listener's age.
    Age,
    /// YouTube asks for a sign-in to prove there is a person.
    SignInCheck,
    /// A format or protection noxx can't play.
    Format,
    /// An expired link, a server hiccup, a slow start …
    Other,
}

/// Sorts an error message of the core, yt-dlp or the engine.
pub(super) fn of(message: &str) -> Trouble {
    let m = message.to_lowercase().replace('’', "'");
    let has = |list: &[&str]| list.iter().any(|s| m.contains(s));
    if has(&["confirm your age", "age-restricted", "age restricted"]) {
        Trouble::Age
    } else if has(&["not a bot", "login_required"]) {
        Trouble::SignInCheck
    } else if has(&["isn't there any more"]) {
        Trouble::FileGone
    } else if has(&[
        "error sending request",
        "the network keeps failing",
        "could not reach",
        "unable to download api page",
        "failed to resolve",
        "dns error",
    ]) {
        Trouble::Offline
    } else if has(&["no youtube match either"]) {
        Trouble::Refused
    } else if m.starts_with("couldn't find") || m.starts_with("don't know how to play") {
        Trouble::NoMatch
    } else if has(&["opus", "encrypted", "unsupported or unreadable", "unsupported codec", "unsupported audio codec", "the file is damaged"]) {
        Trouble::Format
    } else {
        Trouble::Other
    }
}

impl Trouble {
    /// How long to wait before each retry with a fresh link; empty when none can help.
    pub(super) fn waits(self) -> &'static [Duration] {
        const NOW: Duration = Duration::ZERO;
        const SOON: Duration = Duration::from_secs(1);
        const LATER: Duration = Duration::from_secs(3);
        match self {
            // The usual case is an expired link: a new one works right away.
            Trouble::Other => &[NOW, LATER],
            Trouble::Offline => &[SOON, LATER],
            // A damaged download or cached file: the stream may still play.
            Trouble::Format => &[NOW],
            Trouble::FileGone | Trouble::NoMatch | Trouble::Refused | Trouble::Age | Trouble::SignInCheck => &[],
        }
    }

    pub(super) fn text(self, message: &str) -> String {
        match self {
            Trouble::Offline => "Can't connect. Check your internet, then press play".into(),
            Trouble::FileGone => "This file isn't there any more".into(),
            Trouble::NoMatch => "Couldn't find this song on SoundCloud or YouTube".into(),
            Trouble::Refused => "SoundCloud doesn't let noxx play this song, and it isn't on YouTube".into(),
            Trouble::Age => "YouTube has an age limit on this song, so noxx can't play it".into(),
            Trouble::SignInCheck => "YouTube is asking for a sign-in right now. Try again later".into(),
            Trouble::Format => "noxx can't play this audio format".into(),
            Trouble::Other => format!("Couldn't play this song: {}", short(message)),
        }
    }
}

/// The message without links (they are long, and hold private tokens), one line.
fn short(message: &str) -> String {
    let words: Vec<&str> = message.split_whitespace().filter(|w| !w.contains("://")).collect();
    let line = words.join(" ");
    if line.chars().count() > 140 { format!("{}…", line.chars().take(140).collect::<String>().trim_end()) } else { line }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_told_apart() {
        for (m, want) in [
            ("www.youtube.com: error sending request for url (https://x/y)", Trouble::Offline),
            ("the network keeps failing", Trouble::Offline),
            ("Could not reach soundcloud.com: timeout", Trouble::Offline),
            ("ANDROID_VR: LOGIN_REQUIRED: Sign in to confirm you’re not a bot; yt-dlp: yt-dlp exited with exit code: 1", Trouble::SignInCheck),
            ("ANDROID_VR: LOGIN_REQUIRED: Sign in to confirm your age; yt-dlp: ERROR", Trouble::Age),
            ("Couldn't find “Song” to play", Trouble::NoMatch),
            ("No playable stream for this track. (no YouTube match either)", Trouble::Refused),
            ("The file isn't there any more: C:/x.mp3", Trouble::FileGone),
            ("unsupported or unreadable audio: end of stream", Trouble::Format),
            ("no stream after 15 s", Trouble::Other),
            ("upstream answered 403", Trouble::Other),
        ] {
            assert_eq!(of(m), want, "{m}");
        }
    }

    #[test]
    fn retries_only_where_they_help() {
        for t in [Trouble::NoMatch, Trouble::Refused, Trouble::Age, Trouble::SignInCheck, Trouble::FileGone] {
            assert!(t.waits().is_empty(), "{t:?}");
        }
        for t in [Trouble::Other, Trouble::Offline] {
            assert_eq!(t.waits().len(), super::super::RETRIES as usize);
            assert!(t.waits()[1] > t.waits()[0], "{t:?} backs off");
        }
    }

    #[test]
    fn links_never_reach_the_user() {
        let t = Trouble::Other.text("segment failed for url (https://cdn.example/a?ip=203.0.113.7&sig=abc) twice");
        assert!(!t.contains("203.0.113.7") && t.ends_with("twice"), "{t}");
        assert!(Trouble::Other.text(&"é".repeat(500)).chars().count() < 200);
    }
}
