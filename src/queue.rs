//! The queue model (app.js:2030-2222): a play context, a play order over it,
//! a position, and a user queue ("Play next" / "Add to queue") that plays
//! before the context goes on. Pure logic; AppState drives the engine.

use crate::model::{PlayerState, Repeat, TrackRow};

/// What should play after a "next".
#[derive(Debug, PartialEq)]
pub enum Advance {
    /// Play this song (the queue position has moved).
    Play(TrackRow),
    /// Repeat one: start the same song again.
    Again,
    /// End of the queue: stop (or let autoplay refill it).
    End,
}

/// One name for a song's uploads: artist and title without "(Official Video)" and the like.
fn song_of(t: &TrackRow) -> String {
    let title = &t.title[..t.title.find(['(', '[']).filter(|i| *i > 0).unwrap_or(t.title.len())];
    let artist = t.artist.strip_suffix(" - Topic").unwrap_or(&t.artist);
    format!("{}|{}", artist.trim(), title.trim()).to_lowercase()
}

impl PlayerState {
    fn rand(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Build the play order so that context index `start` plays first.
    pub fn build_order(&mut self, start: usize) {
        let n = self.queue.len();
        self.order = (0..n).collect();
        if n == 0 {
            self.queue_pos = 0;
            return;
        }
        let start = start.min(n - 1);
        if self.shuffle {
            for i in (1..n).rev() {
                let j = (self.rand() % (i as u64 + 1)) as usize;
                self.order.swap(i, j);
            }
            if let Some(at) = self.order.iter().position(|&x| x == start) {
                self.order.swap(0, at);
            }
            self.queue_pos = 0;
        } else {
            self.queue_pos = start;
        }
    }

    /// Start playing `tracks` from index `i` (`shuffle` overrides the state).
    pub fn play_list(&mut self, tracks: Vec<TrackRow>, i: usize, shuffle: Option<bool>) -> Option<TrackRow> {
        if let Some(s) = shuffle {
            self.shuffle = s;
        }
        self.queue = tracks;
        self.radio = None;
        self.build_order(i);
        let t = self.context_at(self.queue_pos)?;
        self.current = Some(t.clone());
        Some(t)
    }

    fn context_at(&self, pos: usize) -> Option<TrackRow> {
        self.order.get(pos).and_then(|&i| self.queue.get(i)).cloned()
    }

    /// The song "next" would play, without moving.
    pub fn peek_next(&self) -> Option<TrackRow> {
        if let Some(t) = self.user_queue.first() {
            return Some(t.clone());
        }
        if let Some(t) = self.context_at(self.queue_pos + 1) {
            return Some(t);
        }
        if self.repeat == Repeat::All {
            return self.context_at(0);
        }
        None
    }

    /// Move to the next song. `auto` = the current one ended by itself.
    pub fn advance(&mut self, auto: bool, blocked: impl Fn(&TrackRow) -> bool) -> Advance {
        if !auto && self.radio.is_some() {
            self.ease_off();
        }
        if auto && self.repeat == Repeat::One && self.current.is_some() {
            return Advance::Again;
        }
        while let Some(t) = (!self.user_queue.is_empty()).then(|| self.user_queue.remove(0)) {
            if !blocked(&t) {
                self.current = Some(t.clone());
                return Advance::Play(t);
            }
        }
        let n = self.order.len();
        let mut pos = self.queue_pos + 1;
        let mut wrapped = false;
        loop {
            if pos >= n {
                if self.repeat == Repeat::All && n > 0 && !wrapped {
                    wrapped = true;
                    if self.shuffle {
                        let cur = self.order.get(self.queue_pos).copied().unwrap_or(0);
                        self.build_order(cur);
                        // Reshuffled: start from the top, but not the song that just played.
                        pos = if n > 1 { 1 } else { 0 };
                    } else {
                        pos = 0;
                    }
                    continue;
                }
                return Advance::End;
            }
            match self.context_at(pos) {
                Some(t) if !blocked(&t) => {
                    self.queue_pos = pos;
                    self.current = Some(t.clone());
                    return Advance::Play(t);
                }
                _ => pos += 1,
            }
        }
    }

    /// A radio song skipped early: the rest of its artist's songs wait at the end of the radio
    /// (what the listener queued themselves stays put).
    fn ease_off(&mut self) {
        let early = self.position_now() < (self.duration_ms * 3 / 10).max(30_000);
        let Some(artist) = self.current.as_ref().filter(|_| early).map(|t| t.artist.to_lowercase()) else { return };
        let from = (self.queue_pos + 1).min(self.order.len());
        let queue = &self.queue;
        // false sorts first, and the sort is stable: both parts keep their order.
        self.order[from..].sort_by_key(|&i| queue.get(i).is_some_and(|t| t.artist.to_lowercase() == artist));
    }

    /// "Previous": restart when past 3 s or at the top, else step back.
    /// Returns the song to play, or None to just seek to 0.
    pub fn step_back(&mut self, position_ms: u64) -> Option<TrackRow> {
        if position_ms > 3000 || self.queue_pos == 0 {
            return None;
        }
        self.queue_pos -= 1;
        let t = self.context_at(self.queue_pos)?;
        self.current = Some(t.clone());
        Some(t)
    }

    /// Up to `n` upcoming songs: the user queue, then the context in order.
    pub fn upcoming(&self, n: usize) -> Vec<TrackRow> {
        let mut out: Vec<TrackRow> = self.user_queue.iter().take(n).cloned().collect();
        let mut pos = self.queue_pos + 1;
        while out.len() < n {
            match self.context_at(pos) {
                Some(t) => out.push(t),
                None => break,
            }
            pos += 1;
        }
        out
    }

    /// Number of songs after the current one.
    pub fn upcoming_len(&self) -> usize {
        self.user_queue.len() + self.order.len().saturating_sub(self.queue_pos + 1)
    }

    pub fn set_shuffle(&mut self, on: bool) {
        if self.shuffle == on {
            return;
        }
        self.shuffle = on;
        let cur = self.order.get(self.queue_pos).copied().unwrap_or(0);
        if self.queue.is_empty() {
            return;
        }
        if on {
            self.build_order(cur);
        } else {
            self.order = (0..self.queue.len()).collect();
            self.queue_pos = cur;
        }
    }

    pub fn add_to_queue(&mut self, t: TrackRow, next: bool) {
        if next {
            self.user_queue.insert(0, t);
        } else {
            self.user_queue.push(t);
        }
    }

    /// Remove upcoming item `ix` (an index into [`upcoming`](Self::upcoming)).
    pub fn remove_upcoming(&mut self, ix: usize) -> Option<TrackRow> {
        if ix < self.user_queue.len() {
            return Some(self.user_queue.remove(ix));
        }
        let at = self.queue_pos + 1 + (ix - self.user_queue.len());
        if at >= self.order.len() {
            return None;
        }
        let ci = self.order.remove(at);
        let t = self.queue.remove(ci);
        for o in &mut self.order {
            if *o > ci {
                *o -= 1;
            }
        }
        Some(t)
    }

    /// Move upcoming item `from` to position `to` (both indices into
    /// [`upcoming`](Self::upcoming)). A song dragged into the user-queue part
    /// joins the user queue; one dragged below it joins the play order.
    pub fn move_upcoming(&mut self, from: usize, to: usize) {
        let len = self.upcoming_len();
        if from >= len || to >= len || from == to {
            return;
        }
        let uq = self.user_queue.len();
        if from < uq && to < uq {
            let t = self.user_queue.remove(from);
            self.user_queue.insert(to, t);
            return;
        }
        if from >= uq && to >= uq {
            let a = self.queue_pos + 1 + (from - uq);
            let b = self.queue_pos + 1 + (to - uq);
            let ci = self.order.remove(a);
            self.order.insert(b, ci);
            return;
        }
        // Across the boundary: take it out, put it in on the other side.
        let Some(t) = self.remove_upcoming(from) else {
            return;
        };
        if to < uq || (from >= uq && to <= uq) {
            let at = to.min(self.user_queue.len());
            self.user_queue.insert(at, t);
        } else {
            let uq = self.user_queue.len();
            let ci = self.queue.len();
            self.queue.push(t);
            let at = (self.queue_pos + 1 + (to - uq)).min(self.order.len());
            self.order.insert(at, ci);
        }
    }

    /// Append songs to the context (radio / autoplay refill).
    /// Radio from the song that is playing: it keeps playing (no restart) and
    /// `more` becomes what follows it. The user queue is kept.
    pub fn radio_from_current(&mut self, more: Vec<TrackRow>) -> bool {
        let Some(cur) = self.current.clone() else { return false };
        self.shuffle = false;
        self.queue = vec![cur];
        self.radio = None;
        self.order = vec![0];
        self.queue_pos = 0;
        self.extend_context(more);
        true
    }

    pub fn extend_context(&mut self, more: Vec<TrackRow>) {
        let mut songs: std::collections::HashSet<String> = self.queue.iter().map(song_of).collect();
        for t in more {
            // Another upload of a song that is already here is a repeat too.
            if self.queue.iter().any(|q| q.key == t.key) || !songs.insert(song_of(&t)) {
                continue;
            }
            self.order.push(self.queue.len());
            self.queue.push(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(i: usize) -> TrackRow {
        TrackRow {
            key: format!("t{i}"),
            title: format!("Song {i}"),
            artist: "A".into(),
            duration_ms: 180_000,
            ..Default::default()
        }
    }

    fn list(n: usize) -> Vec<TrackRow> {
        (0..n).map(t).collect()
    }

    fn none(_: &TrackRow) -> bool {
        false
    }

    #[test]
    fn radio_from_current_keeps_the_song() {
        let mut p = PlayerState::default();
        p.play_list(list(3), 1, Some(true));
        assert!(p.radio_from_current(vec![t(1), t(7), t(8)]));
        assert_eq!(p.current.as_ref().unwrap().key, "t1");
        assert_eq!(p.peek_next().unwrap().key, "t7");
        assert_eq!(p.queue.len(), 3);
    }

    #[test]
    fn plays_in_order_and_ends() {
        let mut p = PlayerState::default();
        assert_eq!(p.play_list(list(3), 1, Some(false)).unwrap().key, "t1");
        assert_eq!(p.advance(false, none), Advance::Play(t(2)));
        assert_eq!(p.advance(false, none), Advance::End);
    }

    #[test]
    fn repeat_all_wraps_and_one_repeats() {
        let mut p = PlayerState::default();
        p.play_list(list(2), 1, Some(false));
        p.repeat = Repeat::All;
        assert_eq!(p.advance(false, none), Advance::Play(t(0)));
        p.repeat = Repeat::One;
        assert_eq!(p.advance(true, none), Advance::Again);
        // A manual next still moves on.
        assert_eq!(p.advance(false, none), Advance::Play(t(1)));
    }

    #[test]
    fn user_queue_plays_first_and_upcoming_lists_it() {
        let mut p = PlayerState::default();
        p.play_list(list(4), 0, Some(false));
        p.add_to_queue(t(9), false);
        p.add_to_queue(t(8), true);
        let up: Vec<_> = p.upcoming(10).into_iter().map(|t| t.key).collect();
        assert_eq!(up, ["t8", "t9", "t1", "t2", "t3"]);
        assert_eq!(p.peek_next().unwrap().key, "t8");
        assert_eq!(p.advance(false, none), Advance::Play(t(8)));
        assert_eq!(p.advance(false, none), Advance::Play(t(9)));
        assert_eq!(p.advance(false, none), Advance::Play(t(1)));
    }

    #[test]
    fn shuffle_starts_with_the_chosen_song_and_covers_all() {
        let mut p = PlayerState::default();
        p.play_list(list(20), 7, Some(true));
        assert_eq!(p.current.as_ref().unwrap().key, "t7");
        let mut seen = vec![p.order[0]];
        while let Advance::Play(_) = p.advance(false, none) {
            seen.push(p.order[p.queue_pos]);
        }
        seen.sort();
        assert_eq!(seen, (0..20).collect::<Vec<_>>());
        // Turning shuffle off keeps the current song and goes on in list order.
        p.set_shuffle(false);
        let cur = p.current.clone().unwrap();
        assert_eq!(p.queue[p.order[p.queue_pos]].key, cur.key);
    }

    #[test]
    fn blocked_songs_are_skipped() {
        let mut p = PlayerState::default();
        p.play_list(list(4), 0, Some(false));
        let r = p.advance(false, |t| t.key == "t1" || t.key == "t2");
        assert_eq!(r, Advance::Play(t(3)));
    }

    #[test]
    fn previous_restarts_after_three_seconds() {
        let mut p = PlayerState::default();
        p.play_list(list(3), 2, Some(false));
        assert_eq!(p.step_back(5000), None);
        assert_eq!(p.step_back(1000).unwrap().key, "t1");
        p.queue_pos = 0;
        assert_eq!(p.step_back(1000), None);
    }

    #[test]
    fn reorder_and_remove_upcoming() {
        let mut p = PlayerState::default();
        p.play_list(list(5), 0, Some(false));
        p.add_to_queue(t(9), false);
        // upcoming: t9 | t1 t2 t3 t4
        p.move_upcoming(4, 1); // t4 before t1
        let up: Vec<_> = p.upcoming(10).into_iter().map(|t| t.key).collect();
        assert_eq!(up, ["t9", "t4", "t1", "t2", "t3"]);
        p.move_upcoming(2, 0); // t1 into the user queue, first
        let up: Vec<_> = p.upcoming(10).into_iter().map(|t| t.key).collect();
        assert_eq!(up, ["t1", "t9", "t4", "t2", "t3"]);
        assert_eq!(p.remove_upcoming(3).unwrap().key, "t2");
        let up: Vec<_> = p.upcoming(10).into_iter().map(|t| t.key).collect();
        assert_eq!(up, ["t1", "t9", "t4", "t3"]);
        assert_eq!(p.upcoming_len(), 4);
        // The current song is unaffected.
        assert_eq!(p.queue[p.order[p.queue_pos]].key, "t0");
    }

    #[test]
    fn an_early_radio_skip_puts_the_artist_last() {
        let by = |i: usize, artist: &str| TrackRow { artist: artist.into(), ..t(i) };
        let mut p = PlayerState::default();
        p.play_list(vec![by(0, "X"), by(1, "X"), by(2, "Y"), by(3, "x"), by(4, "Z")], 0, Some(false));
        let keys = |p: &PlayerState| p.upcoming(9).into_iter().map(|t| t.key).collect::<Vec<_>>();
        // A playlist keeps its order.
        let mut plain = p.clone();
        plain.advance(false, none);
        assert_eq!(keys(&plain), ["t2", "t3", "t4"]);
        p.radio = Some("My Wave".into());
        let mut heard = p.clone();
        heard.duration_ms = 180_000;
        heard.position_ms = 170_000;
        heard.advance(false, none);
        assert_eq!(keys(&heard), ["t2", "t3", "t4"], "skipped near its end: heard");
        p.duration_ms = 180_000;
        assert_eq!(p.advance(false, none), Advance::Play(by(2, "Y")));
        assert_eq!(keys(&p), ["t4", "t1", "t3"]);
    }

    #[test]
    fn extend_skips_other_uploads() {
        let mut p = PlayerState::default();
        p.play_list(list(2), 0, Some(false));
        let twin = TrackRow { key: "yt:x".into(), title: "Song 1 (Official Video)".into(), artist: "A - Topic".into(), ..t(9) };
        p.extend_context(vec![twin, t(5)]);
        assert_eq!(p.upcoming_len(), 2);
    }

    #[test]
    fn extend_skips_duplicates() {
        let mut p = PlayerState::default();
        p.play_list(list(2), 0, Some(false));
        p.extend_context(vec![t(1), t(5)]);
        assert_eq!(p.queue.len(), 3);
        assert_eq!(p.upcoming_len(), 2);
    }
}
