//! While a speaker in the network gets the sound, only files of this computer can be played: the songs of
//! Spotify stay where the listener is signed in. The queue goes past them.
use super::*;
pub use rustify_audio::{is_away, AWAY, CLOCK};

/// The error of a song that was chosen and cannot go there.
pub const ONLY_FILES: &str = "Only files of this computer can be played there";

/// How the song that is about to play was come by.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Way {
    /// The listener wants exactly this one.
    #[default]
    Chosen,
    On,
    Back,
}
impl Way {
    pub(super) fn follow(&mut self, command: &PlayerCommand) {
        use PlayerCommand as C;
        match command {
            C::Next => *self = Self::On,
            C::Previous => *self = Self::Back,
            C::PlayContext { .. } | C::PlayTrack(_) | C::PlayOnce(_) | C::Transfer { .. } | C::Restore { .. } | C::PlayUpcoming(_) | C::SetOutput(_)
            | C::TogglePause | C::SetPaused(_) | C::SeekMs(_) => *self = Self::Chosen,
            _ => {}
        }
    }
}

pub(super) fn can_go(track: &Track) -> bool {
    track.narration.is_none() && rustify_core::local_files::is_local_uri(&track.uri)
}

impl QueueModel {
    /// The next file in the queue, and the songs of Spotify before it are over. Without one the queue stays as it is.
    fn next_file(&mut self) -> Option<Track> {
        let again = self.repeat == RepeatMode::Context && self.context_tracks.iter().any(|t| can_go(t) && !self.is_passed_over(t));
        if !again && !self.to_come().any(can_go) {
            return None;
        }
        // Enough for the whole queue, and for its context a second time.
        let most = self.up_next.len() + self.after.len() + self.autoplay_tracks.len() + self.context_tracks.len() * 2;
        (0..=most).find_map(|_| self.next_track(true).filter(can_go))
    }
    /// The same on the way back.
    fn last_file(&mut self) -> Option<Track> {
        let most = self.context_tracks.len() + self.autoplay_tracks.len() + 1;
        (0..=most).find_map(|_| self.previous_track().filter(can_go))
    }
}

impl Engine {
    pub(super) fn is_away(&self) -> bool {
        is_away(self.output.as_deref())
    }
    /// The output of this computer, for what is only a preview.
    pub(super) fn own_output(&self) -> Option<&str> {
        self.output.as_deref().filter(|id| !is_away(Some(id)))
    }
    /// What plays there in place of `track`, or `None` if nothing does, which is said.
    pub(super) fn goes_away(&mut self, track: Track, auto: &mut bool) -> Option<Track> {
        if !self.is_away() || can_go(&track) {
            return Some(track);
        }
        let way = if *auto { Way::On } else { self.way };
        let next = match way {
            Way::Chosen => None,
            Way::On => self.queue.next_file(),
            Way::Back => self.queue.last_file().or_else(|| self.queue.next_file()),
        };
        if next.is_none() {
            self.begin_track(track);
            self.release_load(None);
            self.fail(ONLY_FILES.into());
        } else {
            *auto = true;
            self.sync_queue_state()
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(uris: &[&str], start: usize) -> QueueModel {
        let tracks = uris.iter().map(|uri| Track { uri: uri.to_string(), title: uri.to_string(), duration_ms: 1, playable: true, ..Default::default() }).collect();
        let mut q = QueueModel::new();
        q.set_context("Mix".into(), "spotify:playlist:mix".into(), tracks, start);
        q
    }
    const FILE: &str = "spotify:local:x:x:a:3";
    const OTHER: &str = "spotify:local:x:x:b:3";

    #[test]
    fn the_queue_goes_past_songs_that_stay_here() {
        let mut q = queue(&["spotify:track:1", FILE, "spotify:track:2", "spotify:track:3", OTHER, "spotify:track:4"], 1);
        let uri = |t: Option<Track>| t.map(|t| t.uri);
        assert_eq!(uri(q.next_file()).as_deref(), Some(OTHER));
        assert_eq!(uri(q.last_file()).as_deref(), Some(FILE));
        q.next_file();
        assert!(q.next_file().is_none() && q.context_index == 4, "nothing is thrown away when nothing can go");
        q.repeat = RepeatMode::Context;
        assert_eq!(uri(q.next_file()).as_deref(), Some(FILE));
        let mut none = queue(&["spotify:track:1", "spotify:track:2"], 0);
        none.repeat = RepeatMode::Context;
        assert!(none.next_file().is_none())
    }

    #[test]
    fn only_a_song_that_was_chosen_is_refused() {
        let mut way = Way::default();
        way.follow(&PlayerCommand::Next);
        way.follow(&PlayerCommand::SetVolume(0.5));
        assert_eq!(way, Way::On);
        way.follow(&PlayerCommand::PlayUpcoming(3));
        assert_eq!(way, Way::Chosen)
    }
}
