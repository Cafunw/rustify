//! What the player does without having been asked to, for the listener who wonders about it: a song that never came, music
//! that goes on after the last one, another volume. The other side puts it into words, and knows what can be changed.
use super::*;

/// So many of them are kept. Whoever shows them looks far more often than that many can happen.
const KEPT: usize = 20;
/// A volume that differs by less is the same one to the ear.
const DIFFERS: f32 = 0.05;

/// Why a song did not have its turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passed {
    /// The listener blocked an artist of it.
    Blocked,
    /// The rules of the listener leave it out.
    Rules,
    /// It is not to be had here, by what the list says of it.
    Missing,
    /// It was its turn, and it did not play.
    Broken,
}
#[derive(Clone, Debug)]
pub enum Why {
    /// This song, and so many more right after it for the same reason.
    Passed { why: Passed, song: Arc<Track>, more: usize },
    /// The last song is over, and ones like it go on.
    Similar,
    /// The last song is over and nothing goes on, though songs like it would if they were wanted.
    Ended,
    /// A shuffled list has songs that were heard lately, and they come later.
    Later,
    /// The song has less in it than was wished for. The number is that of its format.
    Quality(u32),
    /// An output has the volume again that it had before.
    Volume { output: String, before: f32, now: f32 },
    /// After a long pause the song goes on from a place a little before that.
    WentBack,
    /// The output went away, and the music stopped.
    Gone(String),
    /// The output went away, and the music goes on with another one.
    WentOn(String),
}
/// The last ones, each with a number that is higher than the one before.
pub type Whys = Arc<Vec<(u64, Why)>>;

impl QueueModel {
    /// Why the song `t` of the context does not have its turn. Speech of the DJ is no song that anybody misses.
    pub(super) fn why_not(&self, t: &Track) -> Option<Passed> {
        match () {
            _ if t.narration.is_some() => None,
            _ if self.is_blocked(t) => Some(Passed::Blocked),
            _ if !t.is_playable() => Some(Passed::Missing),
            _ if self.left_out.contains(&t.uri) => Some(Passed::Rules),
            _ => None,
        }
    }
    /// Keeps in mind that the song `t` is passed over.
    pub(super) fn pass(&mut self, why: Passed, t: &Track) {
        // Songs of two artists that are blocked are two reasons.
        let blocked = |t: &Track| t.artists.iter().find(|a| self.blocked_artists.contains(&a.uri)).map(|a| a.uri.clone());
        let same = matches!(self.whys.last(), Some(Why::Passed { why: before, song, .. }) if *before == why && (why != Passed::Blocked || blocked(song) == blocked(t)));
        match self.whys.last_mut() {
            Some(Why::Passed { more, .. }) if same => *more += 1,
            _ => self.whys.push(Why::Passed { why, song: Arc::new(t.clone()), more: 0 }),
        }
    }
    pub(super) fn pass_context(&mut self) {
        let list = self.context_tracks.clone();
        if let Some(t) = list.get(self.context_index) {
            if let Some(why) = self.why_not(t) {
                self.pass(why, t)
            }
        }
    }
    /// A song that is played now in spite of all rules. The context goes on after it.
    pub(super) fn play_once(&mut self, t: Track) {
        self.guests.now = false;
        self.aside = Some(t)
    }
}

