//! Skips the silent parts of songs: what comes before the first sound and after the last one, and the minutes before a
//! hidden song. An album that plays in its order keeps the pauses between its songs.
use super::*;
use rustify_core::local_files;
use serde::{Deserialize, Serialize};

/// Longer ones are podcasts and mixes, which take too long to look through.
const LONGEST_MS: u64 = 20 * 60 * 1000;
/// Less silence than this is a part of the music: at the start, in the middle and at the end.
const SHORT: [u32; 3] = [600, 3_000, 1_000];
/// How much of it stays, so that nothing is cut off that is only very quiet: before a sound and after one.
const BEFORE: u32 = 150;
const AFTER: u32 = 700;
/// Songs whose silence is kept in mind.
const KNOWN: usize = 400;

/// Which silent parts are skipped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkipQuiet {
    #[default]
    Off,
    /// What comes before the first sound.
    Start,
    Everywhere,
}

type Spans = Arc<Vec<(u32, u32)>>;
pub(super) struct Quiet {
    on: SkipQuiet,
    known: HashMap<String, Spans>,
    asked: HashSet<String>,
    found: (Sender<(String, Spans)>, Receiver<(String, Spans)>),
    /// One song is looked through at a time.
    turn: Arc<Mutex<()>>,
    looked: Option<Instant>,
}
impl Default for Quiet {
    fn default() -> Self {
        Self { on: SkipQuiet::Off, known: HashMap::new(), asked: HashSet::new(), found: mpsc::channel(), turn: Default::default(), looked: None }
    }
}

/// What is skipped of a song of `length` ms with these silent parts. `edges` tells whether its start and its end are.
fn skipped(quiet: &[(u32, u32)], length: u32, on: SkipQuiet, edges: bool) -> Vec<(u32, u32)> {
    let part = |&(from, to): &(u32, u32)| {
        let (first, last) = (from == 0, to + 60 >= length);
        // A song that is silent all the way has a reason for it.
        if first && last || (first || last) && !edges || on == SkipQuiet::Off || on == SkipQuiet::Start && !first {
            return None;
        }
        let short = SHORT[if first { 0 } else if last { 2 } else { 1 }];
        let part = (if first { 0 } else { from + AFTER }, if last { length } else { to.saturating_sub(BEFORE) });
        (to - from >= short && part.0 < part.1).then_some(part)
    };
    quiet.iter().filter_map(part).collect()
}

