//! Songs that are slipped in between those of a list, which itself stays as it is. A guest only knows how many songs
//! of the list still come before it, so neither shuffle nor a song that is moved loses it.
use super::*;

/// What the listener should know of the guests, besides those that are seen in the queue.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuestState {
    /// The song that plays is one.
    pub plays: bool,
    /// How many songs of the list played since the last one, with the one that plays.
    pub since: usize,
}
/// What can be done with them.
#[derive(Clone)]
pub enum Guest {
    /// These songs come, each behind the song of the list that has that address. `revision` is the list they are for.
    Come { revision: u64, songs: Vec<(String, Track)> },
    /// All that did not play yet go.
    Leave,
    /// One goes, and `TakeBack` puts it where it was.
    ThrowOut(String),
    TakeBack,
    /// Shuffle with songs that fit the list. That they come is the work of whoever asks for it.
    Smart(bool),
    /// Songs that are passed over in the continuation, among the guests and in the list with that address.
    PassOver { songs: Arc<HashSet<String>>, list: Option<String> },
}

#[derive(Clone, Default)]
pub(super) struct Guests {
    /// How many songs of the list come before each of them, in the order they are played in.
    waiting: Vec<(usize, Track)>,
    /// The song beside the list that plays is one of them.
    pub now: bool,
    pub since: usize,
    thrown: Option<(usize, Track)>,
}
impl Guests {
    /// Another list begins, or its songs are in another order.
    pub fn leave(&mut self) {
        self.waiting.clear();
        self.thrown = None
    }
    pub fn begin(&mut self) {
        *self = Self { since: 1, ..Default::default() }
    }
    /// The next song of the list has its turn.
    pub fn turn(&mut self) {
        self.now = false;
        self.since += 1;
        self.skip(0)
    }
    /// The song of the list has its turn that has so many others before it.
    fn skip(&mut self, songs: usize) {
        self.waiting.retain(|g| songs == 0 || g.0 > songs);
        for g in self.waiting.iter_mut().chain(&mut self.thrown) {
            g.0 = g.0.saturating_sub(songs + 1)
        }
    }
    fn put(&mut self, before: usize, t: Track) {
        let at = self.waiting.partition_point(|g| g.0 <= before);
        self.waiting.insert(at, (before, t))
    }
}