impl Engine {
    pub(super) fn tell_why(&mut self, why: Why) {
        let all = Arc::make_mut(&mut self.state.whys);
        let number = all.last().map_or(1, |w| w.0 + 1);
        if all.len() >= KEPT {
            all.remove(0);
        }
        all.push((number, why))
    }
    /// The same for what the queue did on its own.
    pub(super) fn tell_queue(&mut self) {
        for why in std::mem::take(&mut self.queue.whys) {
            self.tell_why(why)
        }
    }
    /// A song that was to play did not, and another one takes its place.
    pub(super) fn tell_broken(&mut self) {
        if let Some(song) = self.state.now_playing.clone().filter(|t| t.narration.is_none()) {
            self.tell_why(Why::Passed { why: Passed::Broken, song: Arc::new(song), more: 0 })
        }
    }
    /// The last song is over.
    pub(super) fn tell_end(&mut self) {
        self.tell_queue();
        let on = std::mem::replace(&mut self.state.autoplay, true);
        let could = self.can_autoplay() && self.autoplay_seed().is_some();
        self.state.autoplay = on;
        if could && !on {
            self.tell_why(Why::Ended)
        }
    }
    /// A song begins to play that came in this format.
    pub(super) fn tell_quality(&mut self, format: u32) {
        // Those with every sample differ in nothing that anybody would ask about.
        if format < 3 && rustify_core::spclient::audio_quality().rank(format).is_some_and(|below| below > 0) {
            self.tell_why(Why::Quality(format))
        }
    }
    /// An output plays at the volume it had the last time, and not at the one from before.
    pub(super) fn tell_volume(&mut self, output: &str, before: f32, now: f32) {
        if (before - now).abs() >= DIFFERS {
            self.tell_why(Why::Volume { output: output.to_owned(), before, now })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{engine, track};
    use rustify_core::catalog::ArtistRef;

    fn by(name: &str, artist: &str) -> Track {
        Track { artists: vec![ArtistRef { uri: format!("spotify:artist:{artist}"), name: artist.into() }], ..track(name) }
    }
    /// What the engine told, in short.
    fn told(e: &Engine) -> Vec<String> {
        e.state.whys.iter().map(|(_, w)| match w {
            Why::Passed { why, song, more } => format!("{why:?} {} +{more}", song.title),
            other => format!("{other:?}"),
        }).collect()
    }
    fn list(e: &mut Engine, tracks: Vec<Track>) {
        e.queue.set_context("Mix".into(), "spotify:playlist:x".into(), tracks, 0);
        e.state.now_playing = e.queue.current_track();
    }

    #[test]
    fn songs_that_are_passed_over_are_told_with_their_reason() {
        let (mut e, _tx) = engine();
        let mut away = by("gone", "a");
        away.playable = false;
        list(&mut e, vec![by("one", "a"), by("two", "b"), by("three", "b"), by("four", "c"), by("live", "a"), away, by("last", "a")]);
        e.queue.set_blocked_artists(vec!["spotify:artist:b".into(), "spotify:artist:c".into()]);
        e.queue.left_out.insert("spotify:track:live".into());
        assert_eq!(e.queue.next_track(true).unwrap().title, "last");
        e.sync_queue_state();
        assert_eq!(told(&e), ["Blocked two +1", "Blocked four +0", "Rules live +0", "Missing gone +0"]);
        e.sync_queue_state();
        assert_eq!(e.state.whys.len(), 4, "each is told once");
        assert_eq!(e.state.whys.iter().map(|w| w.0).collect::<Vec<_>>(), [1, 2, 3, 4]);
    }
    #[test]
    fn a_song_that_is_added_and_blocked_is_told_too() {
        let (mut e, _tx) = engine();
        list(&mut e, vec![track("one"), track("two")]);
        e.queue.set_blocked_artists(vec!["spotify:artist:b".into()]);
        e.queue.add_to_queue(by("x", "b"));
        e.queue.add_to_queue(track("y"));
        assert_eq!(e.queue.next_track(true).unwrap().title, "y");
        e.sync_queue_state();
        assert_eq!(told(&e), ["Blocked x +0"]);
    }
    #[test]
    fn nothing_is_told_about_a_list_that_simply_goes_on() {
        let (mut e, _tx) = engine();
        list(&mut e, vec![track("one"), track("two"), track("three")]);
        while e.queue.next_track(true).is_some() {
            e.sync_queue_state()
        }
        e.sync_queue_state();
        assert!(told(&e).is_empty());
    }
    #[test]
    fn a_blocked_song_plays_once_and_the_list_goes_on_after_it() {
        let (mut e, _tx) = engine();
        list(&mut e, vec![track("one"), by("two", "b"), track("three"), by("more", "b"), by("and more", "b"), track("four")]);
        e.queue.set_blocked_artists(vec!["spotify:artist:b".into()]);
        e.state.now_playing = e.queue.next_track(true);
        assert!(e.apply_meta_command(PlayerCommand::PlayOnce(by("two", "b"))));
        assert_eq!(e.pending.as_ref().unwrap().title, "two");
        assert_eq!(e.queue.playing_track().unwrap().title, "two", "also when it is loaded again");
        assert!(e.apply_meta_command(PlayerCommand::Next));
        assert_eq!(e.pending.as_ref().unwrap().title, "four");
        assert_eq!(told(&e), ["Blocked two +0", "Blocked more +1"]);
        assert_eq!(e.queue.previous_track().unwrap().title, "three", "the rule is still there");
    }
    #[test]
    fn similar_songs_are_told_when_they_begin() {
        let (mut e, _tx) = engine();
        list(&mut e, vec![track("one")]);
        e.queue.append_autoplay(vec![track("like it"), track("and this")]);
        for _ in 0..2 {
            e.queue.next_track(true);
            e.sync_queue_state()
        }
        assert_eq!(told(&e), ["Similar"]);
    }
    #[test]
    fn an_end_is_told_when_something_could_go_on() {
        let (mut e, _tx) = engine();
        list(&mut e, vec![track("one")]);
        e.tell_end();
        assert!(told(&e).is_empty(), "similar songs are on, and were looked for");
        e.state.autoplay = false;
        e.tell_end();
        assert_eq!(told(&e), ["Ended"]);
        assert!(!e.state.autoplay);
        e.queue.repeat = RepeatMode::Context;
        e.tell_end();
        assert_eq!(e.state.whys.len(), 1, "it was not the end");
    }
    #[test]
    fn a_shuffled_list_is_told_when_it_puts_songs_off() {
        let (mut e, _tx) = engine();
        let songs: Vec<Track> = ["a", "b", "c", "d", "e", "f"].map(track).into();
        e.queue.set_shuffle(true);
        list(&mut e, songs.clone());
        e.sync_queue_state();
        assert!(told(&e).is_empty(), "nothing was heard yet");
        let mut heard = Heard::default();
        heard.note(&songs[2].uri, &songs[2].title, "", now_secs());
        e.queue.set_freshness(Freshness { heard: Arc::new(heard), ..Default::default() }, false);
        list(&mut e, songs.clone());
        e.sync_queue_state();
        assert_eq!(told(&e), ["Later"]);
        e.queue.set_freshness(Freshness { fewer: false, ..e.queue.freshness.clone() }, false);
        list(&mut e, songs);
        e.sync_queue_state();
        assert_eq!(e.state.whys.len(), 1, "any order is as likely");
    }
    #[test]
    fn only_a_worse_sound_is_told() {
        let (mut e, _tx) = engine();
        // The wish that is not set takes the best that is not lossless.
        for format in [2, 16, 100, 101] {
            e.tell_quality(format)
        }
        assert!(told(&e).is_empty());
        e.tell_quality(1);
        e.tell_volume("Earbuds", 0.5, 0.52);
        e.tell_volume("Earbuds", 0.5, 0.2);
        assert_eq!(told(&e), ["Quality(1)", "Volume { output: \"Earbuds\", before: 0.5, now: 0.2 }"]);
    }
    #[test]
    fn only_the_last_ones_are_kept() {
        let (mut e, _tx) = engine();
        for _ in 0..30 {
            e.tell_why(Why::WentBack)
        }
        assert_eq!((e.state.whys.len(), e.state.whys[0].0, e.state.whys[19].0), (20, 11, 30));
    }
}
