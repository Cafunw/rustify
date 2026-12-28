//! A song that is made longer or shorter than it is: which jumps it takes, and what came of them so far.
use super::*;
use rustify_audio::{Leap, Places};
use std::sync::Weak;

/// A plan is made for a place so far ahead, because the output has the sound until then.
const AHEAD_MS: u64 = 400;
/// So many jumps are known in advance where there is no end.
const KNOWN: usize = 24;
/// To hear a jump, it begins so long before it.
const BEFORE_MS: f64 = 4_000.;

/// How long a song is to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
    Ms(u64),
    Endless,
}

/// What becomes of the length of the song that plays.
#[derive(Clone, Debug)]
pub struct Longer {
    pub uri: String,
    pub length: Length,
    /// The jumps from the last seek on, in the order they come.
    pub plan: Arc<Vec<Leap>>,
    /// How many of them were taken.
    pub taken: usize,
    /// How much was heard a second time so far, in ms. Less than nothing where parts were left out.
    pub gained: f64,
    /// These are not to be used.
    pub without: Arc<Vec<Leap>>,
}
impl Longer {
    pub fn to_come(&self) -> &[Leap] {
        self.plan.get(self.taken..).unwrap_or_default()
    }
    /// How much the jumps that are still to come add, in ms. `None` where there is no end.
    pub fn adds(&self) -> Option<f64> {
        (self.length != Length::Endless).then(|| self.to_come().iter().map(|l| l.gain()).sum())
    }
    /// How long the song is with everything that was and will be heard twice.
    pub fn total_ms(&self, duration_ms: u64) -> Option<u64> {
        Some((duration_ms as f64 + self.gained + self.adds()?).max(0.) as u64)
    }
}

/// Where the answer goes to: the places, or nothing for a song that cannot be read.
pub type FoundPlaces = Box<dyn FnOnce(Option<Places>) + Send>;

/// The part of it that nobody sees.
#[derive(Default)]
pub(super) struct Lengthening {
    places: Option<Arc<Places>>,
    /// Gone as soon as nobody waits for the places of that song any more.
    wanted: Option<Arc<()>>,
    /// The jump to take first once the song is loaded.
    pub(super) first: Option<Leap>,
    seed: u64,
    /// The output could not take the plan, as another song still faded out.
    waits: bool,
}