impl Engine {
    fn skips(&self, track: &Track) -> Vec<(u32, u32)> {
        let Some(quiet) = self.quiet.known.get(&track.uri).filter(|_| self.quiet.on != SkipQuiet::Off && track.narration.is_none()) else { return Vec::new() };
        // A mix knows where its songs begin and end.
        let edges = self.queue.album_in_order(&track.uri).is_none() && self.queue.next_blend(track).is_none();
        skipped(quiet, track.duration_ms as u32, self.quiet.on, edges)
    }
    /// Tells what is skipped of the song that plays, and where it ends.
    pub(super) fn show_skips(&mut self) -> bool {
        let skips = self.state.now_playing.as_ref().map(|t| self.skips(t)).unwrap_or_default();
        let silence = |t: &Track| skips.last().filter(|s| s.0 > 0 && s.1 as u64 >= t.duration_ms).map(|s| s.0 as u64);
        let ends = self.state.now_playing.as_ref().and_then(|t| self.own_end(t).or_else(|| silence(t)));
        let other = *self.state.skips != skips || self.state.ends_ms != ends;
        if other {
            (self.state.skips, self.state.ends_ms) = (Arc::new(skips), ends)
        }
        other
    }
    pub(super) fn first_sound(&self, track: &Track) -> Option<u64> {
        self.skips(track).first().filter(|s| s.0 == 0).map(|s| s.1 as u64)
    }
    /// Goes on with the next sound when this one is silent for long. Returns the place of it.
    pub(super) fn over_quiet(&mut self, pos: u64) -> Option<u64> {
        if self.state.skips.is_empty() || !self.state.is_playing() || self.state.mixing || self.state.ab_repeat != AbRepeat::Off {
            return None;
        }
        let end = self.state.now_playing.as_ref()?.duration_ms;
        let to = self.state.skips.iter().find(|s| (s.0 as u64..s.1 as u64).contains(&pos) && (s.1 as u64) < end)?.1 as u64;
        self.player.as_ref()?.seek_ms(to).ok()?;
        let _ = self.accept_seek(to, Ok(()), true);
        self.length_after_seek(false);
        self.publish();
        Some(to)
    }
    pub(super) fn skip_quiet(&mut self, on: SkipQuiet) {
        self.quiet.on = on;
        if self.show_skips() {
            self.publish()
        }
    }
    /// Looks through the song that plays once it is there, and then through the next one, so that it can begin with
    /// its first sound.
    pub(super) fn follow_quiet(&mut self, arrived: bool) {
        if self.quiet.on == SkipQuiet::Off {
            return;
        }
        let mut new = false;
        while let Ok((uri, spans)) = self.quiet.found.1.try_recv() {
            if self.quiet.known.len() >= KNOWN {
                self.quiet.known.clear();
                self.quiet.asked.clear()
            }
            new |= self.state.now_playing.as_ref().is_some_and(|t| t.uri == uri);
            self.quiet.known.insert(uri, spans);
        }
        // The queue may have changed as well, and with it whether an album plays in its order.
        let looks = new || self.quiet.looked.is_none_or(|at| at.elapsed() > Duration::from_millis(500));
        if !looks {
            return;
        }
        self.quiet.looked = Some(Instant::now());
        if self.show_skips() {
            self.publish()
        }
        if !arrived {
            return;
        }
        let next = self.queue.peek_next().cloned();
        for track in self.state.now_playing.clone().into_iter().chain(next) {
            self.look_through(&track)
        }
    }
    fn look_through(&mut self, track: &Track) {
        let uri = &track.uri;
        if self.quiet.asked.contains(uri) || !Transpose::moves(uri) || track.narration.is_some() || !(1..=LONGEST_MS).contains(&track.duration_ms) {
            return;
        }
        let local = local_files::is_local_uri(uri);
        let file = if local { None } else { self.cache.open(uri) };
        if !local && file.is_none() {
            return;
        }
        self.quiet.asked.insert(uri.clone());
        let (turn, tell, uri) = (self.quiet.turn.clone(), self.quiet.found.0.clone(), uri.clone());
        std::thread::spawn(move || {
            let _turn = turn.lock();
            let song = match file {
                Some((_, file)) => StreamDecoder::cached(file).ok(),
                None => local_files::path_for_uri(&uri).and_then(|path| StreamDecoder::file(&path).ok()),
            };
            let spans = song.map(rustify_audio::silences).unwrap_or_default();
            _ = tell.send((uri, Arc::new(spans)))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{play, title, until, GAP};
    use SkipQuiet::*;

    #[test]
    fn a_pause_in_the_music_is_not_a_gap() {
        let quiet = [(0, 2_000), (30_000, 32_000), (60_000, 180_000), (238_500, 240_000)];
        let all = |on, edges| skipped(&quiet, 240_000, on, edges);
        assert_eq!(all(Everywhere, true), [(0, 1_850), (60_700, 179_850), (239_200, 240_000)]);
        assert_eq!(all(Everywhere, false), [(60_700, 179_850)], "an album in its order");
        assert_eq!(all(Start, true), [(0, 1_850)]);
        assert!(all(Off, true).is_empty() && all(Start, false).is_empty());
        assert!(skipped(&[(0, 60_000)], 60_000, Everywhere, true).is_empty(), "a minute of silence is one");
        assert!(skipped(&[(0, 400)], 60_000, Everywhere, true).is_empty());
    }
    #[test]
    fn the_silence_in_a_song_is_not_heard() {
        let (player, _) = play(0);
        let gap = local_files::track_for_uri(GAP).unwrap();
        player.send(PlayerCommand::SkipQuiet(Everywhere));
        player.play_track(gap.clone());
        until(&player, "the gap to be known", |s| title(s) == "gap" && s.skips.len() == 1);
        let start = Instant::now();
        let after = until(&player, "the second sound", |s| s.position_ms > 4_500);
        assert_eq!(after.skips.len(), 1);
        assert!(after.skips[0].0.abs_diff(1_200) <= 40 && after.skips[0].1.abs_diff(4_350) <= 40, "{:?}", after.skips);
        assert!(start.elapsed() < Duration::from_millis(2_000), "{:?}", start.elapsed());
        // Switched off it is there again.
        player.send(PlayerCommand::SkipQuiet(Off));
        player.play_track(gap);
        until(&player, "the silence", |s| (2_000..4_000).contains(&s.position_ms) && s.skips.is_empty());
    }
}
