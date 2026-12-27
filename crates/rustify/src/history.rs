//! What Spotify wrote down of the listener's plays, long before this app counted any. Spotify sends that on request: a
//! ZIP file, or the JSON files that are in it. The listener picks them, and what is needed of them goes into a file
//! next to the one with the listening stats. It has each song once, and a short line for each play.
use super::*;
use flate2::read::DeflateDecoder;
use rustify_core::songs::{Song as Said, SONG_BATCH};
use serde::{Deserialize, Serialize};
use stats::Piece;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Larger files are no lists of plays. Spotify begins a new one after some twelve megabytes.
const MOST: u64 = 128 << 20;
/// From here on Spotify counts a play, and this is how long somebody listens at least who does not only look for a song.
const PLAYED: u64 = 30_000;
const LEAST: u64 = 2_000;
/// The clocks of Spotify and of this computer differ a little, and some files only know the minute.
const SLACK: u64 = 90;
/// Spotify had its first listeners in 2006.
const FIRST: u64 = 1_136_073_600;

/// Where the plays are kept that belong to the file with the listening stats.
pub fn beside(stats: &Path) -> PathBuf {
    stats.with_extension("spotify.jsonl")
}
/// How they were before the last files were added.
fn before(stats: &Path) -> PathBuf {
    stats.with_extension("spotify.before")
}

/// An entry of these files, in both of the forms that Spotify has for them. All else that is in them, such as addresses
/// and devices, is not even read.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Entry {
    ts: Option<String>,
    ms_played: Option<i64>,
    master_metadata_track_name: Option<String>,
    master_metadata_album_artist_name: Option<String>,
    master_metadata_album_album_name: Option<String>,
    spotify_track_uri: Option<String>,
    episode_name: Option<String>,
    episode_show_name: Option<String>,
    spotify_episode_uri: Option<String>,
    audiobook_title: Option<String>,
    audiobook_chapter_uri: Option<String>,
    audiobook_chapter_title: Option<String>,
    reason_end: Option<String>,
    #[serde(rename = "endTime")]
    end_time: Option<String>,
    #[serde(rename = "artistName")]
    artist_name: Option<String>,
    #[serde(rename = "trackName")]
    track_name: Option<String>,
    #[serde(rename = "podcastName")]
    podcast_name: Option<String>,
    #[serde(rename = "episodeName")]
    short_episode_name: Option<String>,
    #[serde(rename = "msPlayed")]
    short_ms: Option<i64>,
}
impl Entry {
    /// The song without a time, and its play. Nothing if it was not heard, or for what is neither song nor speech.
    fn read(self, now: u64) -> Option<(Song, Play)> {
        let ms = self.ms_played.or(self.short_ms).and_then(|ms| u64::try_from(ms).ok()).filter(|ms| (LEAST..=24 * 3_600_000).contains(ms))?;
        let end = match (&self.ts, &self.end_time) {
            (Some(ts), _) => parse_iso_seconds(ts)?,
            // "2023-01-01 12:34", which is the minute it ended in.
            (_, Some(end)) => parse_iso_seconds(&format!("{}:00Z", end.trim().replace(' ', "T")))?,
            _ => return None,
        };
        let end = u64::try_from(end).ok().filter(|end| (FIRST..=now + 86_400).contains(end))?;
        let some = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let whole = self.reason_end.as_deref() == Some("trackdone");
        let title = some(self.master_metadata_track_name).or(some(self.track_name));
        let song = if let Some(title) = title {
            let by = some(self.master_metadata_album_artist_name).or(some(self.artist_name)).unwrap_or_default();
            Song { uri: some(self.spotify_track_uri).unwrap_or_default(), title, by, album: some(self.master_metadata_album_album_name).unwrap_or_default(), ..Default::default() }
        } else if let Some(title) = some(self.episode_name).or(some(self.short_episode_name)) {
            let by = some(self.episode_show_name).or(some(self.podcast_name)).unwrap_or_default();
            Song { uri: some(self.spotify_episode_uri).unwrap_or_default(), title, by, speech: true, ..Default::default() }
        } else {
            let title = some(self.audiobook_chapter_title).or(some(self.audiobook_title.clone()))?;
            Song { uri: some(self.audiobook_chapter_uri).unwrap_or_default(), title, by: some(self.audiobook_title).unwrap_or_default(), speech: true, ..Default::default() }
        };
        let play = !song.speech && (ms >= PLAYED || whole);
        // How long the song is, from one that ended by itself.
        let song = Song { len: if whole { ms } else { 0 }, ..song };
        Some((song, Play { song: 0, at: end - (ms / 1000).min(end), ms: ms as u32, play }))
    }
}