impl Engine {
    /// Looks for places that sound alike in a song, next to everything else.
    pub(super) fn find_places(&mut self, uri: String, beats: Vec<(u32, bool)>, found: FoundPlaces) {
        let file = self.cache.open(&uri).or_else(|| self.cache.open(&known_relink(&uri)?)).map(|f| f.1);
        let path = rustify_core::local_files::path_for_uri(&uri);
        // It may still be on its way here.
        let coming = self.active.as_ref().filter(|l| l.uri == uri).and_then(|l| l.audio());
        let wanted = Arc::new(());
        let still: Weak<()> = Arc::downgrade(&wanted);
        self.lengthening.wanted = Some(wanted);
        std::thread::spawn(move || {
            let song = match (file, path, coming) {
                (Some(file), ..) => StreamDecoder::cached(file).ok(),
                (_, Some(path), _) => StreamDecoder::file(&path).ok(),
                (.., Some(audio)) => StreamDecoder::growing(audio).ok(),
                _ => None,
            };
            let places = song.and_then(|song| Places::find(song, &beats, || still.strong_count() > 0));
            found(places)
        });
    }
    /// Makes what plays as long as that, from where it is. `None` gives it back its own length.
    pub(super) fn set_length(&mut self, generation: u64, places: Arc<Places>, length: Option<Length>, without: Vec<Leap>) {
        let Some(track) = self.state.now_playing.as_ref().filter(|t| !is_speech(t) && t.narration.is_none()) else { return };
        // A speaker in the network has the whole file, and plays it as it is.
        if generation != self.state.playback_generation || self.is_away() {
            return;
        }
        let uri = track.uri.clone();
        if self.player.is_none() {
            // It is there, but was not loaded yet. The place tells that it goes on with the same song.
            let at = Some(self.state.position_ms).filter(|ms| *ms > 0 && *ms < self.state.duration_ms).unwrap_or_else(|| self.start_of_this());
            self.pending_seek.get_or_insert(at);
        }
        let gained = self.state.longer.as_ref().map_or(0., |l| l.gained);
        self.state.longer = length.map(|length| Longer { uri, length, plan: Default::default(), taken: 0, gained, without: without.into() });
        self.lengthening.places = length.map(|_| places);
        if length.is_some() && self.state.ab_repeat != AbRepeat::Off {
            self.state.ab_repeat.clear();
            self.refresh_duration();
            // The output takes no jumps while a part goes around.
            self.go_around(self.state.position_ms)
        }
        self.plan_length(None);
        self.publish()
    }
    /// Plays the song from a little before a jump that is then taken.
    pub(super) fn hear_leap(&mut self, generation: u64, leap: Leap) {
        if generation != self.state.playback_generation || self.state.longer.is_none() {
            return;
        }
        let at = (leap.from - BEFORE_MS).max(0.) as u64;
        let Some(player) = &self.player else {
            if !self.state.audio_loading {
                self.lengthening.first = Some(leap);
                (self.pending, self.pending_auto) = (self.state.now_playing.clone(), false);
                self.defer_seek(Some(at), true)
            }
            return;
        };
        if player.seek_ms(at).is_ok() {
            player.resume();
            (self.state.paused, self.state.playing) = (false, true);
            let _ = self.accept_seek(at, Ok(()), true);
            self.plan_length(Some(leap));
            self.publish()
        }
    }
    /// Chooses the jumps from here on, `first` before all others.
    pub(super) fn plan_length(&mut self, first: Option<Leap>) {
        let pace = self.state.now_playing.as_ref().map_or(1., |t| self.pace(t));
        let player = self.player.as_ref();
        let (Some(longer), Some(places)) = (&mut self.state.longer, &self.lengthening.places) else {
            self.lengthening.waits = false;
            return player.map_or((), |p| _ = p.set_leaps(&[]));
        };
        let place = player.map_or(self.pending_seek.unwrap_or(self.state.position_ms), |p| p.position_ms());
        let ahead = AHEAD_MS as f64 * pace.max(1.) as f64;
        let at = first.map_or(place as f64 + ahead, |l| l.to);
        let mut plan = Vec::from_iter(first);
        plan.extend(match longer.length {
            Length::Ms(ms) => {
                let whole = self.state.now_playing.as_ref().map_or(0, |t| t.duration_ms).max(player.map_or(0, |p| p.total_ms()));
                places.plan(at, ms as f64 - whole as f64 - longer.gained - first.map_or(0., |l| l.gain()), &longer.without)
            }
            Length::Endless => {
                self.lengthening.seed = self.lengthening.seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(at as u64 | 1);
                places.wander(at, KNOWN, self.lengthening.seed, &longer.without)
            }
        });
        self.lengthening.waits = player.is_some_and(|p| !p.set_leaps(&plan));
        (longer.plan, longer.taken) = (Arc::new(plan), 0)
    }
    /// The listener went somewhere else in the song. `anew` if it begins again from there.
    pub(super) fn length_after_seek(&mut self, anew: bool) {
        if let Some(longer) = &mut self.state.longer {
            if anew {
                longer.gained = 0.
            }
            self.plan_length(None)
        }
    }
    /// Keeps up with the jumps in the output.
    pub(super) fn follow_leaps(&mut self) {
        if self.lengthening.waits && self.player.as_ref().is_some_and(|p| !p.is_mixing()) {
            self.plan_length(None);
            self.publish()
        }
        let (Some(player), Some(longer)) = (&self.player, &mut self.state.longer) else { return };
        let taken = player.leaps_taken().min(longer.plan.len());
        if taken <= longer.taken {
            return;
        }
        longer.gained += longer.plan[longer.taken..taken].iter().map(|l| l.gain()).sum::<f64>();
        longer.taken = taken;
        if longer.length == Length::Endless && longer.to_come().len() < KNOWN / 2 {
            let at = longer.plan.last().map_or(0., |l| l.to);
            let more = self.lengthening.places.as_ref().map_or_else(Vec::new, |p| p.wander(at, KNOWN, self.lengthening.seed ^ taken as u64 * 77, &longer.without));
            player.add_leaps(&more);
            Arc::make_mut(&mut longer.plan).extend(more)
        }
        let at = player.position_ms();
        let _ = self.accept_seek(at, Ok(()), true);
        self.publish()
    }
    /// Whether the song goes back before it gets to its end.
    pub(super) fn has_leaps_ahead(&self) -> bool {
        self.state.longer.as_ref().is_some_and(|l| l.length == Length::Endless || !l.to_come().is_empty())
    }
    /// Whether it jumps so soon that nothing can be timed by where the song is.
    pub(super) fn jumps_within(&self, pos: u64, ms: u64) -> bool {
        self.state.longer.as_ref().and_then(|l| l.to_come().first()).is_some_and(|l| l.from < (pos + ms) as f64)
    }
    /// Another song has the length it has.
    pub(super) fn end_length(&mut self) {
        self.state.longer = None;
        (self.lengthening.places, self.lengthening.wanted, self.lengthening.waits) = (None, None, false)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::blends::{play, until};
    use rustify_core::local_files::LocalFile;

    const URI: &str = "spotify:local:x:x:long:24";
    /// 24 bars of a second, and two parts of four bars that take turns.
    pub(crate) fn song(dir: &std::path::Path) -> LocalFile {
        let path = dir.join("long.wav");
        let (rate, frames) = (8000u32, 8000 * 24u32);
        let mut wav = b"RIFF".to_vec();
        wav.extend((frames * 2 + 36).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend([rate, rate * 2].map(u32::to_le_bytes).concat());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend((frames * 2).to_le_bytes());
        wav.extend((0..frames).flat_map(|n| {
            let t = n as f32 / rate as f32;
            let half = [0, 5, 7, 3, 9, 2, 10, 6][t as usize % 8];
            let beat = t % 0.25;
            let x = (t * 220. * 2f32.powf(half as f32 / 12.) * std::f32::consts::TAU).sin() * (-beat * 6.).exp();
            ((x * 12_000.) as i16).to_le_bytes()
        }));
        std::fs::write(&path, wav).unwrap();
        LocalFile { uri: URI.into(), path, title: "long".into(), artist: String::new(), album: String::new(), duration_ms: 24_000, playable: true, disk: None }
    }

    fn beats() -> Vec<(u32, bool)> {
        (0..96).map(|n| (n * 250, n % 4 == 0)).collect()
    }
    fn long() -> Track {
        Track { uri: URI.into(), title: "long".into(), playable: true, duration_ms: 24_000, ..Default::default() }
    }
    /// The places of that song, and its generation. It plays then.
    fn found(player: &Player) -> (Arc<Places>, u64) {
        player.send(PlayerCommand::PlayTrack(long()));
        let s = until(player, "the long song", |s| s.playing && s.now_playing.as_ref().is_some_and(|t| t.uri == URI));
        let (tx, rx) = mpsc::channel();
        player.send(PlayerCommand::FindPlaces { uri: URI.into(), beats: beats(), found: Box::new(move |p| { let _ = tx.send(p); }) });
        let places = Arc::new(rx.recv_timeout(Duration::from_secs(20)).unwrap().expect("a song that can be read"));
        assert!(places.can_grow());
        (places, s.playback_generation)
    }

    #[test]
    fn another_song_comes_in_on_the_beat_of_a_longer_one() {
        let (player, tracks) = play(0);
        let grid = rustify_core::mix::Grid { beats: beats(), wave: Vec::new() };
        player.send(PlayerCommand::SetGrids(vec![(URI.into(), Arc::new(grid))]));
        for close in [false, true] {
            let (places, generation) = found(&player);
            // Who asks for songs again and again gets each at once.
            std::thread::sleep(Duration::from_millis(1_600));
            player.send(PlayerCommand::SetLength { generation, places, length: Some(Length::Ms(60_000)), without: Vec::new() });
            let leap = until(&player, "a plan", |s| s.longer.is_some()).longer.as_ref().unwrap().plan[0];
            player.send(PlayerCommand::HearLeap { generation, leap });
            // Shortly before a jump the beats that come are not those of the song, so nobody waits for one.
            let from = leap.from as u64 - if close { 1_000 } else { 3_800 };
            until(&player, "the way to the jump", |s| s.position_ms.abs_diff(from) < 400);
            player.send(PlayerCommand::PlayTrack(tracks[0].clone()));
            let waited = std::cell::Cell::new(false);
            let s = until(&player, "the other song", |s| {
                waited.set(waited.get() || s.joining.is_some());
                s.is_playing() && s.now_playing.as_ref().is_some_and(|t| t.uri == tracks[0].uri)
            });
            assert!(s.longer.is_none() && s.joining.is_none());
            assert_eq!(waited.get(), !close, "close to a jump: {close}")
        }
    }

    #[test]
    fn a_song_that_waits_for_play_gets_longer_too() {
        let (player, _) = play(0);
        let (places, _) = found(&player);
        // As after a start: the song is there, and nothing was loaded for it.
        player.send(PlayerCommand::Stop);
        until(&player, "silence", |s| !s.playing);
        player.send(PlayerCommand::Restore { label: "long".into(), uri: String::new(), tracks: vec![long()], index: 0, position_ms: 6_000, volume: 1. });
        let s = until(&player, "the place", |s| s.position_ms == 6_000);
        player.send(PlayerCommand::SetLength { generation: s.playback_generation, places, length: Some(Length::Ms(60_000)), without: Vec::new() });
        let s = until(&player, "a plan", |s| s.longer.is_some());
        let longer = s.longer.clone().unwrap();
        assert!(!s.is_on() && longer.total_ms(24_000).unwrap().abs_diff(60_000) <= 4_000 && longer.plan[0].from > 6_000., "{longer:?}");
        player.toggle_pause();
        let s = until(&player, "the music", |s| s.is_playing());
        let longer = s.longer.clone().expect("it is as long as it was to be");
        assert!(longer.total_ms(24_000).unwrap().abs_diff(60_000) <= 4_000 && s.position_ms >= 6_000, "{longer:?}");
    }

    #[test]
    fn a_length_that_is_set_in_a_transition_counts_after_it() {
        let (player, tracks) = play(0);
        // It is known by now where it can jump.
        let (places, _) = found(&player);
        let long = long();
        // The first jump comes soon, as the end is near.
        let blend = Blend { enter_ms: 16_000, ..crate::blends::blend(1_500) };
        player.send(PlayerCommand::SetMix { context_uri: "mix".into(), blends: [((tracks[0].uri.clone(), URI.to_owned()), blend)].into() });
        player.play_context("Mix".into(), "mix".into(), vec![tracks[0].clone(), long], 0);
        let s = until(&player, "the transition", |s| s.mixing && s.now_playing.as_ref().is_some_and(|t| t.uri == URI));
        player.send(PlayerCommand::SetLength { generation: s.playback_generation, places, length: Some(Length::Ms(60_000)), without: Vec::new() });
        let during = until(&player, "a plan", |s| s.longer.is_some());
        assert!(during.mixing, "it is not over yet");
        let s = until(&player, "the first jump", |s| s.longer.as_ref().is_some_and(|l| l.taken > 0));
        assert!(!s.mixing && s.now_playing.as_ref().is_some_and(|t| t.uri == URI));
    }

    #[test]
    fn a_song_gets_longer_while_it_plays() {
        let (player, _) = play(0);
        let (places, generation) = found(&player);
        let set = |length, without| player.send(PlayerCommand::SetLength { generation, places: places.clone(), length, without });
        set(Some(Length::Ms(60_000)), Vec::new());
        let s = until(&player, "a plan", |s| s.longer.is_some());
        let longer = s.longer.clone().unwrap();
        let total = longer.total_ms(24_000).unwrap();
        assert!(total.abs_diff(60_000) <= 4_000 && longer.taken == 0, "{longer:?}");
        // One of the jumps is heard, and the song goes on from where it leads to.
        let leap = longer.plan[0];
        player.send(PlayerCommand::HearLeap { generation, leap });
        let s = until(&player, "a jump", |s| s.longer.as_ref().is_some_and(|l| l.taken == 1));
        let now = s.longer.clone().unwrap();
        assert!((now.gained - leap.gain()).abs() < 1. && now.plan[0] == leap, "{now:?}");
        assert!(now.total_ms(24_000).unwrap().abs_diff(60_000) <= 4_000, "{now:?}");
        let s = until(&player, "the other place", |s| s.position_ms.abs_diff(leap.to as u64 + 200) < 400);
        assert!(s.is_playing() && s.playback_generation == generation);
        // Without an end, and without that jump.
        set(Some(Length::Endless), vec![leap]);
        let s = until(&player, "no end", |s| s.longer.as_ref().is_some_and(|l| l.length == Length::Endless));
        let endless = s.longer.clone().unwrap();
        assert!(endless.total_ms(24_000).is_none() && endless.plan.len() >= KNOWN && !endless.plan.contains(&leap));
        // Somewhere else it takes other ones.
        player.send(PlayerCommand::SeekMs(9_000));
        until(&player, "the plan from there", |s| s.longer.as_ref().is_some_and(|l| l.plan[0].from > 9_000.));
        set(None, Vec::new());
        until(&player, "its own length", |s| s.longer.is_none());
        // At another speed it goes on with its jumps, and a part that went around gives them their way.
        set(Some(Length::Ms(60_000)), Vec::new());
        until(&player, "a plan again", |s| s.longer.as_ref().is_some_and(|l| l.length != Length::Endless));
        player.send(PlayerCommand::SetPaces(Paces { all: 1.5, ..Default::default() }));
        player.send(PlayerCommand::SetAbRepeat { generation, action: AbRepeatAction::Span { start_ms: 8_000, end_ms: 9_000 } });
        until(&player, "a part of it", |s| s.longer.is_none() && s.ab_repeat.bounds().is_some() && s.position_ms < 9_200);
        set(Some(Length::Ms(60_000)), Vec::new());
        until(&player, "the plan after the part", |s| s.longer.is_some() && s.ab_repeat.bounds().is_none());
        player.send(PlayerCommand::SetPaces(Paces { all: 1.25, ..Default::default() }));
        let leap = until(&player, "the plan at that speed", |s| s.speed() == 1.25 && s.longer.is_some()).longer.as_ref().unwrap().plan[0];
        player.send(PlayerCommand::HearLeap { generation, leap });
        until(&player, "a jump at that speed", |s| s.longer.as_ref().is_some_and(|l| l.taken == 1));
        until(&player, "the place after it", |s| s.position_ms.abs_diff(leap.to as u64 + 200) < 500);
        player.send(PlayerCommand::SetPaces(Paces::default()));
        // Another song does not get longer.
        set(Some(Length::Endless), Vec::new());
        until(&player, "no end again", |s| s.longer.is_some());
        player.send(PlayerCommand::PlayTrack(Track { uri: "spotify:local:x:x:a:3".into(), title: "a".into(), playable: true, duration_ms: 3000, ..Default::default() }));
        until(&player, "another song", |s| s.playing && s.longer.is_none());
        player.send(PlayerCommand::SetLength { generation, places: places.clone(), length: Some(Length::Endless), without: Vec::new() });
        std::thread::sleep(Duration::from_millis(100));
        assert!(player.snapshot().longer.is_none(), "that was the song before");
    }
}
