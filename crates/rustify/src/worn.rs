//! A song leaves traces on the line of its time, as a record does that was played often: places the listener came back
//! to glow a little, and those that were jumped over get thin. It is counted on this computer only, in a file next to
//! the statistics that says nothing about the songs but a number, and it goes with them.
use super::*;
use rust_glass::geometry::lerp;
use std::path::PathBuf;
use std::sync::mpsc;

/// The answer to whether a song is to begin elsewhere.
pub const BEGIN: u64 = u64::MAX - 10;

/// A song has so many places.
pub const PLACES: usize = 100;
/// Whoever looks for a place jumps a few times. Only where the song goes on for so long counts.
const RESTS: Duration = Duration::from_millis(2_500);
/// A shorter way is only a correction, in ms.
const SHORT: u64 = 2_000;
/// The beginning of a song, where most would just hear it again.
const START: u64 = 3_000;
/// Coming back so often leaves a trace, and so does jumping over something.
const SEEN: u32 = 3;
/// An intro is left out as often before it is asked about, and always to about the same place.
const INTRO: usize = 3;
const ABOUT: u32 = 30;
/// The file does not grow further than this. The older half goes then.
const LARGEST: usize = 4 << 20;

/// What the jumps in one song have left. Times are in tenths of a second.
#[derive(Clone)]
pub struct Song {
    back: [u8; PLACES],
    over: [u8; PLACES],
    /// Where the last jumps from its beginning went.
    intro: Vec<u32>,
    /// Nobody is asked twice.
    asked: bool,
}
impl Default for Song {
    fn default() -> Self {
        Self { back: [0; PLACES], over: [0; PLACES], intro: Vec::new(), asked: false }
    }
}

/// The traces as they are seen: how high the line is at each place, and where it glows.
#[derive(Default, PartialEq, Debug)]
pub struct Traces {
    pub high: Vec<f32>,
    /// Where in the song, how much, and how often somebody came back.
    pub spots: Vec<(f32, f32, u32)>,
}

fn place(at: u32, length: u32) -> usize {
    (at as usize * PLACES / length.max(1) as usize).min(PLACES - 1)
}
impl Song {
    /// Takes in a jump. `heard` has a bit for each place that was heard before it in the same go.
    fn jump(&mut self, from: u32, to: u32, length: u32, heard: u128) {
        let (a, b) = (place(from, length), place(to, length));
        if to < from {
            if to as u64 * 100 >= START {
                self.back[b] = self.back[b].saturating_add(1)
            }
            return;
        }
        for n in a..b {
            if heard & 1 << n == 0 {
                self.over[n] = self.over[n].saturating_add(1)
            }
        }
        // As long as an intro is at most.
        if from <= 80 && to <= (length * 2 / 5).min(1_200) {
            self.intro.push(to);
            if self.intro.len() > 8 {
                self.intro.remove(0);
            }
        }
    }
    /// Where the song could begin, in ms, if the last jumps from its beginning all went there. The first of them loses
    /// nothing.
    fn begins(&self) -> Option<u32> {
        let last = self.intro.len().checked_sub(INTRO).map(|n| &self.intro[n..]).filter(|_| !self.asked)?;
        let (low, high) = (*last.iter().min()?, *last.iter().max()?);
        (high - low <= ABOUT).then_some(low / 10 * 1000)
    }
    fn traces(&self) -> Option<Traces> {
        let mut back = self.back.map(|n| n as u32);
        let mut spots = Vec::new();
        // Nobody comes back to quite the same place each time.
        while let Some(n) = (0..PLACES).max_by_key(|n| near(&back, *n)).filter(|n| near(&back, *n) >= SEEN && spots.len() < 8) {
            let count = near(&back, n);
            let mid = (n.saturating_sub(1)..=(n + 1).min(PLACES - 1)).map(|k| back[k] as f32 * (k as f32 + 0.5)).sum::<f32>() / count as f32;
            spots.push((mid / PLACES as f32, lerp(0.45, 1., ((count - SEEN) as f32 / 7.).min(1.)), count));
            back[n.saturating_sub(1)..=(n + 1).min(PLACES - 1)].fill(0)
        }
        let high: Vec<f32> = self.over.iter().map(|n| if (*n as u32) < SEEN { 1. } else if *n < 7 { 0.72 } else { 0.5 }).collect();
        (!spots.is_empty() || high.iter().any(|h| *h < 1.)).then_some(Traces { high, spots })
    }
}
fn near(back: &[u32; PLACES], n: usize) -> u32 {
    back[n.saturating_sub(1)..=(n + 1).min(PLACES - 1)].iter().sum()
}

