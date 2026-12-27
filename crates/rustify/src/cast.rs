//! Speakers and televisions in the network that play the files of this computer. They fetch a file and play it by
//! themselves, while the player here goes on in silence, just as far as they are: so the queue, the bar, the lyrics
//! and the keys stay the same. Songs of Spotify are not sent anywhere.
use super::*;
use rustify_player::{AWAY, CLOCK};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

mod airplay;
mod dlna;
#[cfg(test)]
pub mod fake;
pub mod find;
mod mdns;
mod pane;
mod serve;

/// The number of "Play here" on a toast.
pub const HERE: u64 = u64::MAX - 6;

/// A device that was found.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub name: String,
    /// What it is, by its maker.
    pub about: String,
    pub how: How,
}
#[derive(Clone, Debug, PartialEq)]
pub enum How {
    Dlna(dlna::Device),
    AirPlay(airplay::Device),
}
impl Found {
    fn ip(&self) -> std::net::IpAddr {
        match &self.how {
            How::Dlna(d) => d.at.ip(),
            How::AirPlay(d) => d.at.ip(),
        }
    }
}
/// The file that a speaker gets, and what it may show of it.
#[derive(Clone, Debug, Default)]
pub struct Song {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
}
impl Song {
    fn of(track: &Track) -> Option<Self> {
        let file = local_files::entry_for_uri(&track.uri)?;
        Some(Self { path: file.path, title: file.title, artist: file.artist, album: file.album, duration_ms: if track.duration_ms > 0 { track.duration_ms } else { file.duration_ms } })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Idle,
    Loading,
    Playing,
    Paused,
}
/// What a speaker says when it is asked.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    state: State,
    /// Its place in the song, from where to where, in ms.
    at: Option<(u64, u64)>,
    /// Whether it is about our song. Somebody else can play on it too.
    ours: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It does not answer.
    Gone,
    /// It cannot play this.
    Refused,
    /// It did not get to the file.
    Blocked,
    /// The file is not there any more.
    Missing,
    /// It plays for somebody else.
    Busy,
    /// It wants a password, or only talks with devices of Apple.
    Locked,
}
/// How one of them is played on. All of it may take as long as the network does.
trait Speaker: Send {
    /// Plays this from `at` ms on.
    fn load(&mut self, song: &Song, at: u64) -> Result<(), Trouble>;
    fn play(&mut self) -> Result<(), Trouble>;
    fn pause(&mut self) -> Result<(), Trouble>;
    fn seek(&mut self, ms: u64) -> Result<(), Trouble>;
    fn stop(&mut self);
    /// `None` for one that keeps it to itself.
    fn volume(&mut self) -> Option<f32>;
    fn set_volume(&mut self, volume: f32) -> Result<(), Trouble>;
    fn look(&mut self) -> Result<Look, Trouble>;
    /// Whether it came for the song.
    fn fetches(&self) -> bool;
}
fn open(how: &How) -> Result<Box<dyn Speaker>, Trouble> {
    match how {
        How::Dlna(device) => Ok(Box::new(dlna::Remote::new(device.clone())?)),
        How::AirPlay(device) => Ok(Box::new(airplay::Remote::new(device.clone())?)),
    }
}

/// Where a speaker is in its song. Most of them only count whole seconds, so what several answers have in common
/// is closer than any of them.
#[derive(Clone, Copy, Debug, Default)]
struct Place {
    /// From where to where it was when the clock began, in ms, if it had played since then.
    span: Option<(f64, f64)>,
}
impl Place {
    /// Its clock and the one here go apart by a little.
    const SLACK: f64 = 60.;

