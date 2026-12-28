//! What played before, to go back to: queues that another one took the place of, and places in a song that a jump
//! has left.
use super::*;
use rustify_core::catalog::ImageSet;

/// How many queues are kept, and how many songs they may have together. A list that is played again is only there
/// once.
const KEPT: usize = 10;
const SONGS: usize = 12_000;
/// What was on for so short was only tried, and nobody wants it back.
const TRIED: Duration = Duration::from_secs(4);
/// A jump that is shorter leads nowhere else. Those that follow each other this closely are one.
const JUMP: u64 = 10_000;
const ONE_JUMP: Duration = Duration::from_millis(1500);
/// How many covers a queue is shown with.
const COVERS: usize = 3;

/// A queue that played before, as it is told of.
#[derive(Clone, Debug)]
pub struct Past {
    /// Newer ones have a greater one.
    pub id: u64,
    /// The name and the address of what played.
    pub label: String,
    pub uri: String,
    pub song: Track,
    pub position_ms: u64,
    /// Pictures of that song and of those after it.
    pub covers: Vec<ImageSet>,
    /// How many songs were still to come.
    pub left: usize,
    /// It was to be heard when it was replaced.
    pub heard: bool,
    /// The listener had put songs into it.
    pub own: bool,
    /// Another list took its place, and not the same one from another song on.
    pub other: bool,
    /// It was left by going back, and is there only for somebody who looks for it.
    pub undone: bool,
    /// When that was.
    pub at: Instant,
}
/// A place in the song that plays that was left by a jump.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Jump {
    pub id: u64,
    pub from_ms: u64,
    pub generation: u64,
}

/// All that makes up a queue. What the listener has set for every one is not part of it.
pub(super) struct Queue {
    tracks: Arc<Vec<Track>>,
    label: String,
    uri: String,
    index: usize,
    shuffle: bool,
    repeat: RepeatMode,
    order: Vec<usize>,
    place: usize,
    up_next: Vec<Track>,
    after: Vec<Track>,
    aside: Option<Track>,
    similar: Vec<Track>,
    similar_next: usize,
    similar_now: Option<usize>,
    guests: guests::Guests,
}
/// The same with what an earlier queue does not get back, to go to it as if nothing had been in between.
pub(super) struct Whole {
    queue: Queue,
    pub(super) revision: u64,
    dj: Option<(bool, RepeatMode, bool)>,
    cleared: Option<(bool, Vec<Track>)>,
    smart: bool,
}
#[derive(Default)]
pub(super) struct Kept {
    all: Vec<(Arc<Past>, Queue)>,
    /// Since when the queue is there that plays now.
    since: Option<Instant>,
    /// What that was before the last queue was left, and the number that this one got.
    last: Option<(Option<Instant>, Option<u64>)>,
    /// Where the last jumps began, and when the last one was.
    jump: Option<(u64, Instant)>,
    jumps: u64,
}

impl QueueModel {
    fn kept(&self) -> Queue {
        Queue {
            tracks: self.context_tracks.clone(),
            label: self.context_label.clone(),
            uri: self.context_uri.clone(),
            index: self.context_index,
            shuffle: self.shuffle,
            repeat: self.repeat,
            order: self.shuffle_order.clone(),
            place: self.shuffle_pos,
            up_next: self.up_next.clone(),
            after: self.after.clone(),
            aside: self.aside.clone(),
            similar: self.autoplay_tracks.clone(),
            similar_next: self.autoplay_next,
            similar_now: self.autoplay_current,
            guests: self.guests.clone(),
        }
    }
    fn bring_back(&mut self, q: Queue) {
        if let Some((_, _, advance)) = self.before_dj.take() {
            self.auto_advance = advance
        }
        self.revision = self.revision.wrapping_add(1);
        self.seen_uris = q.tracks.iter().chain(&q.similar).map(|t| t.uri.clone()).filter(|u| !u.is_empty()).collect();
        self.context_tracks = q.tracks;
        self.context_label = q.label;
        self.context_uri = q.uri;
        self.context_index = q.index;
        self.shuffle = q.shuffle;
        self.repeat = q.repeat;
        self.shuffle_order = q.order;
        self.shuffle_pos = q.place;
        self.up_next = q.up_next;
        self.after = q.after;
        self.aside = q.aside;
        self.autoplay_tracks = q.similar;
        self.autoplay_next = q.similar_next;
        self.autoplay_current = q.similar_now;
        self.guests = q.guests;
        self.smart &= q.shuffle;
        self.leave_out();
        self.cleared = None
    }
    pub(super) fn whole(&self) -> Whole {
        Whole { queue: self.kept(), revision: self.revision, dj: self.before_dj, cleared: self.cleared.clone(), smart: self.smart }
    }
    pub(super) fn go_to(&mut self, q: Whole) {
        self.bring_back(q.queue);
        self.auto_advance |= q.dj.is_some();
        (self.before_dj, self.revision, self.cleared, self.smart) = (q.dj, q.revision, q.cleared, q.smart)
    }
}

