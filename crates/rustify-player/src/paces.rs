//! Songs at another tempo: all of them, or each at its own.

use super::*;
use rustify_audio::Way;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use rustify_audio::SONG_PACE;

/// How many times as fast as they were recorded songs are played.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Paces {
    pub all: f32,
    /// Songs with a pace of their own, by uri. 1 keeps one as it is while the others are changed.
    pub songs: BTreeMap<String, f32>,
    /// The key stays. Otherwise it moves along, as on a record.
    pub keep: bool,
}
impl Default for Paces {
    fn default() -> Self {
        Self { all: 1., songs: BTreeMap::new(), keep: true }
    }
}
impl Paces {
    pub fn of(&self, uri: &str) -> f32 {
        let pace = self.songs.get(uri).copied().unwrap_or(self.all);
        if pace.is_finite() { pace.clamp(*SONG_PACE.start(), *SONG_PACE.end()) } else { 1. }
    }
    /// Gives one song its own pace.
    pub fn set(&mut self, uri: &str, pace: f32) {
        if pace == self.all {
            self.songs.remove(uri);
        } else {
            self.songs.insert(uri.into(), pace);
        }
    }
    /// Podcasts have a speed of their own, and the DJ speaks as it is.
    pub(crate) fn pace(&self, track: &Track) -> f32 {
        if crate::Transpose::moves(&track.uri) && track.narration.is_none() { self.of(&track.uri) } else { 1. }
    }
    pub(crate) fn way(&self) -> Way {
        if self.keep { Way::Music } else { Way::Record }
    }
    /// By how many semitones a song sounds higher because of its pace.
    pub fn shift(&self, uri: &str) -> f32 {
        if self.keep { 0. } else { 12. * self.of(uri).log2() }
    }
}

impl Engine {
    /// That of a song now. A speaker in the network has the whole file, and plays it as it is.
    pub(super) fn pace(&self, track: &Track) -> f32 {
        self.queue.paces.pace(track)
    }
    pub(super) fn apply_paces(&self) {
        let (Some(player), Some(now)) = (&self.player, &self.state.now_playing) else { return };
        let next = self.coming.as_ref().map_or(1., |c| self.pace(&c.track));
        player.set_tempo(self.pace(now), next, self.paces.way());
    }
    pub(super) fn set_paces(&mut self, paces: Paces) {
        if *self.paces == paces {
            return;
        }
        self.paces = Arc::new(paces);
        if !self.is_away() {
            self.queue.paces = self.paces.clone()
        }
        if self.state.now_playing.as_ref().is_some_and(|t| self.pace(t) != 1.) {
            // What waits for its bar would come in at its own speed.
            self.join_at_once();
        }
        self.apply_paces();
        self.sync_queue_state();
        self.publish()
    }
    /// How fast `player` is to go with the speech it has.
    fn speech_pace(&self) -> Option<f32> {
        self.state.now_playing.as_ref().filter(|t| is_speech(t) && !self.is_away()).map(|_| self.state.pace)
    }
    /// Tells `player` about the speech it begins with.
    pub(super) fn begin_at_speed(&self, player: &AudioOutput) {
        if let Some(pace) = self.speech_pace().filter(|p| *p != 1.) {
            player.set_pace(pace);
        }
    }
    pub(super) fn pace_speech(&self) {
        if let (Some(player), Some(pace)) = (&self.player, self.speech_pace()) {
            player.set_pace(pace);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{mix, play, title, until};

    fn all(pace: f32, keep: bool) -> PlayerCommand {
        PlayerCommand::SetPaces(Paces { all: pace, keep, ..Default::default() })
    }

    #[test]
    fn a_song_can_differ_from_the_others() {
        let mut p = Paces::default();
        p.set("spotify:track:a", 1.25);
        assert_eq!((p.of("spotify:track:a"), p.of("spotify:track:b")), (1.25, 1.));
        p.all = 0.9;
        p.set("spotify:track:b", 1.);
        assert_eq!((p.of("spotify:track:b"), p.of("spotify:track:c")), (1., 0.9));
        p.set("spotify:track:a", 0.9);
        assert_eq!(p.songs.len(), 1, "the same as the others is nothing of its own");
        let track = |uri: &str| Track { uri: uri.into(), ..Default::default() };
        assert_eq!((p.pace(&track("spotify:episode:e")), p.pace(&track("spotify:track:c"))), (1., 0.9));
        for (wrong, right) in [(9., 1.5), (0., 0.5), (f32::NAN, 1.)] {
            p.all = wrong;
            assert_eq!(p.of("spotify:track:c"), right);
        }
        assert!(Paces::default().keep, "the key stays until somebody wants a record");
        assert_eq!(serde_json::from_str::<Paces>("{}").unwrap(), Paces::default());
        let saved: Paces = serde_json::from_str(r#"{"all":0.8,"songs":{},"keep":false}"#).unwrap();
        assert_eq!((saved.all, saved.keep, saved.songs.len()), (0.8, false, 0));
    }

    #[test]
    fn songs_go_at_the_speed_that_is_asked_for() {
        let (player, _) = play(0);
        assert_eq!(player.snapshot().speed(), 1.);
        player.send(all(1.5, true));
        let fast = until(&player, "the speed", |s| s.speed() == 1.5);
        // Without a mix, and with less time to wait for the end.
        assert_eq!((fast.duration_ms, title(&fast)), (3_000, "a"));
        let start = Instant::now();
        let from = fast.position_ms;
        let second = until(&player, "the next song", |s| title(s) == "b" && s.position_ms > 300);
        let took = start.elapsed().as_millis() as u64;
        assert!(took < 3_000 - from + 300, "{took} ms from {from}");
        assert!(!second.mixing && second.speed() == 1.5, "it stays from song to song");
        player.send(all(1., true));
        until(&player, "the usual speed", |s| s.speed() == 1.);
    }
    #[test]
    fn a_blend_that_sounds_comes_to_its_end_first() {
        let (player, tracks) = play(0);
        player.send(mix(&tracks[..2]));
        until(&player, "the blend", |s| s.mixing);
        player.send(all(0.5, false));
        let slow = until(&player, "the end of it", |s| s.speed() == 0.5 && !s.mixing && title(s) == "b");
        let (from, start) = (slow.position_ms, Instant::now());
        let later = until(&player, "half a second", |s| s.position_ms > from + 300);
        let went = (later.position_ms - from) as f32 / start.elapsed().as_millis() as f32;
        assert!(went < 0.8, "{went}");
        let slow = |keep| Paces { all: 0.5, keep, ..Default::default() }.shift("spotify:track:a");
        assert!((slow(false) + 12.).abs() < 1e-3 && slow(true) == 0.);
    }
}
