//! Hearts that still have to reach SoundCloud (`soundcloud-pending-likes.json`).
//!
//! Every like / unlike of a SoundCloud song goes through here, so none is lost when the login,
//! the network or SoundCloud doesn't cooperate, or when noxx is closed. Per song only the last
//! wish counts: unliking a song whose like was never sent just drops the like.
//!
//! SoundCloud's bot check can refuse noxx's likes. noxx doesn't fight it: everything pauses,
//! for longer each time, and signing in again lifts the pause.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::soundcloud::{now_secs, write_json, LikeFail, Track};

const FILE: &str = "soundcloud-pending-likes.json";
const MAX_ITEMS: usize = 500;
/// Tries that fail for a passing reason before a like waits for the next sign-in.
const MAX_TRIES: u32 = 12;
/// Older wishes are dropped (secs).
const MAX_AGE: u64 = 60 * 24 * 3600;
/// Pauses after a bot check (secs).
const PAUSES: [u64; 3] = [3600, 6 * 3600, 24 * 3600];
/// Waits after a passing failure of one song (secs).
const RETRIES: [u64; 6] = [30, 120, 600, 1800, 3600, 6 * 3600];
/// SoundCloud's list of likes can lag behind a like that was just sent.
const LAG: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Item {
    id: String,
    on: bool,
    /// The SoundCloud account the heart was meant for ("" = the one signed in, id unknown).
    user: String,
    at: u64,
    #[serde(default)]
    tries: u32,
    #[serde(default)]
    next: u64,
    /// A try may have arrived without noxx hearing back.
    #[serde(default)]
    maybe: bool,
    /// SoundCloud said no to this song.
    #[serde(default)]
    refused: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    items: Vec<Item>,
    #[serde(default)]
    paused_until: u64,
    #[serde(default)]
    pauses: u32,
}

#[derive(Default)]
struct Inner {
    saved: Saved,
    in_flight: Option<(String, bool)>,
    /// What was sent lately, for a likes list that doesn't show it yet.
    sent: HashMap<String, (bool, Instant)>,
}

pub(crate) struct Outbox {
    path: PathBuf,
    inner: StdMutex<Inner>,
}

/// How the likes that aren't on SoundCloud stand.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LikesWaiting {
    /// Hearts (likes and unlikes) not on SoundCloud yet.
    pub count: usize,
    /// SoundCloud's bot check refuses noxx's likes for now.
    pub blocked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tell {
    Nothing,
    /// The first refusal by the bot check.
    Blocked,
    /// SoundCloud said no to this one.
    Refused,
}