impl QueueModel {
    pub(super) fn guest_state(&self) -> GuestState {
        GuestState { plays: self.guests.now && self.aside.is_some(), since: self.guests.since }
    }
    /// Whether the listener does not want to hear this song of the continuation, or this guest.
    pub(super) fn is_out(&self, t: &Track) -> bool {
        self.passed_over.contains(&t.uri)
    }
    fn may_come(&self, t: &Track) -> bool {
        t.is_playable() && !self.is_blocked(t) && !self.is_out(t) && !self.rules.leave(t)
    }
    fn counts(&self, t: &Track) -> bool {
        self.has_turn(t) && !(self.skip_dj_speech && t.narration.is_some())
    }
    /// The songs of the list that are left of this round, with the guests between them.
    pub(super) fn round(&self) -> impl Iterator<Item = (UpcomingSource, &Track)> + '_ {
        let mut guests = self.guests.waiting.iter().enumerate().peekable();
        let mut list = self.rest_of_round().map(|i| (i, &self.context_tracks[i])).filter(|(_, t)| !self.left_out.contains(&t.uri));
        let mut before = 0;
        std::iter::from_fn(move || {
            while let Some((n, (_, t))) = guests.next_if(|(_, g)| g.0 <= before) {
                if self.may_come(t) {
                    return Some((UpcomingSource::Guest(n), t));
                }
            }
            let (i, t) = list.next()?;
            before += self.counts(t) as usize;
            Some((UpcomingSource::Context(i), t))
        })
    }
    /// The guest whose turn it is.
    pub(super) fn guest_due(&self) -> Option<&Track> {
        self.guests.waiting.iter().take_while(|g| g.0 == 0).map(|g| &g.1).find(|t| self.may_come(t))
    }
    pub(super) fn next_guest(&mut self) -> Option<Track> {
        self.guest_due()?;
        while self.guests.waiting.first().is_some_and(|g| g.0 == 0) {
            let t = self.guests.waiting.remove(0).1;
            if self.may_come(&t) {
                return Some(self.host(t));
            }
        }
        None
    }
    fn host(&mut self, t: Track) -> Track {
        self.seen_uris.insert(t.uri.clone());
        (self.guests.now, self.guests.since) = (true, 0);
        self.aside = Some(t.clone());
        t
    }
    /// A song of the list is chosen that may be further on. The guests before it are passed as well.
    pub(super) fn guests_on(&mut self, idx: usize) {
        self.guests.now = false;
        self.guests.since += 1;
        let before = self.rest_of_round().take_while(|i| *i != idx).filter(|i| self.counts(&self.context_tracks[*i])).count();
        if self.rest_of_round().any(|i| i == idx) {
            self.guests.skip(before)
        } else {
            self.guests.leave()
        }
    }
    /// The song of the list before this one is played again.
    pub(super) fn guests_back(&mut self) {
        for g in self.guests.waiting.iter_mut().chain(&mut self.guests.thrown) {
            g.0 += 1
        }
    }
    /// Plays a guest, and goes on behind it.
    pub(super) fn select_guest(&mut self, n: usize) -> Option<Track> {
        if n >= self.guests.waiting.len() {
            return None;
        }
        let (before, t) = self.guests.waiting.drain(..=n).next_back()?;
        // The songs before it are passed because the listener wants this one.
        let whys = std::mem::take(&mut self.whys);
        for _ in 0..before {
            self.next_of_context(false);
        }
        self.whys = whys;
        self.autoplay_current = None;
        Some(self.host(t))
    }
    /// Moves a song of the list or a guest while there are guests between the songs. `items` is what is shown.
    /// Returns which song of the list takes the place of which other one, if that is a part of it.
    pub(super) fn move_guests(&mut self, items: &[UpcomingItem], from: usize, to: usize) -> Option<(usize, usize)> {
        use UpcomingSource::{Context, Guest};
        let list = |all: &[UpcomingSource]| all.iter().filter_map(|s| if let Context(i) = s { Some(*i) } else { None }).collect::<Vec<_>>();
        let mut order: Vec<UpcomingSource> = items.iter().map(|i| i.source).collect();
        let old = list(&order);
        let one = order.remove(from);
        order.insert(to, one);
        let mut before = 0;
        let mut places = Vec::new();
        for source in &order {
            match source {
                Guest(n) => places.push((*n, before)),
                Context(i) => before += self.context_tracks.get(*i).is_some_and(|t| self.counts(t)) as usize,
                _ => (),
            }
        }
        for (n, before) in &places {
            self.guests.waiting[*n].0 = *before
        }
        // Two that follow each other can have changed places without a song between them.
        let rank = |n: usize| places.iter().position(|p| p.0 == n).unwrap_or(usize::MAX);
        let mut all: Vec<_> = std::mem::take(&mut self.guests.waiting).into_iter().enumerate().collect();
        all.sort_by_key(|(n, g)| (g.0, rank(*n)));
        self.guests.waiting = all.into_iter().map(|a| a.1).collect();
        let Context(i) = one else { return None };
        let at = list(&order).iter().position(|x| *x == i)?;
        old.get(at).filter(|j| **j != i).map(|j| (i, *j))
    }
    /// Makes room for `many` songs that are put behind `items[at]`, where the guests after them go on. Returns the
    /// song of the list that they come after.
    pub(super) fn guests_make_room(&mut self, items: &[UpcomingItem], at: usize, many: usize) -> usize {
        use UpcomingSource::{Context, Guest};
        let last = items[..=at].iter().rev().find_map(|i| if let Context(i) = i.source { Some(i) } else { None }).unwrap_or(self.context_index);
        let passed = if last == self.context_index { 0 } else {
            // One of a list that starts over is behind all guests.
            let Some(n) = self.rest_of_round().position(|i| i == last) else { return last };
            n + 1
        };
        let before = self.rest_of_round().take(passed).filter(|i| self.counts(&self.context_tracks[*i])).count();
        let stays = match items[at].source {
            Guest(n) => n + 1,
            _ => self.guests.waiting.partition_point(|g| g.0 < before),
        };
        for g in self.guests.waiting.iter_mut().skip(stays) {
            g.0 += many
        }
        last
    }
    /// Returns whether any of them was let in.
    fn invite(&mut self, songs: Vec<(String, Track)>) -> bool {
        let mut came = false;
        for (host, t) in songs {
            let known = |t: &Track| self.guests.waiting.iter().any(|g| g.1.uri == t.uri) || self.context_tracks.iter().any(|c| c.uri == t.uri);
            if !self.may_come(&t) || known(&t) {
                continue;
            }
            let playing = self.context_tracks.get(self.context_index).is_some_and(|c| c.uri == host) && self.autoplay_current.is_none();
            let place = if playing {
                0
            } else {
                let mut songs = self.rest_of_round().map(|i| &self.context_tracks[i]).filter(|c| self.counts(c));
                let Some(n) = songs.position(|c| c.uri == host) else { continue };
                n + 1
            };
            // One that the listener does not want any more makes room.
            let mut there = std::mem::take(&mut self.guests.waiting);
            there.retain(|g| g.0 != place || self.may_come(&g.1));
            self.guests.waiting = there;
            if !self.guests.waiting.iter().any(|g| g.0 == place) {
                self.guests.put(place, t);
                came = true
            }
        }
        came
    }
    /// Returns whether anything is different.
    pub(super) fn guests(&mut self, what: Guest) -> bool {
        match what {
            Guest::Come { revision, songs } => revision == self.revision && self.before_dj.is_none() && self.invite(songs),
            Guest::Leave => {
                let any = !self.guests.waiting.is_empty();
                self.guests.leave();
                any
            }
            Guest::ThrowOut(uri) => {
                if let Some(n) = self.guests.waiting.iter().position(|g| g.1.uri == uri) {
                    self.guests.thrown = Some(self.guests.waiting.remove(n));
                    return true;
                }
                // The one that plays comes next if it is wanted back.
                if let Some(t) = self.aside.clone().filter(|t| self.guests.now && t.uri == uri) {
                    self.guests.thrown = Some((0, t))
                }
                false
            }
            Guest::TakeBack => {
                let Some((before, t)) = self.guests.thrown.take() else { return false };
                self.guests.put(before, t);
                true
            }
            Guest::Smart(on) => {
                self.smart = on;
                if on {
                    self.set_shuffle(true)
                }
                true
            }
            Guest::PassOver { songs, list } => {
                (self.passed_over, self.tuned) = (songs, list);
                self.leave_out();
                true
            }
        }
    }
    /// Finds out anew which songs of the list are left out.
    pub(super) fn leave_out(&mut self) {
        self.left_out = self.rules.leave_of(&self.context_uri, &self.context_tracks);
        if !self.passed_over.is_empty() && self.tuned.as_ref().is_some_and(|l| *l == self.context_uri) {
            self.left_out.extend(self.context_tracks.iter().filter(|t| self.passed_over.contains(&t.uri)).map(|t| t.uri.clone()))
        }
    }
}
impl Engine {
    pub(super) fn guests(&mut self, what: Guest) {
        // More songs of the same kind may be there by now.
        if matches!(what, Guest::PassOver { .. }) {
            self.autoplay_suppress = None
        }
        if self.queue.guests(what) {
            self.sync_queue_state();
            self.publish();
            if self.state.playing {
                self.prefetch_next()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::ArtistRef;

    fn song(id: &str) -> Track {
        Track { uri: format!("spotify:track:{id}"), title: id.into(), artists: vec![ArtistRef { uri: format!("by:{id}"), name: id.into() }], playable: true, duration_ms: 60_000, ..Default::default() }
    }
    fn list() -> QueueModel {
        let mut q = QueueModel::new();
        q.set_context("Mix".into(), "spotify:playlist:p".into(), ["a", "b", "c", "d", "e", "f"].map(song).to_vec(), 0);
        q
    }
    fn come(q: &mut QueueModel, all: &[(&str, &str)]) -> bool {
        let revision = q.revision;
        q.guests(Guest::Come { revision, songs: all.iter().map(|(host, t)| (format!("spotify:track:{host}"), song(t))).collect() })
    }
    fn coming(q: &QueueModel) -> String {
        q.upcoming(64).iter().map(|u| u.track.title.as_str()).collect::<Vec<_>>().join(" ")
    }
    fn next(q: &mut QueueModel) -> String {
        q.next_track(true).map_or("-".into(), |t| t.title)
    }

    #[test]
    fn guests_come_between_the_songs_of_a_list() {
        let mut q = list();
        assert!(come(&mut q, &[("d", "y"), ("b", "x")]));
        assert_eq!(coming(&q), "b x c d y e f");
        assert_eq!(q.context_tracks.len(), 6, "the list stays as it is");
        assert_eq!((next(&mut q), q.guest_state()), ("b".into(), GuestState { plays: false, since: 2 }));
        assert_eq!(q.peek_next().unwrap().title, "x");
        assert_eq!((next(&mut q), q.guest_state()), ("x".into(), GuestState { plays: true, since: 0 }));
        assert_eq!(q.playing_track().unwrap().title, "x");
        assert_eq!((next(&mut q), q.guest_state()), ("c".into(), GuestState { plays: false, since: 1 }));
        assert_eq!(coming(&q), "d y e f");
        assert_eq!([next(&mut q), next(&mut q), next(&mut q), next(&mut q), next(&mut q)], ["d", "y", "e", "f", "-"]);
    }
    #[test]
    fn only_songs_that_are_wanted_come() {
        let mut q = list();
        assert!(!come(&mut q, &[("b", "c"), ("nobody", "x")]), "one of the list, and one behind a song that is not in it");
        assert!(come(&mut q, &[("a", "x"), ("a", "y"), ("b", "x")]));
        assert_eq!(coming(&q), "x b c d e f", "one at a time, and none twice");
        q.set_blocked_artists(vec!["by:x".into()]);
        assert_eq!(coming(&q), "b c d e f");
        assert!(!come(&mut q, &[("c", "x")]));
        assert_eq!(next(&mut q), "b");
        q.set_blocked_artists(Vec::new());
        assert!(!q.guests(Guest::Come { revision: q.revision + 1, songs: vec![("spotify:track:c".into(), song("z"))] }), "for another list");
        q.set_context("Other".into(), "spotify:album:o".into(), ["m", "n"].map(song).to_vec(), 0);
        assert_eq!(coming(&q), "n");
    }
    #[test]
    fn going_back_and_forth_keeps_the_places() {
        let mut q = list();
        come(&mut q, &[("c", "x"), ("e", "y")]);
        assert_eq!((next(&mut q), next(&mut q)), ("b".into(), "c".into()));
        assert_eq!(q.previous_track().unwrap().title, "b");
        assert_eq!(coming(&q), "c x d e y f");
        assert_eq!([next(&mut q), next(&mut q)], ["c", "x"]);
        assert_eq!(q.previous_track().unwrap().title, "c", "before a guest there is the song it came after");
        assert_eq!(coming(&q), "d e y f");
        // Another song of the list, further on.
        q.select(UpcomingSource::Context(4));
        assert_eq!((q.playing_track().unwrap().title, coming(&q)), ("e".into(), "y f".into()));
        q.select(UpcomingSource::Context(1));
        assert_eq!(coming(&q), "c d e f", "nobody knows where they would belong");
    }
    #[test]
    fn a_guest_that_is_chosen_takes_the_list_along() {
        let mut q = list();
        come(&mut q, &[("b", "x"), ("d", "y")]);
        let at = q.upcoming(64).iter().position(|u| u.track.title == "y").unwrap();
        assert_eq!(q.select_upcoming(at).unwrap().title, "y");
        assert_eq!((coming(&q), q.guest_state().plays), ("e f".into(), true));
        q.play_next(song("own"));
        assert_eq!((next(&mut q), q.guest_state().plays), ("own".into(), false));
        assert_eq!(next(&mut q), "e");
    }
    #[test]
    fn songs_and_guests_can_be_moved_past_each_other() {
        let mut q = list();
        come(&mut q, &[("b", "x"), ("d", "y")]);
        assert_eq!(coming(&q), "b x c d y e f");
        assert!(q.move_upcoming(1, 3));
        assert_eq!(coming(&q), "b c d x y e f");
        assert!(q.move_upcoming(4, 3));
        assert_eq!(coming(&q), "b c d y x e f");
        assert!(q.move_upcoming(0, 5));
        assert_eq!(coming(&q), "c d y x e b f");
        assert!(q.move_upcoming(5, 2));
        assert_eq!(coming(&q), "c d b y x e f");
        assert!(q.move_upcoming(3, 0));
        assert_eq!(coming(&q), "y c d b x e f");
        assert!(q.insert_upcoming(1, vec![song("own"), song("two")]));
        assert_eq!(coming(&q), "y own two c d b x e f");
        assert!(q.insert_upcoming(6, vec![song("more")]));
        assert_eq!(coming(&q), "y own two c d b more x e f");
        assert!(q.insert_upcoming(8, vec![song("last")]));
        assert_eq!(coming(&q), "y own two c d b more x last e f");
        assert_eq!([next(&mut q), next(&mut q), next(&mut q)], ["y", "own", "two"]);
    }
    #[test]
    fn a_shuffled_list_has_guests_too() {
        let mut q = list();
        q.guests(Guest::Smart(true));
        assert!(q.shuffle && q.smart);
        let order: Vec<String> = q.upcoming(64).into_iter().map(|u| u.track.title).collect();
        assert!(come(&mut q, &[(&order[1], "x"), (&order[3], "y")]));
        let want = format!("{} {} x {} {} y {}", order[0], order[1], order[2], order[3], order[4]);
        assert_eq!(coming(&q), want);
        assert!(q.move_upcoming(0, 1) && q.insert_upcoming(1, vec![song("own")]));
        assert_eq!(coming(&q), format!("{} own {} x {} {} y {}", order[1], order[0], order[2], order[3], order[4]));
        for _ in 0..4 {
            next(&mut q);
        }
        assert!(q.guest_state().plays);
        q.set_shuffle(false);
        assert!(!q.smart && !coming(&q).contains('y'));
    }
    #[test]
    fn one_that_was_thrown_out_can_come_back() {
        let mut q = list();
        come(&mut q, &[("b", "x"), ("d", "y")]);
        assert!(q.guests(Guest::ThrowOut("spotify:track:x".into())));
        assert_eq!(coming(&q), "b c d y e f");
        next(&mut q);
        assert!(q.guests(Guest::TakeBack));
        assert_eq!(coming(&q), "x c d y e f");
        assert!(!q.guests(Guest::TakeBack));
        // Also the one that plays.
        next(&mut q);
        q.guests(Guest::ThrowOut("spotify:track:x".into()));
        assert_eq!(next(&mut q), "c");
        assert!(q.guests(Guest::TakeBack));
        assert_eq!(coming(&q), "x d y e f");
        assert!(q.guests(Guest::Leave) && !q.guests(Guest::Leave));
        assert_eq!(coming(&q), "d e f");
    }
    #[test]
    fn songs_are_passed_over_only_where_nobody_picked_them() {
        let mut q = list();
        come(&mut q, &[("b", "x")]);
        q.append_autoplay(["s", "t", "u"].map(song).to_vec());
        let out = |ids: &[&str], list: Option<&str>| Guest::PassOver { songs: Arc::new(ids.iter().map(|i| format!("spotify:track:{i}")).collect()), list: list.map(Into::into) };
        q.guests(out(&["c", "x", "t"], None));
        assert_eq!(coming(&q), "b c d e f s u", "the listener has picked the list");
        q.guests(out(&["c", "x", "t"], Some("spotify:playlist:p")));
        assert_eq!((coming(&q), q.left_out()), ("b d e f s u".into(), 1));
        assert_eq!([next(&mut q), next(&mut q)], ["b", "d"]);
        q.guests(out(&[], None));
        assert_eq!(coming(&q), "x e f s t u", "they come back as soon as they are wanted");
        q.guests(out(&["s", "t", "u"], None));
        assert_eq!([next(&mut q), next(&mut q), next(&mut q), next(&mut q)], ["x", "e", "f", "-"]);

        // Another one takes the place of a guest that is not wanted any more.
        let mut q = list();
        come(&mut q, &[("b", "x")]);
        q.guests(out(&["x"], None));
        come(&mut q, &[("b", "y")]);
        assert_eq!(coming(&q), "b y c d e f");
        q.guests(out(&[], None));
        assert_eq!(coming(&q), "b y c d e f")
    }
}
