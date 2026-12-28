//! A song that somebody asks for while another one plays waits for the next bar of that one, and comes in on it. A
//! short blend if the tempo of the two fits, and otherwise a cut with the echo of the last beat.
use super::past::Whole;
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
    /// The queue once it is there. Until then the one that is shown stays the one to work with.
    to: Whole,
}
/// How everything was when a song was asked for.
pub(super) struct Before {
    state: PlayerState,
    queue: Whole,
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
    pub(super) fn before(&self) -> Before {
        Before { state: self.state.clone(), queue: self.queue.whole() }
    }
    /// Has the song in `pending` wait for the next bar, while everything is as `before`. `false` when it has to
    /// come at once: in a pause, without beats, or for somebody who skips on and on.
    pub(super) fn wait_for_bar(&mut self, before: Before) -> bool {
        let skims = self.on_beat.asked.replace(Instant::now()).is_some_and(|at| at.elapsed() < SKIMS);
        let (Some(track), Some(now), Some(player)) = (&self.pending, &self.state.now_playing, &self.player) else { return false };
        if skims || !self.state.is_playing() || self.state.mixing || self.state.ab_repeat != AbRepeat::Off || self.pending_seek.is_some()
            || self.pace(now) != 1. || self.pace(track) != 1. || track.uri == now.uri || track.narration.is_some() || is_speech(track) || self.preview.is_some() || player.is_lost()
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
        self.measure(&track.uri);
        let load = (!rustify_core::local_files::is_local_uri(&track.uri) && self.cache.open(&track.uri).is_none())
            .then(|| self.loader.open(&track.uri, true));
        let since = Instant::now();
        let joining = Joining { track: Arc::new(track.clone()), since, until: since + Duration::from_millis(at - pos) };
        self.coming = Some(ComingSong { track: track.clone(), blend, stage: ComingStage::Fetching });
        self.on_beat.turn = Some(Turn { track, from_ms: pos, at_ms: at, load, to: self.queue.whole() });
        self.queue.go_to(before.queue);
        // What the queue did on its way to that song is told already.
        let whys = self.state.whys.clone();
        self.state = PlayerState { joining: Some(joining), whys, ..before.state };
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
    /// Whether it is of another list than the one that plays.
    pub(super) fn joins_another_list(&self) -> bool {
        self.on_beat.turn.as_ref().is_some_and(|t| t.to.revision != self.queue.revision)
    }
    /// Lets go of the song that waits. Another one is on its way, or none.
    fn drop_joining(&mut self) -> Option<Turn> {
        let turn = self.on_beat.turn.take()?;
        self.state.joining = None;
        self.coming = None;
        if let Some(player) = &self.player {
            player.drop_next();
        }
        Some(turn)
    }
    /// The song that waits has its place now, and what comes is what comes after it.
    fn take_turn(&mut self) -> Option<Track> {
        let turn = self.drop_joining()?;
        self.queue.go_to(turn.to);
        self.sync_queue_state();
        Some(turn.track)
    }
    /// The song that waits comes now. `false` when there is none.
    pub(super) fn join_at_once(&mut self) -> bool {
        let Some(track) = self.take_turn() else { return false };
        self.pending = Some(track);
        self.pending_auto = false;
        self.defer_seek(None, false);
        true
    }
    /// The same for a change of the list that is shown. Where its rows are then, unless they are gone.
    fn join_with_rows(&mut self) -> impl Fn(usize) -> Option<usize> {
        let old = if self.joins_another_list() { Default::default() } else { self.state.upcoming.clone() };
        self.join_at_once();
        let new = self.state.upcoming.clone();
        move |n| {
            let uri = &old.get(n)?.track.uri;
            let same = new.iter().enumerate().filter(|(_, u)| u.track.uri == *uri);
            same.map(|(i, _)| i).min_by_key(|i| (i + 1).abs_diff(n))
        }
    }
    /// Changes what comes with the song that waits, and leaves what is shown until then.
    fn change_waiting(&mut self, change: impl FnOnce(&mut QueueModel)) {
        let Some(mut turn) = self.on_beat.turn.take() else { return };
        let shown = self.queue.whole();
        self.queue.go_to(turn.to);
        change(&mut self.queue);
        turn.to = self.queue.whole();
        self.queue.go_to(shown);
        self.on_beat.turn = Some(turn)
    }
    /// Nobody waits any more, and nothing was asked for.
    pub(super) fn call_off(&mut self) {
        if self.joins_another_list() {
            self.keep_nothing()
        }
        if self.drop_joining().is_some() {
            self.publish()
        }
    }
    /// The output has left before the bar. The song that waited is the one to go on with on the next one.
    pub(super) fn begin_unheard(&mut self) -> bool {
        let Some(track) = self.take_turn() else { return false };
        self.defer_seek(None, false);
        self.begin_track(track);
        (self.state.playing, self.state.audio_loading) = (true, false);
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
                self.take_turn();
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
                self.defer_seek(Some(ms), true)
            }
            // It has just begun.
            PlayerCommand::Previous if self.player.as_ref().is_some_and(|p| !p.drop_next()) => {
                self.join_at_once();
                if let Some(back) = self.queue.previous_track() {
                    self.pending = Some(back);
                    self.sync_queue_state()
                }
            }
            PlayerCommand::Previous => self.call_off(),
            PlayerCommand::BringBack { id, .. } if self.joins_another_list() && self.was_kept_last(id) => self.call_off(),
            PlayerCommand::SetOutput(_) => {
                self.join_at_once();
                if let Some(player) = self.player.take() {
                    player.fade_out(Duration::from_millis(120))
                }
                self.apply_meta_command(command);
            }
            PlayerCommand::SetPaused(false) | PlayerCommand::SetAbRepeat { .. } => (),
            PlayerCommand::PlayContext { .. } | PlayerCommand::PlayTrack(_) => {
                self.drop_joining();
                return Some(command);
            }
            PlayerCommand::PlayUpcoming(_) | PlayerCommand::PlayOnce(_) | PlayerCommand::Transfer { .. } | PlayerCommand::Restore { .. }
            | PlayerCommand::BringBack { .. } | PlayerCommand::Stop => {
                self.call_off();
                return Some(command);
            }
            // Those are rows of the list without the skip.
            PlayerCommand::MoveUpcoming { from, to } => {
                let row = self.join_with_rows();
                return row(from).map(|from| PlayerCommand::MoveUpcoming { from, to: row(to).unwrap_or(0) });
            }
            PlayerCommand::InsertUpcoming { at, tracks } => {
                let last = at.min(self.state.upcoming.len()).checked_sub(1);
                let row = self.join_with_rows();
                return Some(PlayerCommand::InsertUpcoming { at: last.and_then(row).map_or(0, |n| n + 1), tracks });
            }
            // Some lists have an order of their own, and are started together with that.
            PlayerCommand::SetShuffle(on) if self.joins_another_list() => self.change_waiting(|queue| queue.set_shuffle(on)),
            PlayerCommand::Guests(Guest::Smart(on)) if self.joins_another_list() => self.change_waiting(|queue| _ = queue.guests(Guest::Smart(on))),
            // What comes after the song that waits is meant.
            PlayerCommand::AddToQueue(_) | PlayerCommand::PlayNext(_) | PlayerCommand::PlayAfter(_) | PlayerCommand::ClearQueue { .. }
            | PlayerCommand::UndoClear | PlayerCommand::ToggleShuffle | PlayerCommand::SetShuffle(_) | PlayerCommand::CycleRepeat
            | PlayerCommand::SetRepeat(_) | PlayerCommand::SetAutoplay(_) | PlayerCommand::SetFreshness { anew: true, .. }
            | PlayerCommand::SetRules(_) | PlayerCommand::AppendDj { .. } | PlayerCommand::Guests(Guest::Smart(_)) => {
                self.join_at_once();
                return Some(command);
            }
            // They have their places between the songs, before and after the skip.
            PlayerCommand::Guests(what) => {
                self.change_waiting(|queue| _ = queue.guests(what.clone()));
                return Some(PlayerCommand::Guests(what));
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
        if player.is_lost() {
            return;
        }
        let ready = matches!(coming.stage, ComingStage::Ready(..));
        let (mut at, song) = (turn.at_ms, turn.track.clone());
        let Some(now) = self.state.now_playing.as_ref().map(|t| t.uri.clone()) else { return };
        if matches!(coming.stage, ComingStage::Failed) || player.is_finished() {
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
        self.queue.go_to(turn.to);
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
        player.send(PlayerCommand::SetPaces(Paces { all: 1.25, ..Default::default() }));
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

    /// Waits for the next beat of the song that plays, which is almost a second away, with what `ask` asks for.
    fn waiting(player: &Player, song: &Track, ask: PlayerCommand) -> Arc<PlayerState> {
        let far = Arc::new(Grid { beats: vec![(0, true), (2_600, true)], wave: Vec::new() });
        player.send(PlayerCommand::SetGrids(vec![(song.uri.clone(), far)]));
        until(player, "the music", |s| s.playing && title(s) == song.title && s.position_ms > 1_650);
        player.send(ask);
        until(player, "the wait", |s| s.joining.is_some())
    }
    fn coming(s: &PlayerState) -> String {
        s.upcoming.iter().map(|u| u.track.title.as_str()).collect()
    }

    #[test]
    fn a_row_is_the_one_that_is_shown_while_a_song_waits() {
        let other = |tracks: &[Track]| PlayerCommand::PlayContext { label: "Other".into(), uri: "spotify:playlist:o".into(), tracks: tracks[2..].to_vec(), start: 0 };
        let row = PlayerCommand::PlayUpcoming;
        let moved = |from, to| PlayerCommand::MoveUpcoming { from, to };
        let put = |at, t: &Track| PlayerCommand::InsertUpcoming { at, tracks: vec![t.clone()] };
        for n in 0..8 {
            let (player, t) = play(0);
            let s = waiting(&player, &t[0], if n < 6 { PlayerCommand::Next } else { other(&t) });
            assert_eq!((title(&s), coming(&s).as_str(), s.context_index), ("a", "bcd", 0));
            let (command, song, then) = match n {
                0 => (row(1), "c", "d"),
                1 => (row(2), "d", ""),
                2 => (moved(2, 1), "b", "dc"),
                // It cannot wait behind another one any more.
                3 => (moved(0, 2), "b", "cd"),
                4 => (put(2, &t[0]), "b", "cad"),
                5 => (PlayerCommand::AddToQueue(t[0].clone()), "b", "acd"),
                6 => (row(0), "b", "cd"),
                _ => (put(2, &t[0]), "c", "ad"),
            };
            player.send(command);
            if n == 3 {
                // Nothing is moved, and the song comes at once.
                std::thread::sleep(Duration::from_millis(50));
            }
            let s = until(&player, "the song", |s| title(s) == song && !s.audio_loading && coming(s) == then);
            assert!(s.is_playing() && s.joining.is_none(), "{n}");
            assert_eq!(s.context_uri == "spotify:playlist:o", n == 7, "{n}");
        }
    }

    #[test]
    fn a_guest_that_comes_while_a_song_waits_stays() {
        let (player, t) = play(0);
        let s = waiting(&player, &t[0], PlayerCommand::Next);
        let guest = Track { uri: "spotify:track:x".into(), title: "x".into(), ..t[0].clone() };
        player.send(PlayerCommand::Guests(Guest::Come { revision: s.context_revision, songs: vec![(t[2].uri.clone(), guest)] }));
        let s = until(&player, "the guest", |s| coming(s) == "bcxd");
        assert!(s.joining.is_some() && title(&s) == "a", "nobody has to hurry for it");
        let s = until(&player, "the song", |s| title(s) == "b");
        assert_eq!(coming(&s), "cxd")
    }

    #[test]
    fn a_skip_that_is_called_off_leaves_everything_as_it_was() {
        let (player, t) = play(0);
        // One that the listener had put into the queue.
        player.play_next(t[3].clone());
        let s = waiting(&player, &t[0], PlayerCommand::Next);
        assert_eq!(s.joining.as_ref().unwrap().track.title, "d");
        player.previous();
        let stays = until(&player, "to go on", |s| s.joining.is_none());
        assert_eq!((title(&stays), coming(&stays).as_str(), stays.playback_generation), ("a", "dbcd", s.playback_generation));
        assert!(stays.jumped.is_none() && stays.is_playing());
        // It plays now, and the song before it is not the one to go on with.
        player.next();
        until(&player, "that song", |s| title(s) == "d" && s.playing);
        let s = waiting(&player, &t[3], PlayerCommand::Next);
        player.previous();
        let stays = until(&player, "to go on once more", |s| s.joining.is_none());
        assert_eq!((title(&stays), coming(&stays).as_str(), stays.playback_generation), ("d", "bcd", s.playback_generation));
        // It is still the one that the list came to a halt for.
        until(&player, "what comes after it", |s| title(s) == "b" && s.playing);
    }

    #[test]
    fn another_list_that_is_called_off_leaves_nothing_behind() {
        let (player, t) = play(0);
        let list = |n: usize| PlayerCommand::PlayContext { label: format!("{n}"), uri: format!("spotify:playlist:{n}"), tracks: t[n..].to_vec(), start: 0 };
        let s = waiting(&player, &t[0], list(2));
        let id = s.past[0].id;
        player.send(PlayerCommand::BringBack { id, undo: true });
        let stays = until(&player, "to go on", |s| s.joining.is_none());
        assert_eq!((title(&stays), coming(&stays).as_str(), stays.playback_generation), ("a", "bcd", s.playback_generation));
        assert!(stays.past.is_empty() && stays.context_uri == s.context_uri && stays.position_ms > 1_650);

        // A list that is started together with its order still waits for the bar.
        let (player, t) = play(0);
        player.set_shuffle(true);
        waiting(&player, &t[0], list(1));
        player.set_shuffle(false);
        std::thread::sleep(Duration::from_millis(60));
        let s = player.snapshot();
        assert!(s.joining.is_some() && s.shuffle);
        let s = until(&player, "the list", |s| title(s) == "b" && s.playing);
        assert_eq!((coming(&s).as_str(), s.shuffle), ("cd", false));

        // Another one instead of the one that waits: the queue that is left is the one that was heard.
        let (player, t) = play(0);
        player.play_next(t[3].clone());
        waiting(&player, &t[0], PlayerCommand::Next);
        player.send(list(1));
        let s = until(&player, "the list", |s| title(s) == "b" && s.playing && s.context_uri == "spotify:playlist:1");
        assert_eq!(s.past.len(), 1);
        assert_eq!((s.past[0].song.title.as_str(), s.past[0].left), ("a", 4));
        player.send(PlayerCommand::BringBack { id: s.past[0].id, undo: true });
        let back = until(&player, "the queue", |s| title(s) == "a" && s.playing);
        assert_eq!(coming(&back), "dbcd", "nothing is passed over");
    }

    #[test]
    fn a_song_does_not_come_out_of_the_loudspeakers_instead() {
        use rustify_audio::outputs::pretend;
        let (player, t) = play(0);
        pretend::plug("Buds", false);
        player.send(PlayerCommand::SetOutput(Some("Buds".into())));
        std::thread::sleep(Duration::from_millis(50));
        waiting(&player, &t[0], PlayerCommand::Next);
        pretend::unplug("Buds");
        let s = until(&player, "silence", |s| {
            assert!(!(title(s) == "b" && s.playing), "it plays on something else");
            s.gone.is_some()
        });
        let gone = s.gone.as_ref().unwrap();
        assert_eq!((gone.name.as_str(), gone.position_ms, title(&s), s.context_index, s.paused), ("Buds", 0, "b", 1, true));
        assert!(s.joining.is_none());
        pretend::plug("Buds", false);
        until(&player, "the music", |s| title(s) == "b" && s.playing);
        pretend::unplug("Buds")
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
