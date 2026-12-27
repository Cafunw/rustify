//! A song that somebody asks for while another one plays waits for the next bar of that one, and comes in on it. A
//! short blend if the tempo of the two fits, and otherwise a cut with the echo of the last beat.
use super::*;
use rustify_core::mix::{matched, Grid};

/// The longest wait for a bar. When none begins until then, the next beat will do.
pub const LONGEST_WAIT: u64 = 1_000;
/// How much longer it may take a song to load.
const LATE: u64 = 500;
/// What the output needs to have the next song ready.
const LEAD: u64 = 160;
/// Too late for a beat that is this close.
const CLOSE: u64 = 60;
/// Who skips again within this time looks for a song, and does not want to wait for each.
const SKIMS: Duration = Duration::from_millis(1_500);
/// Two presses this close mean two songs. Later on the second one means that it takes too long.
const TWICE: Duration = Duration::from_millis(350);
/// As far into a song as its first beat may be to begin there. What is before it is not heard.
const PICKUP: u64 = 1_000;

/// A song that comes in at the next bar of the one that plays.
#[derive(Clone, Debug)]
pub struct Joining {
    pub track: Arc<Track>,
    pub since: Instant,
    pub until: Instant,
}
#[derive(Default)]
pub(super) struct OnBeat {
    /// The beats of the songs that somebody may go to or come from now.
    pub(super) grids: Vec<(String, Arc<Grid>)>,
    turn: Option<Turn>,
    /// When a song was asked for the last time.
    asked: Option<Instant>,
}
struct Turn {
    track: Track,
    /// Where in the song that plays it was asked for, and where it comes in.
    from_ms: u64,
    at_ms: u64,
    load: Option<Arc<Load>>,
}

/// The first bar that begins soon after `pos` and not after `until`, or else the first beat.
fn next_beat(beats: &[(u32, bool)], pos: u64, until: u64) -> Option<u64> {
    let first = beats.partition_point(|b| (b.0 as u64) < pos + LEAD);
    // The slowest songs have less than one beat in a second.
    let soon = |until: u64| beats[first..].iter().take_while(move |b| b.0 as u64 <= until);
    soon(until).find(|b| b.1).or_else(|| soon(until + LEAD).next()).map(|b| b.0 as u64)
}
/// How long a beat takes around the `n`th.
fn beat_ms(beats: &[(u32, bool)], n: usize) -> Option<f32> {
    let some = &beats[n.saturating_sub(4)..(n + 9).min(beats.len())];
    let (first, last) = (some.first()?, some.last()?);
    Some((last.0 - first.0) as f32 / (some.len() - 1) as f32).filter(|ms| (200. ..=2_000.).contains(ms))
}
/// Where a song begins so that a beat comes first.
fn enters(beats: &[(u32, bool)], beat: f32) -> u64 {
    let soon = |b: &&(u32, bool)| b.0 as u64 <= PICKUP;
    let first = beats.iter().take_while(soon).find(|b| b.1).or_else(|| beats.iter().take_while(soon).next());
    // Without one it begins in time, so that they meet once they are there.
    first.map(|b| b.0 as u64).or_else(|| Some((beats.first()?.0 as f32 % beat) as u64)).unwrap_or(0)
}
/// How a song with the beats of `a` goes over at `at` into one with those of `b`, if they are known.
fn join(a: &Grid, at: u64, b: Option<&Grid>) -> Blend {
    let n = a.beats.partition_point(|x| (x.0 as u64) < at);
    let beat = beat_ms(&a.beats, n).unwrap_or(500.);
    let fits = b.and_then(|b| {
        let own = beat_ms(&b.beats, 0)?;
        Some((matched(60_000. / beat, 60_000. / own)?, enters(&b.beats, own)))
    });
    let Some((speed, enter_ms)) = fits else {
        return Blend {
            leave_ms: at,
            length_ms: (beat * 3.) as u64,
            speed: 1.,
            tail: true,
            echo_ms: (beat * 0.75).min(1_000.) as u32,
            echo_amount: 0.42,
            echo_feedback: 0.38,
            ..Default::default()
        };
    };
    let mut bars = a.beats[n..].iter().enumerate().filter(|(_, b)| b.1).map(|(i, _)| i);
    let bar = beat * bars.next().zip(bars.next()).map_or(4, |(from, to)| to - from) as f32;
    let bars = if bar < 1_400. { 2 } else { 1 };
    Blend {
        leave_ms: at,
        enter_ms,
        length_ms: (bar * bars as f32) as u64,
        bars,
        speed,
        volume: VolumeBlend::CutInFadeOut,
        eq: EqBlend::BassSwapAtStart,
        ..Default::default()
    }
}