    /// It was at a place between these two at some time between `asked` and `told`.
    fn saw(&mut self, (from, to): (u64, u64), asked: f64, told: f64) {
        let (from, to) = (from as f64 - told, to as f64 - asked);
        self.span = Some(match self.span {
            Some((a, b)) if from.max(a) <= to.min(b) + Self::SLACK => {
                let (x, y) = (from.max(a), to.min(b));
                (x.min(y), y.max(x))
            }
            _ => (from, to),
        })
    }
    /// Its place now, and how far off that can be.
    fn now(&self, at: f64) -> Option<(i64, i64)> {
        self.span.map(|(a, b)| (((a + b) * 0.5 + at) as i64, ((b - a) * 0.5) as i64))
    }
}
/// What is done about the difference to the place of the speaker.
#[derive(Debug, PartialEq)]
enum Shift {
    Fine,
    /// The song here waits or hurries for so many ms.
    By(i64),
    /// It is too far for that.
    Seek,
}
fn shift(speaker: i64, vague: i64, here: i64) -> Shift {
    let by = speaker - here;
    match by {
        _ if by.abs() <= (vague + 120).max(220) => Shift::Fine,
        -3000..=5000 => Shift::By(by),
        _ => Shift::Seek,
    }
}

/// What becomes of it, for the eyes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Phase {
    #[default]
    Connecting,
    Ready,
    Loading,
    Playing,
    Paused,
}
pub enum News {
    Found(Vec<Found>, bool),
    /// These are about the connection with this number.
    Phase(u64, Phase),
    /// The song could not be played.
    No(u64, Trouble),
    /// The connection is over. The bool is whether there ever was one.
    Over(u64, Trouble, bool),
}

#[derive(Default)]
struct Shared {
    over: AtomicBool,
    joined: AtomicBool,
    /// How loud it was here before.
    before: AtomicU32,
    /// What plays the sound here again when the speaker is lost.
    home: std::sync::Mutex<Option<String>>,
    /// Held for each step that changes the player, so that nothing of it comes after the end.
    step: std::sync::Mutex<()>,
}
impl Shared {
    fn step(&self) -> std::sync::MutexGuard<'_, ()> {
        self.step.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The player goes over to the speaker, with its volume, unless the listener thought better of it.
    fn join(&self, player: &Player, volume: Option<f32>) -> bool {
        let _step = self.step();
        if self.over.load(Relaxed) {
            return false;
        }
        self.before.store(player.snapshot().volume.to_bits(), Relaxed);
        self.joined.store(true, Relaxed);
        CLOCK.hold(true);
        // This comes first: a volume that is set before is that of the output here.
        player.send(PlayerCommand::SetOutput(Some(AWAY.into())));
        if let Some(v) = volume {
            player.set_volume(v)
        }
        true
    }
    /// Lets the speaker go. `true` if it had the sound and nobody has ended that before.
    fn end(&self, player: &Player, home: Option<Option<String>>) -> bool {
        let _step = self.step();
        let joined = !self.over.swap(true, Relaxed) && self.joined.load(Relaxed);
        if joined {
            player.set_volume(f32::from_bits(self.before.load(Relaxed)));
            if let Some(output) = home {
                player.send(PlayerCommand::SetOutput(output))
            }
        }
        joined
    }
}
/// The connection to a speaker. It is let go when this is dropped.
struct Link {
    found: Found,
    phase: Phase,
    serial: u64,
    shared: Arc<Shared>,
    done: mpsc::Receiver<()>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.shared.over.store(true, Relaxed)
    }
}

