//! After a long pause a song does not go on in the middle of a word, but a little earlier: where the line began
//! that was sung, or the bar. Where that is only the listener's side knows, which has the lyrics.
use super::*;

/// A shorter pause goes on exactly where it was.
const LONG: Duration = Duration::from_secs(30);
/// Nobody goes back further than this.
pub const MOST_BACK: u64 = 10_000;
/// How long the music takes to be there again.
const RISE: Duration = Duration::from_millis(350);
/// The place of a pause may still have been on its way to whoever looked for the line.
const NEAR: u64 = 1500;

/// Where a song goes on that was paused at `at_ms`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GoOn {
    pub generation: u64,
    pub at_ms: u64,
    pub from_ms: u64,
}
/// A part of the song that is played once more.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Again {
    pub from_ms: u64,
    pub until_ms: u64,
}

/// The pause that is on, or the last one.
#[derive(Default)]
pub(super) struct Rest {
    /// Nothing for a song that was already paused when the player began.
    since: Option<Instant>,
    /// The listener has looked for a place since, and means that one.
    picked: bool,
    go_on: Option<GoOn>,
    rises: bool,
    /// When the stream was started again that had stood still.
    woke: Option<Instant>,
}

impl Engine {
    /// The music has stopped.
    pub(super) fn begin_rest(&mut self) {
        self.rest = Rest { since: Some(Instant::now()), ..Default::default() }
    }
    /// Follows what stops the music and starts it again.
    pub(super) fn keep_rest(&mut self, command: &PlayerCommand) {
        match command {
            PlayerCommand::TogglePause | PlayerCommand::SetPaused(false) if !self.state.is_on() => self.step_back(),
            PlayerCommand::TogglePause | PlayerCommand::SetPaused(true) if self.state.is_on() => self.begin_rest(),
            PlayerCommand::SeekMs(_) => {
                self.rest.picked = true;
                self.state.again = None
            }
            PlayerCommand::Restore { .. } | PlayerCommand::Transfer { .. } => self.rest = Default::default(),
            PlayerCommand::GoOnFrom(g) => self.rest.go_on = Some(*g),
            _ => (),
        }
    }
    /// The music is about to go on. After a long pause it does so from the place that was found for that.
    pub(super) fn step_back(&mut self) {
        let rest = std::mem::take(&mut self.rest);
        self.rest.woke = self.player.as_ref().filter(|p| p.is_let_go()).map(|_| Instant::now());
        let Some(g) = rest.go_on.filter(|g| g.generation == self.state.playback_generation && !rest.picked) else { return };
        let long = rest.since.is_none_or(|at| at.elapsed() >= LONG);
        let at = self.player.as_ref().map(|p| p.position_ms()).or(self.pending_seek);
        let Some(at) = at.filter(|at| long && at.abs_diff(g.at_ms) <= NEAR && self.state.ab_repeat == AbRepeat::Off) else { return };
        if g.from_ms >= at || at - g.from_ms > MOST_BACK + NEAR {
            return;
        }
        match &self.player {
            Some(player) => {
                if player.seek_ms(g.from_ms).is_err() {
                    return;
                }
                player.rise(RISE)
            }
            None => {
                self.defer_seek(Some(g.from_ms), false);
                self.rest.rises = true
            }
        }
        let _ = self.accept_seek(g.from_ms, Ok(()), true);
        self.state.again = Some(Again { from_ms: g.from_ms, until_ms: at });
        // The output has forgotten where it was to jump.
        self.length_after_seek(false);
        self.tell_why(Why::WentBack);
        self.publish()
    }
    pub(super) fn rests_for(&self, time: Duration) -> bool {
        self.rest.since.is_none_or(|at| at.elapsed() >= time)
    }
    /// The output has only just begun to run again after a pause.
    pub(super) fn woke_just_now(&self) -> bool {
        self.rest.woke.is_some_and(|at| at.elapsed() < Duration::from_secs(1))
    }
    /// The song is on its output now.
    pub(super) fn rise_again(&mut self, player: &AudioOutput) {
        if std::mem::take(&mut self.rest.rises) {
            player.rise(RISE)
        }
    }
    /// Another song begins, or the same one somewhere else.
    pub(super) fn keep_again(&mut self) {
        self.state.again = self.state.again.filter(|a| self.pending_seek == Some(a.from_ms))
    }
    /// As if the pause had begun long ago.
    #[cfg(any(test, feature = "lab"))]
    pub(super) fn rest_long(&mut self) {
        self.rest.since = Instant::now().checked_sub(LONG)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{engine, track};

    /// A song that is loaded and was paused at 63 seconds.
    fn paused() -> (Engine, mpsc::Sender<PlayerCommand>) {
        let (mut e, tx) = engine();
        e.state.now_playing = Some(Track { duration_ms: 200_000, ..track("a") });
        e.state.duration_ms = 200_000;
        e.state.playing = true;
        e.state.playback_generation = 5;
        e.keep_rest(&PlayerCommand::TogglePause);
        (e.state.playing, e.state.paused, e.state.position_ms) = (false, true, 63_000);
        e.pending_seek = Some(63_000);
        (e, tx)
    }
    const LINE: GoOn = GoOn { generation: 5, at_ms: 63_000, from_ms: 60_200 };

    #[test]
    fn a_long_pause_goes_on_from_the_line_and_a_short_one_where_it_was() {
        let (mut e, _tx) = paused();
        e.keep_rest(&PlayerCommand::GoOnFrom(LINE));
        e.keep_rest(&PlayerCommand::TogglePause);
        assert_eq!((e.pending_seek, e.state.again), (Some(63_000), None), "that was short");

        let (mut e, _tx) = paused();
        e.keep_rest(&PlayerCommand::GoOnFrom(LINE));
        e.rest_long();
        e.keep_rest(&PlayerCommand::SetPaused(false));
        assert_eq!((e.pending_seek, e.state.position_ms), (Some(60_200), 60_200));
        assert_eq!(e.state.again, Some(Again { from_ms: 60_200, until_ms: 63_000 }));
        // It stays known while the song is loaded, and only then.
        let song = e.state.now_playing.clone().unwrap();
        e.begin_track(song.clone());
        assert!(e.state.again.is_some());
        e.pending_seek = None;
        e.begin_track(song);
        assert!(e.state.again.is_none());
    }

    #[test]
    fn a_place_that_was_looked_for_is_meant() {
        let go = |change: &dyn Fn(&mut Engine), line: GoOn| {
            let (mut e, _tx) = paused();
            e.keep_rest(&PlayerCommand::GoOnFrom(line));
            e.rest_long();
            change(&mut e);
            e.keep_rest(&PlayerCommand::TogglePause);
            e.pending_seek
        };
        let far = Some(63_000);
        assert_eq!(go(&|_| (), LINE), Some(60_200));
        assert_eq!(go(&|e| e.keep_rest(&PlayerCommand::SeekMs(63_000)), LINE), far, "that very place");
        assert_eq!(go(&|e| e.state.playback_generation = 6, LINE), far, "another song");
        assert_eq!(go(&|e| e.pending_seek = Some(80_000), LINE), Some(80_000), "moved from elsewhere");
        assert_eq!(go(&|_| (), GoOn { from_ms: 40_000, ..LINE }), far, "too far back");
        assert_eq!(go(&|_| (), GoOn { from_ms: 63_000, ..LINE }), far);
        assert_eq!(go(&|e| _ = e.state.ab_repeat.apply(AbRepeatAction::SetStart, 61_000, 200_000), LINE), far, "between two marks");
    }
}
