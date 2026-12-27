//! What was listened to on this computer: for how long, and which songs and artists were played most. It is counted
//! here and nowhere else, from the first song on that is played with this version. A file next to the settings has a
//! line for each piece of a song that was heard.
use super::*;
use library::Rows;
use menus::Menu;
use rust_glass::animation::Spring;
use rust_glass::geometry::{lerp, smoothstep};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::sync::{mpsc, Arc};
use std::time::Instant;

/// After this a song counts as played. Of a short one half is enough.
const PLAYED: Duration = Duration::from_secs(30);
/// What was heard is written down after this long, when the song ends, and once it was paused for a while.
const PIECE: Duration = Duration::from_secs(600);
const RESTS: Duration = Duration::from_secs(30);
/// After a longer time between two looks at the player the position in the song says how much of it was heard. A
/// window that is covered by others looks rarely, and the computer may have slept.
const GAP: Duration = Duration::from_secs(10);
/// Less than this is only somebody who looks for a song.
const LEAST: Duration = Duration::from_secs(2);
/// ListenBrainz and Last.fm have a rule of their own: half of a song, or this much of a long one, and nothing that is
/// not longer than 30 seconds. They hear that a song has begun once nobody is likely to skip it.
const FAR: Duration = Duration::from_secs(240);
const SHORT: u64 = 30_000;
const SETTLED: Duration = Duration::from_secs(3);

/// A line of the file: a piece of a song that was heard at one time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Piece {
    /// When it began, in seconds since 1970, and the day of that where the listener was, in days since then.
    pub at: u64,
    pub day: i64,
    pub ms: u64,
    /// The song counted as played in this piece. Its other ones only have the time.
    pub play: bool,
    pub uri: String,
    pub title: String,
    /// The artists and the album, each with its address and its name.
    pub by: Vec<(String, String)>,
    pub album: (String, String),
    pub art: String,
    pub len: u64,
    /// A podcast or a book, which is not among the songs.
    pub speech: bool,
}
impl Piece {
    pub fn of(t: &Track) -> Self {
        Self {
            uri: t.uri.clone(),
            title: t.title.clone(),
            by: t.artists.iter().map(|a| (a.uri.clone(), a.name.clone())).collect(),
            album: t.album.as_ref().map(|a| (a.uri.clone(), a.name.clone())).unwrap_or_default(),
            art: t.art.pick(200).unwrap_or_default(),
            len: t.duration_ms,
            speech: rustify_player::is_speech(t),
            ..Default::default()
        }
    }
    pub fn track(&self, plays: u64) -> Track {
        let source = |url: &String| ImageSource { url: url.clone(), width: None, height: None };
        Track {
            uri: self.uri.clone(),
            title: self.title.clone(),
            artist_names: self.by.iter().map(|a| a.1.as_str()).collect::<Vec<_>>().join(", "),
            artists: self.by.iter().map(|(uri, name)| ArtistRef { uri: uri.clone(), name: name.clone() }).collect(),
            album: (!self.album.1.is_empty()).then(|| AlbumRef { uri: self.album.0.clone(), name: self.album.1.clone() }),
            duration_ms: self.len,
            art: ImageSet { sources: Some(&self.art).filter(|u| !u.is_empty()).map(source).into_iter().collect() },
            playable: true,
            playcount: Some(plays),
            ..Default::default()
        }
    }
}