/// A song, an episode or a chapter of these files. The short ones have no address for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Song {
    #[serde(skip_serializing_if = "String::is_empty")]
    uri: String,
    title: String,
    by: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    album: String,
    len: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    speech: bool,
    /// What Spotify was asked for later: all artists and the album with their addresses, and the cover.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    asked: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    artists: Vec<(String, String)>,
    #[serde(skip_serializing_if = "String::is_empty")]
    record: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    art: String,
}
impl Song {
    fn names(&self) -> (String, String) {
        names(&self.title, &self.by)
    }
}
/// What tells a song without an address from others.
fn names(title: &str, by: &str) -> (String, String) {
    (title.trim().to_lowercase(), by.trim().to_lowercase())
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Play {
    song: u32,
    /// When it began, in seconds since 1970.
    at: u64,
    ms: u32,
    play: bool,
}
impl Play {
    fn end(&self) -> u64 {
        self.at + self.ms as u64 / 1000
    }
}

/// All plays that Spotify told of.
#[derive(Default)]
pub struct Past {
    songs: Vec<Song>,
    plays: Vec<Play>,
}
/// A line is a song, or a play of one of the songs above it.
#[derive(Deserialize)]
#[serde(untagged)]
enum Line {
    Play(u32, u64, u32, u8),
    Song(Song),
}
impl Past {
    pub fn load(stats: &Path) -> Self {
        let mut all = Self::default();
        let Ok(file) = std::fs::File::open(beside(stats)) else { return all };
        for line in std::io::BufReader::new(file).split(b'\n').map_while(Result::ok) {
            match serde_json::from_slice(&line) {
                Ok(Line::Song(song)) => all.songs.push(song),
                Ok(Line::Play(song, at, ms, play)) if (song as usize) < all.songs.len() => all.plays.push(Play { song, at, ms, play: play > 0 }),
                _ => {}
            }
        }
        all
    }
    fn save(&self, stats: &Path) -> std::io::Result<()> {
        let at = beside(stats);
        let new = at.with_extension("new");
        let mut out = std::io::BufWriter::new(std::fs::File::create(&new)?);
        for s in &self.songs {
            serde_json::to_writer(&mut out, s)?;
            out.write_all(b"\n")?
        }
        for p in &self.plays {
            writeln!(out, "[{},{},{},{}]", p.song, p.at, p.ms, p.play as u8)?
        }
        out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(new, at)
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.plays.len()
    }
    /// Adds the plays of a file, and returns how many were not there yet.
    fn add(&mut self, new: Vec<(Song, Play)>, at: &mut Places) -> usize {
        let mut count = 0;
        for (song, mut play) in new {
            let names = song.names();
            // The same play can be in the file for one year and in the one for all years, and the first of them has
            // neither an address nor the second in which it ended.
            let same = |p: &Play| p.end().abs_diff(play.end()) <= 60;
            if let Some(n) = at.plays.get(&(names.0.clone(), play.ms)).and_then(|all| all.iter().copied().find(|n| same(&self.plays[*n]))) {
                let old = &self.songs[self.plays[n].song as usize];
                if old.uri.is_empty() && !song.uri.is_empty() {
                    self.plays[n] = Play { song: self.place(song, names, at), ..play }
                }
                continue;
            }
            play.song = self.place(song, names.clone(), at);
            at.plays.entry((names.0, play.ms)).or_default().push(self.plays.len());
            self.plays.push(play);
            count += 1
        }
        count
    }
    /// The number of a song, which is a new one if it was not there.
    fn place(&mut self, song: Song, names: (String, String), at: &mut Places) -> u32 {
        let key = if song.uri.is_empty() { names } else { (song.uri.clone(), String::new()) };
        let n = *at.songs.entry(key).or_insert(self.songs.len());
        match self.songs.get_mut(n) {
            // What Spotify said itself is right.
            Some(old) if old.asked => {}
            Some(old) => old.len = old.len.max(song.len),
            None => self.songs.push(song),
        }
        n as u32
    }
    /// Lets go of songs that no play is left of, and puts the plays in the order of their time.
    fn tidy(&mut self) {
        self.plays.sort_by_key(|p| p.at);
        let mut to = vec![u32::MAX; self.songs.len()];
        let mut songs = Vec::new();
        for p in &mut self.plays {
            let n = &mut to[p.song as usize];
            if *n == u32::MAX {
                *n = songs.len() as u32;
                songs.push(std::mem::take(&mut self.songs[p.song as usize]))
            }
            p.song = *n
        }
        self.songs = songs
    }
}
/// Where songs and plays are while more of them come.
#[derive(Default)]
struct Places {
    songs: HashMap<(String, String), usize>,
    plays: HashMap<(String, u32), Vec<usize>>,
}
impl Places {
    fn of(all: &Past) -> Self {
        let mut at = Self::default();
        for (n, s) in all.songs.iter().enumerate() {
            let key = if s.uri.is_empty() { s.names() } else { (s.uri.clone(), String::new()) };
            at.songs.insert(key, n);
        }
        for (n, p) in all.plays.iter().enumerate() {
            at.plays.entry((all.songs[p.song as usize].names().0, p.ms)).or_default().push(n)
        }
        at
    }
}

/// The file that a ZIP file begins or ends with, as far as it matters here.
struct Zipped {
    name: String,
    deflated: bool,
    packed: u64,
    at: u64,
}
/// The JSON files in a ZIP file. Nothing if it is none.
fn zipped(file: &mut std::fs::File) -> Option<Vec<Zipped>> {
    let two = |b: &[u8], at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize);
    let four = |b: &[u8], at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as u64);
    let eight = |b: &[u8], at: usize| Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?));
    let size = file.metadata().ok()?.len();
    // Its table of contents is at the end, before a remark that can have any length.
    let from = size.saturating_sub(22 + 65_535);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut end = Vec::new();
    file.take(22 + 65_535).read_to_end(&mut end).ok()?;
    let last = end.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let (length, at) = (four(&end, last + 12)?, four(&end, last + 16)?);
    if length > MOST || at + length > size {
        return None;
    }
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut table = Vec::new();
    file.take(length).read_to_end(&mut table).ok()?;
    let (mut all, mut at) = (Vec::new(), 0);
    while table.get(at..at + 4) == Some(b"PK\x01\x02") {
        let (name, extra, remark) = (two(&table, at + 28)?, two(&table, at + 30)?, two(&table, at + 32)?);
        let text = String::from_utf8_lossy(table.get(at + 46..at + 46 + name)?).into_owned();
        // Numbers that did not fit are in a part of their own, in this order.
        let more = table.get(at + 46 + name..at + 46 + name + extra)?;
        let mut wide = 0;
        while two(more, wide).is_some_and(|kind| kind != 1) {
            wide += 4 + two(more, wide + 2)?
        }
        wide += 4;
        let mut fits = |n: u64| {
            if n != u32::MAX as u64 {
                return Some(n);
            }
            wide += 8;
            eight(more, wide - 8)
        };
        let (_, packed, place) = (fits(four(&table, at + 24)?)?, fits(four(&table, at + 20)?)?, fits(four(&table, at + 42)?)?);
        let method = two(&table, at + 10)?;
        // A locked one cannot be read.
        if text.to_lowercase().ends_with(".json") && matches!(method, 0 | 8) && two(&table, at + 8)? & 1 == 0 {
            all.push(Zipped { name: text, deflated: method == 8, packed, at: place })
        }
        at += 46 + name + extra + remark
    }
    Some(all)
}
impl Zipped {
    /// Whether it is one with plays, by the names that Spotify has given them over the years.
    fn plays(&self) -> bool {
        let name = self.name.rsplit(['/', '\\']).next().unwrap_or_default().to_lowercase().replace('_', "");
        name.starts_with("streaminghistory") || name.starts_with("endsong")
    }
    fn read(&self, file: &mut std::fs::File) -> Option<Vec<u8>> {
        let mut head = [0; 30];
        file.seek(SeekFrom::Start(self.at)).ok()?;
        file.read_exact(&mut head).ok()?;
        if !head.starts_with(b"PK\x03\x04") {
            return None;
        }
        let skip = u16::from_le_bytes([head[26], head[27]]) as i64 + u16::from_le_bytes([head[28], head[29]]) as i64;
        file.seek(SeekFrom::Current(skip)).ok()?;
        let mut out = Vec::new();
        let packed = file.take(self.packed);
        // Something small can unpack to something endless.
        if self.deflated { DeflateDecoder::new(packed).take(MOST + 1).read_to_end(&mut out) } else { packed.take(MOST + 1).read_to_end(&mut out) }.ok()?;
        (out.len() as u64 <= MOST).then_some(out)
    }
}
/// The plays in the text of one file. Nothing if it has something else.
fn plays(text: &[u8], now: u64) -> Option<Vec<(Song, Play)>> {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let all: Vec<Entry> = serde_json::from_slice(text).ok()?;
    let any = all.iter().any(|e| e.ts.is_some() && e.ms_played.is_some() || e.end_time.is_some() && e.short_ms.is_some());
    any.then(|| all.into_iter().filter_map(|e| e.read(now)).collect())
}