impl Engine {
    /// Keeps what a command is about to leave behind.
    pub(super) fn keep_past(&mut self, command: &PlayerCommand) {
        match command {
            PlayerCommand::PlayContext { uri, tracks, .. } if !tracks.is_empty() => self.keep_queue(uri, false),
            PlayerCommand::PlayTrack(_) => self.keep_queue("", false),
            PlayerCommand::SeekMs(ms) => self.keep_jump(*ms),
            PlayerCommand::Previous if self.place_now() > 3000 && self.player.is_some() && !self.joins() => self.keep_jump(0),
            _ => (),
        }
    }
    fn place_now(&self) -> u64 {
        self.player.as_ref().map_or(self.pending_seek.unwrap_or(self.state.position_ms), |p| p.position_ms())
    }
    fn keep_queue(&mut self, next: &str, undone: bool) {
        // What waits for its bar is not heard any more, and it is still the one before that is left.
        if self.joins_another_list() {
            self.keep_nothing()
        }
        self.past.jump = None;
        self.state.jumped = None;
        self.past.last = Some((self.past.since, None));
        let tried = self.past.since.replace(Instant::now()).is_some_and(|at| at.elapsed() < TRIED);
        // The DJ goes on by itself, and nothing can be put back into it.
        let Some(song) = self.state.now_playing.clone().filter(|t| t.narration.is_none() && self.queue.before_dj.is_none()) else { return };
        let position_ms = self.place_now().min(song.duration_ms);
        let (heard, own) = (self.state.is_on(), !self.queue.up_next.is_empty() || !self.queue.after.is_empty());
        let left = self.queue.to_come().count();
        let over = !heard && !self.state.paused && left == 0 && position_ms + 1000 >= song.duration_ms;
        let other = self.queue.context_uri != next || next.is_empty();
        if over || self.queue.context_tracks.is_empty() {
            return;
        }
        if tried && !own {
            // The one before it is what was meant to go on, and stays the newest.
            let old = self.past.all.first_mut().filter(|p| !p.0.undone && !undone);
            if let Some((old, _)) = old {
                let old = Arc::make_mut(old);
                old.id = self.state.past_serial + 1;
                old.at = Instant::now();
                old.other = old.uri != next || next.is_empty();
                self.state.past_serial += 1;
                self.tell_past()
            }
            if undone || !self.past.all.is_empty() {
                return;
            }
        }
        let mut covers: Vec<ImageSet> = Vec::new();
        for t in std::iter::once(&song).chain(self.queue.to_come().take(12)) {
            let url = |art: &ImageSet| art.sources.first().map(|s| s.url.clone());
            if covers.len() < COVERS && covers.iter().all(|c| url(c) != url(&t.art)) {
                covers.push(t.art.clone())
            }
        }
        let past = Past {
            id: self.state.past_serial + 1,
            label: self.queue.context_label.clone(),
            uri: self.queue.context_uri.clone(),
            left,
            song,
            position_ms,
            covers,
            heard,
            own,
            other,
            undone,
            at: Instant::now(),
        };
        self.state.past_serial += 1;
        // Another song of the same list leads nowhere else, and many of them would leave no room for the others.
        let step = |p: &Past| !p.other && !p.own && !p.undone;
        if step(&past) && self.past.all.first().is_some_and(|(old, _)| step(old) && old.uri == past.uri) {
            self.past.all.remove(0);
        }
        self.past.last = Some((self.past.last.and_then(|l| l.0), Some(past.id)));
        self.past.all.insert(0, (Arc::new(past), self.queue.kept()));
        self.past.all.truncate(KEPT);
        while self.past.all.len() > 1 && self.past.songs() > SONGS {
            self.past.all.pop();
        }
        self.tell_past()
    }
    /// Forgets the queue that was left last, because it is still there.
    pub(super) fn keep_nothing(&mut self) {
        let Some((since, id)) = self.past.last.take() else { return };
        self.past.since = since;
        if id.is_some() {
            self.past.all.retain(|p| Some(p.0.id) != id);
            self.tell_past()
        }
    }
    pub(super) fn was_kept_last(&self, id: u64) -> bool {
        self.past.last.is_some_and(|l| l.1 == Some(id))
    }
    fn tell_past(&mut self) {
        self.state.past = Arc::new(self.past.all.iter().map(|p| p.0.clone()).collect())
    }
    /// Plays an earlier queue on where it was left. One that is taken back is as silent as it was, and what played
    /// instead is not in the way of the one before that.
    pub(super) fn bring_back(&mut self, id: u64, undo: bool) -> bool {
        let Some(n) = self.past.all.iter().position(|p| p.0.id == id) else { return false };
        let (past, queue) = self.past.all.remove(n);
        self.keep_queue(&past.uri, undo);
        self.tell_past();
        // It was not only tried, however soon something else is played.
        self.past.since = None;
        self.queue.bring_back(queue);
        self.autoplay = None;
        self.autoplay_suppress = None;
        self.auto_skips = 0;
        self.pending_auto = false;
        self.pending_paused = false;
        self.end_wait();
        self.defer_seek(Some(past.position_ms), false);
        self.state.error = None;
        if past.heard || !undo {
            self.pending = Some(past.song.clone());
        } else {
            self.pending = None;
            self.state.playback_generation = self.state.playback_generation.wrapping_add(1);
            self.state.now_playing = Some(past.song.clone());
            self.state.position_ms = past.position_ms;
            self.state.duration_ms = past.song.duration_ms;
            (self.state.playing, self.state.paused, self.state.audio_loading) = (false, true, false);
            self.state.ab_repeat_available = false;
            self.state.ab_repeat.clear();
        }
        self.sync_queue_state();
        self.publish();
        true
    }
    fn keep_jump(&mut self, to: u64) {
        let generation = self.state.playback_generation;
        // Back to where a jump began takes it back.
        if self.state.jumped.is_some_and(|j| j.from_ms == to && j.generation == generation) {
            self.state.jumped = None;
            self.past.jump = None;
            return;
        }
        if self.state.now_playing.is_none() || self.state.audio_loading {
            return;
        }
        let now = Instant::now();
        let from = self.past.jump.filter(|(_, at)| at.elapsed() < ONE_JUMP).map_or(self.place_now(), |j| j.0);
        let same = self.past.jump.replace((from, now)).is_some_and(|(old, _)| old == from);
        if to.abs_diff(from) < JUMP {
            return;
        }
        let id = match self.state.jumped.filter(|j| same && j.generation == generation && j.from_ms == from) {
            Some(j) => j.id,
            None => {
                self.past.jumps += 1;
                self.past.jumps
            }
        };
        self.state.jumped = Some(Jump { id, from_ms: from, generation })
    }
}