/// The song that plays, as far as it was heard.
struct Run {
    piece: Piece,
    /// When the song began. The time in the piece is that of its next line in the file.
    began: u64,
    generation: u64,
    heard: Duration,
    /// How much of that is in the file already.
    written: Duration,
    played: bool,
    /// Others know that it counts as played, that it has begun, and that it was heard far enough for them.
    told: bool,
    named: bool,
    far: bool,
    /// Whether it sounded at the last look at it, when that was, where it was then, and when it sounded last.
    on: bool,
    seen: Instant,
    position: u64,
    rested: Instant,
}
impl Run {
    /// What was heard since the last look, if the song goes on at `position`.
    fn since(&self, position: u64, now: Instant) -> Duration {
        let gone = now.saturating_duration_since(self.seen);
        match position.checked_sub(self.position) {
            _ if !self.on => Duration::ZERO,
            _ if gone <= GAP => gone,
            Some(ms) => gone.min(Duration::from_millis(ms)),
            // Somebody went back in it.
            None => GAP,
        }
    }
    fn add(&mut self, heard: Duration) {
        self.heard += heard;
        if !self.played && !self.piece.speech && !self.heard.is_zero() && self.heard >= PLAYED.min(Duration::from_millis(self.piece.len / 2)) {
            (self.played, self.piece.play) = (true, true)
        }
    }
}
/// Tells a line from the others: when it began, the song, and how long it was heard.
pub type Mark = (u64, String, u64);
fn mark(p: &Piece) -> Mark {
    (p.at, p.uri.clone(), p.ms)
}
/// The file changes at one place at a time.
static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Everything that was counted, for another computer. Files of this one stay out of it.
pub fn for_others(file: &std::path::Path) -> Vec<Piece> {
    pieces(Some(file.to_owned()))
        .filter(|p| p.uri.starts_with("spotify:") && !local_files::is_local_uri(&p.uri))
        .map(|p| Piece { art: Some(p.art).filter(|a| a.starts_with("https://")).unwrap_or_default(), ..p })
        .collect()
}
/// Adds what was counted on another computer, and returns what was not there before.
pub fn merge(file: &std::path::Path, new: Vec<Piece>) -> std::io::Result<Vec<Mark>> {
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let old = std::fs::read(file).unwrap_or_default();
    let mut there: HashSet<Mark> = old.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()).map(|p| mark(&p)).collect();
    // A line that was cut off by a crash must not take the next one with it.
    let mut text = if old.last().is_some_and(|b| *b != b'\n') { String::from("\n") } else { String::new() };
    let mut added = Vec::new();
    // Sums and charts go wrong with what no day can have.
    let days = 0..=day_of(session::now_ms() / 1000) + 1;
    for p in new.into_iter().filter(|p| p.uri.starts_with("spotify:") && p.ms <= 24 * 3_600_000 && days.contains(&p.day)) {
        if there.insert(mark(&p)) {
            text += &serde_json::to_string(&p)?;
            text.push('\n');
            added.push(mark(&p))
        }
    }
    if !added.is_empty() {
        std::fs::create_dir_all(file.parent().unwrap_or(file))?;
        std::fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(text.as_bytes())?
    }
    Ok(added)
}
/// Takes these lines out again.
pub fn unmerge(file: &std::path::Path, added: Vec<Mark>) {
    if added.is_empty() {
        return;
    }
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let added: HashSet<Mark> = added.into_iter().collect();
    let Ok(old) = std::fs::read(file) else { return };
    let stays = |l: &&[u8]| !serde_json::from_slice(l).is_ok_and(|p| added.contains(&mark(&p)));
    let left = old.split_inclusive(|b| *b == b'\n').filter(stays).collect::<Vec<_>>().concat();
    let _ = rustify_core::user_data::write_settings(file, &left);
}
/// Counts what is heard.
pub struct Meter {
    /// Where that is written to. Without a file nothing is counted.
    pub file: Option<PathBuf>,
    run: Option<Run>,
    /// Another number for each line that was added.
    lines: u64,
    /// How often each song was played, once somebody wants to know that.
    pub own: columns::Own,
    /// The song that counts as played since the last look.
    pub counted: Option<Piece>,
    /// The same for ListenBrainz and Last.fm: the song that has begun, and the one that was heard far enough.
    pub begun: Option<Piece>,
    pub through: Option<Piece>,
}
impl Default for Meter {
    fn default() -> Self {
        // Tests play songs too.
        let file = (!cfg!(test)).then(|| rustify_core::user_data::data_dir().join("listening.jsonl"));
        Self { file, run: None, lines: 0, own: Default::default(), counted: None, begun: None, through: None }
    }
}
impl Meter {
    /// Looks at what plays on this computer. `at` is the time in seconds since 1970.
    pub fn follow(&mut self, a: &PlayerState, now: Instant, at: u64) {
        let song = a.now_playing.as_ref().filter(|t| self.file.is_some() && t.narration.is_none() && !t.uri.is_empty());
        if let (Some(r), Some(t)) = (&mut self.run, song) {
            // Another output or quality starts it anew, where it was.
            if t.uri == r.piece.uri && a.position_ms > 3_000 && a.position_ms + 3_000 > r.position {
                r.generation = a.playback_generation
            }
        }
        let on = a.is_playing() && !a.audio_loading && !a.held;
        // What the next song had already played when it was seen first.
        let mut begun = Duration::ZERO;
        let over = |r: &Run| song.is_none_or(|t| t.uri != r.piece.uri || a.playback_generation != r.generation);
        if let Some(r) = self.run.as_mut().filter(|r| over(r)) {
            if r.on {
                let gone = now.saturating_duration_since(r.seen);
                begun = if song.is_some() && on { gone.min(Duration::from_millis(a.position_ms)) } else { Duration::ZERO };
                r.add((gone - begun).min(Duration::from_millis(r.piece.len.saturating_sub(r.position))))
            }
            // It no longer plays.
            r.named = true;
            self.tell();
            self.write();
            self.run = None
        }
        let Some(t) = song else { return };
        if self.run.is_none() && on {
            let piece = Piece { at, ..Piece::of(t) };
            let mut r = Run { piece, began: at, generation: a.playback_generation, heard: Duration::ZERO, written: Duration::ZERO, played: false, told: false, named: false, far: false, on: false, seen: now, position: a.position_ms, rested: now };
            r.add(begun);
            self.run = Some(r)
        }
        let Some(r) = &mut self.run else { return };
        if on && r.heard == r.written {
            r.piece.at = at
        }
        // What is played once more after a pause was counted before it.
        let new = match a.again.filter(|g| r.position <= g.until_ms && a.position_ms >= g.from_ms) {
            Some(g) => Duration::from_millis(a.position_ms.saturating_sub(g.until_ms)),
            None => Duration::MAX,
        };
        r.add(r.since(a.position_ms, now).min(new));
        (r.on, r.seen, r.position) = (on, now, a.position_ms);
        if on {
            r.rested = now
        }
        self.tell();
        let Some(r) = &self.run else { return };
        if r.heard - r.written >= PIECE || !on && now.saturating_duration_since(r.rested) >= RESTS {
            self.write()
        }
    }
    fn tell(&mut self) {
        let Some(r) = self.run.as_mut() else { return };
        if r.played && !r.told {
            r.told = true;
            self.counted = Some(r.piece.clone())
        }
        if r.piece.speech {
            return;
        }
        let since = |r: &Run| Some(Piece { at: r.began, ..r.piece.clone() });
        if !r.named && r.heard >= SETTLED {
            r.named = true;
            self.begun = since(r)
        }
        // A file may not say how long it is.
        let far = if r.piece.len == 0 { FAR } else { FAR.min(Duration::from_millis(r.piece.len / 2)) };
        if !r.far && r.heard >= far && (r.piece.len == 0 || r.piece.len > SHORT) {
            r.far = true;
            self.through = since(r)
        }
    }
    /// Writes down what was heard since the last time.
    pub fn write(&mut self) {
        let (Some(r), Some(file)) = (&mut self.run, &self.file) else { return };
        let new = r.heard - r.written;
        if new < LEAST && !r.piece.play {
            return;
        }
        r.piece.ms = new.as_millis() as u64;
        r.piece.day = day_of(r.piece.at);
        let Ok(mut line) = serde_json::to_string(&r.piece) else { return };
        line.push('\n');
        let add = || {
            let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
            std::fs::create_dir_all(file.parent()?).ok()?;
            std::fs::OpenOptions::new().create(true).append(true).open(file).ok()?.write_all(line.as_bytes()).ok()
        };
        // It is tried again with the next piece.
        if add().is_some() {
            r.written = r.heard;
            self.own.add(&r.piece.uri, r.piece.play, r.piece.day, self.lines);
            r.piece.play = false;
            self.lines += 1
        }
    }
    /// The file has other lines than before.
    pub fn grew(&mut self) {
        self.lines += 1
    }
    /// Reads how often each song was played, on a thread, when that is not known yet or something else has written
    /// to the file. To be called again until it is there.
    pub fn count_songs(&mut self) {
        let file = self.file.clone();
        self.own.look(self.lines, move || {
            let mut own = (HashMap::new(), None::<i64>);
            for p in pieces(file) {
                own.1 = Some(own.1.map_or(p.day, |d| d.min(p.day)));
                if p.play {
                    let song: &mut (u32, i64) = own.0.entry(columns::mark(&p.uri)).or_default();
                    *song = (song.0 + 1, song.1.max(p.day))
                }
            }
            own
        })
    }
    /// Forgets everything. What plays now is counted from here on.
    pub fn clear(&mut self) -> bool {
        let gone = self.file.as_ref().is_none_or(|f| std::fs::remove_file(f).is_ok() || !f.exists());
        if gone {
            if let Some(r) = &mut self.run {
                r.written = r.heard;
                r.piece.play = false
            }
            self.lines += 1;
            self.own = Default::default()
        }
        gone
    }
}
/// The day of a time in seconds since 1970, by the clock of this computer.
pub fn day_of(at: u64) -> i64 {
    (at as i64 + zone(at)).div_euclid(86_400)
}
/// A time in seconds since 1970 as that clock shows it.
pub fn local(at: u64) -> u64 {
    (at as i64 + zone(at)).max(0) as u64
}
/// How far that clock is from UTC, in seconds.
#[cfg(windows)]
fn zone(at: u64) -> i64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToLocalFileTime(utc: *const [u32; 2], local: *mut [u32; 2]) -> i32;
    }
    // Tenths of a microsecond since 1601.
    let utc = (at + 11_644_473_600) * 10_000_000;
    let mut local = [0; 2];
    let done = unsafe { FileTimeToLocalFileTime(&[utc as u32, (utc >> 32) as u32], &mut local) };
    let local = local[0] as u64 | (local[1] as u64) << 32;
    if done == 0 { 0 } else { (local as i64 - utc as i64) / 10_000_000 }
}
#[cfg(not(windows))]
fn zone(at: u64) -> i64 {
    use std::ffi::{c_char, c_int, c_long};
    /// The same on Linux and on macOS.
    #[repr(C)]
    struct Tm {
        fields: [c_int; 9],
        offset: c_long,
        name: *const c_char,
    }
    unsafe extern "C" {
        fn localtime_r(time: *const i64, out: *mut Tm) -> *mut Tm;
    }
    let mut tm = Tm { fields: [0; 9], offset: 0, name: std::ptr::null() };
    let done = unsafe { localtime_r(&(at as i64), &mut tm) };
    if done.is_null() { 0 } else { tm.offset as i64 }
}