/// How the files were taken.
#[derive(Clone, Debug, PartialEq)]
pub struct Added {
    pub plays: usize,
    /// The first and the last year of all plays that are there now.
    pub years: (i64, i64),
}
/// The files change at one place at a time.
static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Adds the plays of these files, which the listener picked. Nothing if none of them has any.
pub fn add(stats: &Path, files: &[String], now: u64) -> Option<std::io::Result<Added>> {
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = Past::load(stats);
    let mut at = Places::of(&all);
    let (mut any, mut count) = (false, 0);
    let mut take = |text: Vec<u8>| {
        if let Some(new) = plays(&text, now) {
            drop(text);
            any = true;
            count += all.add(new, &mut at)
        }
    };
    for path in files {
        let Ok(mut file) = std::fs::File::open(path) else { continue };
        if let Some(inside) = zipped(&mut file) {
            for one in inside.iter().filter(|z| z.plays()) {
                if let Some(text) = one.read(&mut file) {
                    take(text)
                }
            }
        } else if file.metadata().is_ok_and(|m| m.is_file() && m.len() <= MOST) {
            let mut text = Vec::new();
            if file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_end(&mut text)).is_ok() {
                take(text)
            }
        }
    }
    drop(at);
    if !any {
        return None;
    }
    all.tidy();
    let year = |p: Option<&Play>| p.map_or(0, |p| civil_from_days(stats::day_of(p.at)).0);
    let done = Added { plays: count, years: (year(all.plays.first()), year(all.plays.last())) };
    if count == 0 {
        return Some(Ok(done));
    }
    let (file, old) = (beside(stats), before(stats));
    let write = || {
        std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
        _ = std::fs::remove_file(&old);
        if file.exists() {
            std::fs::copy(&file, &old)?;
        }
        all.save(stats)
    };
    Some(write().map(|()| done))
}
/// Takes all of them away. They can come back until something else is added.
pub fn put_away(stats: &Path) -> bool {
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    _ = std::fs::remove_file(before(stats));
    std::fs::rename(beside(stats), before(stats)).is_ok()
}
/// Makes it as it was before files were added, or before all of them were taken away.
pub fn take_back(stats: &Path) {
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if std::fs::rename(before(stats), beside(stats)).is_err() {
        _ = std::fs::remove_file(beside(stats))
    }
}
/// The songs that Spotify was not asked for yet, those first that were played most.
fn unknown(stats: &Path) -> Vec<String> {
    let all = Past::load(stats);
    let mut plays = vec![0u32; all.songs.len()];
    all.plays.iter().filter(|p| p.play).for_each(|p| plays[p.song as usize] += 1);
    let mut left: Vec<(u32, &Song)> = plays.into_iter().zip(&all.songs).filter(|(n, s)| *n > 0 && !s.asked && s.uri.starts_with("spotify:track:")).collect();
    left.sort_by_key(|s| std::cmp::Reverse(s.0));
    left.into_iter().map(|s| s.1.uri.clone()).collect()
}
/// Writes down what Spotify said to these songs.
fn learn(stats: &Path, mut said: HashMap<String, Option<Said>>) -> bool {
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = Past::load(stats);
    if all.songs.is_empty() {
        return false;
    }
    for s in &mut all.songs {
        let Some(said) = said.remove(&s.uri) else { continue };
        s.asked = true;
        if let Some(said) = said {
            (s.artists, s.record, s.art) = (said.artists, said.album.0, said.art);
            if said.ms > 0 {
                s.len = said.ms
            }
        }
    }
    all.save(stats).is_ok()
}
/// Deletes what was left to take something back. The listener does not ask for that any more.
pub fn tidy(stats: &Path) {
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    _ = std::fs::remove_file(before(stats))
}
/// Deletes them, and what was left to take that back.
pub fn forget(stats: &Path) {
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    _ = std::fs::remove_file(beside(stats));
    _ = std::fs::remove_file(before(stats))
}