struct Follow {
    speaker: Box<dyn Speaker>,
    player: Player,
    shared: Arc<Shared>,
    clock: Instant,
    /// Which song it has, by its number in the player.
    loaded: Option<u64>,
    /// It was told to play.
    on: bool,
    jumps: u64,
    /// Since when the song here waits for it, and from where on it is to play.
    waits: Option<(Instant, u64)>,
    nudged: bool,
    began: Instant,
    place: Place,
    looked: Instant,
    missed: u8,
    /// Since when the song is about to end.
    near: Option<Instant>,
    ended: bool,
    /// Since when nothing is played here.
    quiet: Option<Instant>,
    volume: f32,
    told_volume: Instant,
    heard_volume: Option<f32>,
    phase: Phase,
    tell: Box<dyn Fn(News) + Send>,
    serial: u64,
}
impl Follow {
    /// `volume` is what the speaker says about its own.
    fn new(speaker: Box<dyn Speaker>, player: Player, shared: Arc<Shared>, volume: Option<f32>, serial: u64, tell: Box<dyn Fn(News) + Send>) -> Self {
        let now = Instant::now();
        let wanted = volume.unwrap_or(player.snapshot().volume);
        Self {
            speaker, player, shared, serial, tell, clock: now, loaded: None, on: false, jumps: 0, waits: None, nudged: false, began: now, place: Default::default(), looked: now,
            missed: 0, near: None, ended: false, quiet: None, volume: wanted, told_volume: now, heard_volume: volume, phase: Phase::Connecting,
        }
    }
    fn phase(&mut self, to: Phase) {
        if std::mem::replace(&mut self.phase, to) != to {
            (self.tell)(News::Phase(self.serial, to))
        }
    }
    fn at(&self, when: Instant) -> f64 {
        when.saturating_duration_since(self.clock).as_secs_f64() * 1000.
    }
    /// Tells the player here, which belongs to somebody else as soon as this is over.
    fn order(&self, command: PlayerCommand) {
        let _step = self.shared.step();
        if !self.shared.over.load(Relaxed) {
            self.player.send(command)
        }
    }
    /// Stops or starts the song here, and waits until that is so.
    fn pause_here(&self, on: bool) {
        self.order(PlayerCommand::SetPaused(on));
        let since = Instant::now();
        while self.player.snapshot().is_playing() == on && since.elapsed() < Duration::from_millis(700) {
            std::thread::sleep(Duration::from_millis(5))
        }
    }
    /// Forgets the song it has. It gets another one when the music goes on.
    fn empty(&mut self) {
        (self.loaded, self.on, self.waits, self.near, self.ended) = (None, false, None, None, false);
        self.place = Default::default()
    }
    fn refuse(&mut self, why: Trouble) {
        self.pause_here(true);
        self.speaker.stop();
        self.empty();
        self.phase(Phase::Ready);
        (self.tell)(News::No(self.serial, why))
    }
    /// Hands over what the speaker did not want. Only a silent one ends everything.
    fn settle(&mut self, done: Result<(), Trouble>) -> Result<(), Trouble> {
        match done {
            Err(Trouble::Gone) => self.miss(),
            _ => Ok(()),
        }
    }
    fn miss(&mut self) -> Result<(), Trouble> {
        self.missed += 1;
        if self.missed >= 3 { Err(Trouble::Gone) } else { Ok(()) }
    }
    fn load(&mut self, now: &PlayerState) -> Result<(), Trouble> {
        CLOCK.hold(true);
        self.jumps = CLOCK.jumps();
        self.empty();
        self.phase(Phase::Loading);
        let Some(song) = now.now_playing.as_ref().and_then(Song::of).filter(|s| s.path.is_file()) else {
            self.refuse(Trouble::Missing);
            return Ok(());
        };
        let at = self.player.snapshot().position_ms;
        match self.speaker.load(&song, at) {
            Ok(()) => {
                (self.loaded, self.on) = (Some(now.playback_generation), true);
                self.waits = Some((Instant::now(), at));
                self.looked = Instant::now()
            }
            Err(Trouble::Gone) => return self.miss(),
            Err(e) => self.refuse(e),
        }
        Ok(())
    }
    /// What is different here since the last time goes to the speaker.
    fn follow(&mut self, now: &PlayerState) -> Result<(), Trouble> {
        let jumped = CLOCK.jumps() != self.jumps;
        if now.playing {
            if self.loaded != Some(now.playback_generation) || jumped && (self.ended || !self.on) {
                return self.load(now);
            }
            if jumped {
                CLOCK.hold(true);
                self.jumps = CLOCK.jumps();
                self.near = None;
                let to = self.player.snapshot().position_ms;
                let done = self.speaker.seek(to);
                if done.is_ok() {
                    self.place = Default::default();
                    self.waits = Some((Instant::now(), to))
                }
                return self.settle(done);
            }
            if !self.on {
                CLOCK.hold(true);
                self.on = true;
                self.place = Default::default();
                self.waits = Some((Instant::now(), now.position_ms));
                let done = self.speaker.play();
                return self.settle(done);
            }
        } else if self.on {
            (self.on, self.waits) = (false, None);
            self.phase(Phase::Paused);
            let done = self.speaker.pause();
            // For a moment it may still say that it plays, which would look like a press on its own button.
            self.looked = Instant::now();
            // One that cannot pause is stopped, and gets the song again.
            if done == Err(Trouble::Refused) {
                self.speaker.stop();
                self.empty()
            }
            return self.settle(done);
        }
        Ok(())
    }
    fn follow_volume(&mut self, now: &PlayerState) -> Result<(), Trouble> {
        let wanted = now.volume.clamp(0., 1.);
        if (wanted - self.volume).abs() > 0.002 {
            (self.volume, self.told_volume, self.heard_volume) = (wanted, Instant::now(), None);
            let done = self.speaker.set_volume(wanted);
            return self.settle(done);
        }
        // Its own buttons and other programs change it too.
        if self.loaded.is_some() && self.told_volume.elapsed() > Duration::from_secs(3) {
            self.told_volume = Instant::now();
            if let Some(v) = self.speaker.volume() {
                if self.heard_volume.replace(v).is_some_and(|old| (old - v).abs() > 0.002) {
                    self.volume = v;
                    self.order(PlayerCommand::SetVolume(v))
                }
            }
        }
        Ok(())
    }
    /// How long until it is asked again how far it is.
    fn patience(&self) -> Duration {
        Duration::from_millis(match self.place.now(0.) {
            _ if !self.on => 2000,
            _ if self.waits.is_some() || self.near.is_some() => 250,
            // Some answers in a row tell the place closer than one.
            Some((_, vague)) if vague < 150 => 2000,
            _ => 730,
        })
    }
    fn look(&mut self, now: &PlayerState) -> Result<(), Trouble> {
        let asked = Instant::now();
        let look = self.speaker.look();
        self.looked = Instant::now();
        let look = match look {
            Ok(look) => look,
            Err(Trouble::Gone) => return self.miss(),
            Err(_) => return Ok(()),
        };
        self.missed = 0;
        if !look.ours {
            // Somebody else plays there now, and is left alone.
            if self.on {
                self.pause_here(true)
            }
            self.empty();
            self.phase(Phase::Ready);
            return Ok(());
        }
        let (asked, told) = (self.at(asked), self.at(self.looked));
        match look.state {
            State::Loading => {}
            State::Playing => {
                if let Some((since, to)) = self.waits {
                    // For a moment it still tells the place it comes from.
                    let there = look.at.is_none_or(|(from, end)| end + 1500 >= to && from <= to + 6000);
                    if !there && since.elapsed() < Duration::from_secs(4) {
                        return Ok(());
                    }
                    (self.waits, self.nudged) = (None, false);
                    self.began = Instant::now();
                    CLOCK.hold(false)
                }
                if !self.on {
                    // It was started at the speaker.
                    self.on = true;
                    CLOCK.hold(false);
                    self.pause_here(false)
                }
                self.phase(Phase::Playing);
                if let Some(at) = look.at {
                    self.place.saw(at, asked, told)
                }
                self.align()
            }
            State::Paused if self.waits.is_none() && self.on => {
                self.on = false;
                self.pause_here(true);
                self.phase(Phase::Paused)
            }
            State::Paused => {
                let waited = self.waits.map_or(Duration::ZERO, |w| w.0.elapsed());
                if waited > Duration::from_millis(2500) {
                    // Somebody paused it there in this very moment.
                    (self.on, self.waits) = (false, None);
                    self.pause_here(true);
                    self.phase(Phase::Paused)
                } else if waited > Duration::from_millis(1200) && !std::mem::replace(&mut self.nudged, true) {
                    // Some stay paused after they were sent to another place.
                    let done = self.speaker.play();
                    return self.settle(done);
                }
            }
            State::Idle if !self.on => self.empty(),
            State::Idle if self.waits.is_some() => {}
            State::Idle => {
                let left = now.duration_ms.saturating_sub(self.player.snapshot().position_ms);
                let over = self.place.now(self.at(Instant::now())).is_some_and(|(at, _)| at + 4000 >= now.duration_ms as i64);
                if left < 5000 || over {
                    self.end(left)
                } else if self.began.elapsed() < Duration::from_secs(3) {
                    self.refuse(Trouble::Refused)
                } else {
                    self.pause_here(true);
                    self.empty();
                    self.phase(Phase::Paused)
                }
            }
        }
        Ok(())
    }
    /// The speaker is through with the song, so the one here is too.
    fn end(&mut self, left: u64) {
        (self.ended, self.near) = (true, None);
        CLOCK.hold(false);
        CLOCK.differs(left as i64 + 400)
    }
    fn align(&mut self) {
        let Some((there, vague)) = self.place.now(self.at(Instant::now())) else { return };
        let here = self.player.snapshot().position_ms as i64;
        match shift(there, vague, here) {
            Shift::Fine => {}
            Shift::By(ms) => CLOCK.differs(ms),
            Shift::Seek => {
                self.order(PlayerCommand::SeekMs(there.max(0) as u64));
                let since = Instant::now();
                while CLOCK.jumps() == self.jumps && since.elapsed() < Duration::from_millis(400) {
                    std::thread::sleep(Duration::from_millis(5))
                }
                self.jumps = CLOCK.jumps()
            }
        }
    }
    fn turn(&mut self) -> Result<(), Trouble> {
        let mut now = self.player.snapshot();
        if now.held {
            // Something else is listened to on this computer, and the speaker is silent meanwhile.
            let now = Arc::make_mut(&mut now);
            (now.playing, now.paused) = (false, now.playing || now.paused)
        }
        self.follow_volume(&now)?;
        if now.audio_backend != "a speaker in the network" || now.audio_loading || !now.playing && !now.paused {
            // Between two songs it is like that for a moment.
            if now.audio_loading {
                self.quiet = None
            } else if self.quiet.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(700) {
                if self.loaded.is_some() {
                    // The last moments of the last song may still be on their way.
                    if !self.ended {
                        self.speaker.stop()
                    }
                    self.empty()
                }
                self.phase(Phase::Ready)
            }
            return Ok(());
        }
        self.quiet = None;
        self.follow(&now)?;
        if self.loaded.is_none() || self.ended {
            return Ok(());
        }
        if self.waits.is_some_and(|w| w.0.elapsed() > Duration::from_secs(if cfg!(test) { 3 } else { 15 })) {
            if self.missed > 0 {
                return Err(Trouble::Gone);
            }
            self.refuse(if self.speaker.fetches() { Trouble::Refused } else { Trouble::Blocked });
            return Ok(());
        }
        if self.on && self.waits.is_none() && now.duration_ms > 0 && now.position_ms + 800 >= now.duration_ms {
            // The last moments belong to the speaker: the next song would cut them off.
            if self.near.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(4) {
                CLOCK.hold(true)
            } else {
                self.end(now.duration_ms.saturating_sub(now.position_ms));
                return Ok(());
            }
        }
        if self.looked.elapsed() >= self.patience() { self.look(&now) } else { Ok(()) }
    }
}

