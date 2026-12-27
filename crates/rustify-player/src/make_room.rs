//! Makes room for other programs. A signal is let be. A short sound has the music go on more quietly, and for a long
//! one it ends its phrase and pauses. Once it is quiet again the music comes back.
use super::*;
use rustify_audio::others::Around;
use rustify_audio::{Others, Program};

/// What is heard for less than this is a signal, and no reason to do anything.
const HEED: Duration = Duration::from_millis(600);
/// Who speaks for so long goes on speaking.
const LONG: Duration = Duration::from_secs(6);
/// And has to have said something in that time.
const SAID: Duration = Duration::from_millis(2_500);
/// A break to breathe is no end.
const BREATH: Duration = Duration::from_millis(1_500);
/// How long it has to be quiet before the music starts again after a pause: when the program has closed its sound, and
/// when that is still open, as in a call in which nobody says anything.
const CLOSED: Duration = Duration::from_millis(2_500);
const OPEN: Duration = Duration::from_secs(10);
/// A program that the listener lets speak is a new one after so long.
const FORGOTTEN: Duration = Duration::from_secs(30);
/// Whoever is away for longer wants to begin by hand.
const WAITS: Duration = Duration::from_secs(60 * 60);
/// What is left of the music next to somebody who speaks. That is 14 dB less.
pub const ASIDE: f32 = 0.2;
const DOWN: Duration = Duration::from_millis(450);
const UP: Duration = Duration::from_millis(1_000);
/// How long the music takes to be gone at the end of its phrase, in ms.
const LEAVES: u64 = 900;
/// The furthest end of a phrase that is waited for, and of a bar where none ends in time.
const PHRASE: u64 = 9_000;
const BAR: u64 = 4_000;
/// What begins within this time of a press on play is known to the listener.
const PRESSED: Duration = Duration::from_millis(1_000);

/// The program that the music makes room for.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub program: Program,
    /// The music has stopped and comes back by itself. Otherwise it only plays more quietly.
    pub paused: bool,
    /// What is left of the music.
    pub gain: f32,
}

/// Something that another program lets be heard.
struct Noise {
    program: Program,
    since: Instant,
    last: Instant,
    /// How long it was loud in all.
    said: Duration,
    open: bool,
    /// The listener wants to hear the music as well.
    let_be: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Way {
    #[default]
    Forward,
    Aside,
    /// Goes on until the end of its phrase.
    Leaving { song: u64, at_ms: u64 },
    Away { since: Instant },
}
/// What is to be done about it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Aside(f32),
    /// Loud again, and within how long.
    Forward(Duration),
    Fade(Duration),
    Pause,
    Resume,
    /// It stays paused.
    GiveUp,
}
/// Where the music is.
struct Now<'a> {
    song: u64,
    pos: u64,
    beats: &'a [(u32, bool)],
}

#[derive(Default)]
pub(super) struct Making {
    on: bool,
    /// The programs next to which the music stays loud, by their keys.
    loud: Vec<String>,
    others: Option<Others>,
    heard: u64,
    asked: Option<Instant>,
    noises: Vec<Noise>,
    way: Way,
    fades: bool,
    /// What the mixer of the system has left of our volume.
    left: f32,
    pressed: Option<Instant>,
    /// A program that fell silent with the music may only have passed it on, as a virtual cable does. If it is there again
    /// with the music, it is no reason to stop.
    echo: Option<(String, Instant)>,
}

/// The first bar after `from`, and four of them are a phrase.
fn phrase_end(beats: &[(u32, bool)], from: u64) -> Option<u64> {
    let bars: Vec<u64> = beats.iter().filter(|b| b.1).map(|b| b.0 as u64).collect();
    let next = bars.partition_point(|at| *at < from + LEAVES);
    let soon = |most: u64| bars[next..].iter().copied().enumerate().take_while(move |(_, at)| *at <= from + most);
    let phrase = soon(PHRASE).find(|(n, _)| (next + n) % 4 == 0);
    phrase.or_else(|| soon(BAR).next()).map(|(_, at)| at)
}
/// How long it is to the next bar, for music that is to be all there with it.
fn until_bar(now: &Now) -> Duration {
    let bar = now.beats.iter().filter(|b| b.1).map(|b| b.0 as u64).find(|at| *at >= now.pos + 500).map(|at| at - now.pos);
    bar.filter(|ms| *ms <= 2_200).map_or(UP, Duration::from_millis)
}