/// How many songs are asked for before what is known of them is written down, and the pause between two questions.
const STEP: usize = 10 * SONG_BATCH;
const PAUSE: Duration = Duration::from_millis(400);
const PATIENCE: Duration = Duration::from_secs(40);

impl Jobs {
    /// Asks Spotify who made these songs, and for their covers. The files only have names. Each time that some more are
    /// known it is told, and what is left goes on when the stats are opened again.
    pub fn know_past(&self, stats: PathBuf) -> tokio::task::JoinHandle<()> {
        let j = self.clone();
        tokio::spawn(async move {
            let file = stats.clone();
            let left = tokio::task::spawn_blocking(move || unknown(&file)).await.unwrap_or_default();
            let sp = SpClient::new(j.api.clone());
            let mut said: HashMap<String, Option<Said>> = HashMap::new();
            let last = left.len().div_ceil(SONG_BATCH);
            let mut all = true;
            for (n, some) in left.chunks(SONG_BATCH).enumerate() {
                #[cfg(feature = "lab")]
                let found = if lab::fixture::active() { Some(lab::fixture::known(some)) } else { tokio::time::timeout(PATIENCE, sp.songs(some)).await.ok().and_then(Result::ok) };
                #[cfg(not(feature = "lab"))]
                let found = tokio::time::timeout(PATIENCE, sp.songs(some)).await.ok().and_then(Result::ok);
                // Without any answer it is not the songs.
                let Some(mut found) = found.filter(|f| !f.is_empty()) else {
                    all = false;
                    break;
                };
                said.extend(some.iter().map(|u| (u.clone(), found.remove(u))));
                // The first ones are those that are seen.
                if n == 0 || n + 1 == last || said.len() >= STEP {
                    let (file, new) = (stats.clone(), std::mem::take(&mut said));
                    if !tokio::task::spawn_blocking(move || learn(&file, new)).await.unwrap_or(false) {
                        return;
                    }
                    j.send(Event::Past(News::Known(false)));
                    tray::wake()
                }
                tokio::time::sleep(PAUSE).await
            }
            if !said.is_empty() {
                _ = tokio::task::spawn_blocking(move || learn(&stats, said)).await
            }
            if all || last > 0 {
                j.send(Event::Past(News::Known(all)))
            }
        })
    }
}