type Songs = HashMap<u64, Song>;
/// A song as a number that is the same with every version.
pub fn number(uri: &str) -> u64 {
    uri.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}
/// A line of the file is a jump, or says that the song was asked about.
fn read(text: &str) -> Songs {
    let mut songs = Songs::new();
    for line in text.lines() {
        let mut parts = line.split(' ');
        let Some(song) = parts.next().and_then(|n| u64::from_str_radix(n, 16).ok()) else { continue };
        let numbers: Vec<u128> = parts.filter_map(|n| u128::from_str_radix(n, 16).ok()).collect();
        let song = songs.entry(song).or_default();
        match numbers[..] {
            [from, to, length, heard] => song.jump(from as u32, to as u32, length as u32, heard),
            [_] => song.asked = true,
            _ => (),
        }
    }
    songs
}

/// A jump that may still go on.
struct Jump {
    from: u64,
    to: u64,
    at: Instant,
    heard: u128,
}
/// The song that plays.
struct Now {
    uri: String,
    number: u64,
    run: u64,
    length: u32,
    heard: u128,
    /// Where it was when it was looked at last.
    seen: (u64, Instant),
    jump: Option<Jump>,
}
pub struct Worn {
    /// Without a file nothing is counted.
    pub file: Option<PathBuf>,
    songs: Option<Songs>,
    coming: Option<mpsc::Receiver<Songs>>,
    now: Option<Now>,
    /// Another number whenever the traces of the song may be others.
    changed: u64,
    /// What was asked about, and where the song would begin.
    offer: Option<(String, u32)>,
}
impl Default for Worn {
    fn default() -> Self {
        // Tests play songs too.
        let file = (!cfg!(test)).then(|| rustify_core::user_data::data_dir().join("jumps"));
        Self { file, songs: None, coming: None, now: None, changed: 0, offer: None }
    }
}
impl Worn {
    /// Reads the file on a thread. Until then nothing is seen, and nothing is lost either.
    fn load(&mut self, ctx: &mut Context) {
        if self.songs.is_some() {
            return;
        }
        let Some(coming) = &self.coming else {
            let (send, coming) = mpsc::channel();
            self.coming = Some(coming);
            let file = self.file.clone();
            std::thread::spawn(move || {
                let mut text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
                if text.len() > LARGEST {
                    let half = text.len() / 2;
                    let cut = text.bytes().skip(half).position(|b| b == b'\n').map_or(text.len(), |n| half + n + 1);
                    text.drain(..cut);
                    if let Some(f) = &file {
                        let _ = std::fs::write(f, &text);
                    }
                }
                let _ = send.send(read(&text));
            });
            return ctx.request_repaint_after(Duration::from_millis(100));
        };
        match coming.try_recv() {
            Ok(songs) => {
                (self.songs, self.coming) = (Some(songs), None);
                self.changed += 1
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(_) => self.songs = Some(Songs::new()),
        }
    }
    fn write(&self, line: String) {
        let Some(file) = self.file.clone() else { return };
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = std::fs::create_dir_all(file.parent()?);
            std::fs::OpenOptions::new().create(true).append(true).open(file).ok()?.write_all(line.as_bytes()).ok()
        });
    }
    /// The listener has gone from one place of the song to another one.
    pub fn jumped(&mut self, from: u64, to: u64, now: Instant) {
        let Some(n) = &mut self.now else { return };
        match &mut n.jump {
            Some(j) => (j.to, j.at) = (to, now),
            None => n.jump = Some(Jump { from, to, at: now, heard: n.heard }),
        }
        n.seen = (to, now)
    }
    /// Follows the song. Returns whether it is time to ask where it is to begin.
    fn follow(&mut self, a: &PlayerState, song: Option<&Track>, now: Instant) -> Option<u32> {
        let Some(t) = song else {
            self.now = None;
            return None;
        };
        if self.now.as_ref().is_none_or(|n| n.uri != t.uri || n.run != a.playback_generation) {
            // One that was left soon after a jump does not say whether that was the right place.
            self.now = Some(Now { uri: t.uri.clone(), number: number(&t.uri), run: a.playback_generation, length: 0, heard: 0, seen: (a.position_ms, now), jump: None });
            self.changed += 1
        }
        let n = self.now.as_mut()?;
        n.length = (a.duration_ms / 100) as u32;
        let went = now.duration_since(n.seen.1).as_millis() as u64 * 2 + 1_500;
        if a.position_ms >= n.seen.0 && a.position_ms - n.seen.0 <= went {
            let place = |ms: u64| place((ms / 100) as u32, n.length);
            for k in place(n.seen.0)..=place(a.position_ms) {
                n.heard |= 1 << k
            }
        }
        n.seen = (a.position_ms, now);
        let done = n.jump.as_ref().is_some_and(|j| now.duration_since(j.at) >= RESTS) && a.is_playing();
        let j = n.jump.take_if(|_| done)?;
        if j.from.abs_diff(j.to) < SHORT || n.length == 0 {
            return None;
        }
        let song = self.songs.as_mut()?.entry(n.number).or_default();
        let (from, to) = ((j.from / 100) as u32, (j.to / 100) as u32);
        song.jump(from, to, n.length, j.heard);
        let begins = song.begins();
        song.asked |= begins.is_some();
        self.changed += 1;
        let mut line = format!("{:x} {from:x} {to:x} {:x} {:x}\n", n.number, n.length, j.heard);
        if begins.is_some() {
            line += &format!("{:x} 1\n", n.number)
        }
        self.write(line);
        begins
    }
    /// The traces of the song that plays, once they are others than at `last`.
    fn new_traces(&self, last: &mut u64) -> Option<Option<Traces>> {
        if std::mem::replace(last, self.changed) == self.changed {
            return None;
        }
        let song = self.songs.as_ref().zip(self.now.as_ref()).and_then(|(songs, n)| songs.get(&n.number));
        Some(song.and_then(Song::traces))
    }
    /// Forgets all of it. What was asked once is asked again then.
    pub fn clear(&mut self) {
        if let Some(f) = &self.file {
            let _ = std::fs::remove_file(f);
        }
        self.songs = Some(Songs::new());
        self.coming = None;
        self.now = None;
        self.changed += 1
    }
}