impl Engine {
    pub(super) fn beats_of(&self, uri: &str) -> Option<&Arc<Grid>> {
        self.on_beat.grids.iter().find(|(u, g)| u == uri && !g.beats.is_empty()).map(|(_, g)| g)
    }
    /// Has the song in `pending` wait for the next bar, while everything looks as `before`. `false` when it has to
    /// come at once: in a pause, without beats, or for somebody who skips on and on.
    pub(super) fn wait_for_bar(&mut self, before: PlayerState) -> bool {
        let skims = self.on_beat.asked.replace(Instant::now()).is_some_and(|at| at.elapsed() < SKIMS);
        let (Some(track), Some(now), Some(player)) = (&self.pending, &self.state.now_playing, &self.player) else { return false };
        if skims || !self.state.is_playing() || self.state.mixing || self.state.ab_repeat != AbRepeat::Off || self.pending_seek.is_some()
            || self.queue.speed != 1. || track.uri == now.uri || track.narration.is_some() || is_speech(track) || self.preview.is_some() || player.is_lost()
            || self.jumps_within(player.position_ms(), LONGEST_WAIT + LATE + LEAD)
        {
            return false;
        }
        let pos = player.position_ms();
        let at = self.beats_of(&now.uri).and_then(|grid| next_beat(&grid.beats, pos, pos + LONGEST_WAIT));
        // One that was to be mixed in here has no place any more.
        let Some(at) = at.filter(|_| player.drop_next()) else { return false };
        let blend = self.join_at(at, &now.uri, track);
        let track = self.pending.take().unwrap();
        self.ask_level(&track);
        let load = (!rustify_core::local_files::is_local_uri(&track.uri) && self.cache.open(&track.uri).is_none())
            .then(|| self.loader.open(&track.uri, true));
        let since = Instant::now();
        let joining = Joining { track: Arc::new(track.clone()), since, until: since + Duration::from_millis(at - pos) };
        self.coming = Some(ComingSong { track: track.clone(), blend, stage: ComingStage::Fetching });
        self.on_beat.turn = Some(Turn { track, from_ms: pos, at_ms: at, load });
        // What the queue did on its way to that song is true already.
        let whys = self.state.whys.clone();
        self.state = PlayerState { joining: Some(joining), whys, ..before };
        self.publish();
        true
    }
    fn join_at(&self, at: u64, from: &str, to: &Track) -> Blend {
        let none = Arc::new(Grid::default());
        let beats = self.beats_of(&to.uri);
        let mut blend = join(self.beats_of(from).unwrap_or(&none), at, beats.map(|g| &**g));
        // One that begins later than it was recorded does so on a beat of its own.
        if let Some(start) = self.start_of(to).filter(|start| *start > blend.enter_ms) {
            let after = beats.map_or(&[][..], |g| &g.beats[g.beats.partition_point(|b| (b.0 as u64) < start)..]);
            let soon = after.iter().take_while(|b| b.0 as u64 <= start + PICKUP);
            blend.enter_ms = soon.clone().find(|b| b.1).or(soon.clone().next()).map_or(start, |b| b.0 as u64)
        }
        blend
    }
    /// Whether a song waits for its bar.
    pub(super) fn joins(&self) -> bool {
        self.on_beat.turn.is_some()
    }
    /// Lets go of the song that waits. Another one is on its way, or none.
    pub(super) fn drop_joining(&mut self) -> Option<Track> {
        let turn = self.on_beat.turn.take()?;
        self.state.joining = None;
        self.coming = None;
        if let Some(player) = &self.player {
            player.drop_next();
        }
        Some(turn.track)
    }
    /// The song that waits comes now. `false` when there is none.
    pub(super) fn join_at_once(&mut self) -> bool {
        let Some(track) = self.drop_joining() else { return false };
        self.pending = Some(track);
        self.pending_auto = false;
        self.pending_seek = None;
        self.sync_queue_state();
        true
    }
    /// A command while a song waits for its bar. Returns what is left to do. If `pending` is set after that, it is to
    /// begin at once.
    pub(super) fn while_joining(&mut self, command: PlayerCommand) -> Option<PlayerCommand> {
        if !self.joins() {
            return Some(command);
        }
        match command {
            PlayerCommand::Next if self.on_beat.asked.is_some_and(|at| at.elapsed() < TWICE) => {
                self.drop_joining();
                return Some(command);
            }
            PlayerCommand::Next | PlayerCommand::ReloadAudio => {
                self.on_beat.asked = Some(Instant::now());
                self.join_at_once();
            }
            PlayerCommand::TogglePause | PlayerCommand::SetPaused(true) => {
                self.join_at_once();
                self.pending_paused = true
            }
            PlayerCommand::SeekMs(ms) => {
                self.join_at_once();
                self.pending_seek = Some(ms)
            }
            // It has just begun.
            PlayerCommand::Previous if self.player.as_ref().is_some_and(|p| !p.drop_next()) => return Some(command),
            PlayerCommand::Previous => {
                // The song that plays is the one before it, unless it is of another list.
                let track = self.drop_joining();
                let back = self.queue.previous_track();
                let stays = back.as_ref().zip(self.state.now_playing.as_ref()).is_some_and(|(a, b)| a.uri == b.uri);
                self.sync_queue_state();
                if !stays {
                    self.pending = back.or(track);
                    self.pending_auto = false;
                    self.pending_seek = None
                }
                self.publish()
            }
            PlayerCommand::SetOutput(_) => {
                self.join_at_once();
                if let Some(player) = self.player.take() {
                    player.fade_out(Duration::from_millis(120))
                }
                self.apply_meta_command(command);
            }
            PlayerCommand::SetPaused(false) | PlayerCommand::SetAbRepeat { .. } => (),
            PlayerCommand::PlayContext { .. } | PlayerCommand::PlayTrack(_) | PlayerCommand::PlayOnce(_) | PlayerCommand::PlayUpcoming(_)
            | PlayerCommand::Transfer { .. } | PlayerCommand::Restore { .. } | PlayerCommand::BringBack { .. } | PlayerCommand::Stop => {
                self.drop_joining();
                return Some(command);
            }
            other => return Some(other),
        }
        None
    }
    /// Gets the song that waits into the output, and looks for another beat when it is late for its own.
    pub(super) fn prepare_joining(&mut self, pos: u64) {
        let (Some(turn), Some(coming), Some(player)) = (&self.on_beat.turn, &self.coming, &self.player) else {
            // Without either of them there is nothing to wait for.
            self.join_at_once();
            return;
        };
        let ready = matches!(coming.stage, ComingStage::Ready(..));
        let (mut at, song) = (turn.at_ms, turn.track.clone());
        let Some(now) = self.state.now_playing.as_ref().map(|t| t.uri.clone()) else { return };
        if matches!(coming.stage, ComingStage::Failed) || player.is_finished() || player.is_lost() {
            self.join_at_once();
            return;
        }
        // An output takes a song a little before it is heard.
        if if ready { pos > at + 2 * CLOSE } else { pos + CLOSE > at } {
            let last = turn.from_ms + LONGEST_WAIT + LATE;
            let Some(next) = self.beats_of(&now).and_then(|grid| next_beat(&grid.beats, pos, last)) else {
                self.join_at_once();
                return;
            };
            at = next
        }
        // The beats of the song may be known only now.
        let blend = self.join_at(at, &now, &song);
        let (Some(turn), Some(coming), Some(player)) = (&mut self.on_beat.turn, &mut self.coming, &self.player) else { return };
        if coming.blend != blend && (!ready || at != turn.at_ms || pos + LEAD < at) {
            if ready && !player.update_blend(blend, false) {
                self.join_at_once();
                return;
            }
            coming.blend = blend
        }
        let load = turn.load.clone();
        if at != turn.at_ms {
            turn.at_ms = at;
            if let Some(joining) = &mut self.state.joining {
                joining.until = Instant::now() + Duration::from_millis(at - pos)
            }
            self.publish()
        }
        self.open_coming(load.as_deref())
    }
    /// The song that waited is the one that is heard now. `false` when none did.
    pub(super) fn joined(&mut self) -> bool {
        let Some(turn) = self.on_beat.turn.take() else { return false };
        self.state.joining = None;
        self.transfer_sync = None;
        self.keep_again();
        // What the other one still has to say is in the output already.
        self.release_load(None);
        self.active = turn.load;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{play, title, until};

    /// Bars of four beats at `bpm`, the first one at `from`.
    fn grid(bpm: f32, from: u32, beats: usize) -> Arc<Grid> {
        Arc::new(Grid { beats: (0..beats).map(|n| (from + (n as f32 * 60_000. / bpm) as u32, n % 4 == 0)).collect(), wave: Vec::new() })
    }

    #[test]
    fn it_waits_for_a_bar_but_never_long() {
        // A bar takes two seconds.
        let g = grid(120., 0, 40);
        let next = |pos: u64| next_beat(&g.beats, pos, pos + LONGEST_WAIT);
        assert_eq!(next(5_100), Some(6_000), "the bar");
        assert_eq!(next(4_100), Some(4_500), "the bar is too far away");
        assert_eq!(next(5_900), Some(6_500), "there is no time for the bar");
        assert_eq!(next(19_600), None, "the last beat was before");
        let slow = grid(62., 0, 40);
        assert!((0..20_000).step_by(37).all(|pos| next_beat(&slow.beats, pos, pos + LONGEST_WAIT).is_some_and(|at| at - pos <= LONGEST_WAIT + LEAD)));
    }

    #[test]
    fn songs_of_one_tempo_blend_and_others_are_cut() {
        let a = grid(120., 0, 40);
        let same = join(&a, 6_000, Some(&grid(125., 300, 40)));
        assert_eq!((same.leave_ms, same.enter_ms, same.length_ms, same.bars, same.tail), (6_000, 300, 2_000, 1, false));
        assert!((same.speed - 0.96).abs() < 0.001);
        let fast = grid(180., 0, 40);
        assert_eq!(join(&fast, 4_000, Some(&fast)).bars, 2, "one bar is too short");
        for other in [Some(grid(97., 0, 40)), Some(Arc::new(Grid::default())), None] {
            let cut = join(&a, 6_000, other.as_deref());
            assert_eq!((cut.tail, cut.speed, cut.enter_ms, cut.length_ms, cut.echo_ms), (true, 1., 0, 1_500, 375));
        }
        // A long beginning without beats is heard, from where the beats would fall together.
        assert_eq!(join(&a, 6_000, Some(&grid(120., 12_340, 40))).enter_ms, 340);
    }

    #[test]
    fn the_next_song_comes_in_on_the_bar() {
        let (player, tracks) = play(0);
        // Bars begin at 0.2 and 1.8 seconds, beats every 0.4.
        player.send(PlayerCommand::SetGrids(tracks.iter().map(|t| (t.uri.clone(), grid(150., 200, 7))).collect()));
        until(&player, "a second", |s| s.position_ms > 1_000);
        player.next();
        let waits = until(&player, "the wait", |s| s.joining.is_some());
        let j = waits.joining.as_ref().unwrap();
        assert_eq!((title(&waits), j.track.title.as_str(), waits.context_index), ("a", "b", 0));
        assert!(j.until - j.since <= Duration::from_millis(LONGEST_WAIT));
        let came = until(&player, "the change", |s| {
            assert!(s.is_playing(), "it never stops");
            s.joining.is_none()
        });
        assert_eq!((title(&came), came.context_index, came.mixing, came.finished_serial), ("b", 1, true, waits.finished_serial));
        assert!(came.mixing_from.is_none() && came.playback_generation != waits.playback_generation);
        until(&player, "the end of the blend", |s| !s.mixing && title(s) == "b");
    }

    #[test]
    fn a_song_with_a_start_of_its_own_comes_in_on_a_beat_after_it() {
        let (player, tracks) = play(0);
        player.send(PlayerCommand::SetGrids(tracks.iter().map(|t| (t.uri.clone(), grid(150., 200, 7))).collect()));
        let mut marks = Marks::default();
        marks.set(&tracks[1].uri, Mark { from: 700, to: 0 });
        player.send(PlayerCommand::SetMarks(marks));
        until(&player, "a second", |s| s.position_ms > 1_000);
        player.next();
        let came = until(&player, "the change", |s| title(s) == "b");
        assert!(came.mixing && (1_000..1_300).contains(&came.position_ms), "{}", came.position_ms);
        // At another speed no song waits for a beat.
        until(&player, "the end of the blend", |s| !s.mixing);
        player.send(PlayerCommand::SetSpeed(Speed::new(1.25, true)));
        std::thread::sleep(SKIMS);
        player.next();
        until(&player, "the one after that", |s| {
            assert!(s.joining.is_none());
            title(s) != "b"
        });
    }

    #[test]
    fn a_second_press_skips_at_once_and_going_back_calls_it_off() {
        let (player, tracks) = play(0);
        let slow = Arc::new(Grid { beats: (0..4).map(|n| (n * 900, false)).collect(), wave: Vec::new() });
        player.send(PlayerCommand::SetGrids(vec![(tracks[0].uri.clone(), slow)]));
        until(&player, "the music", |s| s.position_ms > 950);
        player.next();
        until(&player, "the wait", |s| s.joining.is_some());
        player.previous();
        let stays = until(&player, "to go on", |s| s.joining.is_none());
        assert_eq!((title(&stays), stays.context_index, stays.is_playing()), ("a", 0, true));
        // Whoever skips on and on does not wait.
        player.next();
        let b = until(&player, "the next one", |s| {
            assert!(s.joining.is_none());
            title(s) == "b" && s.playing
        });
        assert_eq!(b.context_index, 1);
        std::thread::sleep(SKIMS);
        // Nobody knows the beats of this one.
        player.next();
        until(&player, "the one after that", |s| {
            assert!(s.joining.is_none());
            title(s) == "c" && s.playing
        });
        std::thread::sleep(Duration::from_millis(600));
        player.send(PlayerCommand::Previous);
        until(&player, "to be back", |s| title(s) == "b" && s.playing);
    }

    #[test]
    fn a_pause_or_a_second_press_ends_the_wait() {
        for (paused, quick) in [(false, false), (true, false), (false, true)] {
            let (player, tracks) = play(0);
            let far = Arc::new(Grid { beats: vec![(0, true), (2_600, true)], wave: Vec::new() });
            player.send(PlayerCommand::SetGrids(vec![(tracks[0].uri.clone(), far)]));
            until(&player, "the music", |s| s.position_ms > 1_650);
            player.next();
            let beat = until(&player, "the wait", |s| s.joining.is_some()).joining.as_ref().unwrap().until;
            if !quick {
                std::thread::sleep(TWICE)
            }
            player.send(if paused { PlayerCommand::TogglePause } else { PlayerCommand::Next });
            let (song, index) = if quick { ("c", 2) } else { ("b", 1) };
            let after = until(&player, "the next one", |s| title(s) == song && !s.audio_loading);
            assert!(Instant::now() < beat, "it did not wait for the beat");
            assert_eq!((after.context_index, after.paused, after.is_playing()), (index, paused, !paused));
        }
    }
}