/// An artist among those that were played most.
#[derive(Clone, Debug, Default, PartialEq)]
struct Fan {
    who: ArtistRef,
    plays: u64,
    ms: u64,
}
/// What was heard in one of the periods.
#[derive(Clone, Default)]
pub struct Sum {
    ms: u64,
    plays: u64,
    songs: usize,
    artists: usize,
    top: Vec<Track>,
    fans: Vec<Fan>,
    /// The time of each day or month, with the first day of it.
    bars: Vec<(i64, u64)>,
}
#[derive(Clone, Default)]
pub struct Sums {
    /// The last 7 days, the last 30 days, and all of it by month.
    periods: [Sum; 3],
    /// The days around this one in an earlier year, and how many years ago that is.
    then: Option<(i64, Sum)>,
    since: Option<i64>,
}
/// How many songs and artists are listed.
const TOP: usize = 10;
/// And how many songs can be played or go into a playlist.
const MIX: usize = 50;
/// The fewest and the most months that are shown.
const MONTHS: (i64, i64) = (6, 24);

fn month_of(day: i64) -> i64 {
    let (y, m, _) = civil_from_days(day);
    y * 12 + m - 1
}
/// Adds up the lines of the file for somebody who looks at them on the day `today`.
fn sums(pieces: impl Iterator<Item = Piece>, today: i64) -> Sums {
    #[derive(Default)]
    struct Count {
        ms: u64,
        plays: u64,
        songs: HashMap<String, (Piece, u64, u64)>,
        fans: HashMap<String, Fan>,
        bars: HashMap<i64, u64>,
    }
    impl Count {
        fn add(&mut self, p: &Piece, bar: i64) {
            let plays = p.play as u64;
            self.ms += p.ms;
            *self.bars.entry(bar).or_default() += p.ms;
            if p.speech {
                return;
            }
            self.plays += plays;
            let s = self.songs.entry(p.uri.clone()).or_insert_with(|| (p.clone(), 0, 0));
            (s.1, s.2) = (s.1 + plays, s.2 + p.ms);
            for (uri, name) in &p.by {
                let f = self.fans.entry(if uri.is_empty() { name } else { uri }.clone()).or_default();
                f.who = ArtistRef { uri: uri.clone(), name: name.clone() };
                (f.plays, f.ms) = (f.plays + plays, f.ms + p.ms)
            }
        }
        /// `bars` are the days or months that are shown.
        fn sum(self, bars: impl Iterator<Item = (i64, i64)>) -> Sum {
            let bars = bars.map(|(at, day)| (day, self.bars.get(&at).copied().unwrap_or(0))).collect();
            let mut songs: Vec<_> = self.songs.into_values().filter(|s| s.1 > 0).collect();
            let mut fans: Vec<_> = self.fans.into_values().filter(|f| f.plays > 0).collect();
            let (known, heard) = (songs.len(), fans.len());
            songs.sort_by(|a, b| (b.1, b.2).cmp(&(a.1, a.2)).then_with(|| a.0.title.cmp(&b.0.title)));
            fans.sort_by(|a, b| (b.plays, b.ms).cmp(&(a.plays, a.ms)).then_with(|| a.who.name.cmp(&b.who.name)));
            fans.truncate(TOP);
            Sum { ms: self.ms, plays: self.plays, songs: known, artists: heard, top: songs.iter().take(MIX).map(|s| s.0.track(s.1)).collect(), fans, bars }
        }
    }
    let mut all: [Count; 3] = Default::default();
    let mut years: std::collections::BTreeMap<i64, Count> = Default::default();
    let mut since: Option<i64> = None;
    for p in pieces {
        since = Some(since.map_or(p.day, |s| s.min(p.day)));
        // A clock that was wrong for a while must not hide what was heard then.
        let day = p.day.min(today);
        for (n, c) in all.iter_mut().enumerate() {
            if day > today - [7, 30, i64::MAX / 2][n] {
                c.add(&p, if n == 2 { month_of(day) } else { day })
            }
        }
        if let Some(ago) = once::years_back(day, today) {
            years.entry(ago).or_default().add(&p, day)
        }
    }
    let first = since.unwrap_or(today).min(today);
    let days = |from: i64, to: i64| (from..=to).map(|d| (d, d));
    let now = month_of(today);
    let from = month_of(first).min(now - MONTHS.0 + 1).max(now - MONTHS.1 + 1);
    let months = (from..=now).map(|m| (m, days_from_civil(m.div_euclid(12), m.rem_euclid(12) + 1, 1)));
    let [week, month, whole] = all;
    let periods = [week.sum(days(today - 6, today)), month.sum(days(today - 29, today)), whole.sum(months)];
    // The last year in which enough was played.
    let then = years.into_iter().find_map(|(ago, c)| {
        let day = once::back(today, ago);
        let s = c.sum(days(day - once::AROUND, day + once::AROUND));
        once::enough(s.songs).then_some((ago, s))
    });
    Sums { periods, then, since }
}
/// The songs that were played most around this day in an earlier year, and how long that is ago.
pub fn songs_back_then(file: Option<PathBuf>, today: i64) -> Option<(i64, Vec<Track>)> {
    read(file, today).then.map(|(years, s)| (years, s.top))
}
fn read(file: Option<PathBuf>, today: i64) -> Sums {
    sums(pieces(file), today)
}
/// All songs that were played, the last one first. The day that it was added is the one when it was heard first.
pub fn heard(file: Option<PathBuf>) -> Vec<Track> {
    let mut songs: HashMap<String, (u64, Piece)> = HashMap::new();
    for p in pieces(file).filter(|p| p.play && !p.speech) {
        let first = songs.get(&p.uri).map_or(p.at, |s| s.0);
        songs.insert(p.uri.clone(), (first, p));
    }
    let mut all: Vec<_> = songs.into_values().collect();
    all.sort_by_key(|s| std::cmp::Reverse(s.1.at));
    all.into_iter().map(|(first, p)| Track { playcount: None, added_at: session::iso(first * 1000), ..p.track(0) }).collect()
}
/// The lines of the file.
fn pieces(file: Option<PathBuf>) -> impl Iterator<Item = Piece> {
    let lines = file.and_then(|f| std::fs::File::open(f).ok()).map(|f| std::io::BufReader::new(f).split(b'\n'));
    // A line that was cut off by a crash is left out.
    lines.into_iter().flatten().map_while(Result::ok).filter_map(|l| serde_json::from_slice(&l).ok())
}