impl Making {
    fn hear(&mut self, around: &Around, now: Instant) {
        // The time since it was asked the last time counts as heard, unless nobody asked for long.
        let passed = self.asked.map_or(Duration::ZERO, |at| now.duration_since(at)).min(Duration::from_millis(300));
        self.asked = Some(now);
        self.left = around.left;
        for n in &mut self.noises {
            n.open = around.sounds.iter().any(|s| s.program.key == n.program.key)
        }
        for s in around.sounds.iter().filter(|s| s.loud && !self.loud.contains(&s.program.key)) {
            if let Some(n) = self.noises.iter_mut().find(|n| n.program.key == s.program.key) {
                n.last = now;
                n.said += passed;
                continue;
            }
            let known = self.pressed.is_some_and(|at| now.duration_since(at) < PRESSED);
            let echo = self.echo.as_ref().is_some_and(|(key, at)| *key == s.program.key && now.duration_since(*at) < PRESSED);
            self.noises.push(Noise { program: s.program.clone(), since: now, last: now, said: Duration::ZERO, open: true, let_be: known || echo })
        }
        self.noises.retain(|n| {
            let quiet = now.duration_since(n.last);
            quiet < if !n.open { CLOSED } else if n.let_be { FORGOTTEN } else { OPEN }
        });
    }
    /// The one that is to be heard now.
    fn speaks(&self, now: Instant) -> Option<&Noise> {
        self.noises.iter().filter(|n| !n.let_be && n.said >= HEED && now.duration_since(n.last) < BREATH).min_by_key(|n| n.since)
    }
    /// The listener wants music, whoever speaks.
    fn press(&mut self, now: Instant) {
        self.pressed = Some(now);
        self.noises.iter_mut().for_each(|n| n.let_be = true)
    }
    fn gain(&self) -> f32 {
        // Windows may have turned the music down for a call already. Both together would be too much.
        (ASIDE / self.left.max(0.01)).min(1.)
    }
    /// What to do now, with the music where `at` says. `playing` is false in its pause.
    fn step(&mut self, now: Instant, at: &Now) -> Option<Step> {
        let speaks = self.speaks(now);
        let (someone, long) = (speaks.is_some(), speaks.is_some_and(|n| now.duration_since(n.since) >= LONG && n.said >= SAID));
        match self.way {
            Way::Forward if someone => {
                self.way = Way::Aside;
                Some(Step::Aside(self.gain()))
            }
            Way::Aside | Way::Leaving { .. } if !someone => {
                (self.way, self.fades) = (Way::Forward, false);
                Some(Step::Forward(until_bar(at)))
            }
            Way::Aside if long => {
                let end = phrase_end(at.beats, at.pos).unwrap_or(at.pos + LEAVES + 300);
                self.way = Way::Leaving { song: at.song, at_ms: end };
                None
            }
            // Another song has begun, or this one goes on somewhere else.
            Way::Leaving { song, at_ms } if song != at.song || at.pos > at_ms + 500 || at_ms > at.pos + PHRASE + 500 => {
                self.way = Way::Aside;
                std::mem::take(&mut self.fades).then(|| Step::Aside(self.gain()))
            }
            Way::Leaving { at_ms, .. } if at.pos + 20 >= at_ms => {
                (self.way, self.fades) = (Way::Away { since: now }, false);
                Some(Step::Pause)
            }
            Way::Leaving { at_ms, .. } if at.pos + LEAVES >= at_ms && !self.fades => {
                self.fades = true;
                Some(Step::Fade(Duration::from_millis(at_ms - at.pos)))
            }
            Way::Away { since } if now.duration_since(since) >= WAITS => {
                self.way = Way::Forward;
                Some(Step::GiveUp)
            }
            Way::Away { since } => {
                if let Some(n) = self.noises.iter().find(|n| !n.open && n.last.saturating_duration_since(since) < Duration::from_secs(1)) {
                    self.echo = Some((n.program.key.clone(), now))
                }
                let quiet = self.noises.iter().all(|n| n.let_be);
                quiet.then(|| {
                    if let Some((_, at)) = &mut self.echo {
                        *at = now
                    }
                    self.way = Way::Forward;
                    Step::Resume
                })
            }
            _ => None,
        }
    }
}

