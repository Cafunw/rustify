//! Songs at another tempo: all of them, or each at its own.

use super::*;
use rustify_audio::Way;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use rustify_audio::SONG_PACE;

/// What the tempo of all songs is measured in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TempoUnit {
    /// One BPM target for every song that has a known tempo.
    #[default]
    Bpm,
    /// One speed change in percent for every song.
    Percent,
}

/// How many times as fast as they were recorded songs are played.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Paces {
    /// The pace of all songs, as a multiplier, unless `unit` is BPM.
    pub all: f32,
    /// Songs with a pace of their own, by uri. 1 keeps one as it is while the others are changed.
    pub songs: BTreeMap<String, f32>,
    /// The key stays. Otherwise it moves along, as on a record.
    pub keep: bool,
    /// Whether the global tempo is chosen in BPM or percent.
    pub unit: TempoUnit,
    /// The BPM every song without a pace of its own follows, when `unit` is BPM.
    pub all_bpm: Option<f32>,
    /// The BPM each song was recorded at, learned while playing.
    #[serde(skip)]
    pub bpms: BTreeMap<String, f32>,
}
impl Default for Paces {
    fn default() -> Self {
        Self { all: 1., songs: BTreeMap::new(), keep: true, unit: TempoUnit::Bpm, all_bpm: None, bpms: BTreeMap::new() }
    }
}
impl PartialEq for Paces {
    fn eq(&self, other: &Self) -> bool {
        self.all == other.all && self.songs == other.songs && self.keep == other.keep && self.unit == other.unit && self.all_bpm == other.all_bpm
    }
}
impl Paces {
    fn clamp(pace: f32) -> f32 {
        if pace.is_finite() { pace.clamp(*SONG_PACE.start(), *SONG_PACE.end()) } else { 1. }
    }
    /// The pace of a song without an override of its own.
    pub fn global_pace(&self, uri: &str) -> f32 {
        if self.unit == TempoUnit::Bpm {
            if let (Some(target), Some(&own)) = (self.all_bpm, self.bpms.get(uri)) {
                if target.is_finite() && target > 0. && own.is_finite() && own > 0. {
                    return Self::clamp(target / own);
                }
            }
        }
        Self::clamp(self.all)
    }
    pub fn of(&self, uri: &str) -> f32 {
        self.songs.get(uri).copied().map_or_else(|| self.global_pace(uri), Self::clamp)
    }
    /// Gives one song its own pace.
    pub fn set(&mut self, uri: &str, pace: f32) {
        let pace = Self::clamp(pace);
        if (pace - self.global_pace(uri)).abs() < 1e-4 {
            self.songs.remove(uri);
        } else {
            self.songs.insert(uri.into(), pace);
        }
    }
    /// Remembers the BPM a song was recorded at. Returns whether it changed.
    pub fn record_bpm(&mut self, uri: &str, bpm: f32) -> bool {
        if !(bpm.is_finite() && bpm > 0.) {
            return false;
        }
        self.bpms.insert(uri.into(), bpm) != Some(bpm)
    }
    /// Changes what the global tempo is measured in, keeping the current song's tempo if its own BPM is known.
    pub fn switch_unit(&mut self, unit: TempoUnit, own: Option<f32>) {
        if unit == self.unit {
            return;
        }
        let own = own.filter(|bpm| bpm.is_finite() && *bpm > 0.);
        match (self.unit, unit) {
            (TempoUnit::Percent, TempoUnit::Bpm) if self.all != 1. => {
                if let Some(own) = own {
                    self.all_bpm = Some(own * self.all);
                    self.all = 1.;
                }
            }
            (TempoUnit::Bpm, TempoUnit::Percent) => {
                if let Some(own) = own {
                    if let Some(target) = self.all_bpm.take() {
                        self.all = Self::clamp(target / own);
                    }
                }
            }
            _ => {}
        }
        self.unit = unit;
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
        let same = *self.paces == paces;
        if same && self.paces.bpms == paces.bpms {
            return;
        }
        let pace = |paces: &Paces| self.state.now_playing.as_ref().map(|t| paces.pace(t));
        let moves = !same || pace(&self.paces) != pace(&paces);
        self.paces = Arc::new(paces);
        if !self.is_away() {
            self.queue.paces = self.paces.clone()
        }
        if moves && self.state.now_playing.as_ref().is_some_and(|t| self.pace(t) != 1.) {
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

    #[test]
    fn a_bpm_target_is_the_same_tempo_for_every_song() {
        let mut p = Paces::default();
        assert_eq!(p.unit, TempoUnit::Bpm);
        assert_eq!(p.of("a"), 1.);
        p.all_bpm = Some(89.);
        p.record_bpm("a", 100.);
        p.record_bpm("b", 178.);
        p.record_bpm("c", 50.);
        assert!((p.of("a") - 0.89).abs() < 1e-6);
        assert!((p.of("b") - 0.5).abs() < 1e-6);
        assert!((p.of("c") - 1.5).abs() < 1e-6, "clamped to the fastest allowed pace");
        assert_eq!(p.of("unknown"), 1., "a song without a known tempo keeps its own");
        p.set("a", p.of("a"));
        assert!(p.songs.is_empty(), "the global pace is not stored as an override");
        p.set("a", 1.2);
        assert_eq!(p.songs.len(), 1);
        assert_for(p.of("a"), 1.2);
        p.songs.clear();
        p.unit = TempoUnit::Percent;
        p.all = 1.25;
        assert_eq!(p.of("a"), 1.25);
        assert_eq!(p.of("unknown"), 1.25);
        p.record_bpm("a", 100.);
        assert!(p.record_bpm("a", 100.) == false);
        let saved = serde_json::to_string(&p).unwrap();
        assert!(!saved.contains("bpms"), "learned BPMs are not persisted");
        assert_eq!(serde_json::from_str::<Paces>(&saved).unwrap(), p);
        // Comparing settings ignores the learned BPM cache.
        let mut q = p.clone();
        q.bpms.insert("x".into(), 120.);
        assert_eq!(p, q);
    }

    #[test]
    fn the_next_song_gets_the_same_bpm_once_it_is_known() {
        let mut p = Paces::default();
        p.all_bpm = Some(89.);
        assert_eq!(p.of("next"), 1., "without its own BPM it keeps its tempo");
        assert!(p.record_bpm("next", 120.));
        assert_for(p.of("next"), 89. / 120.);
        assert!(p.record_bpm("slow", 40.));
        assert_for(p.of("slow"), 1.5);
        assert_for(p.of("fast"), 1.);
        // A song of its own stays where it was set.
        p.set("next", 1.2);
        assert_for(p.of("next"), 1.2);
        p.record_bpm("next", 100.);
        assert_for(p.of("next"), 1.2);
    }

    #[test]
    fn switching_the_unit_keeps_the_current_songs_tempo() {
        let mut p = Paces::default();
        p.record_bpm("a", 100.);
        p.unit = TempoUnit::Percent;
        p.all = 1.25;
        p.switch_unit(TempoUnit::Bpm, Some(100.));
        assert_eq!((p.unit, p.all_bpm, p.all), (TempoUnit::Bpm, Some(125.), 1.));
        assert_for(p.of("a"), 1.25);
        p.switch_unit(TempoUnit::Percent, Some(100.));
        assert_eq!((p.unit, p.all_bpm, p.all), (TempoUnit::Percent, None, 1.25));
        assert_for(p.of("a"), 1.25);
        // Without a known BPM there is no number to convert.
        let mut p = Paces::default();
        p.all_bpm = Some(89.);
        p.switch_unit(TempoUnit::Percent, None);
        assert_eq!((p.unit, p.all, p.all_bpm), (TempoUnit::Percent, 1., Some(89.)));
    }
    fn assert_for(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-5, "{a} instead of {b}");
    }
}
