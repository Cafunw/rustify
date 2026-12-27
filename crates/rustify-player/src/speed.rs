//! Music that goes slower or faster than it was recorded, for every song until the listener changes it back.
use super::*;
use rustify_audio::Way;

pub const SLOWEST: f32 = 0.5;
pub const FASTEST: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speed {
    pub speed: f32,
    /// The key of the song stays. Otherwise it moves along, as on a record.
    pub keep: bool,
}
impl Default for Speed {
    fn default() -> Self {
        Self { speed: 1., keep: true }
    }
}
impl Speed {
    pub fn new(speed: f32, keep: bool) -> Self {
        Self { speed: if speed.is_finite() { speed.clamp(SLOWEST, FASTEST) } else { 1. }, keep }
    }
    /// By how many semitones songs sound higher.
    pub fn shift(self) -> f32 {
        if self.keep { 0. } else { 12. * self.speed.log2() }
    }
}

impl Engine {
    /// How fast a song goes, and what becomes of its pitch.
    fn pace_of(&self, track: &Track) -> (f32, Way) {
        let Speed { speed, keep } = self.state.song_speed;
        match () {
            // A speaker in the network has the whole file, and plays it as it is.
            _ if self.is_away() => (1., Way::Record),
            _ if is_speech(track) => (self.state.pace, Way::Speech),
            _ if track.narration.is_some() => (1., Way::Record),
            _ => (speed, if keep { Way::Music } else { Way::Record }),
        }
    }
    /// Tells `player` about the song it begins with.
    pub(super) fn begin_at_speed(&mut self, player: &AudioOutput) {
        self.speed_due = false;
        if let Some((pace, way)) = self.state.now_playing.as_ref().map(|t| self.pace_of(t)).filter(|p| p.0 != 1.) {
            player.set_pace(pace, way);
        }
    }
    /// Two songs that sound together go at the speed of their blend, so what is new waits for its end.
    pub(super) fn apply_speed(&mut self) {
        let (Some(player), Some(now)) = (&self.player, &self.state.now_playing) else { return };
        let (pace, way) = self.pace_of(now);
        self.speed_due = !player.set_pace(pace, way) && player.is_mixing();
        if !self.speed_due {
            // The output goes on from here without the jumps it knew.
            self.length_after_seek(false)
        }
    }
    pub(super) fn set_speed(&mut self, to: Speed) {
        let to = Speed::new(to.speed, to.keep);
        if self.state.song_speed == to {
            return;
        }
        self.state.song_speed = to;
        self.queue.speed = if self.is_away() { 1. } else { to.speed };
        if to.speed != 1. {
            // What waits for its bar would come in at its own speed.
            self.join_at_once();
        }
        self.apply_speed();
        self.sync_queue_state();
        self.publish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{mix, play, title, until};

    #[test]
    fn songs_go_at_the_speed_that_is_asked_for() {
        let (player, _) = play(0);
        assert_eq!(player.snapshot().speed(), 1.);
        player.send(PlayerCommand::SetSpeed(Speed::new(1.5, true)));
        let fast = until(&player, "the speed", |s| s.speed() == 1.5);
        // Without a mix, and with less time to wait for the end.
        assert_eq!((fast.duration_ms, title(&fast)), (3_000, "a"));
        let start = Instant::now();
        let from = fast.position_ms;
        let second = until(&player, "the next song", |s| title(s) == "b" && s.position_ms > 300);
        let took = start.elapsed().as_millis() as u64;
        assert!(took < 3_000 - from + 300, "{took} ms from {from}");
        assert!(!second.mixing && second.speed() == 1.5, "it stays from song to song");
        player.send(PlayerCommand::SetSpeed(Speed::default()));
        until(&player, "the usual speed", |s| s.speed() == 1.);
    }
    #[test]
    fn a_blend_that_sounds_comes_to_its_end_first() {
        let (player, tracks) = play(0);
        player.send(mix(&tracks[..2]));
        until(&player, "the blend", |s| s.mixing);
        player.send(PlayerCommand::SetSpeed(Speed::new(0.5, false)));
        let slow = until(&player, "the end of it", |s| s.speed() == 0.5 && !s.mixing && title(s) == "b");
        let (from, start) = (slow.position_ms, Instant::now());
        let later = until(&player, "half a second", |s| s.position_ms > from + 300);
        let went = (later.position_ms - from) as f32 / start.elapsed().as_millis() as f32;
        assert!(went < 0.8, "{went}");
        assert!((Speed::new(0.5, false).shift() + 12.).abs() < 1e-3 && Speed::new(f32::NAN, true).speed == 1.);
    }
}