/// What the work with the files leads to.
pub enum News {
    /// The files that were picked are read.
    Reads,
    /// What was in them. Without a result it was nothing.
    Added(Option<std::io::Result<Added>>),
    /// Spotify has told more of the songs in them, and whether that is all.
    Known(bool),
    /// They are gone, or as they were before.
    Changed(bool),
    /// The file with everything that was heard, if it could be written.
    Saved(Option<PathBuf>),
}

/// Everything that was heard: first what this computer counted, and then what Spotify told of the time in which it did
/// not count that song itself.
pub struct Pieces<I> {
    own: Option<I>,
    past: std::vec::IntoIter<Play>,
    songs: Vec<Piece>,
    file: Option<PathBuf>,
    /// When this computer heard a title, from when to when.
    heard: HashMap<String, Vec<(u64, u64)>>,
    known: Known,
    /// Whether there is anything from Spotify, for which all of this is needed.
    any: bool,
}
/// What the lines of this computer know of a song or an artist that the files of Spotify only have by name.
#[derive(Default)]
struct Known {
    songs: HashMap<String, Piece>,
    names: HashMap<(String, String), String>,
    artists: HashMap<String, String>,
    /// The addresses of albums, by their names and those of their artists.
    records: HashMap<(String, String), String>,
}
impl Known {
    fn learn(&mut self, p: &Piece) {
        if self.songs.contains_key(&p.uri) {
            return;
        }
        self.songs.insert(p.uri.clone(), Piece { at: 0, day: 0, ms: 0, play: false, ..p.clone() });
        self.names.insert(names(&p.title, p.by.first().map_or("", |a| &a.1)), p.uri.clone());
        for (uri, name) in p.by.iter().filter(|a| !a.0.is_empty()) {
            self.artists.entry(name.to_lowercase()).or_insert_with(|| uri.clone());
        }
        self.record(&p.album.0, &p.album.1, p.by.first().map_or("", |a| &a.1))
    }
    fn record(&mut self, uri: &str, name: &str, by: &str) {
        if !uri.is_empty() {
            self.records.entry(names(name, by)).or_insert_with(|| uri.to_owned());
        }
    }
    fn piece(&self, s: Song) -> Piece {
        let known = self.songs.get(&s.uri).or_else(|| self.songs.get(self.names.get(&s.names()).filter(|_| s.uri.is_empty())?));
        if let Some(p) = known {
            return p.clone();
        }
        let by = self.artists.get(&s.by.to_lowercase()).cloned().unwrap_or_default();
        let by = if !s.artists.is_empty() { s.artists } else if s.by.is_empty() { Vec::new() } else { vec![(by, s.by)] };
        let record = if s.record.is_empty() { self.records.get(&names(&s.album, by.first().map_or("", |a| &a.1))).cloned().unwrap_or_default() } else { s.record };
        // Without an address the names have to tell it from others.
        let uri = if s.uri.is_empty() { format!("{BY_NAME}{} {}", s.title, by.first().map_or("", |a| &a.1)) } else { s.uri };
        Piece { uri, title: s.title, by, album: (record, s.album), art: s.art, len: s.len, speech: s.speech, ..Default::default() }
    }
}
/// What stands for the address of a song that only its names are known of. What follows finds it in a search.
pub const BY_NAME: &str = "rustify:named:";

