//! An output that is not here: a speaker in the network gets the file itself and plays it. This computer
//! stays quiet, and a song goes on here just as far as that speaker is with it. So the queue, the bar and
//! the lyrics go by what is heard in the room.
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// The ID of this output.
pub const AWAY: &str = "away:";

pub fn is_away(id: Option<&str>) -> bool {
    id == Some(AWAY)
}

/// How far the song may go on. There is one of them, as there is one such output.
pub struct Clock {
    held: AtomicBool,
    /// How far it has to jump ahead, or how long it waits if it is below 0, in ms.
    owed: AtomicI64,
    jumps: AtomicU64,
}
pub static CLOCK: Clock = Clock { held: AtomicBool::new(false), owed: AtomicI64::new(0), jumps: AtomicU64::new(0) };

/// One turn of the output.
pub(crate) const TURN: Duration = Duration::from_millis(10);
/// How many turns it makes up for at a time. The decoder has to keep up.
const RUSH: i64 = 20;

impl Clock {
    /// Nothing goes on until the speaker does.
    pub fn hold(&self, on: bool) {
        self.held.store(on, Relaxed)
    }
    pub fn is_held(&self) -> bool {
        self.held.load(Relaxed)
    }
    /// The speaker is so many ms ahead of the song here, or behind it.
    pub fn differs(&self, ms: i64) {
        self.owed.store(ms, Relaxed)
    }
    /// Counts how often the place in the song was changed by anything but time.
    pub fn jumps(&self) -> u64 {
        self.jumps.load(Relaxed)
    }
    pub(crate) fn jumped(&self) {
        self.owed.store(0, Relaxed);
        self.jumps.fetch_add(1, Relaxed);
    }
    /// How many times the output is filled in this turn.
    pub(crate) fn turns(&self) -> i64 {
        if self.held.load(Relaxed) {
            return 0;
        }
        let turn = TURN.as_millis() as i64;
        let owed = self.owed.load(Relaxed);
        let more = (owed / turn).clamp(-1, RUSH);
        // Somebody may have told of another difference meanwhile, and then that one counts.
        let _ = self.owed.compare_exchange(owed, owed - more * turn, Relaxed, Relaxed);
        1 + more
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_waits_for_its_speaker_and_catches_up() {
        let clock = Clock { held: AtomicBool::new(false), owed: AtomicI64::new(0), jumps: AtomicU64::new(0) };
        assert_eq!(clock.turns(), 1);
        clock.hold(true);
        assert_eq!(clock.turns(), 0);
        clock.hold(false);
        clock.differs(300);
        assert_eq!((clock.turns(), clock.turns(), clock.turns()), (21, 11, 1), "300 ms more, and then as usual");
        clock.differs(-25);
        assert_eq!((clock.turns(), clock.turns(), clock.turns()), (0, 0, 1));
        clock.differs(5000);
        clock.jumped();
        assert_eq!((clock.turns(), clock.jumps()), (1, 1), "what was owed belongs to the old place");
        assert!(is_away(Some(AWAY)) && !is_away(None) && !is_away(Some("Speakers")))
    }
}