impl Engine {
    pub(super) fn set_make_room(&mut self, on: bool, loud: Vec<String>) {
        self.making.noises.retain(|n| on && !loud.contains(&n.program.key));
        (self.making.on, self.making.loud) = (on, loud)
    }
    /// The listener stops the music or wants some. That comes before all others.
    pub(super) fn keep_room(&mut self, command: &PlayerCommand) {
        let now = Instant::now();
        let away = matches!(self.making.way, Way::Away { .. });
        match command {
            PlayerCommand::TogglePause | PlayerCommand::SetPaused(false) if !self.state.is_on() => self.making.press(now),
            PlayerCommand::PlayContext { .. } | PlayerCommand::PlayTrack(_) | PlayerCommand::PlayOnce(_) | PlayerCommand::PlayUpcoming(_) | PlayerCommand::BringBack { .. } => self.making.press(now),
            PlayerCommand::Next | PlayerCommand::Previous if away => self.making.press(now),
            // Whoever looks for another song is to hear some of it.
            PlayerCommand::Next | PlayerCommand::Previous => return self.making.noises.iter_mut().for_each(|n| (n.since, n.said) = (now, n.said.min(HEED))),
            PlayerCommand::TogglePause | PlayerCommand::SetPaused(true) | PlayerCommand::Stop | PlayerCommand::Restore { .. } | PlayerCommand::Transfer { .. } => (),
            _ => return,
        }
        self.end_room();
    }
    /// Nobody makes room any more. The music is loud again, or as soon as it goes on.
    pub(super) fn end_room(&mut self) {
        (self.making.way, self.making.fades) = (Way::Forward, false);
        if self.player.is_none() {
            self.eq.step_aside(1., Duration::ZERO)
        }
        if self.state.room.take().is_some() {
            self.publish()
        }
    }
    /// Listens to the others while the music plays, and while it waits for them.
    pub(super) fn make_room(&mut self) {
        let away = matches!(self.making.way, Way::Away { .. });
        // What is heard here does not disturb music that comes out of a speaker in the network.
        let listens = self.making.on && !self.is_away() && (away || self.state.is_playing() && self.state.volume > 0.);
        if !listens {
            // Then it only goes back to where it was.
            self.making.noises.clear();
            self.making.others = None;
            self.making.asked = None
        }
        if self.eq.aside() < 1. {
            // In a pause nobody hears that it is loud again.
            if !self.state.is_playing() && self.rests_for(Duration::from_millis(300)) {
                self.eq.step_aside(1., Duration::ZERO)
            } else if self.state.is_playing() && self.making.way == Way::Forward {
                self.eq.step_aside(1., DOWN)
            }
        }
        if !listens && self.making.way == Way::Forward {
            return;
        }
        let now = Instant::now();
        if listens {
            let (count, around) = self.making.others.get_or_insert_with(Others::watch).now();
            if count > 0 && count != std::mem::replace(&mut self.making.heard, count) {
                self.making.hear(&around, now)
            }
        }
        self.step_room(now)
    }
    fn step_room(&mut self, now: Instant) {
        let Some(player) = &self.player else { return };
        let uri = self.state.now_playing.as_ref().map_or("", |t| t.uri.as_str());
        let grid = self.beats_of(uri).cloned();
        let at = Now { song: self.state.playback_generation, pos: player.position_ms(), beats: grid.as_ref().map_or(&[], |g| &g.beats) };
        let step = self.making.step(now, &at);
        // Somebody else speaks now.
        if let (None, Some(room), Some(n)) = (step, &self.state.room, self.making.speaks(now)) {
            if room.program != n.program && !room.paused {
                self.state.room = Some(Arc::new(Room { program: n.program.clone(), ..room.as_ref().clone() }));
                self.publish()
            }
        }
        let Some(step) = step else { return };
        match step {
            Step::Aside(gain) => {
                self.eq.step_aside(gain, DOWN);
                let program = self.making.speaks(now).map(|n| n.program.clone()).unwrap_or_default();
                self.state.room = Some(Arc::new(Room { program, paused: false, gain }))
            }
            Step::Forward(over) => {
                self.eq.step_aside(1., over);
                self.state.room = None
            }
            Step::Fade(over) => return self.eq.step_aside(0., over),
            Step::Pause => {
                if let Some(player) = &self.player {
                    player.pause()
                }
                self.begin_rest();
                (self.state.playing, self.state.paused) = (false, true);
                if let Some(room) = &self.state.room {
                    self.state.room = Some(Arc::new(Room { paused: true, gain: 1., ..room.as_ref().clone() }))
                }
            }
            Step::Resume => {
                self.eq.step_aside(1., Duration::ZERO);
                self.step_back();
                if let Some(player) = &self.player {
                    player.rise(UP);
                    player.resume()
                }
                (self.state.playing, self.state.paused, self.state.room) = (true, false, None)
            }
            Step::GiveUp => self.state.room = None,
        }
        self.publish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{engine, track};
    use rustify_audio::others::Sound;

    fn program(name: &str) -> Program {
        Program { key: name.to_lowercase(), name: name.into() }
    }
    /// A bar of two seconds after the other, from the first one on.
    fn beats() -> Vec<(u32, bool)> {
        (0..400).map(|n| (n * 500, n % 4 == 0)).collect()
    }
    /// The music beside other programs, one tenth of a second after the other.
    struct Days {
        making: Making,
        now: Instant,
        beats: Vec<(u32, bool)>,
        song: u64,
        pos: u64,
        steps: Vec<Step>,
    }
    impl Days {
        fn new() -> Self {
            Self { making: Making { on: true, left: 1., ..Default::default() }, now: Instant::now(), beats: beats(), song: 1, pos: 10_000, steps: Vec::new() }
        }
        /// For so many tenths these are there, and loud where they say so.
        fn go(&mut self, tenths: usize, there: &[(&str, bool)]) -> Vec<Step> {
            let sounds = there.iter().map(|(name, loud)| Sound { program: program(name), loud: *loud }).collect();
            let around = Around { sounds, left: self.making.left };
            let from = self.steps.len();
            for _ in 0..tenths {
                self.now += Duration::from_millis(100);
                if !matches!(self.making.way, Way::Away { .. }) {
                    self.pos += 100
                }
                self.making.hear(&around, self.now);
                let at = Now { song: self.song, pos: self.pos, beats: &self.beats };
                self.steps.extend(self.making.step(self.now, &at))
            }
            self.steps[from..].to_vec()
        }
    }
    const NONE: [Step; 0] = [];

    #[test]
    fn a_signal_is_let_be_and_a_short_sound_makes_the_music_quieter() {
        let mut d = Days::new();
        assert_eq!(d.go(4, &[("Mail", true)]), NONE);
        assert_eq!(d.go(30, &[]), NONE);
        assert_eq!(d.go(20, &[("Mail", true)]), [Step::Aside(ASIDE)]);
        assert_eq!(d.go(10, &[("Mail", false)]), NONE, "somebody takes a breath");
        assert_eq!(d.go(5, &[("Mail", true)]), NONE);
        let back = d.go(30, &[]);
        assert!(matches!(back[..], [Step::Forward(over)] if over >= Duration::from_millis(500) && over <= Duration::from_millis(2_200)), "{back:?}");
        assert_eq!(d.go(100, &[]), NONE);
    }
    #[test]
    fn a_long_one_has_the_music_end_its_phrase_and_wait() {
        let mut d = Days::new();
        let steps = d.go(200, &[("Call", true)]);
        assert!(matches!(steps[..], [Step::Aside(_), Step::Fade(_), Step::Pause]), "{steps:?}");
        // Eight seconds are a phrase here, and the pause is where one ends.
        assert_eq!((d.pos + 50) / 100 * 100 % 8_000, 0, "{}", d.pos);
        // Nobody says anything, and the call is still there.
        assert_eq!(d.go(80, &[("Call", false)]), NONE);
        assert_eq!(d.go(5, &[("Call", true)]), NONE);
        assert_eq!(d.go(90, &[("Call", false)]), NONE);
        assert_eq!(d.go(20, &[("Call", false)]), [Step::Resume]);

        let mut d = Days::new();
        d.go(200, &[("Call", true)]);
        assert_eq!(d.go(30, &[]), [Step::Resume], "the call has ended");
    }
    #[test]
    fn a_song_without_beats_pauses_as_well() {
        let mut d = Days::new();
        d.beats.clear();
        let steps = d.go(80, &[("Video", true)]);
        assert!(matches!(steps[..], [Step::Aside(_), Step::Fade(_), Step::Pause]), "{steps:?}");
    }
    #[test]
    fn a_phrase_ends_with_a_bar() {
        let beats = beats();
        assert_eq!(phrase_end(&beats, 10_000), Some(16_000));
        assert_eq!(phrase_end(&beats, 7_500), Some(16_000), "too late for this one");
        // Bars of three seconds: the end of the phrase is too far away.
        let slow: Vec<(u32, bool)> = (0..40).map(|n| (n * 3_000, true)).collect();
        assert_eq!(phrase_end(&slow, 1_000), Some(3_000));
        assert_eq!(phrase_end(&[], 1_000), None);
        assert_eq!(phrase_end(&slow, 200_000), None);
    }
    #[test]
    fn another_song_while_it_leaves_ends_its_own_phrase() {
        let mut d = Days::new();
        d.go(62, &[("Call", true)]);
        assert!(matches!(d.making.way, Way::Leaving { song: 1, at_ms: 24_000 }), "{:?}", d.making.way);
        (d.song, d.pos) = (2, 0);
        d.go(3, &[("Call", true)]);
        assert!(matches!(d.making.way, Way::Leaving { song: 2, at_ms: 8_000 }), "{:?}", d.making.way);
    }
    #[test]
    fn who_presses_play_hears_the_music() {
        let mut d = Days::new();
        d.go(20, &[("Game", true)]);
        d.making.press(d.now);
        d.making.way = Way::Forward;
        assert_eq!(d.go(300, &[("Game", true)]), NONE);
        assert_eq!(d.go(200, &[("Game", false)]), NONE);
        assert_eq!(d.go(100, &[("Game", true)]), NONE, "a call has breaks");
        assert_eq!(d.go(20, &[("Game", true), ("Mail", true)]), [Step::Aside(ASIDE)], "another one is new");
        d.go(40, &[]);
        assert_eq!(d.go(20, &[("Game", true)]), [Step::Aside(ASIDE)], "and so is this one once it was closed");
    }
    #[test]
    fn a_program_that_may_be_heard_is_no_reason() {
        let mut d = Days::new();
        d.making.loud = vec!["game".into()];
        assert_eq!(d.go(200, &[("Game", true)]), NONE);
    }
    #[test]
    fn what_windows_took_already_is_not_taken_twice() {
        let mut d = Days::new();
        d.making.left = 0.2;
        assert_eq!(d.go(10, &[("Call", true)]), [Step::Aside(1.)]);
        let mut d = Days::new();
        d.making.left = 0.5;
        assert_eq!(d.go(10, &[("Call", true)]), [Step::Aside(0.4)]);
    }
    #[test]
    fn a_program_that_only_passes_the_music_on_does_not_stop_it_again_and_again() {
        let mut d = Days::new();
        for _ in 0..600 {
            // It is silent and closed as soon as the music is.
            let on = !matches!(d.making.way, Way::Away { .. });
            d.go(2, if on { &[("Cable", true)] } else { &[] });
        }
        assert_eq!(d.steps.iter().filter(|s| **s == Step::Pause).count(), 1, "{:?}", d.steps);
        assert_eq!(d.steps.last(), Some(&Step::Resume))
    }
    #[test]
    fn nobody_waits_forever() {
        let mut d = Days::new();
        d.go(200, &[("Film", true)]);
        let steps = d.go(36_100, &[("Film", true)]);
        assert_eq!(steps[0], Step::GiveUp);
    }

    /// A song that plays, next to somebody who has spoken for a while.
    fn beside() -> (Engine, mpsc::Sender<PlayerCommand>, Instant) {
        std::env::set_var("RUSTIFY_FIXTURE", std::env::temp_dir());
        let (mut e, tx) = engine();
        e.player = Some(AudioOutput::play_owned(vec![0.5; 44_100 * 2 * 30], 44_100, 2, None, e.eq.clone(), 1., "room").unwrap());
        e.state.now_playing = Some(Track { duration_ms: 30_000, ..track("a") });
        (e.state.playing, e.state.duration_ms, e.making.on, e.making.left) = (true, 30_000, true, 1.);
        let start = Instant::now();
        (e, tx, start)
    }
    fn speak(e: &mut Engine, from: Instant, tenths: std::ops::Range<u64>, there: bool) {
        for n in tenths {
            let around = Around { sounds: there.then(|| Sound { program: program("Call"), loud: true }).into_iter().collect(), left: 1. };
            let now = from + Duration::from_millis(n * 100);
            e.making.hear(&around, now);
            e.step_room(now)
        }
    }
    #[test]
    fn the_music_says_for_whom_it_makes_room() {
        let (mut e, _tx, start) = beside();
        speak(&mut e, start, 0..10, true);
        assert_eq!(e.state.room.as_deref(), Some(&Room { program: program("Call"), paused: false, gain: ASIDE }));
        assert_eq!((e.eq.aside(), e.state.volume), (ASIDE, 0.8), "the volume stays the one that was chosen");
        speak(&mut e, start, 10..30, false);
        assert_eq!((e.state.room.clone(), e.eq.aside()), (None, 1.));

        // A long one, in a song whose beats nobody knows. Its position does not move here, so it is looked at from its end.
        speak(&mut e, start, 100..165, true);
        assert!(matches!(e.making.way, Way::Leaving { .. }));
        e.making.way = Way::Leaving { song: e.state.playback_generation, at_ms: e.player.as_ref().unwrap().position_ms() };
        speak(&mut e, start, 165..166, true);
        assert!(e.state.room.as_ref().is_some_and(|r| r.paused) && e.state.paused && !e.state.playing);
        speak(&mut e, start, 166..200, false);
        assert_eq!((e.state.room.clone(), e.state.playing, e.state.paused), (None, true, false));
    }
    #[test]
    fn the_listener_has_the_last_word() {
        let paused = || {
            let (mut e, tx, start) = beside();
            speak(&mut e, start, 0..10, true);
            e.making.way = Way::Leaving { song: e.state.playback_generation, at_ms: e.player.as_ref().unwrap().position_ms() };
            speak(&mut e, start, 10..11, true);
            assert!(e.state.room.as_ref().is_some_and(|r| r.paused));
            (e, tx, start)
        };
        // Play: loud, also while they go on speaking.
        let (mut e, _tx, start) = paused();
        e.keep_room(&PlayerCommand::TogglePause);
        (e.state.playing, e.state.paused) = (true, false);
        speak(&mut e, start, 11..200, true);
        assert_eq!((e.state.room.clone(), e.state.playing), (None, true));
        // Pause, as a sleep timer does: it stays so.
        let (mut e, _tx, start) = paused();
        e.keep_room(&PlayerCommand::SetPaused(true));
        assert!(e.state.room.is_none());
        speak(&mut e, start, 11..200, false);
        assert!(e.state.paused && !e.state.playing);
        // This program never again.
        let (mut e, _tx, start) = paused();
        e.set_make_room(true, vec!["call".into()]);
        speak(&mut e, start, 11..12, true);
        assert!(e.state.playing && e.state.room.is_none());
        // Turned off it does not leave the music paused.
        let (mut e, _tx, start) = paused();
        e.set_make_room(false, Vec::new());
        e.step_room(start + Duration::from_millis(1_200));
        assert!(e.state.playing && e.state.room.is_none());
    }
}