/// The period of an earlier year, after the others.
pub const THEN: usize = 3;
/// The page while it is open.
#[derive(Default)]
pub struct Board {
    data: Option<Arc<Sums>>,
    coming: Option<mpsc::Receiver<Sums>>,
    /// The lines that are in it.
    lines: u64,
    pub period: usize,
    /// Since when the period is shown.
    at: f64,
}
/// The motion of what is new on the page, and over how long the first and the last of its parts set out.
fn motion() -> (Tuning, f64) {
    match css::skin() {
        Skin::Glass => (Tuning::new(0.55, 0.68), 0.26),
        Skin::Spotify => (Tuning::new(0.26, 1.), 0.1),
        Skin::Apple => (Tuning::new(0.62, 1.), 0.3),
    }
}
/// How far what stands at `part` of 1 has come since the period was opened.
fn arrives(ctx: &mut Context, id: Id, at: f64, part: f32) -> f32 {
    let (tuning, over) = motion();
    let on = ctx.theme.reduce_motion || ctx.time >= at + over * part as f64;
    if !on {
        ctx.request_repaint()
    }
    // It begins anew with each period.
    let begun: f64 = ctx.get(id.with("at"));
    if begun != at {
        ctx.set(id.with("at"), at);
        ctx.set(id, Spring::new(0.))
    }
    ctx.animate_bool(id, on, tuning)
}
/// The time between two lines of the chart, and how many of them are needed for `most`.
fn scale(most: u64) -> (u64, u64) {
    const MINUTE: u64 = 60_000;
    let steps = [1, 2, 5, 10, 15, 20, 30, 60, 120, 180, 240, 360, 480, 720, 1440].into_iter().chain((1..).map(|n| n * 2880));
    let step = steps.map(|m| m * MINUTE).find(|s| most <= 3 * s).unwrap_or(u64::MAX);
    (step, most.div_ceil(step).max(1))
}
fn played(plays: u64) -> String {
    i18n::tn("{count} play", "{count} plays", plays)
}
/// The room for the widest of these numbers, so that the bars next to them begin below each other.
fn widest(ctx: &mut Context, plays: impl Iterator<Item = u64>) -> f32 {
    plays.map(|n| ctx.measure(&played(n), 12.5, Weight::Medium).x).fold(58., f32::max).ceil()
}
fn hours(ms: u64) -> String {
    format!("{}:{:02}", ms / 3_600_000, ms / 60_000 % 60)
}
pub fn iso(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}
/// The day of today where the listener is.
pub fn today() -> String {
    iso(day_of(session::now_ms() / 1000))
}
/// The surface of a part of the page.
fn card(ui: &mut Ui, a: Rect) {
    let (color, round) = match css::skin() {
        Skin::Glass => (Color::white(0.06), 18.),
        Skin::Spotify => (spotify::card_color(), 8.),
        Skin::Apple => (Color::white(0.06), 12.),
    };
    ui.painter().fill(a, round, color)
}
const ROW: f32 = 56.;
const HEAD: f32 = 40.;