/// Plays on this one until the link is let go or the speaker is gone.
fn run(how: How, player: Player, shared: Arc<Shared>, serial: u64, tell: Box<dyn Fn(News) + Send>) {
    let mut speaker = match open(&how) {
        Ok(speaker) => speaker,
        Err(e) => return tell(News::Over(serial, e, false)),
    };
    // It stays as loud as it was: nobody knows better who is asleep next to it. The answer may take seconds.
    let volume = speaker.volume();
    if !shared.join(&player, volume) {
        return speaker.stop();
    }
    let mut follow = Follow::new(speaker, player.clone(), shared.clone(), volume, serial, tell);
    loop {
        let busy = follow.loaded.is_some() && follow.on || player.snapshot().audio_loading;
        std::thread::sleep(Duration::from_millis(if busy { 60 } else { 150 }));
        if shared.over.load(Relaxed) {
            break follow.speaker.stop();
        }
        if let Err(e) = follow.turn() {
            // It does not go on in this room all of a sudden.
            follow.pause_here(true);
            let home = shared.home.lock().map(|h| h.clone()).unwrap_or_default();
            if shared.end(&player, Some(home)) {
                (follow.tell)(News::Over(serial, e, true))
            }
            break;
        }
    }
}

/// What the desk knows of the speakers.
#[derive(Default)]
pub struct Cast {
    /// Those that were found, and whether they are on their way out.
    rows: Vec<(Found, bool)>,
    searching: bool,
    searched: Option<Instant>,
    /// Their list is on the screen.
    open: bool,
    link: Option<Link>,
    serial: u64,
    /// The lab shows what there is on macOS.
    #[cfg(test)]
    pub as_on_macos: bool,
}
impl Cast {
    /// Whether the system plays on speakers with AirPlay by itself.
    fn of_system(&self) -> bool {
        #[cfg(test)]
        if self.as_on_macos {
            return true;
        }
        airplay::OF_THE_SYSTEM
    }
}