impl Kept {
    /// How many songs are in memory for them.
    fn songs(&self) -> usize {
        let lists: HashSet<*const Vec<Track>> = self.all.iter().map(|p| Arc::as_ptr(&p.1.tracks)).collect();
        // Each of them is still alive here.
        let of = |list| self.all.iter().find(|p| Arc::as_ptr(&p.1.tracks) == list).map_or(0, |p| p.1.tracks.len());
        lists.into_iter().map(of).sum::<usize>() + self.all.iter().map(|p| p.1.up_next.len() + p.1.after.len() + p.1.similar.len()).sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{engine, track};

    fn songs(names: &str) -> Vec<Track> {
        names.chars().map(|c| Track { duration_ms: 200_000, ..track(&c.to_string()) }).collect()
    }
    fn play(e: &mut Engine, uri: &str, names: &str, start: usize) {
        let command = PlayerCommand::PlayContext { label: uri.into(), uri: uri.into(), tracks: songs(names), start };
        e.keep_past(&command);
        assert!(e.apply_meta_command(command));
        let song = e.pending.take().unwrap();
        e.begin_track(song);
        (e.state.playing, e.state.audio_loading) = (true, false);
    }
    /// As if it had been on for longer than a moment.
    fn heard(e: &mut Engine, ms: u64) {
        e.past.since = Instant::now().checked_sub(2 * TRIED);
        e.state.position_ms = ms;
        e.pending_seek = None;
    }
    fn coming(e: &Engine) -> String {
        e.queue.to_come().map(|t| t.title.as_str()).collect()
    }
    fn past(e: &Engine) -> Vec<(&str, bool)> {
        e.state.past.iter().map(|p| (p.uri.as_str(), p.undone)).collect()
    }

    #[test]
    fn a_replaced_queue_comes_back_as_it_was() {
        let (mut e, _tx) = engine();
        e.queue.shuffle = true;
        play(&mut e, "one", "abcdefgh", 2);
        assert!(e.state.past.is_empty(), "nothing played before it");
        e.queue.next_track(false);
        e.queue.add_to_queue(track("x"));
        e.queue.after.push(track("y"));
        e.sync_queue_state();
        let (order, song) = (coming(&e), e.queue.current_track().unwrap());
        e.state.now_playing = Some(song.clone());
        heard(&mut e, 83_250);
        play(&mut e, "two", "pq", 0);
        let kept = e.state.past[0].clone();
        assert_eq!((kept.song.title.as_str(), kept.position_ms, kept.left), (song.title.as_str(), 83_250, order.len()));
        assert!(kept.heard && kept.own && kept.other && !kept.undone);
        assert_eq!(coming(&e).len(), 1);

        // Taken back at once, what was only tried leaves nothing behind.
        assert!(e.bring_back(kept.id, true));
        assert_eq!((coming(&e), e.pending.take().unwrap().title, e.pending_seek), (order.clone(), song.title.clone(), Some(83_250)));
        assert!(e.queue.shuffle && e.state.past.is_empty());
        assert_eq!(e.state.context_uri, "one");
        assert!(!e.bring_back(kept.id, true), "only once");

        // Taken back later, the other one can still be looked for.
        e.begin_track(song.clone());
        (e.state.playing, e.state.audio_loading) = (true, false);
        play(&mut e, "two", "pq", 0);
        heard(&mut e, 9_000);
        let id = e.state.past[0].id;
        assert!(e.bring_back(id, true));
        assert_eq!(past(&e), [("two", true)]);
        assert_eq!(coming(&e), order);
    }

    #[test]
    fn a_paused_queue_comes_back_paused_unless_it_was_picked() {
        let (mut e, _tx) = engine();
        play(&mut e, "one", "abc", 0);
        heard(&mut e, 60_000);
        (e.state.playing, e.state.paused) = (false, true);
        play(&mut e, "two", "pq", 0);
        heard(&mut e, 30_000);
        assert!(!e.state.past[0].heard);
        let id = e.state.past[0].id;
        assert!(e.bring_back(id, true));
        assert!(e.pending.is_none() && e.state.paused && !e.state.is_on());
        assert_eq!((e.state.position_ms, e.pending_seek), (60_000, Some(60_000)));
        let id = e.state.past[0].id;
        assert!(e.bring_back(id, false));
        assert_eq!(e.pending.take().unwrap().title, "p");
        assert_eq!(past(&e), [("one", false)], "that one may be wanted back in turn");
    }

    #[test]
    fn what_was_only_tried_is_not_kept() {
        let (mut e, _tx) = engine();
        play(&mut e, "one", "abc", 1);
        heard(&mut e, 60_000);
        play(&mut e, "two", "pq", 0);
        let first = e.state.past_serial;
        play(&mut e, "three", "rs", 0);
        assert_eq!(past(&e), [("one", false)]);
        assert!(e.state.past_serial > first && e.state.past[0].id == e.state.past_serial, "it is told of once more");
        // Songs of the listener are worth keeping.
        e.queue.add_to_queue(track("x"));
        play(&mut e, "one", "abc", 0);
        assert_eq!(past(&e), [("three", false), ("one", false)]);
        for n in 0..14 {
            heard(&mut e, 60_000);
            play(&mut e, &format!("list {n}"), "abc", 0);
        }
        assert_eq!(e.state.past.len(), KEPT);
        assert_eq!(e.state.past[0].uri, "list 12");
    }

    #[test]
    fn many_songs_of_one_list_leave_room_for_the_queue_before_it() {
        let (mut e, _tx) = engine();
        play(&mut e, "long", "abcdefgh", 2);
        for n in 0..14 {
            heard(&mut e, 60_000);
            play(&mut e, "one", "abcdefgh", n % 8)
        }
        assert_eq!(past(&e), [("one", false), ("long", false)]);
        assert_eq!(e.state.past[0].song.title, "e", "the one before the last click");
        // One with songs of the listener is worth more than a click, and so is the way back to another list.
        heard(&mut e, 60_000);
        e.queue.add_to_queue(track("x"));
        play(&mut e, "one", "abcdefgh", 3);
        heard(&mut e, 60_000);
        play(&mut e, "one", "abcdefgh", 4);
        heard(&mut e, 60_000);
        play(&mut e, "two", "pq", 0);
        let kept: Vec<_> = e.state.past.iter().map(|p| (p.uri.as_str(), p.own, p.other)).collect();
        assert_eq!(kept, [("one", false, true), ("one", false, false), ("one", true, false), ("one", false, false), ("long", false, true)]);
    }

    #[test]
    fn earlier_queues_do_not_fill_the_memory() {
        let (mut e, _tx) = engine();
        let many = |from: usize| (0..5000).map(|n| Track { duration_ms: 1, ..track(&format!("{}", from + n)) }).collect::<Vec<_>>();
        for round in 0..4 {
            for _ in 0..2 {
                heard(&mut e, 1000);
                let command = PlayerCommand::PlayContext { label: String::new(), uri: format!("list {round}"), tracks: many(round * 5000), start: 7 };
                e.keep_past(&command);
                e.apply_meta_command(command);
                e.state.now_playing = e.pending.take();
                e.state.playing = true;
            }
        }
        assert!(e.past.songs() <= SONGS, "{}", e.past.songs());
        // The same list from another song on is only there once.
        assert!(Arc::ptr_eq(&e.past.all[0].1.tracks, &e.queue.context_tracks));
        assert_eq!(e.past.all.len(), 3);
    }

    #[test]
    fn a_long_jump_can_be_taken_back() {
        let (mut e, _tx) = engine();
        play(&mut e, "one", "abc", 0);
        let mut jump = |e: &mut Engine, from: u64, to: u64| {
            e.state.position_ms = from;
            e.keep_past(&PlayerCommand::SeekMs(to));
            e.state.jumped.map(|j| (j.id, j.from_ms))
        };
        assert_eq!(jump(&mut e, 60_000, 65_000), None, "five seconds are no loss");
        // A held key makes many short ones.
        assert_eq!(jump(&mut e, 65_000, 70_000), Some((1, 60_000)));
        assert_eq!(jump(&mut e, 70_000, 75_000), Some((1, 60_000)));
        e.past.jump = None;
        assert_eq!(jump(&mut e, 90_000, 10_000), Some((2, 90_000)));
        assert_eq!(jump(&mut e, 10_400, 90_000), None, "that takes it back");
    }
}