impl Desk {
    /// Counts what plays on this computer, also while the window is away.
    pub fn count_listening(&mut self) {
        self.keep_place();
        self.v.meter.follow(&self.local, Instant::now(), session::now_ms() / 1000);
        self.send_plays();
        self.know_songs();
        let open = |r: Option<&Route>| r == Some(&Route::Stats);
        if self.v.stats.data.is_some() && !open(Some(&self.route)) && !open(self.v.prev_route.as_ref()) {
            self.v.stats = Board { period: self.v.stats.period, ..Default::default() }
        }
    }
    /// Reads what was counted, and again when there is more.
    fn look_at_stats(&mut self, ctx: &mut Context) {
        let s = &mut self.v.stats;
        if let Some(coming) = &s.coming {
            match coming.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return ctx.request_repaint_after(Duration::from_millis(30)),
                Err(_) => _ = s.data.get_or_insert_default(),
                Ok(new) => {
                    if s.data.is_none() {
                        s.at = ctx.time
                    }
                    s.data = Some(Arc::new(new))
                }
            }
            s.coming = None
        }
        if s.data.is_none() || s.lines != self.v.meter.lines {
            if s.data.is_none() {
                self.v.meter.write()
            }
            s.lines = self.v.meter.lines;
            let (tx, rx) = mpsc::channel();
            let (file, today) = (self.v.meter.file.clone(), day_of(session::now_ms() / 1000));
            std::thread::spawn(move || tx.send(read(file, today)));
            s.coming = Some(rx);
            ctx.request_repaint_after(Duration::from_millis(15))
        }
    }
    pub fn stats_page(&mut self, ui: &mut Ui) {
        ui.spacing = 0.;
        self.look_at_stats(ui.ctx);
        page_title(ui, tr("Listening stats"));
        ui.space(8.);
        let Some(d) = self.v.stats.data.clone() else {
            let a = row(ui, 260.);
            return sized_spinner(ui, a.center(), 0.8, 11.);
        };
        if d.periods[2].ms == 0 {
            state(ui, Icon::Chart, tr("Nothing played yet"), tr("Songs you play from now on are counted here, and only on this computer."), None);
            return;
        }
        let then = d.then.as_ref().map(|(years, _)| once::title(*years));
        let labels: Vec<&str> = [tr("Last 7 days"), tr("Last 30 days"), tr("All time")].into_iter().chain(then.as_deref()).collect();
        let widest = labels.iter().map(|l| ui.ctx.measure(l, 14., Weight::Semibold).x).fold(0., f32::max);
        let mut period = self.v.stats.period.min(labels.len() - 1);
        if ui.add(Segmented::new(&mut period, &labels).width((labels.len() as f32 * (widest + 32.)).min(ui.available_width()))).changed() {
            (self.v.stats.period, self.v.stats.at) = (period, ui.ctx.time)
        }
        ui.space(16.);
        let at = self.v.stats.at;
        let (s, date) = match &d.then {
            Some((years, s)) if period == THEN => (s, Some(once::back(day_of(session::now_ms() / 1000), *years))),
            _ => (&d.periods[period], (period < 2).then(|| day_of(session::now_ms() / 1000))),
        };

        let w = ui.available_width();
        let a = row(ui, 312.);
        card(ui, a);
        text(ui, sub(a, 20., 16., w - 40., 18.), tr("Time listened"), 13., Weight::Medium, MUTED);
        let minutes = ui.ctx.animate(Id::new("stats-time"), (s.ms / 60_000) as f32, Tuning::new(0.5, 1.)).round().max(0.);
        text(ui, sub(a, 20., 36., w - 40., 40.), &i18n::format_duration_long(minutes as u64 * 60_000), 32., Weight::Bold, WHITE);
        self.stats_chart(ui, sub(a, 20., 88., w - 40., 208.), s, period == 2, at);

        ui.space(12.);
        let a = row(ui, 78.);
        let cell = (w - 24.) / 3.;
        for (n, (label, value)) in [(tr("Plays"), s.plays), (tr("Songs"), s.songs as u64), (tr("Artists"), s.artists as u64)].into_iter().enumerate() {
            let b = sub(a, n as f32 * (cell + 12.), 0., cell, 78.);
            card(ui, b);
            text_snug(ui, sub(b, 20., 14., cell - 32., 18.), label, 13., Weight::Medium, MUTED);
            let shown = ui.ctx.animate(Id::new(("stats-number", n)), value as f32, Tuning::new(0.5, 1.)).round().max(0.);
            text(ui, sub(b, 20., 34., cell - 32., 30.), &i18n::format_count(shown as u64), 24., Weight::Bold, WHITE)
        }

        if !s.top.is_empty() {
            ui.space(26.);
            // Next to each other where both have room.
            let beside = w >= 780.;
            let column = if beside { (w - 28.) * 0.5 } else { w };
            let tall = |n: usize| HEAD + n as f32 * ROW;
            let (songs, fans) = (tall(s.top.len().min(TOP)), tall(s.fans.len()));
            let a = row(ui, if beside { songs.max(fans) } else { songs + 22. + fans });
            self.top_songs(ui, sub(a, 0., 0., column, songs), &s.top[..s.top.len().min(TOP)], at);
            self.top_song_buttons(ui, sub(a, 0., 0., column, 32.), &s.top, date.map(|d| pages::day(&iso(d), true)));
            let b = if beside { sub(a, column + 28., 0., column, fans) } else { sub(a, 0., songs + 22., column, fans) };
            self.top_artists(ui, b, &s.fans, at)
        }

        ui.space(20.);
        let a = row(ui, 36.);
        let label = tr("Clear");
        let size = button_width(ui, label, 14., 51., 96.);
        if let Some(day) = d.since {
            let since = tf("Counted on this computer since {date}", &[("date", &pages::day(&iso(day), true))]);
            text_snug(ui, sub(a, 0., 0., w - size - 16., 36.), &since, 13., Weight::Regular, MUTED)
        }
        if pill(ui, "clear-stats", sub(a, w - size, 0., size, 36.), label, Some(Icon::Trash), false) {
            self.popup(ui.ctx, Menu::ClearStats)
        }
        ui.space(12.)
    }
    /// The time of each day or month as a bar. The one that is pointed at says what it stands for.
    fn stats_chart(&mut self, ui: &mut Ui, a: Rect, s: &Sum, months: bool, at: f64) {
        const LOW: f32 = 24.;
        const SIDE: f32 = 46.;
        let (step, lines) = scale(s.bars.iter().map(|b| b.1).max().unwrap_or(0));
        let plot = sub(a, 0., 8., a.width() - SIDE, a.height() - 8. - LOW);
        for n in 0..=lines {
            let y = (plot.bottom() - plot.height() * n as f32 / lines as f32).round();
            ui.painter().fill(rect(plot.left(), y, plot.width(), 1.), 0., Color::white(if n == 0 { 0.16 } else { 0.07 }));
            if n > 0 {
                right(ui, rect(plot.right(), y - 9., SIDE, 18.), &hours(n * step), 11.5, Weight::Regular, MUTED)
            }
        }
        let count = s.bars.len();
        let slot = plot.width() / count as f32;
        let wide = (slot * 0.62).clamp(3., 38.).round();
        let field = Rect { min: vec2(plot.left(), a.top()), max: plot.max };
        let pointed = ui.ctx.input.pointer.filter(|_| ui.ctx.dragged_id().is_none() && self.over(ui, field));
        let on = pointed.map(|p| (((p.x - plot.left()) / slot) as usize).min(count - 1));
        let dim = ui.ctx.animate_bool(Id::new("stats-dim"), on.is_some(), Tuning::SNAP).clamp(0., 1.);
        let accent = accent_color();
        let clip = ui.clip;
        // Their lower ends are straight, on the line.
        ui.clip = clip.intersect(Rect { min: vec2(plot.left(), a.top() - 12.), max: vec2(plot.right(), plot.bottom().round()) });
        let mut tops = Vec::with_capacity(count);
        for (n, (_, ms)) in s.bars.iter().enumerate() {
            let id = Id::new(("stats-bar", n));
            let part = n as f32 / count.max(2) as f32;
            let grown = arrives(ui.ctx, id, at, part);
            let share = ui.ctx.animate(id.with("share"), *ms as f32 / (step * lines) as f32, Tuning::SMOOTH);
            let lit = ui.ctx.animate_bool(id.with("lit"), on == Some(n), Tuning::SNAP).clamp(0., 1.);
            let high = if *ms > 0 { (plot.height() * share * grown).max(3. * grown.min(1.)) } else { 0. };
            let b = rect((plot.left() + slot * (n as f32 + 0.5) - wide * 0.5).round(), plot.bottom() - high, wide, high + 8.);
            if high > 0.3 {
                ui.painter().fill(b, (wide * 0.3).min(5.), accent.fade(lerp(1., lerp(0.42, 1., lit), dim)))
            }
            tops.push(b.top())
        }
        ui.clip = clip;
        let label = |day: i64| {
            let (y, m, d) = civil_from_days(day);
            if months { format!("{y}-{m:02}") } else { i18n::format_date(None, m as usize, d as usize) }
        };
        // The day of today, which is in the middle where the days around it are shown.
        let own = if self.v.stats.period == THEN && !months { count - once::AROUND as usize } else { count };
        // As many as have room, and always the last one.
        let every = ((ui.ctx.measure(&label(s.bars[0].0), 11.5, Weight::Medium).x + 14.) / slot).ceil().max(1.) as usize;
        for (n, (day, _)) in s.bars.iter().enumerate().filter(|(n, _)| (count - 1 - n) % every == 0) {
            let x = plot.left() + slot * (n as f32 + 0.5);
            center(ui, rect(x - 32., plot.bottom() + 6., 64., 18.), &label(*day), 11.5, Weight::Medium, if n + 1 == own { WHITE } else { MUTED })
        }
        self.stats_bubble(ui.ctx, on.map(|n| {
            let (day, ms) = s.bars[n];
            let when = if months { label(day) } else { pages::day(&iso(day), false) };
            (vec2(plot.left() + slot * (n as f32 + 0.5), tops[n]), format!("{when} · {}", i18n::format_duration_long(ms)))
        }))
    }
    /// What the bar says that is pointed at, above it. It goes on to the next one with the pointer.
    fn stats_bubble(&mut self, ctx: &mut Context, says: Option<(Vec2, String)>) {
        let id = Id::new("stats-bubble");
        let t = ctx.animate_bool(id, says.is_some(), if css::skin() == Skin::Glass { Tuning::new(0.3, 0.72) } else { Tuning::SNAP });
        if let Some((at, words)) = says {
            if t < 0.05 {
                ctx.set(id.with("x"), Spring::new(at.x));
                ctx.set(id.with("y"), Spring::new(at.y))
            }
            ctx.set(id.with("says"), (at, std::rc::Rc::new(words)))
        }
        if t < 0.01 {
            return;
        }
        let Some((to, words)) = ctx.try_get::<(Vec2, std::rc::Rc<String>)>(id.with("says")) else { return };
        let at = vec2(ctx.animate(id.with("x"), to.x, Tuning::SNAP), ctx.animate(id.with("y"), to.y, Tuning::SNAP));
        let l = ctx.text.layout(&words, &TextStyle::new(12.5).weight(Weight::Semibold));
        let size = l.size + vec2(24., 14.);
        let r = Rect::from_center_size(at - vec2(0., 10. + size.y * 0.5), size).clamp_inside(ctx.screen.shrink(6.));
        let grows = if css::skin() == Skin::Glass { lerp(0.86, 1., t) } else { 1. };
        let r = r.scale_from_center(grows, grows);
        let seen = t.clamp(0., 1.);
        let layer = ctx.layer(id, Order::Tooltip);
        if css::spotify() {
            let mut p = ctx.painter(layer, Rect::EVERYTHING);
            p.shadow(r, 6., 12., Color::black(0.4 * seen));
            p.fill(r, 6., spotify::card_color().lerp(WHITE, 0.1).fade(seen));
            return p.text_centered(r, &l, text_color().fade(seen), 1.);
        }
        let mut g = Glass::new(r, Corner::Capsule, ctx.theme.thick).presence(seen);
        let a = ctx.prepare_glass(id, &mut g, false);
        let mut p = ctx.painter(layer, Rect::EVERYTHING);
        p.glass(&g);
        p.text_centered(r, &l, a.surface().text_color().fade(seen), 1.)
    }
    fn top_songs(&mut self, ui: &mut Ui, a: Rect, songs: &[Track], at: f64) {
        self.stats_head(ui, a, tr("Top songs"));
        let most = songs.first().and_then(|t| t.playcount).unwrap_or(1).max(1);
        let size = widest(ui.ctx, songs.iter().filter_map(|t| t.playcount));
        let list = Rows { name: tr("Listening stats"), uri: "", tracks: songs, order: None, own: None, limit: TOP, art: true };
        for (n, t) in songs.iter().enumerate() {
            let id = ui.make_id(("stats-song", &t.uri));
            let plays = t.playcount.unwrap_or(0);
            let (b, whole) = self.stats_row(ui, "songs", a, n, at);
            self.v.right_targets.push((b, Menu::track(t.clone(), None)));
            let (r, _) = hit(ui, id, b, item_title(&t.uri, &t.title));
            let carried = self.carry_song(ui, &r, &list, n, 42.);
            let inside = ui.ctx.dragged_id().is_none() && (r.hovered || self.over(ui, b));
            let (tasted, there) = self.taste_row(ui, id, &t.uri, b, 10.);
            ui.opacity *= there;
            let (room, h) = self.stats_line(ui, id, b, n, (plays, most, size), (inside, true), at);
            let on = self.current(&t.uri);
            let index = sub(b, 0., 0., 42., b.height());
            if h > 0.01 {
                ui.painter().icon(index.center(), 15., if on && self.audio.is_on() { Icon::Pause } else { Icon::Play }, WHITE.fade(h))
            }
            self.cover(ui, sub(b, 44., 8., 40., 40.).expand(3. * tasted), &t.art, false, Icon::Music);
            text(ui, sub(b, 96., 8., room - 96., 21.), item_title(&t.uri, &t.title), 14.5, Weight::Semibold, if on { accent_color() } else { WHITE });
            let on_artist = self.artist_line(ui, id.with("by"), sub(b, 96., 29., room - 96., 18.), t, 12.5);
            if r.secondary_clicked && !on_artist {
                self.popup(ui.ctx, Menu::track(t.clone(), None))
            } else if r.clicked() && !carried {
                self.play_index(list.name, "", songs, n, ui.ctx.time)
            }
            ui.opacity = whole
        }
    }
    fn top_artists(&mut self, ui: &mut Ui, a: Rect, fans: &[Fan], at: f64) {
        self.stats_head(ui, a, tr("Top artists"));
        let most = fans.first().map_or(1, |f| f.plays).max(1);
        let size = widest(ui.ctx, fans.iter().map(|f| f.plays));
        for (n, f) in fans.iter().enumerate() {
            let id = ui.make_id(("stats-artist", &f.who.uri, &f.who.name));
            let (b, whole) = self.stats_row(ui, "artists", a, n, at);
            let menu = || Menu::artist(f.who.clone());
            let known = !f.who.uri.is_empty();
            if known {
                self.v.right_targets.push((b, menu()))
            }
            let (r, _) = hit(ui, id, b, &f.who.name);
            let (room, _) = self.stats_line(ui, id, b, n, (f.plays, most, size), (r.hovered, false), at);
            let art = self.library().iter().find(|i| i.uri == f.who.uri && known).map(|i| i.art.clone()).unwrap_or_default();
            self.cover(ui, sub(b, 44., 8., 40., 40.), &art, true, Icon::User);
            text(ui, sub(b, 96., 8., room - 96., 21.), &f.who.name, 14.5, Weight::Semibold, WHITE);
            text(ui, sub(b, 96., 29., room - 96., 18.), &i18n::format_duration_long(f.ms), 12.5, Weight::Regular, MUTED);
            if known && r.secondary_clicked {
                self.popup(ui.ctx, menu())
            } else if known && r.clicked() {
                self.open(ui.ctx, &f.who.uri)
            }
            ui.opacity = whole
        }
    }
    fn stats_head(&mut self, ui: &mut Ui, a: Rect, s: &str) {
        let b = sub(a, 0., 0., a.width(), 32.);
        mark_heading(ui, b, s);
        text(ui, b, s, section_size(), Weight::Bold, WHITE)
    }
    /// Where the row `n` of a list is on its way in. Returns the opacity that was there before too.
    fn stats_row(&mut self, ui: &mut Ui, list: &str, a: Rect, n: usize, at: f64) -> (Rect, f32) {
        let t = arrives(ui.ctx, ui.make_id(("stats-row", list, n)), at, n as f32 / TOP as f32);
        let from = match css::skin() {
            Skin::Glass => 22.,
            Skin::Spotify => 0.,
            Skin::Apple => 12.,
        };
        let whole = ui.opacity;
        ui.opacity = whole * smoothstep(0., 0.9, t);
        (sub(a, 0., HEAD + n as f32 * ROW + (1. - t) * from, a.width(), ROW), whole)
    }
    /// What every row has: its light below the pointer, its number, and how often it was played next to the others.
    /// A song has a symbol in place of its number then. Returns where the room for its name ends, and how much of the
    /// light is there.
    fn stats_line(&mut self, ui: &mut Ui, id: Id, b: Rect, n: usize, (plays, most, size): (u64, u64, f32), (inside, song): (bool, bool), at: f64) -> (f32, f32) {
        let h = ui.ctx.animate_bool(id.with("inside"), inside, Tuning::SNAP).clamp(0., 1.);
        let round = match css::skin() {
            Skin::Glass => 14.,
            Skin::Spotify => 4.,
            Skin::Apple => 8.,
        };
        ui.painter().fill(b.shrink2(vec2(0., 1.)), round, Color::white(0.075 * h));
        let hidden = if song { h } else { 0. };
        center(ui, sub(b, 0., 0., 42., b.height()), &(n + 1).to_string(), 13.5, Weight::Semibold, muted_color().fade(1. - hidden));
        right(ui, sub(b, b.width() - size - 12., 0., size, b.height()), &played(plays), 12.5, Weight::Medium, MUTED);
        let bar = if b.width() >= 380. { (b.width() * 0.2).min(120.) } else { 0. };
        let x = b.width() - size - 24. - bar;
        if bar > 0. {
            let c = sub(b, x, b.height() * 0.5 - 2.5, bar, 5.);
            let share = arrives(ui.ctx, id.with("share"), at, n as f32 / TOP as f32).max(0.) * plays as f32 / most as f32;
            ui.painter().fill(c, Corner::Capsule, Color::white(0.08));
            ui.painter().fill(sub(c, 0., 0., (bar * share).clamp(5., bar), 5.), Corner::Capsule, accent_color())
        }
        (x - 14., h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(uri: &str, by: &str, day: i64, ms: u64, play: bool) -> Piece {
        Piece { day, ms, play, uri: uri.into(), title: uri.into(), by: vec![(format!("artist:{by}"), by.into())], len: 200_000, ..Default::default() }
    }

    #[test]
    fn what_was_heard_is_a_list_of_songs() {
        let file = std::env::temp_dir().join(format!("rustify-heard-{}.jsonl", std::process::id()));
        let at = |at: u64, p: Piece| serde_json::to_string(&Piece { at, ..p }).unwrap();
        let lines = [
            at(100, song("a", "x", 0, 9, true)),
            at(200, song("b", "x", 0, 9, true)),
            at(300, song("c", "x", 0, 9, false)),
            at(400, Piece { speech: true, ..song("d", "x", 0, 9, true) }),
            at(500, song("a", "x", 0, 9, true)),
        ];
        std::fs::write(&file, lines.join("\n")).unwrap();
        let all = heard(Some(file.clone()));
        _ = std::fs::remove_file(file);
        assert_eq!(all.iter().map(|t| t.uri.as_str()).collect::<Vec<_>>(), ["a", "b"], "the last one first, each once");
        assert_eq!(parse_iso_seconds(&all[0].added_at), Some(100), "when it was heard first");
        assert!(heard(None).is_empty())
    }
    #[test]
    fn a_song_counts_once_it_was_heard_for_a_while() {
        let dir = std::env::temp_dir().join(format!("rustify-stats-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        let mut m = Meter { file: Some(dir.join("listening.jsonl")), ..Default::default() };
        let start = Instant::now();
        let mut a = PlayerState { now_playing: Some(Piece { uri: "a".into(), title: "A".into(), len: 180_000, ..Default::default() }.track(0)), playing: true, playback_generation: 1, ..Default::default() };
        let mut now = 0;
        let mut plays = |m: &mut Meter, a: &PlayerState, seconds: u64| {
            for _ in 0..seconds * 4 {
                m.follow(a, start + Duration::from_millis(now), 1_800_000_000 + now / 1000);
                now += 250
            }
        };
        // Long enough, with a pause that does not count.
        plays(&mut m, &a, 20);
        a.paused = true;
        plays(&mut m, &a, 40);
        a.paused = false;
        plays(&mut m, &a, 20);
        let told = m.counted.take().expect("told as soon as it counts");
        assert!(told.uri == "a" && (1_800_000_000..1_800_000_080).contains(&told.at), "at {}", told.at);
        // It waits while another song is only listened to.
        a.held = true;
        plays(&mut m, &a, 90);
        a.held = false;
        // Skipped soon, and the next one at once.
        a.now_playing = Some(Piece { uri: "b".into(), title: "B".into(), len: 180_000, ..Default::default() }.track(0));
        a.playback_generation = 2;
        plays(&mut m, &a, 10);
        a.now_playing = Some(Piece { uri: "c".into(), title: "C".into(), len: 180_000, ..Default::default() }.track(0));
        a.playback_generation = 3;
        plays(&mut m, &a, 1);
        assert!(m.counted.is_none());
        // The same song again.
        a.now_playing = Some(Piece { uri: "a".into(), title: "A".into(), len: 180_000, ..Default::default() }.track(0));
        for generation in [4, 5] {
            a.playback_generation = generation;
            plays(&mut m, &a, 35)
        }
        a.now_playing = None;
        plays(&mut m, &a, 1);
        let day = day_of(1_800_000_000);
        let all = read(m.file.clone(), day).periods[0].clone();
        assert_eq!((all.plays, all.songs), (3, 1), "a three times, b and c not");
        assert_eq!(all.top[0].playcount, Some(3));
        let close = |ms: u64, seconds: u64| ms.abs_diff(seconds * 1000) < 2_000;
        assert!(close(all.ms, 40 + 10 + 70), "{} ms", all.ms);
        assert_eq!(all.bars.last().map(|b| b.0), Some(day));
        // A covered window looks only when the song changes, and a sleeping computer plays nothing.
        let mut look = |uri: &str, generation: u64, position_ms: u64, second: u64| {
            a.now_playing = Some(Piece { uri: uri.into(), title: uri.into(), len: 180_000, ..Default::default() }.track(0));
            (a.playback_generation, a.position_ms) = (generation, position_ms);
            m.follow(&a, start + Duration::from_secs(second), 1_800_000_000 + second);
            m.run.as_ref().map(|r| r.heard.as_secs())
        };
        assert_eq!(look("d", 6, 0, 1000), Some(0));
        assert_eq!(look("e", 7, 1_000, 1181), Some(1));
        assert_eq!(look("e", 7, 61_000, 9000), Some(61), "a minute of it, and then the computer slept");
        assert_eq!(look("e", 8, 62_000, 9001), Some(62), "another output");
        assert_eq!(look("e", 9, 20_000, 9139), Some(20), "from its beginning again");
        look("f", 10, 0, 9140);
        let all = read(m.file.clone(), day).periods[0].clone();
        assert_eq!((all.plays, all.songs), (3 + 2, 3), "d and e once each, and the second e was too short");
        assert!(close(all.ms, 120 + 180 + 180 + 21), "{} ms", all.ms);
        assert!(m.clear() && read(m.file.clone(), day).periods[2].ms == 0, "all of it is gone");
        _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn half_of_a_song_or_four_minutes_of_it_are_passed_on() {
        let dir = std::env::temp_dir().join(format!("rustify-far-{}", std::process::id()));
        let mut m = Meter { file: Some(dir.join("listening.jsonl")), ..Default::default() };
        let (start, first) = (Instant::now(), 1_800_000_000);
        let mut second = 0;
        let mut plays = |uri: &str, minutes: f64, speech: bool, on: u64, seconds: u64| {
            let song = Piece { uri: uri.into(), title: uri.into(), len: (minutes * 60_000.) as u64, ..Default::default() }.track(0);
            let song = Track { uri: if speech { format!("spotify:episode:{uri}") } else { song.uri.clone() }, ..song };
            let a = PlayerState { now_playing: Some(song), playing: true, paused: on == 0, playback_generation: uri.len() as u64, ..Default::default() };
            for _ in 0..seconds {
                m.follow(&a, start + Duration::from_secs(second), first + second);
                second += 1
            }
            (m.begun.take().map(|p| (p.uri, p.at - first)), m.through.take().map(|p| (p.uri, p.at - first)))
        };
        let some = |uri: &str, at| Some((uri.to_owned(), at));
        assert_eq!(plays("a", 4., false, 1, 100), (some("a", 0), None));
        // The time is that of its start, also when it was paused for long.
        assert_eq!(plays("a", 4., false, 0, 1000), (None, None));
        assert_eq!(plays("a", 4., false, 1, 30), (None, some("a", 0)));
        assert_eq!(plays("a", 4., false, 1, 100), (None, None), "once");
        assert_eq!(plays("bb", 30., false, 1, 230), (some("bb", 1230), None));
        assert_eq!(plays("bb", 30., false, 1, 20), (None, some("bb", 1230)), "four minutes of a long one");
        assert_eq!(plays("ccc", 0.5, false, 1, 28), (some("ccc", 1480), None), "too short");
        assert_eq!(plays("dddd", 3., false, 1, 2), (None, None), "skipped at once");
        assert_eq!(plays("eeeee", 3., true, 1, 170), (None, None), "a podcast");
        _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn what_is_heard_once_more_after_a_pause_does_not_count_twice() {
        let mut m = Meter { file: Some(std::env::temp_dir().join("rustify-never-written.jsonl")), ..Default::default() };
        let start = Instant::now();
        let mut a = PlayerState { now_playing: Some(Piece { uri: "a".into(), len: 180_000, ..Default::default() }.track(0)), playing: true, playback_generation: 1, position_ms: 60_000, ..Default::default() };
        let mut look = |a: &PlayerState, ms: u64| {
            m.follow(a, start + Duration::from_millis(ms), 1_800_000_000);
            m.run.as_ref().unwrap().heard.as_millis()
        };
        look(&a, 0);
        a.position_ms = 61_000;
        assert_eq!(look(&a, 1000), 1000);
        a.paused = true;
        look(&a, 1100);
        a.paused = false;
        a.position_ms = 58_000;
        a.again = Some(rustify_player::Again { from_ms: 58_000, until_ms: 61_000 });
        assert_eq!(look(&a, 60_000), 1100);
        for (position, heard) in [(59_000, 1100), (60_900, 1100), (62_000, 2100), (63_000, 3100)] {
            a.position_ms = position;
            assert_eq!(look(&a, position + 2_000), heard, "at {position}")
        }
    }
    #[test]
    fn what_was_heard_is_added_up_by_day_and_month() {
        let today = days_from_civil(2026, 3, 10);
        let mut speech = song("episode", "host", today, 600_000, false);
        speech.speech = true;
        let all = [
            song("a", "x", today, 100_000, true),
            song("a", "x", today, 50_000, false),
            song("b", "y", today - 6, 100_000, true),
            song("b", "y", today - 7, 100_000, true),
            song("c", "x", today - 29, 100_000, true),
            song("c", "x", today - 200, 100_000, true),
            // Its day has not come yet.
            song("a", "x", today + 40, 10_000, false),
            speech,
        ];
        let d = sums(all.into_iter(), today);
        let [week, month, whole] = &d.periods;
        assert_eq!((week.plays, week.songs, week.artists, week.ms), (2, 2, 2, 860_000));
        assert_eq!((week.bars.len(), week.bars[6], week.bars[0]), (7, (today, 760_000), (today - 6, 100_000)));
        assert_eq!((month.plays, month.bars.len(), month.bars[0].1), (4, 30, 100_000));
        assert_eq!(month.top.iter().map(|t| t.uri.as_str()).collect::<Vec<_>>(), ["b", "a", "c"], "by plays, then by time");
        assert_eq!((whole.plays, whole.songs, d.since), (5, 3, Some(today - 200)));
        assert_eq!(whole.bars.len(), 8, "August to March");
        assert_eq!(whole.bars[0], (days_from_civil(2025, 8, 1), 100_000));
        assert_eq!(whole.fans[0].who.name, "x");
        assert!(whole.fans.iter().all(|f| f.who.name != "host"));
        assert_eq!(sums(std::iter::empty(), today).periods[2].bars.len(), 6);
    }
    #[test]
    fn the_days_around_this_one_come_back_in_a_later_year() {
        let today = days_from_civil(2026, 3, 10);
        let around = |year: i64, songs: usize| {
            let day = days_from_civil(year, 3, 10);
            (0..songs).map(move |n| song(&format!("{year}-{n}"), "x", day - 3 + n as i64 % 7, 100_000 + n as u64, true))
        };
        // Two songs of last year are too few.
        let d = sums(around(2025, 2).chain(around(2024, 9)).chain(around(2020, 9)).chain(around(2026, 9)), today);
        let (years, s) = d.then.expect("a year with enough songs");
        assert_eq!((years, s.plays, s.bars.len(), s.bars[3].0), (2, 9, 7, days_from_civil(2024, 3, 10)));
        assert_eq!(s.top[0].uri, "2024-8");
        assert!(sums(around(2025, 4), today).then.is_none());
        let many = sums((0..80).map(|n| song(&format!("{n:02}"), "x", today, 100_000, true)), today);
        assert_eq!((many.periods[0].songs, many.periods[0].top.len()), (80, MIX));
    }
    #[test]
    fn the_lines_of_the_chart_are_at_round_times() {
        let minutes = |m: u64| scale(m * 60_000);
        assert_eq!(scale(0), (60_000, 1));
        assert_eq!(minutes(29), (600_000, 3));
        assert_eq!(minutes(61), (30 * 60_000, 3));
        assert_eq!(minutes(200), (120 * 60_000, 2));
        assert_eq!(minutes(60 * 24 * 20), (8 * 24 * 3_600_000, 3), "twenty days");
        assert_eq!((hours(90 * 60_000), hours(36 * 3_600_000)), ("1:30".into(), "36:00".into()));
    }
    #[test]
    fn a_line_from_the_file_can_miss_what_came_later() {
        let p: Piece = serde_json::from_str(r#"{"at":5,"day":1,"ms":3000,"uri":"a","title":"A"}"#).unwrap();
        assert!(p.uri == "a" && !p.play && p.by.is_empty());
        assert!(zone(1_800_000_000).abs() <= 14 * 3600);
    }
}