#[cfg(all(test, feature = "lab"))]
impl Cast {
    pub fn found(&self) -> usize {
        self.rows.iter().filter(|r| !r.1).count()
    }
    pub fn is_searching(&self) -> bool {
        self.searching
    }
    pub fn is_free(&self) -> bool {
        self.link.is_none()
    }
}

impl Desk {
    /// How loud it is on this computer, whatever the speaker does.
    pub fn own_volume(&self, now: f32) -> f32 {
        let link = self.v.cast.link.as_ref().filter(|l| l.shared.joined.load(Relaxed));
        link.map_or(now, |l| f32::from_bits(l.shared.before.load(Relaxed)))
    }
    /// Whether a speaker in the network has the sound.
    pub fn is_cast(&self) -> bool {
        self.v.cast.link.as_ref().is_some_and(|l| l.phase != Phase::Connecting)
    }
    pub fn cast_name(&self) -> Option<&str> {
        self.v.cast.link.as_ref().filter(|l| l.phase != Phase::Connecting).map(|l| l.found.name.as_str())
    }
    /// What the bar says below the song in place of its quality.
    pub fn cast_line(&self) -> Option<(String, bool)> {
        Some((tf("Playing on {device}", &[("device", self.cast_name()?)]), false))
    }
    /// The music is heard somewhere else, and what is done to the sound here does not matter there.
    pub fn plays_elsewhere(&self) -> bool {
        self.is_cast() || self.remote_target().is_some()
    }
    pub fn cast_search(&mut self) {
        if std::mem::replace(&mut self.v.cast.searching, true) {
            return;
        }
        self.v.cast.searched = Some(Instant::now());
        let jobs = self.jobs.clone();
        find::begin(move |all, over| jobs.send(Event::Cast(News::Found(all, over))))
    }
    /// Sends the sound there.
    pub fn cast_to(&mut self, found: &Found) {
        if self.v.cast.link.as_ref().is_some_and(|l| l.found.id == found.id) {
            return;
        }
        self.cast_end();
        self.v.cast.serial += 1;
        let serial = self.v.cast.serial;
        let shared = Arc::new(Shared { home: std::sync::Mutex::new(self.extra.output_id()), ..Default::default() });
        let (over, done) = mpsc::channel();
        let (how, player, jobs, theirs) = (found.how.clone(), self.player.clone(), self.jobs.clone(), shared.clone());
        std::thread::spawn(move || {
            run(how, player, theirs, serial, Box::new(move |news| jobs.send(Event::Cast(news))));
            let _ = over.send(());
        });
        self.v.cast.link = Some(Link { found: found.clone(), phase: Phase::Connecting, serial, shared, done });
        if !std::mem::replace(&mut self.extra.cast_used, true) {
            self.save()
        }
    }
    /// The sound is back on this computer, and goes on where it was. `true` if it was away.
    pub fn cast_end(&mut self) -> bool {
        let Some(link) = self.v.cast.link.take() else { return false };
        link.shared.end(&self.player, Some(self.extra.output_id()))
    }
    /// The same when the program closes, which waits a moment so that the speaker hears of it.
    pub fn cast_close(&mut self) {
        let Some(link) = self.v.cast.link.take() else { return };
        link.shared.end(&self.player, None);
        let _ = link.done.recv_timeout(Duration::from_millis(1500));
    }
    /// The player goes on with the output that is chosen here, or hears of it when the speaker is let go.
    pub fn send_output(&mut self) {
        let id = self.extra.output_id();
        match &self.v.cast.link {
            Some(link) => {
                if let Ok(mut home) = link.shared.home.lock() {
                    *home = id
                }
            }
            None => self.player.send(PlayerCommand::SetOutput(id)),
        }
    }
    pub fn cast_news(&mut self, ctx: &mut Context, news: News) {
        ctx.request_repaint();
        match news {
            News::Found(all, over) => {
                let cast = &mut self.v.cast;
                if over {
                    cast.searching = false;
                    let on = cast.link.as_ref().map(|l| l.found.id.clone());
                    for (f, gone) in &mut cast.rows {
                        *gone |= Some(&f.id) != on.as_ref() && !all.iter().any(|a| a.id == f.id)
                    }
                }
                for found in all {
                    match cast.rows.iter_mut().find(|r| r.0.id == found.id) {
                        Some(row) => *row = (found, false),
                        None => {
                            pane::comes(ctx, &found);
                            cast.rows.push((found, false))
                        }
                    }
                }
                cast.rows.sort_by_key(|(f, ..)| (f.name.to_lowercase(), f.id.clone()))
            }
            News::Phase(serial, phase) => {
                if let Some(link) = self.v.cast.link.as_mut().filter(|l| l.serial == serial) {
                    link.phase = phase
                }
            }
            News::No(serial, why) => {
                let Some(link) = self.v.cast.link.as_ref().filter(|l| l.serial == serial) else { return };
                ctx.toast(Some(Icon::Warning), said(why, &link.found.name))
            }
            News::Over(serial, why, was_there) => {
                let Some(link) = self.v.cast.link.take_if(|l| l.serial == serial) else { return };
                let device = [("device", link.found.name.as_str())];
                let words = match why {
                    Trouble::Gone if was_there => tf("{device} is gone, so the music stopped.", &device),
                    Trouble::Gone => tf("{device} does not answer.", &device),
                    _ => said(why, &link.found.name),
                };
                ctx.toast(Some(Icon::Warning), words)
            }
        }
    }
    /// The list was closed. It is looked through again the next time.
    pub fn cast_tick(&mut self) {
        if self.v.pane != Pane::AudioOutput {
            self.v.cast.open = false
        }
    }
    /// Says why the song that was chosen stays silent, and offers to hear it here.
    pub fn cast_stays(&mut self, ctx: &mut Context) {
        let words = tf("{device} only gets the files of this computer.", &[("device", self.cast_name().unwrap_or_default())]);
        ctx.toast_action(Some(Icon::Info), words, tr("Play here"), HERE)
    }
    pub fn cast_home(&mut self) {
        if self.cast_end() && !self.audio.is_on() {
            self.player.toggle_pause()
        }
    }
}
fn said(why: Trouble, name: &str) -> String {
    let device = [("device", name)];
    match why {
        Trouble::Gone => tf("{device} does not answer.", &device),
        Trouble::Refused => tf("{device} cannot play this file.", &device),
        Trouble::Blocked => tf("{device} does not reach this computer. The firewall of this computer has to let Rustify through.", &device),
        Trouble::Busy => tf("{device} is playing for somebody else.", &device),
        Trouble::Locked => tf("{device} wants a password or a newer AirPlay, so Rustify cannot play on it.", &device),
        Trouble::Missing => tr("The file is not there any more.").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_seconds_tell_the_place_closely_after_some_answers() {
        // It began 340 ms after the clock and answers every 730 ms.
        let mut place = Place::default();
        for n in 1..12 {
            let at = n as f64 * 730.;
            let second = ((at - 340.) / 1000.).floor() as u64 * 1000;
            place.saw((second, second + 999), at - 20., at + 5.)
        }
        let (now, vague) = place.now(20_000.).unwrap();
        assert!((now - 19_660).abs() <= vague + 1 && vague < 60, "{now} ± {vague}");
        // It stopped for two seconds, so what was known before does not count.
        place.saw((18_000, 18_999), 20_700., 20_700.);
        let (now, vague) = place.now(20_700.).unwrap();
        assert!((now - 18_500).abs() < 2 && vague > 400);
        assert!(Place::default().now(0.).is_none())
    }

    #[test]
    fn the_song_here_follows_gently_or_all_at_once() {
        assert_eq!(shift(10_100, 50, 10_000), Shift::Fine);
        assert_eq!(shift(10_600, 500, 10_000), Shift::Fine, "nobody knows it that closely");
        assert_eq!(shift(10_600, 50, 10_000), Shift::By(600));
        assert_eq!(shift(8_000, 50, 10_000), Shift::By(-2000));
        assert_eq!((shift(0, 500, 60_000), shift(60_000, 500, 0)), (Shift::Seek, Shift::Seek))
    }
}