impl Outbox {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(FILE);
        let mut saved: Saved = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let now = now_secs();
        saved.items.retain(|i| i.at + MAX_AGE > now);
        Self { path, inner: StdMutex::new(Inner { saved, ..Default::default() }) }
    }

    fn save(&self, g: &Inner) {
        write_json(&self.path, &g.saved);
    }

    /// The user wants `id` liked / unliked on SoundCloud. `there`: it is liked there as far as
    /// noxx knows. Returns true when that needs nothing sent (a wish that was still waiting is
    /// taken back), i.e. SoundCloud already has it as wanted.
    pub fn want(&self, user: &str, id: &str, on: bool, there: bool) -> bool {
        let mut g = self.inner.lock().unwrap();
        let flying = g.in_flight.as_ref().is_some_and(|(x, _)| x == id);
        let old = g.saved.items.iter().position(|i| i.id == id).map(|p| g.saved.items.remove(p));
        let done = !flying
            && match &old {
                // The opposite was never sent: SoundCloud still has it the way it is wanted now.
                Some(o) if o.on != on => !o.maybe,
                Some(_) => false,
                None => there == on,
            };
        if !done {
            let maybe = old.is_some_and(|o| o.maybe);
            g.saved.items.push(Item { id: id.into(), on, user: user.into(), at: now_secs(), tries: 0, next: 0, maybe, refused: false });
            if g.saved.items.len() > MAX_ITEMS {
                g.saved.items.remove(0);
            }
        }
        self.save(&g);
        done
    }

    fn mine(i: &Item, user: &str) -> bool {
        i.user.is_empty() || i.user == user
    }

    /// The next one to send for `user`, marked as on its way.
    pub fn next(&self, user: &str) -> Option<(String, bool)> {
        let mut g = self.inner.lock().unwrap();
        let now = now_secs();
        if g.saved.paused_until > now {
            return None;
        }
        let i = g.saved.items.iter().find(|i| Self::mine(i, user) && !i.refused && i.tries < MAX_TRIES && i.next <= now)?;
        let out = (i.id.clone(), i.on);
        g.in_flight = Some(out.clone());
        Some(out)
    }

    pub fn done(&self, id: &str, on: bool) {
        let mut g = self.inner.lock().unwrap();
        g.in_flight = None;
        g.saved.items.retain(|i| !(i.id == id && i.on == on));
        g.saved.pauses = 0;
        g.sent.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(3600));
        g.sent.insert(id.to_string(), (on, Instant::now()));
        self.save(&g);
    }

    pub fn failed(&self, id: &str, on: bool, why: &LikeFail) -> Tell {
        let mut g = self.inner.lock().unwrap();
        g.in_flight = None;
        let now = now_secs();
        let mut tell = Tell::Nothing;
        if *why == LikeFail::BotCheck {
            let n = g.saved.pauses;
            g.saved.paused_until = now + PAUSES[(n as usize).min(PAUSES.len() - 1)];
            g.saved.pauses = n + 1;
            if n == 0 {
                tell = Tell::Blocked;
            }
        }
        // Changed its mind meanwhile: the newer wish stands on its own.
        if let Some(i) = g.saved.items.iter_mut().find(|i| i.id == id && i.on == on) {
            match why {
                LikeFail::Later { maybe, .. } => {
                    i.next = now + RETRIES[(i.tries as usize).min(RETRIES.len() - 1)];
                    i.tries += 1;
                    i.maybe |= *maybe;
                }
                LikeFail::Refused(_) => {
                    i.refused = true;
                    tell = Tell::Refused;
                }
                LikeFail::BotCheck | LikeFail::Login => {}
            }
        } else if let (LikeFail::Later { maybe: true, .. }, Some(i)) = (why, g.saved.items.iter_mut().find(|i| i.id == id)) {
            i.maybe = true;
        }
        self.save(&g);
        tell
    }

    /// Signed in again: everything of that account gets a fresh start.
    pub fn restart(&self, user: &str) {
        let mut g = self.inner.lock().unwrap();
        g.saved.paused_until = 0;
        g.saved.pauses = 0;
        for i in g.saved.items.iter_mut().filter(|i| Self::mine(i, user)) {
            (i.tries, i.next, i.refused) = (0, 0, false);
        }
        self.save(&g);
    }

    pub fn waiting(&self, user: &str) -> LikesWaiting {
        let g = self.inner.lock().unwrap();
        LikesWaiting { count: g.saved.items.iter().filter(|i| Self::mine(i, user)).count(), blocked: g.saved.pauses > 0 }
    }

    /// Fits a likes list read from SoundCloud (reading began at `since`) to what noxx sent or
    /// still has to send: unliked songs don't come back, and a like that arrived some other way
    /// no longer waits. Returns likes sent so recently that the list may not show them yet.
    pub fn fit(&self, user: &str, liked: &mut Vec<(Track, i64)>, since: Instant) -> Vec<String> {
        let mut g = self.inner.lock().unwrap();
        let there: std::collections::HashSet<String> = liked.iter().map(|(t, _)| t.id.clone()).collect();
        let before = g.saved.items.len();
        g.saved.items.retain(|i| !(Self::mine(i, user) && i.on && there.contains(&i.id)));
        if g.saved.items.len() != before {
            self.save(&g);
        }
        let recent = |on: bool| {
            let sent = g.sent.iter().filter(move |(_, (o, at))| *o == on && *at + LAG > since);
            sent.map(|(id, _)| id.clone()).collect::<Vec<_>>()
        };
        let mut gone = recent(false);
        gone.extend(g.saved.items.iter().filter(|i| Self::mine(i, user) && !i.on).map(|i| i.id.clone()));
        // A wish made after the last send wins over it.
        gone.retain(|id| !g.saved.items.iter().any(|i| i.on && i.id == *id));
        liked.retain(|(t, _)| !gone.contains(&t.id));
        recent(true).into_iter().filter(|id| !there.contains(id) && !gone.contains(id)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::Tmp;

    fn track(id: &str) -> (Track, i64) {
        (serde_json::from_value(serde_json::json!({ "id": id, "title": id, "artist": "a", "duration": 1, "artwork": "", "url": "" })).unwrap(), 0)
    }

    fn ids(l: &[(Track, i64)]) -> Vec<&str> {
        l.iter().map(|(t, _)| t.id.as_str()).collect()
    }

    fn later(maybe: bool) -> LikeFail {
        LikeFail::Later { text: String::new(), maybe }
    }

    #[test]
    fn hearts_survive_a_restart_and_only_the_last_wish_counts() {
        let d = Tmp::new("ob-keep");
        let o = Outbox::load(&d.0);
        assert!(!o.want("1", "5", true, false));
        assert!(!o.want("1", "6", true, false));
        // Never sent: unliking takes the like back and nothing goes out.
        assert!(o.want("1", "5", false, false));
        let o = Outbox::load(&d.0);
        assert_eq!(o.waiting("1"), LikesWaiting { count: 1, blocked: false });
        assert_eq!(o.next("1"), Some(("6".into(), true)));
        o.done("6", true);
        assert_eq!(o.next("1"), None);
        assert_eq!(Outbox::load(&d.0).waiting("1").count, 0);
    }

    #[test]
    fn unliking_while_the_like_is_on_its_way_is_sent_after_it() {
        let d = Tmp::new("ob-race");
        let o = Outbox::load(&d.0);
        o.want("1", "5", true, false);
        let (id, on) = o.next("1").unwrap();
        assert!(!o.want("1", "5", false, false));
        o.done(&id, on);
        assert_eq!(o.next("1"), Some(("5".into(), false)));
        // Same when noxx never heard whether the like arrived.
        o.done("5", false);
        o.want("1", "7", true, false);
        o.next("1").unwrap();
        o.failed("7", true, &later(true));
        assert!(!o.want("1", "7", false, false));
        assert_eq!(o.next("1"), Some(("7".into(), false)));
    }

    #[test]
    fn a_bot_check_pauses_everything_until_the_next_sign_in() {
        let d = Tmp::new("ob-bot");
        let o = Outbox::load(&d.0);
        o.want("1", "5", true, false);
        o.want("1", "6", true, false);
        let (id, on) = o.next("1").unwrap();
        assert_eq!(o.failed(&id, on, &LikeFail::BotCheck), Tell::Blocked);
        assert_eq!(o.next("1"), None);
        let o = Outbox::load(&d.0);
        assert_eq!((o.next("1"), o.waiting("1")), (None, LikesWaiting { count: 2, blocked: true }));
        // The pause ran out and it is still refused: no second message, a longer pause.
        o.inner.lock().unwrap().saved.paused_until = 0;
        o.next("1").unwrap();
        assert_eq!(o.failed("5", true, &LikeFail::BotCheck), Tell::Nothing);
        assert!(o.inner.lock().unwrap().saved.paused_until > now_secs() + 5 * 3600);
        o.restart("1");
        assert!(o.next("1").is_some());
    }

    #[test]
    fn passing_trouble_waits_and_a_refusal_ends_it() {
        let d = Tmp::new("ob-retry");
        let o = Outbox::load(&d.0);
        o.want("1", "5", true, false);
        for _ in 0..MAX_TRIES {
            o.next("1").unwrap();
            assert_eq!(o.failed("5", true, &later(false)), Tell::Nothing);
            assert_eq!(o.next("1"), None, "not right away");
            o.inner.lock().unwrap().saved.items[0].next = 0;
        }
        assert_eq!(o.next("1"), None);
        assert_eq!(o.waiting("1").count, 1, "still shown as not on SoundCloud");
        o.want("1", "6", true, false);
        o.next("1").unwrap();
        assert_eq!(o.failed("6", true, &LikeFail::Refused(404)), Tell::Refused);
        assert_eq!(o.next("1"), None);
        // Only for the account they were made on.
        o.restart("2");
        assert_eq!((o.next("2"), o.waiting("2").count), (None, 0));
        o.restart("1");
        assert!(o.next("1").is_some());
    }

    #[test]
    fn a_likes_sync_respects_what_waits() {
        let d = Tmp::new("ob-fit");
        let o = Outbox::load(&d.0);
        o.want("1", "1", false, true); // unliked here, not sent yet
        o.want("1", "2", true, false); // liked on soundcloud.com by the user meanwhile
        o.want("1", "3", true, false);
        o.next("1").unwrap();
        o.done("3", true); // just sent; the list is older
        let mut liked = vec![track("1"), track("2"), track("9")];
        let fresh = o.fit("1", &mut liked, Instant::now());
        assert_eq!((ids(&liked), fresh), (vec!["2", "9"], vec!["3".to_string()]));
        assert_eq!(o.waiting("1").count, 1);
        let lib_dir = d.0.join("lib");
        let mut lib = crate::library::Library::load(&lib_dir);
        lib.toggle_favorite(track("3").0);
        lib.mark_synced_like("3", true);
        lib.apply_likes_with(liked, &["3".into()]);
        assert!(lib.is_favorite("3") && lib.is_synced_like("3"));
        // Later a list without it means it was unliked on SoundCloud.
        lib.apply_likes_with(vec![track("9")], &[]);
        assert!(!lib.is_favorite("3"));
    }

    #[test]
    fn it_never_grows_without_end() {
        let d = Tmp::new("ob-cap");
        let o = Outbox::load(&d.0);
        for i in 0..MAX_ITEMS + 5 {
            o.want("1", &i.to_string(), true, false);
        }
        assert_eq!(o.waiting("1").count, MAX_ITEMS);
    }
}
