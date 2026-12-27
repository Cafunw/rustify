//! Tells whoever asked for it when there begins and ends something to hear. That comes from the thread of the player,
//! which goes on when no window gets a frame.
use super::*;

/// The next song may take a while to load. After this it is not to come at all.
const LOADS: Duration = Duration::from_secs(60);
/// A pause that is longer lets go of the device. Windows and macOS stay awake as long as a stream is open.
const LETS_GO: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Watch {
    tell: Option<Box<dyn FnMut(bool) + Send>>,
    told: bool,
    /// When it was playing the last time that somebody looked.
    heard: Option<Instant>,
}
impl Watch {
    /// Somebody else is to be told. The one before is let go, with all that it holds.
    pub(super) fn set(&mut self, tell: Option<Box<dyn FnMut(bool) + Send>>) {
        (self.tell, self.told) = (tell, false)
    }
    fn follow(&mut self, state: &PlayerState, now: Instant) {
        if state.is_playing() {
            self.heard = Some(now)
        }
        let on = state.is_on() && self.heard.is_some_and(|at| now.saturating_duration_since(at) < LOADS);
        if on != self.told {
            self.told = on;
            if let Some(tell) = &mut self.tell {
                tell(on)
            }
        }
    }
}
impl Engine {
    /// Called whenever something may have changed, and again and again while a song loads or plays.
    pub(super) fn watch(&mut self) {
        self.watch.follow(&self.state, Instant::now());
        if let Some(player) = self.player.as_ref().filter(|_| self.state.paused && self.rests_for(LETS_GO)) {
            player.let_go()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{engine, track};

    #[test]
    fn it_tells_when_there_is_something_to_hear() {
        let (tx, told) = mpsc::channel();
        let mut w = Watch::default();
        w.set(Some(Box::new(move |on| tx.send(on).unwrap())));
        let start = Instant::now();
        let mut state = PlayerState { now_playing: Some(track("a")), audio_loading: true, ..Default::default() };
        let mut look = |playing, loading, paused, second: u64| {
            (state.playing, state.audio_loading, state.paused) = (playing, loading, paused);
            w.follow(&state, start + Duration::from_secs(second));
            told.try_recv().ok()
        };
        assert_eq!(look(false, true, false, 0), None, "nothing was heard yet");
        assert_eq!(look(true, false, false, 1), Some(true));
        assert_eq!(look(true, false, false, 199), None);
        assert_eq!(look(false, true, false, 200), None, "the next song loads");
        assert_eq!(look(true, false, false, 201), None);
        assert_eq!(look(false, false, true, 210), Some(false));
        assert_eq!(look(true, false, false, 300), Some(true));
        assert_eq!(look(false, true, false, 330), None);
        assert_eq!(look(false, true, false, 361), Some(false), "and does not come");
    }

    #[test]
    fn a_long_pause_lets_go_of_the_device() {
        let (mut e, _tx) = engine();
        let sound = AudioOutput::play_owned(vec![0.5; 44_100 * 2 * 20], 44_100, 2, None, Default::default(), 1., "awake").unwrap();
        e.player = Some(sound);
        e.state.now_playing = Some(track("a"));
        e.state.playing = true;
        e.keep_rest(&PlayerCommand::TogglePause);
        e.player.as_ref().unwrap().pause();
        (e.state.playing, e.state.paused) = (false, true);
        std::thread::sleep(Duration::from_millis(400));
        e.watch();
        assert!(!e.player.as_ref().unwrap().is_let_go(), "it is a short one so far");
        e.rest_long();
        e.watch();
        assert!(e.player.as_ref().unwrap().is_let_go());
        // A device that left meanwhile is only noticed now, and is not waited for.
        e.keep_rest(&PlayerCommand::TogglePause);
        e.player.as_ref().unwrap().resume();
        assert!(!e.player.as_ref().unwrap().is_let_go() && e.woke_just_now());
    }
}