impl<I: Iterator<Item = Piece>> Pieces<I> {
    pub fn new(own: I, file: Option<PathBuf>) -> Self {
        let any = file.as_ref().is_some_and(|f| beside(f).exists());
        Self { own: Some(own), past: Vec::new().into_iter(), songs: Vec::new(), file, heard: HashMap::new(), known: Known::default(), any }
    }
}
impl<I: Iterator<Item = Piece>> Iterator for Pieces<I> {
    type Item = Piece;
    fn next(&mut self) -> Option<Piece> {
        if let Some(own) = &mut self.own {
            if let Some(p) = own.next() {
                if self.any {
                    self.heard.entry(p.title.to_lowercase()).or_default().push((p.at, p.at + p.ms / 1000));
                    self.known.learn(&p)
                }
                return Some(p);
            }
            self.own = None;
            if let Some(file) = self.file.as_ref().filter(|_| self.any) {
                let past = Past::load(file);
                let mut known = std::mem::take(&mut self.known);
                for (uri, name) in past.songs.iter().flat_map(|s| &s.artists).filter(|a| !a.0.is_empty()) {
                    known.artists.entry(name.to_lowercase()).or_insert_with(|| uri.clone());
                }
                past.songs.iter().for_each(|s| known.record(&s.record, &s.album, s.artists.first().map_or(&s.by, |a| &a.1)));
                // One file can know the address that another one lacks.
                let same: HashMap<_, _> = if past.songs.iter().any(|s| s.uri.is_empty()) { past.songs.iter().filter(|s| !s.uri.is_empty()).map(|s| (s.names(), s.clone())).collect() } else { HashMap::new() };
                self.songs = past.songs.into_iter().map(|s| known.piece(same.get(&s.names()).filter(|_| s.uri.is_empty()).cloned().unwrap_or(s))).collect();
                self.past = past.plays.into_iter()
            }
        }
        let (heard, songs) = (&self.heard, &self.songs);
        self.past.find_map(|p| {
            let song = &songs[p.song as usize];
            let twice = heard.get(&song.title.to_lowercase()).is_some_and(|all| all.iter().any(|(from, to)| *from <= p.end() + SLACK && p.at <= to + SLACK));
            (!twice).then(|| Piece { at: p.at, day: stats::day_of(p.at), ms: p.ms as u64, play: p.play, past: true, ..song.clone() })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustify-history-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    const NOW: u64 = 1_800_000_000;
    /// A play as the file for all years has it.
    fn long(ts: &str, ms: i64, title: &str, end: &str) -> Value {
        json!({"ts": ts, "username": "somebody", "platform": "windows", "ms_played": ms, "conn_country": "DE", "ip_addr": "10.0.0.1",
            "master_metadata_track_name": title, "master_metadata_album_artist_name": "Vera Lund", "master_metadata_album_album_name": "Salt & Water",
            "spotify_track_uri": format!("spotify:track:{title}"), "episode_name": null, "episode_show_name": null, "spotify_episode_uri": null,
            "reason_start": "clickrow", "reason_end": end, "shuffle": false, "skipped": null, "offline": false, "offline_timestamp": 1_600_000_000, "incognito_mode": false})
    }
    fn write(dir: &Path, name: &str, v: &Value) -> String {
        let at = dir.join(name);
        std::fs::write(&at, v.to_string()).unwrap();
        at.to_string_lossy().into_owned()
    }
    /// A ZIP file as programs write it: each file, and then the table of contents.
    fn zip(files: &[(&str, Vec<u8>, bool)]) -> Vec<u8> {
        let (mut out, mut table) = (Vec::new(), Vec::new());
        for (name, text, deflate) in files {
            let mut packed = text.clone();
            if *deflate {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(text).unwrap();
                packed = e.finish().unwrap()
            }
            let (at, method) = (out.len() as u32, if *deflate { 8u16 } else { 0 });
            // The sizes of the first one only are in the table, as they are for a program that writes in one go.
            out.extend(b"PK\x03\x04\x14\x00\x08\x00");
            out.extend(method.to_le_bytes());
            out.extend([0; 16]);
            out.extend((name.len() as u16).to_le_bytes());
            out.extend(3u16.to_le_bytes());
            out.extend(name.as_bytes());
            out.extend([1, 2, 3]);
            out.extend(&packed);
            table.extend(b"PK\x01\x02\x14\x00\x14\x00\x08\x00");
            table.extend(method.to_le_bytes());
            table.extend([0; 8]);
            table.extend((packed.len() as u32).to_le_bytes());
            table.extend((text.len() as u32).to_le_bytes());
            table.extend((name.len() as u16).to_le_bytes());
            table.extend([0; 12]);
            table.extend(at.to_le_bytes());
            table.extend(name.as_bytes())
        }
        let at = out.len() as u32;
        out.extend(&table);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((table.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend(6u16.to_le_bytes());
        out.extend(b"remark");
        out
    }

    #[test]
    fn both_kinds_of_files_are_read_and_nothing_counts_twice() {
        let dir = dir("both");
        let stats = dir.join("listening.jsonl");
        let all = json!([
            long("2020-05-04T10:03:00Z", 180_000, "water", "trackdone"),
            long("2020-05-04T10:03:20Z", 20_000, "rain", "fwdbtn"),
            long("2020-05-04T10:03:21Z", 900, "lime", "fwdbtn"),
            long("2020-05-04T10:04:01Z", 40_000, "jingle", "trackdone"),
            long("2020-05-04T10:04:26Z", 25_000, "jingle", "trackdone"),
            {"ts": "2021-01-01T00:00:00Z", "ms_played": 1_200_000, "master_metadata_track_name": null, "spotify_track_uri": null, "episode_name": "Pilot", "episode_show_name": "Night talk", "spotify_episode_uri": "spotify:episode:x"},
            {"ts": "2021-01-02T00:00:00Z", "ms_played": 60_000, "audiobook_title": "A book", "audiobook_uri": "spotify:show:b", "audiobook_chapter_uri": "spotify:episode:c", "audiobook_chapter_title": "One"},
            {"ts": "1999-01-02T00:00:00Z", "ms_played": 60_000, "master_metadata_track_name": "too early"},
            {"ts": "2021-01-02T00:00:00Z", "ms_played": 60_000}
        ]);
        let one = write(&dir, "Streaming_History_Audio_2020-2021_0.json", &all);
        let year = json!([
            // The same play as the first one above, and one that is only here.
            {"endTime": "2020-05-04 10:03", "artistName": "Vera Lund", "trackName": "water", "msPlayed": 180_000},
            {"endTime": "2021-06-04 10:03", "artistName": "Vera Lund", "trackName": "Water", "msPlayed": 70_000},
            {"endTime": "2021-06-05 10:03", "podcastName": "Night talk", "episodeName": "Second", "msPlayed": 70_000}
        ]);
        let short = write(&dir, "StreamingHistory0.json", &year);
        // In whichever order they come, the play keeps its address.
        for files in [[&one, &short], [&short, &one]] {
            forget(&stats);
            let mut plays = 0;
            for file in files {
                plays += add(&stats, &[file.clone()], NOW).unwrap().unwrap().plays
            }
            assert_eq!(plays, 6 + 2);
            assert_eq!(add(&stats, &[one.clone(), short.clone()], NOW).unwrap().unwrap(), Added { plays: 0, years: (2020, 2021) }, "all of it was there");
            let past = Past::load(&stats);
            assert_eq!((past.len(), past.songs.len()), (8, 7), "{:?}", past.songs);
            let water: Vec<_> = past.plays.iter().filter(|p| past.songs[p.song as usize].uri == "spotify:track:water").collect();
            assert_eq!(water, [&Play { song: 0, at: parse_iso_seconds("2020-05-04T10:00:00Z").unwrap() as u64, ms: 180_000, play: true }]);
            assert_eq!(past.plays.iter().filter(|p| p.play).count(), 4, "twenty seconds are no play, unless that is all of the song");
            assert_eq!(past.songs.iter().find(|s| s.uri == "spotify:track:jingle").unwrap().len, 40_000);
            assert_eq!(past.songs.iter().filter(|s| s.speech).count(), 3);
        }
        let text = std::fs::read_to_string(beside(&stats)).unwrap();
        assert!(!text.contains("somebody") && !text.contains("10.0.0.1") && !text.contains("windows"), "only what is needed: {text}");

        // What this computer counted itself is not taken from there, and tells who somebody is.
        let own = |title: &str, at: &str| Piece {
            at: parse_iso_seconds(at).unwrap() as u64,
            ms: 180_000,
            play: true,
            uri: format!("spotify:track:{title}"),
            title: title.into(),
            by: vec![("spotify:artist:vera".into(), "Vera Lund".into())],
            art: "a cover".into(),
            ..Default::default()
        };
        let heard = |own: Vec<Piece>| Pieces::new(own.into_iter(), Some(stats.clone())).collect::<Vec<_>>();
        let all = heard(vec![own("water", "2020-05-04T10:00:40Z"), own("other", "2020-05-04T11:00:40Z")]);
        assert_eq!(all.len(), 2 + 7, "that one was counted here");
        assert!(all.iter().filter(|p| p.by.iter().any(|a| a.1 == "Vera Lund")).all(|p| p.by[0].0 == "spotify:artist:vera"));
        let water: Vec<_> = all.iter().filter(|p| p.title == "water").collect();
        assert_eq!(water.len(), 2);
        assert!(water.iter().all(|p| p.uri == "spotify:track:water" && p.art == "a cover"), "the one without an address has got it: {water:?}");
        assert_eq!(heard(vec![own("water", "2020-05-04T10:20:40Z")]).len(), 1 + 8, "another play of it");
        let alone = heard(Vec::new());
        assert_eq!(alone.iter().filter(|p| p.uri == "spotify:track:water").count(), 2, "one file knows the address that the other one lacks");
        assert!(alone.iter().any(|p| p.uri == format!("{BY_NAME}Second Night talk")));

        // All of it goes and comes back.
        assert!(put_away(&stats) && Past::load(&stats).len() == 0);
        take_back(&stats);
        assert_eq!(Past::load(&stats).len(), 8);
        let more = write(&dir, "more.json", &json!([long("2022-05-04T10:03:00Z", 180_000, "water", "trackdone")]));
        assert_eq!(add(&stats, &[more], NOW).unwrap().unwrap(), Added { plays: 1, years: (2020, 2022) });
        take_back(&stats);
        assert_eq!(Past::load(&stats).len(), 8);
        forget(&stats);
        assert!(!beside(&stats).exists() && !before(&stats).exists());
        take_back(&stats);
        _ = std::fs::remove_dir_all(dir)
    }
    #[test]
    fn the_file_that_spotify_sends_is_read_as_it_is() {
        let dir = dir("zip");
        let stats = dir.join("listening.jsonl");
        let text = |title: &str| json!([long("2020-05-04T10:03:00Z", 180_000, title, "trackdone")]).to_string().into_bytes();
        let files = [
            ("Spotify Extended Streaming History/ReadMeFirst.pdf", b"no".to_vec(), false),
            ("Spotify Extended Streaming History/Streaming_History_Audio_2020_1.json", text("a"), true),
            ("Spotify Extended Streaming History/Streaming_History_Video_2020.json", text("b"), false),
            ("MyData/StreamingHistory_music_0.json", text("c"), true),
            ("MyData/endsong_3.json", text("d"), true),
            ("MyData/Playlist1.json", text("e"), true),
        ];
        let at = dir.join("my_spotify_data.zip");
        let whole = zip(&files);
        std::fs::write(&at, &whole).unwrap();
        let path = [at.to_string_lossy().into_owned()];
        assert_eq!(add(&stats, &path, NOW).unwrap().unwrap().plays, 4);
        // One that is broken, and what is no such file at all, are left alone.
        for cut in [10, 40, whole.len() / 2, whole.len() - 30] {
            std::fs::write(&at, &whole[..cut]).unwrap();
            assert!(add(&stats, &path, NOW).is_none(), "{cut}")
        }
        std::fs::write(&at, zip(&files[..1])).unwrap();
        assert!(add(&stats, &path, NOW).is_none());
        for (n, text) in ["{}", "[]", "[{\"a\":1}]", "no", ""].iter().enumerate() {
            let at = dir.join(format!("{n}.json"));
            std::fs::write(&at, text).unwrap();
            assert!(add(&stats, &[at.to_string_lossy().into_owned()], NOW).is_none(), "{text}")
        }
        assert!(add(&stats, &[dir.to_string_lossy().into_owned(), "nowhere".into()], NOW).is_none());
        assert_eq!(Past::load(&stats).len(), 4);
        _ = std::fs::remove_dir_all(dir)
    }
}