impl Desk {
    /// Counts the jumps in what plays here, and gives the line its traces.
    pub fn worn_tick(&mut self, ctx: &mut Context) {
        let w = &mut self.v.worn;
        if self.extra.no_traces || w.file.is_none() {
            w.now = None;
            return self.v.wave.groove.wear(ctx, Some(None));
        }
        let a = self.audio.clone();
        // What another device plays is jumped through there, and nobody tells by whom.
        let here = self.v.connect_remote.is_empty() && a.ab_repeat == rustify_player::AbRepeat::Off;
        let song = a.now_playing.as_ref().filter(|t| here && t.narration.is_none() && !t.uri.is_empty() && !rustify_player::is_speech(t));
        if song.is_some() {
            w.load(ctx)
        }
        if let Some(ms) = w.follow(&a, song, Instant::now()) {
            let uri = song.map(|t| t.uri.clone()).unwrap_or_default();
            if self.extra.marks.of(&uri).from == 0 {
                w.offer = Some((uri, ms));
                ctx.toast_action(Some(Icon::Ends), tf("Begin at {time} from now on?", &[("time", &format_ms(ms as u64))]), tr("Yes"), BEGIN)
            }
        }
        if w.now.as_ref().is_some_and(|n| n.jump.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(500))
        }
        let mut last = self.v.wave.groove.traces_at;
        let new = w.new_traces(&mut last);
        self.v.wave.groove.traces_at = last;
        self.v.wave.groove.wear(ctx, new)
    }
    /// The song begins there from now on, as the listener has said.
    pub fn begin_there(&mut self) {
        if let Some((uri, from)) = self.v.worn.offer.take() {
            let mark = rustify_player::Mark { from, ..self.extra.marks.of(&uri) };
            self.set_mark(&uri, mark)
        }
    }
    pub fn worn_settings(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Traces on the progress bar"), !self.extra.no_traces) {
            self.extra.no_traces ^= true;
            self.save()
        }
        if self.v.settings_query.trim().is_empty() {
            let s = tr("Places you often go back to glow, and those you often skip get thin. It is counted on this computer only.");
            ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumps_leave_traces() {
        let mut s = Song::default();
        assert!(s.traces().is_none() && s.begins().is_none());
        // Back to about the same place, and once to somewhere else.
        for to in [1_000, 1_010, 1_022, 400] {
            s.jump(1_500, to, 2_000, 0)
        }
        let t = s.traces().unwrap();
        assert_eq!(t.spots.len(), 1);
        assert!((t.spots[0].0 - 0.51).abs() < 0.01 && t.spots[0].2 == 3, "{t:?}");
        assert!(t.high.iter().all(|h| *h == 1.));
        // Back to its first moment is only once more.
        (0..5).for_each(|_| s.jump(1_500, 0, 2_000, 0));
        assert_eq!(s.traces().unwrap().spots.len(), 1);
        for _ in 0..3 {
            s.jump(1_600, 1_800, 2_000, 0)
        }
        let t = s.traces().unwrap();
        assert!(t.high[79] == 1. && t.high[80] < 1. && t.high[89] < 1. && t.high[90] == 1.);
        // What was heard a moment ago is not left out when somebody goes back to where he was.
        let mut s = Song::default();
        (0..9).for_each(|_| s.jump(400, 1_600, 2_000, u128::MAX));
        assert!(s.traces().is_none());
    }
    #[test]
    fn an_intro_is_asked_about_once() {
        let mut s = Song::default();
        s.jump(10, 433, 2_000, 0);
        s.jump(0, 600, 2_000, 0);
        s.jump(30, 428, 2_000, 0);
        s.jump(12, 441, 2_000, 0);
        assert_eq!(s.begins(), None, "one of the last three went elsewhere");
        s.jump(5, 436, 2_000, 0);
        assert_eq!(s.begins(), Some(42_000));
        s.asked = true;
        assert_eq!(s.begins(), None);
        // The middle of a song, and most of it, are no intro.
        let mut s = Song::default();
        for _ in 0..4 {
            s.jump(300, 700, 2_000, 0);
            s.jump(10, 1_500, 2_000, 0)
        }
        assert_eq!(s.begins(), None);
    }
    #[test]
    fn it_is_the_same_after_the_file_was_read() {
        let n = number("spotify:track:a");
        let line = |from: u32, to: u32| format!("{n:x} {from:x} {to:x} {:x} {:x}\n", 2_000, 7u128);
        let text = line(1_500, 1_000).repeat(9) + "broken\n\nzz 1 2\n" + &line(10, 400) + &format!("{n:x} 1\n");
        let songs = read(&text);
        assert_eq!(songs.len(), 1);
        let s = &songs[&n];
        assert!(s.asked && s.intro == [400] && s.over[0] == 0 && s.over[5] == 1);
        assert_eq!(s.traces().unwrap().spots[0].2, 9);
    }
    #[test]
    fn only_where_somebody_stays_counts() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let song = Track { uri: "spotify:track:a".into(), duration_ms: 200_000, ..Default::default() };
        let state = |ms: u64| PlayerState { position_ms: ms, duration_ms: 200_000, playing: true, now_playing: Some(song.clone()), ..Default::default() };
        let mut w = Worn { songs: Some(Songs::new()), ..Default::default() };
        let mut goes = |w: &mut Worn, from: u64, to: u64, t: u64| {
            for s in from..=to {
                w.follow(&state(s * 1000), Some(&song), at(t + s - from));
            }
        };
        goes(&mut w, 100, 120, 0);
        // Two presses in a row are one way.
        w.jumped(120_000, 70_000, at(20));
        w.jumped(70_000, 40_000, at(21));
        goes(&mut w, 40, 60, 21);
        let n = number(&song.uri);
        let s = w.songs.as_ref().unwrap()[&n].clone();
        assert_eq!((s.back[20], s.back[35], s.back.iter().map(|n| *n as u32).sum::<u32>()), (1, 0, 1));
        // From there to where he was: only what was not heard is left out.
        w.jumped(60_000, 125_000, at(41));
        goes(&mut w, 125, 130, 41);
        let s = &w.songs.as_ref().unwrap()[&n];
        assert_eq!((s.over[40], s.over[55], s.over[61]), (1, 0, 1), "{:?}", s.over);
        w.follow(&state(5_000), None, at(60));
        assert!(w.now.is_none());
    }
}
