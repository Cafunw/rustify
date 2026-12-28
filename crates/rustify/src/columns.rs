//! The columns of the lists of songs. The same ones are there in every version: which a listener wants is chosen in
//! a menu, a press on a name sorts by it, and a window without room for all of them keeps those that were chosen
//! last. What costs requests is only asked for while its column is shown or the list is sorted by it.
use super::*;
use library::Rows;
use menus::Menu;
use rust_glass::geometry::lerp;
use rustify_core::{catalog::PlaylistMember, mix::Tempo, released::RELEASED_BATCH};
use serde::{Deserialize, Deserializer, Serialize};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    Artist,
    Album,
    Added,
    Released,
    /// How often everybody played it, and how often it was played on this computer.
    Plays,
    Mine,
    Tempo,
    Key,
    /// The listener's other playlists that have it.
    Lists,
    /// What the listener noted about it.
    Stars,
    Tags,
    /// Who put it into the playlist.
    By,
}
use Column as C;
impl Column {
    pub fn sort(self) -> PlaylistSort {
        match self {
            C::Artist => PlaylistSort::Artist,
            C::Album => PlaylistSort::Album,
            C::Added => PlaylistSort::Added,
            C::Released => PlaylistSort::Released,
            C::Plays => PlaylistSort::Plays,
            C::Mine => PlaylistSort::Mine,
            C::Tempo => PlaylistSort::Tempo,
            C::Key => PlaylistSort::Key,
            C::Lists => PlaylistSort::Lists,
            C::Stars => PlaylistSort::Stars,
            C::Tags => PlaylistSort::Tags,
            C::By => PlaylistSort::By,
        }
    }
    pub fn label(self) -> &'static str {
        if self == C::Added { tr("Date added") } else { playlist_sort_label(self.sort(), false) }
    }
    /// Whether its numbers stand below each other at their right end. In Music they do not.
    fn right(self) -> bool {
        matches!(self, C::Plays | C::Mine) && !css::apple()
    }
}

/// Which columns the listener turned on and off. The others are as they are by themselves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    /// The one that was turned on last is at the end.
    #[serde(deserialize_with = "known")]
    on: Vec<Column>,
    #[serde(deserialize_with = "known")]
    off: Vec<Column>,
}
/// Leaves out what only a later version knows, instead of losing all settings to it.
fn known<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Column>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(all.into_iter().filter_map(|c| serde_json::from_value(c).ok()).collect())
}
impl Choice {
    pub fn wants(&self, c: Column, usual: bool) -> bool {
        self.on.contains(&c) || usual && !self.off.contains(&c)
    }
    pub fn toggle(&mut self, c: Column, usual: bool) {
        if self.wants(c, usual) {
            self.on.retain(|o| *o != c);
            if usual {
                self.off.push(c)
            }
        } else {
            self.off.retain(|o| *o != c);
            self.on.push(c)
        }
    }
    pub fn untouched(&self) -> bool {
        self.on.is_empty() && self.off.is_empty()
    }
}
/// Takes over what was hidden when only the Apple Music version had a choice.
pub fn convert(e: &mut Extras) {
    let old = std::mem::take(&mut e.song_hidden);
    for (choice, (hidden, names)) in e.columns.iter_mut().zip(old.into_iter().zip([[C::Album, C::Added], [C::Artist, C::Plays]])) {
        for (_, c) in hidden.into_iter().zip(names).filter(|(hidden, _)| *hidden) {
            if !choice.off.contains(&c) {
                choice.off.push(c)
            }
        }
    }
}

/// A song as a number, which takes less memory than its address.
pub fn mark(uri: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    uri.hash(&mut h);
    h.finish()
}

type Counted = (HashMap<u64, (u32, i64)>, Option<i64>);
/// How often each song was played on this computer, and the day of the last time. The file with that is read once,
/// and then counted on.
#[derive(Default)]
pub struct Own {
    songs: HashMap<u64, (u32, i64)>,
    /// The day of the first one, in days since 1970.
    pub since: Option<i64>,
    /// Another number whenever something was counted.
    pub version: u64,
    /// The lines of the file that are in it.
    lines: Option<u64>,
    coming: Option<(u64, mpsc::Receiver<Counted>)>,
}
impl Own {
    pub fn of(&self, uri: &str) -> u32 {
        self.songs.get(&mark(uri)).map_or(0, |s| s.0)
    }
    /// The same with the day of the last time. Nothing before the file was read.
    pub fn plays(&self, uri: &str) -> Option<(u32, Option<i64>)> {
        self.lines?;
        Some(self.songs.get(&mark(uri)).map_or((0, None), |s| (s.0, Some(s.1))))
    }
    /// A line about something that was heard on `day` was written after `lines` others.
    pub fn add(&mut self, uri: &str, play: bool, day: i64, lines: u64) {
        if self.lines == Some(lines) {
            self.lines = Some(lines + 1);
            if play {
                let song = self.songs.entry(mark(uri)).or_default();
                *song = (song.0 + 1, song.1.max(day));
                self.version += 1
            }
        }
    }
    pub fn look(&mut self, lines: u64, read: impl FnOnce() -> Counted + Send + 'static) {
        if let Some((at, rx)) = &self.coming {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok((songs, since)) => (self.songs, self.since, self.lines, self.version) = (songs, since, Some(*at), self.version + 1),
                Err(_) => (self.lines, self.version) = (Some(*at), self.version + 1),
            }
            self.coming = None
        }
        if self.lines != Some(lines) {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || tx.send(read()));
            self.coming = Some((lines, rx))
        }
    }
    fn waits(&self) -> bool {
        self.coming.is_some()
    }
}

/// After a request failed the next one waits this long.
const RETRY: Duration = Duration::from_secs(20);
/// What was asked for of these songs, and the answer. Without one it failed.
enum Came {
    Days(Vec<u64>, Option<HashMap<String, u32>>),
    Tempos(Vec<u64>, Option<HashMap<String, Tempo>>),
    Tags(Vec<u64>, Option<HashMap<String, Vec<String>>>),
}
/// What Spotify was asked about songs for their columns, and for rules about them.
pub struct Facts {
    days: HashMap<u64, u32>,
    /// Whether there was an answer for the songs that were asked for: about their days, their tempos and their tags.
    asked: [HashMap<u64, bool>; 3],
    /// How many songs still wait for one, and when it failed.
    waits: [usize; 3],
    failed: [Option<Instant>; 3],
    /// Another number whenever something came.
    pub version: u64,
    tx: mpsc::Sender<Came>,
    rx: mpsc::Receiver<Came>,
}
impl Default for Facts {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { days: HashMap::new(), asked: Default::default(), waits: [0; 3], failed: [None; 3], version: 0, tx, rx }
    }
}
pub const DAYS: usize = 0;
pub const TEMPOS: usize = 1;
pub const TAGS: usize = 2;
/// What has to be asked for before a list can be sorted by this.
fn source(key: PlaylistSort) -> Option<usize> {
    match key {
        PlaylistSort::Released => Some(DAYS),
        PlaylistSort::Tempo | PlaylistSort::Key => Some(TEMPOS),
        _ => None,
    }
}
impl Facts {
    /// What Spotify said about this song, if it has said something: the day it came out, or nothing.
    pub fn day(&self, uri: &str) -> Option<Option<u32>> {
        let song = mark(uri);
        (self.asked[DAYS].get(&song) == Some(&true)).then(|| self.days.get(&song).copied())
    }
    /// Whether some answers are still on their way.
    pub fn waiting(&self, what: usize) -> bool {
        self.waits[what] > 0
    }
    /// Whether it has said something about this one.
    pub fn said(&self, what: usize, uri: &str) -> bool {
        self.asked[what].get(&mark(uri)) == Some(&true)
    }
    /// Those of `uris` that nobody asked for yet, which are asked for now.
    fn missing<'a>(&mut self, what: usize, uris: impl Iterator<Item = &'a str>) -> Vec<String> {
        if self.failed[what].is_some_and(|at| at.elapsed() < RETRY) {
            return Vec::new();
        }
        let asked = &mut self.asked[what];
        let mut new = |u: &&str| {
            let there = asked.len();
            asked.entry(mark(u)).or_insert(false);
            asked.len() > there
        };
        let all: Vec<String> = uris.filter(|u| u.starts_with("spotify:track:")).filter(|u| new(u)).map(str::to_owned).collect();
        self.waits[what] += all.len();
        all
    }
    fn answered(&mut self, what: usize, songs: Vec<u64>, there: bool) {
        self.waits[what] = self.waits[what].saturating_sub(songs.len());
        for s in songs {
            if there {
                self.asked[what].insert(s, true);
            } else {
                self.asked[what].remove(&s);
            }
        }
        if !there {
            self.failed[what] = Some(Instant::now())
        }
        self.version += 1
    }
    /// Whether most of these songs have no answer yet, so that an order by it would change all the time.
    fn coming(&self, what: usize, tracks: &[Track]) -> bool {
        self.waits[what] > 0 && tracks.iter().filter(|t| self.asked[what].get(&mark(&t.uri)) == Some(&false)).count() * 10 > tracks.len()
    }
}
/// Asks for all of `uris`, some at a time. What came stays, also when a later part of a long list fails.
fn fetch(jobs: &Jobs, what: usize, uris: Vec<String>, tx: mpsc::Sender<Came>) {
    let sp = SpClient::new(jobs.api.clone());
    tokio::spawn(async move {
        let mut left = uris.chunks([RELEASED_BATCH, rustify_core::mix::TEMPO_BATCH, rustify_core::moods::TAG_BATCH][what]);
        let marks = |some: &[String]| some.iter().map(|u| mark(u)).collect::<Vec<_>>();
        while let Some(some) = left.next() {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                let _ = tx.send(match what {
                    DAYS => Came::Days(marks(some), Some(lab::fixture::released(some))),
                    TAGS => Came::Tags(marks(some), Some(lab::fixture::tags(some))),
                    _ => Came::Tempos(marks(some), Some(lab::fixture::tempos(some))),
                });
                continue;
            }
            let (came, there) = match what {
                DAYS => {
                    let days = sp.released(some).await.ok();
                    let there = days.is_some();
                    (Came::Days(marks(some), days), there)
                }
                TAGS => {
                    let tags = sp.tags(some).await.ok();
                    let there = tags.is_some();
                    // Those without any have to be known, too.
                    let all = |mut tags: HashMap<String, Vec<String>>| {
                        some.iter().for_each(|u| _ = tags.entry(u.clone()).or_default());
                        tags
                    };
                    (Came::Tags(marks(some), tags.map(all)), there)
                }
                _ => {
                    let tempos = sp.tempos(some).await.ok();
                    let there = tempos.is_some();
                    (Came::Tempos(marks(some), tempos), there)
                }
            };
            let _ = tx.send(came);
            if !there {
                let rest: Vec<u64> = left.flat_map(marks).collect();
                let _ = tx.send(match what {
                    DAYS => Came::Days(rest, None),
                    TAGS => Came::Tags(rest, None),
                    _ => Came::Tempos(rest, None),
                });
                return;
            }
        }
    });
}

/// The order of `values`, the largest first if `desc`. What has none comes last either way.
fn ordered(values: &[Option<f32>], desc: bool) -> Vec<usize> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|a, b| match (values[*a], values[*b]) {
        (Some(a), Some(b)) if desc => b.total_cmp(&a),
        (Some(a), Some(b)) => a.total_cmp(&b),
        (a, b) => b.is_some().cmp(&a.is_some()),
    });
    order
}
/// Whether more than one person put songs into a list.
fn several(by: &[PlaylistMember]) -> bool {
    let mut known = by.iter().filter(|m| !m.username.is_empty());
    known.next().is_some_and(|first| known.any(|m| m.username != first.username))
}
/// `n` songs by the names of who added them. Those that nobody is known for come last either way.
fn by_person(by: &[PlaylistMember], n: usize, desc: bool) -> Vec<usize> {
    let names: Vec<String> = (0..n).map(|i| by.get(i).map_or(String::new(), |m| library::member_name(m).to_lowercase())).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| {
        let (a, b) = (&names[*a], &names[*b]);
        a.is_empty().cmp(&b.is_empty()).then_with(|| if desc { b.cmp(a) } else { a.cmp(b) })
    });
    order
}
/// The place of a key around the wheel: those next to each other go well together.
fn wheel(key: &str) -> Option<f32> {
    let n: f32 = key.trim_end_matches(['A', 'B']).parse().ok()?;
    Some(n * 2. + key.ends_with('B') as u8 as f32)
}
/// A day like 20110304 as people write it, or only the year where nobody knows more.
fn day_label(day: u32) -> String {
    let (y, m, d) = (day / 10_000, day / 100 % 100, day % 100);
    if m == 0 || d == 0 {
        return y.to_string();
    }
    if i18n::current() != i18n::Language::English {
        return i18n::format_date(Some(&y.to_string()), m as usize, d as usize);
    }
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{} {d}, {y}", MONTHS[(m as usize - 1).min(11)])
}

/// A column in the table: how far it is from the left of the list, how wide, and how much of it is there.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub column: Column,
    pub x: f32,
    pub w: f32,
    pub shown: f32,
}
/// What the table of a list looks like in this frame.
pub struct Table {
    /// How wide the column of the titles is.
    pub title: f32,
    pub cells: Vec<Cell>,
    /// Whether the names of the columns are above them.
    named: bool,
    /// The order the list is in. Nothing where it has only one.
    pub sort: Option<PlaylistSortSetting>,
    pub menu: Option<Menu>,
}
/// The least an album gets.
const ALBUM: f32 = 186.;
/// The columns that have room in `free`: each with its width, and what the title keeps before there is one. The
/// first ones come first.
fn fitting(free: f32, all: &[(Column, f32, f32)]) -> Vec<Column> {
    let mut left = free;
    all.iter()
        .filter(|(_, w, title)| {
            let fits = left - w >= *title;
            if fits {
                left -= w
            }
            fits
        })
        .map(|c| c.0)
        .collect()
}
fn motion() -> Tuning {
    match css::skin() {
        Skin::Glass => Tuning::new(0.44, 0.76),
        Skin::Spotify => Tuning::new(0.2, 1.),
        Skin::Apple => Tuning::new(0.35, 1.),
    }
}
/// Whether this is a list people come back to, so that it can have the columns they want. The songs of an artist
/// or of a search only are the first few of many.
fn lasting(uri: &str) -> bool {
    pages::is_liked(uri) || ["spotify:playlist:", "spotify:album:", "rustify:downloads"].iter().any(|p| uri.starts_with(p)) || uri == LOCAL
}
fn is_record(uri: &str) -> bool {
    uri.starts_with("spotify:album:")
}

impl Desk {
    /// Takes in what came for the columns, and keeps the count of the songs that were played if somebody looks at it.
    pub fn know_songs(&mut self) {
        self.v.stars.look();
        while let Ok(came) = self.v.facts.rx.try_recv() {
            let f = &mut self.v.facts;
            match came {
                Came::Days(songs, days) => {
                    f.answered(DAYS, songs, days.is_some());
                    f.days.extend(days.into_iter().flatten().map(|(u, d)| (mark(&u), d)))
                }
                Came::Tempos(songs, tempos) => {
                    f.answered(TEMPOS, songs, tempos.is_some());
                    self.mixer.tempos.extend(tempos.into_iter().flatten())
                }
                Came::Tags(songs, tags) => {
                    f.answered(TAGS, songs, tags.is_some());
                    self.v.moods.tags.extend(tags.into_iter().flatten())
                }
            }
        }
        let shown = self.extra.columns.iter().any(|c| c.on.contains(&C::Mine));
        if shown || self.v.focus.counts || matches!(self.route, Route::Item(ref u, _) if u.starts_with("spotify:track:")) || self.extra.playlist_sort.values().any(|s| s.key == PlaylistSort::Mine) {
            self.v.meter.count_songs()
        }
    }
    /// Asks for what is not known yet about these songs: [`DAYS`], [`TEMPOS`] or [`TAGS`].
    pub fn ask_facts(&mut self, what: usize, tracks: &[Track]) {
        let tags = &self.v.moods.tags;
        let new = tracks.iter().map(|t| t.uri.as_str()).filter(|u| what != TAGS || !tags.contains_key(*u));
        let missing = self.v.facts.missing(what, new);
        if !missing.is_empty() {
            fetch(&self.jobs, what, missing, self.v.facts.tx.clone())
        }
    }
    /// The orders a list can be put in.
    pub fn song_sorts(&self, liked: bool, tracks: &[Track]) -> Vec<PlaylistSort> {
        use PlaylistSort as By;
        let mut all = if liked { LIKED_SORTS.to_vec() } else { PLAYLIST_SORTS.to_vec() };
        if tracks.iter().take(30).any(|t| t.playcount.is_some()) {
            all.push(By::Plays)
        }
        all.push(By::Mine);
        if !self.v.stars.is_empty() {
            all.push(By::Stars)
        }
        if tracks.iter().take(30).any(|t| t.uri.starts_with("spotify:track:")) {
            all.extend([By::Released, By::Tempo, By::Key])
        }
        all
    }
    /// [`playlist_sort_order`], also by what is not known from the songs themselves. While that is on its way the
    /// list stays in its own order.
    pub fn song_order(&self, tracks: &[Track], sort: PlaylistSortSetting) -> Vec<usize> {
        if source(sort.key).is_some_and(|what| self.v.facts.coming(what, tracks)) {
            return (0..tracks.len()).collect();
        }
        let tempo = |t: &Track| self.tempo(&t.uri);
        let value = |t: &Track| match sort.key {
            PlaylistSort::Mine => Some(self.v.meter.own.of(&t.uri) as f32),
            // Precise enough for a day: the years before 1600 have no songs.
            PlaylistSort::Released => self.v.facts.days.get(&mark(&t.uri)).map(|d| (*d - 16_000_000.min(*d)) as f32),
            PlaylistSort::Tempo => tempo(t).map(|t| t.bpm),
            PlaylistSort::Key => tempo(t).and_then(|t| wheel(&t.key)),
            PlaylistSort::Lists => Some(self.lists_count(&t.uri)).filter(|n| *n > 0).map(|n| n as f32),
            PlaylistSort::Stars => Some(self.v.stars.of(&t.uri).stars).filter(|n| *n > 0).map(|n| n as f32),
            PlaylistSort::Tags => Some(self.v.stars.of(&t.uri).tags.len()).filter(|n| *n > 0).map(|n| n as f32),
            _ => None,
        };
        match sort.key {
            PlaylistSort::By => {
                let page = self.page_with(tracks);
                let by = match page.as_ref().map(|p| &*p.0) {
                    Some(Page::List(l)) => &l.added_by[..],
                    _ => &[],
                };
                by_person(by, tracks.len(), sort.desc)
            }
            PlaylistSort::Mine | PlaylistSort::Released | PlaylistSort::Tempo | PlaylistSort::Key | PlaylistSort::Lists | PlaylistSort::Stars | PlaylistSort::Tags => ordered(&tracks.iter().map(value).collect::<Vec<_>>(), sort.desc),
            _ => playlist_sort_order(tracks, sort),
        }
    }
    /// The same for a page that shows it, kept from frame to frame.
    pub fn page_order(&self, ctx: &mut Context, id: &str, tracks: &[Track], sort: PlaylistSortSetting) -> Rc<Vec<usize>> {
        let Some(page) = self.page_with(tracks) else { return Rc::new(self.song_order(tracks, sort)) };
        let waits = source(sort.key).is_some_and(|what| self.v.facts.coming(what, tracks));
        remember(ctx, Id::new(id), (page, sort, waits, self.known()), || self.song_order(tracks, sort))
    }
    /// The order that the page of this list shows its songs in, where it can be another one.
    pub fn table_sort(&self, list: &Rows) -> Option<PlaylistSortSetting> {
        let liked = pages::is_liked(list.uri);
        let page = || matches!(self.pages.get(&self.route).map(AsRef::as_ref), Some(Page::List(l)) if l.uri == list.uri);
        // Spotify keeps mixed playlists in their own order.
        let fixed = css::spotify() && self.mixes(list.uri);
        (list.tracks.len() > 1 && !fixed && (liked || is_record(list.uri) || page())).then(|| self.playlist_sort_for(list.uri, liked))
    }
    /// The columns this list can have, from left to right, and whether each is there by itself.
    pub fn table_offers(&self, list: &Rows) -> Vec<(Column, bool)> {
        let ts = list.tracks;
        let (flat, apple, record, liked) = (css::spotify(), css::apple(), is_record(list.uri), pages::is_liked(list.uri));
        let lasts = lasting(list.uri);
        let mix = self.mixes(list.uri);
        let some = |f: &dyn Fn(&Track) -> bool| ts.iter().take(30).any(f);
        let songs = lasts && some(&|t| t.uri.starts_with("spotify:track:"));
        let dated = !record && (liked || some(&|t| !t.added_at.is_empty()));
        let by = list.added_by.filter(|_| !record && !liked).unwrap_or(&[]);
        // Only Music has room for them in a column of their own.
        let artists = record && apple && !mix;
        [
            (C::Tempo, songs, mix),
            (C::Key, songs, mix),
            (C::Artist, artists, true),
            (C::Album, !record && some(&|t| t.album.as_ref().is_some_and(|a| !a.name.is_empty())), true),
            (C::Released, songs && !record, false),
            // Tempo and key take the place of how often a song was played.
            (C::Plays, some(&|t| t.playcount.is_some()), !mix && (record || !apple)),
            (C::Mine, lasts, false),
            (C::Stars, lasts, false),
            (C::Tags, lasts, false),
            (C::Lists, songs && self.has_labels(), false),
            (C::By, by.iter().any(|m| !library::member_name(m).is_empty()), several(by)),
            (C::Added, dated, liked || flat || apple),
        ]
        .into_iter()
        .filter(|c| c.1)
        .map(|c| (c.0, c.2))
        .collect()
    }
    /// Those of them that are wanted, the ones that matter most first, and how wide each is. The last number is what
    /// the title keeps at least before the column gets any room.
    fn table_wants(&self, ui: &mut Ui, list: &Rows, offers: &[(Column, bool)], sort: Option<PlaylistSortSetting>) -> Vec<(Column, f32, f32)> {
        let choice = &self.extra.columns[is_record(list.uri) as usize];
        // Without a head there is no way to choose, and what they have by themselves is there.
        let free = lasting(list.uri) || css::apple();
        let mix = self.mixes(list.uri);
        let by = sort.map(|s| s.key);
        let wants = |c: Column, usual: bool| if free { choice.wants(c, usual) || by == Some(c.sort()) && !choice.off.contains(&c) } else { usual };
        let mut all: Vec<(i32, Column, f32, f32)> = offers
            .iter()
            .filter(|(c, usual)| wants(*c, *usual))
            .enumerate()
            .map(|(n, (c, _))| {
                // What it is sorted by, what was chosen last, and then what is there by itself.
                let (rank, title) = match (by == Some(c.sort()), choice.on.iter().rposition(|o| o == c)) {
                    (true, _) => (-1000, 150.),
                    (_, Some(at)) if free => (-1 - at as i32, 150.),
                    _ if mix && matches!(c, C::Tempo | C::Key) => (0, 118.),
                    _ if *c == C::Album => (1, 204.),
                    // The day before the plays, as they have been.
                    _ => (20 - n as i32, 204.),
                };
                (rank, *c, self.column_width(ui, *c), title)
            })
            .collect();
        all.sort_by_key(|c| c.0);
        all.into_iter().map(|(_, c, w, title)| (c, w, title)).collect()
    }
    /// How wide a column is. The album takes what is left, and this is the least of it.
    fn column_width(&self, ui: &mut Ui, c: Column) -> f32 {
        let size = if css::apple() { 11. } else { 12.5 };
        // With the arrow behind it.
        let name = ui.ctx.measure(c.label(), size, Weight::Semibold).x + 16.;
        match c {
            C::Artist | C::Album => ALBUM,
            C::Added => 132.,
            C::Released => (name + 14.).clamp(112., 146.),
            C::Plays => 112.,
            C::Mine => (name + 20.).clamp(92., 140.),
            C::Tempo => 76.,
            C::Key => name.clamp(74., 110.),
            C::Lists => 158.,
            C::Stars => 98.,
            C::Tags => 142.,
            C::By => 128.,
        }
    }
    /// Lays out the columns between the title, which begins `text_x` from the left, and `end`.
    pub fn table(&mut self, ui: &mut Ui, list: &Rows, text_x: f32, end: f32) -> Table {
        let sort = self.table_sort(list);
        let offers = self.table_offers(list);
        let wants = self.table_wants(ui, list, &offers, sort);
        let free = end - text_x - 8.;
        let fits = fitting(free, &wants);
        // The search has two lists of songs below each other, of which one has less room.
        let id = ui.make_id(("columns", list.uri, self.mixes(list.uri)));
        let mut cells: Vec<Cell> = offers
            .iter()
            .map(|(c, _)| {
                let shown = ui.ctx.animate_bool(id.with(c), fits.contains(c), motion()).clamp(0., 1.);
                let w = wants.iter().find(|w| w.0 == *c).map_or_else(|| self.column_width(ui, *c), |w| w.1);
                Cell { column: *c, x: 0., w, shown }
            })
            .collect();
        let taken: f32 = cells.iter().filter(|c| c.column != C::Album).map(|c| c.w * c.shown).sum();
        let left = free - taken;
        let album = cells.iter().find(|c| c.column == C::Album).map_or(0., |c| c.shown);
        let title = (left * lerp(1., 0.57, album) - 10. * (1. - album)).max(60.);
        let mut x = text_x + title + 18.;
        for c in &mut cells {
            if c.column == C::Album {
                c.w = (left * 0.43 - 10.).max(0.)
            }
            c.x = x;
            x += c.w * c.shown
        }
        cells.retain(|c| c.shown > 0.004);
        let lasts = lasting(list.uri);
        // Spotify leaves the popular songs of an artist without one.
        let named = if css::spotify() { !list.uri.starts_with("spotify:artist:") } else { !cells.is_empty() || lasts && end > 340. };
        let menu = lasts.then(|| Menu::Columns { album: is_record(list.uri), of: offers });
        Table { title, cells, named, sort, menu }
    }
    /// The columns behind those that Music has always had, from 0 on. `ends` is how wide the list is without the
    /// sheet and next to it, and `keeps` what is not theirs. Returns how much they take at both ends, too.
    pub fn more_columns(&mut self, ui: &mut Ui, list: &Rows, ends: [f32; 2], keeps: f32, between: impl Fn([f32; 2]) -> f32) -> (Vec<Cell>, [f32; 2]) {
        let sort = self.table_sort(list);
        let old = if is_record(list.uri) { [C::Artist, C::Plays] } else { [C::Album, C::Added] };
        let offers: Vec<_> = self.table_offers(list).into_iter().filter(|c| lasting(list.uri) && !old.contains(&c.0)).collect();
        let wants = self.table_wants(ui, list, &offers, sort);
        let fits = ends.map(|w| fitting(w - keeps, &wants));
        let (mut x, mut taken) = (0., [0.; 2]);
        let mut cells = Vec::new();
        for (c, _) in offers {
            // It has its width also while it goes.
            let w = self.column_width(ui, c);
            let on = ui.ctx.animate_bool(Id::new(("columns", list.uri, c)), wants.iter().any(|w| w.0 == c), motion()).clamp(0., 1.);
            let there = fits.each_ref().map(|f| (f.contains(&c) || !wants.iter().any(|w| w.0 == c)) as u8 as f32 * on);
            let shown = between(there);
            for (t, there) in taken.iter_mut().zip(there) {
                *t += w * there
            }
            if shown > 0.004 {
                cells.push(Cell { column: c, x, w, shown });
                x += w * shown
            }
        }
        (cells, taken)
    }
    /// Asks for what the columns `cells` of `list` show, or what it is sorted by. `seen` are the rows in view.
    pub fn want_facts(&mut self, ui: &mut Ui, list: &Rows, cells: &[Cell], seen: std::ops::Range<usize>) {
        let sort = self.table_sort(list).and_then(|s| source(s.key));
        let ts = list.tracks;
        for what in [DAYS, TEMPOS] {
            let shown = cells.iter().any(|c| source(c.column.sort()) == Some(what));
            // An order needs all of them, and a column only what is seen of it, with some more ahead.
            let missing = if sort == Some(what) {
                self.v.facts.missing(what, ts.iter().map(|t| t.uri.as_str()))
            } else if shown && !ts.is_empty() {
                let rows = seen.start / 50 * 50..(seen.end + 50).div_ceil(50) * 50;
                let at = |i: usize| ts.get(list.order.map_or(Some(i), |o| o.get(i).copied())?);
                self.v.facts.missing(what, rows.filter_map(at).map(|t| t.uri.as_str()))
            } else {
                Vec::new()
            };
            if !missing.is_empty() {
                fetch(&self.jobs, what, missing, self.v.facts.tx.clone())
            }
            if (shown || sort == Some(what)) && self.v.facts.waits[what] > 0 {
                ui.ctx.request_repaint_after(Duration::from_millis(60))
            }
        }
        if self.v.meter.own.waits() {
            ui.ctx.request_repaint_after(Duration::from_millis(30))
        }
    }
    /// The name of a column at `a`, which sorts the list when it is pressed. `on` tells which way it does by this
    /// one. Returns whether it was pressed.
    fn head_name(&mut self, ui: &mut Ui, c: &str, a: Rect, label: &str, right: bool, sort: Option<Option<bool>>, waits: bool) -> bool {
        let (size, weight) = if css::apple() { (11., Weight::Semibold) } else { (if css::spotify() { 12.5 } else { 12. }, Weight::Medium) };
        let size = snug(ui, label, TextStyle::new(size).weight(weight), a.width() - 12.).size;
        let w = ui.ctx.measure(label, size, weight).x.min(a.width() - 12.).max(0.);
        let words = if right { rect(a.right() - w, a.top(), w + 1., a.height()) } else { rect(a.left(), a.top(), w + 1., a.height()) };
        let Some(desc) = sort else {
            text(ui, words, label, size, weight, MUTED);
            return false;
        };
        let (r, h) = hit(ui, ("head", c), Rect { min: words.min - vec2(4., 0.), max: words.max + vec2(16., 0.) }, label);
        let on = ui.ctx.animate_bool(r.id.with("on"), desc.is_some(), motion()).clamp(0., 1.);
        let down = ui.ctx.animate(r.id.with("way"), if desc == Some(true) { 1. } else { -1. }, motion());
        text(ui, words, label, size, weight, muted_color().lerp(text_color(), on.max(h)));
        let at = vec2(words.right() + 8., words.center().y + 0.5);
        if waits && desc.is_some() {
            sized_spinner(ui, at, 0.8, 4.);
        } else if on > 0.01 {
            // It turns over with the order.
            let (color, tip) = (accent_color().fade(on), at + vec2(0., 1.8 * down));
            let mut p = ui.painter();
            p.line(at + vec2(-3.4, -1.8 * down), tip, 1.5, color);
            p.line(at + vec2(3.4, -1.8 * down), tip, 1.5, color)
        }
        if c == "mine" && r.hovered {
            let since = self.v.meter.own.since.map(civil_from_days).map(|(y, m, d)| day_label(y.max(0) as u32 * 10_000 + m as u32 * 100 + d as u32));
            let words = match since {
                Some(day) => tf("Played on this computer since {date}", &[("date", &day)]),
                None => tr("Songs you play from now on are counted here, and only on this computer.").to_owned(),
            };
            tooltip(ui.ctx, r.id, r.rect, &words)
        }
        r.clicked()
    }
    /// The names of `cells` in the line `a`, whose columns are counted from its left.
    pub fn head_names(&mut self, ui: &mut Ui, list: &Rows, a: Rect, cells: &[Cell], sort: Option<PlaylistSortSetting>) {
        let old = ui.opacity;
        for c in cells {
            ui.opacity = old * c.shown;
            let right = c.column.right();
            let b = sub(a, c.x, 0., if right { c.w - 20. } else { c.w - 6. }, a.height());
            let on = sort.map(|s| (s.key == c.column.sort()).then_some(s.desc));
            let waits = source(c.column.sort()).is_some_and(|what| self.v.facts.coming(what, list.tracks));
            let key = if c.column == C::Mine { "mine".to_owned() } else { format!("{:?}", c.column) };
            if self.head_name(ui, &key, b, c.column.label(), right, on, waits) {
                self.sort_here(list, c.column.sort())
            }
        }
        ui.opacity = old
    }
    pub fn sort_here(&mut self, list: &Rows, key: PlaylistSort) {
        self.sort_by_column(list.uri, pages::is_liked(list.uri), key)
    }
    /// The names above the songs in Glass and in Spotify. The time is `time_x` from the left.
    pub fn table_head(&mut self, ui: &mut Ui, list: &Rows, table: &Table, text_x: f32, time_x: f32) {
        if !table.named {
            return;
        }
        let flat = css::spotify();
        let w = ui.available_width();
        let a = row(ui, if flat { 34. } else { 26. });
        let line = sub(a, 0., 0., w, 26.);
        let size = if flat { 12.5 } else { 12. };
        if flat {
            if css::see_through() {
                // The songs of a search have something else next to them.
                let out = if list.uri.is_empty() { 0. } else { spotify::plate_out() };
                picture::plate(ui, "column-names", sub(a, -out, -2., w + 2. * out, 30.), 10.)
            } else {
                ui.painter().fill(sub(a, 0., 31., w, 1.), 0., Color::white(0.1))
            }
            center(ui, sub(line, 0., 0., 42., 26.), "#", size, Weight::Regular, MUTED)
        }
        let sort = table.sort;
        // After the titles come the artists, who stand below them.
        let artists = sort.is_some_and(|s| s.key == PlaylistSort::Artist);
        let on = sort.map(|s| (artists || s.key == PlaylistSort::Title).then_some(s.desc));
        let at = if flat { 46. } else { text_x };
        if self.head_name(ui, "title", sub(line, at, 0., table.title + text_x - at, 26.), if artists { tr("Artist") } else { tr("Title") }, false, on, false) {
            self.sort_here(list, PlaylistSort::Title)
        }
        self.head_names(ui, list, line, &table.cells, sort);
        let by_time = sort.map(|s| (s.key == PlaylistSort::Duration).then_some(s.desc));
        if flat {
            let mid = vec2(line.left() + time_x + 42., line.center().y);
            let mut color = muted_color();
            if let Some(on) = by_time {
                let (r, h) = hit(ui, ("head", "time"), Rect::from_center_size(mid, vec2(28., 26.)), tr("Time"));
                let t = ui.ctx.animate_bool(r.id.with("on"), on.is_some(), motion()).clamp(0., 1.);
                let down = ui.ctx.animate(r.id.with("way"), if on == Some(true) { 1. } else { -1. }, motion());
                color = color.lerp(text_color(), h.max(t));
                if t > 0.01 {
                    let at = mid + vec2(-17., 0.5);
                    let (green, tip) = (accent_color().fade(t), at + vec2(0., 1.8 * down));
                    let mut p = ui.painter();
                    p.line(at + vec2(-3.4, -1.8 * down), tip, 1.5, green);
                    p.line(at + vec2(3.4, -1.8 * down), tip, 1.5, green)
                }
                if r.hovered {
                    tooltip(ui.ctx, r.id, r.rect, tr("Time"))
                }
                if r.clicked() {
                    self.sort_here(list, PlaylistSort::Duration)
                }
            }
            ui.painter().icon(mid, 17., Icon::Clock, color)
        } else {
            // The numbers below it end where its name does, and the arrow is behind them.
            let words = sub(line, time_x - 24., 0., 74., 26.);
            if self.head_name(ui, "time", words, tr("Time"), true, by_time, false) {
                self.sort_here(list, PlaylistSort::Duration)
            }
        }
        if let Some(menu) = &table.menu {
            self.columns_button(ui, a, vec2(line.left() + w - 21., line.center().y), menu)
        }
    }
    /// The button for the menu of the columns, at the end of their names in `line`. A right click on them does the same.
    pub fn columns_button(&mut self, ui: &mut Ui, line: Rect, mid: Vec2, menu: &Menu) {
        self.v.right_targets.push((line, menu.clone()));
        if ui.ctx.input.secondary_clicked && self.over(ui, line) {
            self.popup(ui.ctx, menu.clone())
        }
        let a = Rect::from_center_size(mid, Vec2::splat(26.));
        let near = self.over(ui, line) || menus::opened_from(ui.ctx, a) || ui.ctx.shows_focus(ui.make_id("columns"));
        let there = ui.ctx.animate_bool(Id::new(("columns-near", line.width() as u32)), near, Tuning::SNAP).clamp(0., 1.);
        let old = ui.opacity;
        ui.opacity *= lerp(0.45, 1., there);
        if icon(ui, "columns", a, Icon::Columns, tr("Columns"), false) {
            self.popup(ui.ctx, menu.clone())
        }
        ui.opacity = old
    }
    /// What the columns `cells` say of the song `t` in the line `b`, which `by` added. Returns whether the menu of the song was asked
    /// for on the name of its album.
    pub fn song_cells(&mut self, ui: &mut Ui, id: Id, b: Rect, t: &Track, by: Option<&PlaylistMember>, cells: &[Cell], color: Color) -> bool {
        let (old, mut asked) = (ui.opacity, false);
        let size = if css::apple() { 13. } else { 12.2 };
        for c in cells {
            ui.opacity = old * c.shown;
            let a = sub(b, c.x, 0., c.w - 14., b.height());
            let words = match c.column {
                C::Artist => t.artist_names.clone(),
                C::Album => {
                    if let Some(al) = &t.album {
                        let (open, menu) = link_text_ex(ui, id.with("album"), sub(b, c.x, 0., c.w - 4., b.height()), &al.name, size, Weight::Regular, color);
                        asked |= menu;
                        if open && !al.uri.is_empty() {
                            self.open(ui.ctx, &al.uri)
                        }
                    }
                    continue;
                }
                C::Added => format_added_at(&t.added_at),
                C::By => {
                    if let Some(m) = by.filter(|m| !m.username.is_empty()) {
                        if link_text_ex(ui, id.with("by"), a, library::member_name(m), size, Weight::Regular, color).0 {
                            self.go(Route::User(format!("spotify:user:{}", m.username)))
                        }
                    }
                    continue;
                }
                C::Plays => t.playcount.map(format_count).unwrap_or_default(),
                C::Mine => {
                    let n = self.v.meter.own.of(&t.uri);
                    if n == 0 {
                        // Nobody knows about the time before it was counted.
                        ui.opacity *= 0.5;
                        "–".to_owned()
                    } else {
                        format_count(n as u64)
                    }
                }
                C::Lists => {
                    let (n, names) = self.labels(&t.uri);
                    if n == 0 {
                        ui.opacity *= 0.5;
                        "–".to_owned()
                    } else {
                        names
                    }
                }
                C::Tags => self.v.stars.of(&t.uri).tags.iter().map(|t| &**t).collect::<Vec<_>>().join(", "),
                C::Stars => {
                    let n = self.v.stars.of(&t.uri).stars;
                    // Those that could be given are only there under the pointer and the keyboard.
                    let near = self.over(ui, b) || ui.ctx.has_focus(ui.make_id((id, "stars")));
                    let quiet = ui.ctx.animate_bool(id.with("near"), near, Tuning::SNAP).clamp(0., 1.);
                    if let Some(n) = dials::stars(ui, (id, "stars"), a, 16., Some(n), quiet, tr("Your stars")) {
                        self.give_stars(ui.ctx, t, n)
                    }
                    continue;
                }
                C::Released => {
                    let day = self.v.facts.days.get(&mark(&t.uri)).copied();
                    self.fact_comes(ui, id, c, a, day.is_some(), t, DAYS);
                    day.map(day_label).unwrap_or_default()
                }
                C::Tempo | C::Key => {
                    let tempo = self.tempo(&t.uri).cloned();
                    self.fact_comes(ui, id, c, a, tempo.is_some(), t, TEMPOS);
                    match (tempo, c.column) {
                        (Some(tempo), C::Key) => {
                            mixer::key_chip(ui, a, &tempo);
                            continue;
                        }
                        (tempo, _) => tempo.map(|t| format!("{:.0}", t.bpm)).unwrap_or_default(),
                    }
                }
            };
            if c.column.right() {
                right(ui, sub(b, c.x, 0., c.w - 20., b.height()), &words, size, Weight::Regular, color)
            } else {
                text(ui, a, &words, size, Weight::Regular, color)
            }
        }
        ui.opacity = old;
        asked
    }
    /// Lets what was asked for come in softly, over a mark that stands for it until then.
    fn fact_comes(&mut self, ui: &mut Ui, id: Id, c: &Cell, a: Rect, there: bool, t: &Track, what: usize) {
        let shown = ui.ctx.animate_bool(id.with(("fact", c.column)), there, Tuning::new(0.4, 1.)).clamp(0., 1.);
        if shown < 1. && self.v.facts.asked[what].get(&mark(&t.uri)) == Some(&false) {
            ui.painter().fill(rect(a.left(), a.center().y - 4., (a.width() * 0.5).min(34.), 8.), Corner::Capsule, Color::white(0.07 * (1. - shown)))
        }
        ui.opacity *= shown
    }
    /// How often the listener played this song here, in words. Nothing for one that was not.
    pub fn own_plays_line(&self, t: &Track) -> Option<String> {
        let n = self.v.meter.own.of(&t.uri);
        (n > 0).then(|| i18n::tn("You played it {count} time", "You played it {count} times", n as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_are_put_in_order_by_who_added_them() {
        let who = |n: &str| PlaylistMember { name: n.to_uppercase(), username: n.into() };
        let by: Vec<_> = ["bo", "", "ann", "bo"].map(who).into();
        assert_eq!(by_person(&by, 5, false), [2, 0, 3, 1, 4], "nobody comes last");
        assert_eq!(by_person(&by, 5, true), [0, 3, 2, 1, 4]);
        assert!(several(&by) && !several(&[who("ann"), who(""), who("ann")]) && !several(&[]));
    }
    #[test]
    fn a_choice_of_columns_is_kept_and_an_unknown_one_does_no_harm() {
        let mut c = Choice::default();
        assert!(c.untouched() && c.wants(C::Album, true) && !c.wants(C::Mine, false));
        c.toggle(C::Mine, false);
        c.toggle(C::Album, true);
        c.toggle(C::Tempo, false);
        assert!(c.wants(C::Mine, false) && !c.wants(C::Album, true));
        assert_eq!(c.on, [C::Mine, C::Tempo], "the last one is at the end");
        let text = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Choice>(&text).unwrap(), c);
        c.toggle(C::Mine, false);
        c.toggle(C::Tempo, false);
        c.toggle(C::Album, true);
        assert_eq!((c.on, c.off), (vec![C::Album], vec![]));
        let later: Choice = serde_json::from_str(r#"{"on":["mine","taste"],"off":["key"],"more":1}"#).unwrap();
        assert_eq!((later.on, later.off), (vec![C::Mine], vec![C::Key]));
        assert!(serde_json::from_str::<Extras>("{}").unwrap().columns.iter().all(Choice::untouched));
        let mut old: Extras = serde_json::from_str(r#"{"song_hidden":[[false,true],[true,false]]}"#).unwrap();
        convert(&mut old);
        assert!(!old.columns[0].wants(C::Added, true) && old.columns[0].wants(C::Album, true));
        assert!(!old.columns[1].wants(C::Artist, true) && old.columns[1].wants(C::Plays, true));
        assert_eq!(old.song_hidden, [[false; 2]; 2]);
    }
    #[test]
    fn a_narrow_list_keeps_what_was_chosen_last() {
        let all = [(C::Mine, 100., 150.), (C::Released, 112., 150.), (C::Album, 186., 204.), (C::Added, 132., 204.)];
        assert_eq!(fitting(1000., &all), [C::Mine, C::Released, C::Album, C::Added]);
        assert_eq!(fitting(610., &all), [C::Mine, C::Released, C::Album]);
        assert_eq!(fitting(370., &all), [C::Mine, C::Released]);
        assert_eq!(fitting(260., &all), [C::Mine]);
        assert_eq!(fitting(200., &all), []);
        // A narrow one goes where a wide one does not.
        assert_eq!(fitting(550., &[(C::Album, 186., 204.), (C::Added, 200., 204.), (C::Tempo, 76., 204.)]), [C::Album, C::Tempo]);
    }
    #[test]
    fn songs_without_a_value_come_last_either_way() {
        let v = [Some(3.), None, Some(9.), Some(3.), Some(1.)];
        assert_eq!(ordered(&v, false), [4, 0, 3, 2, 1]);
        assert_eq!(ordered(&v, true), [2, 0, 3, 4, 1]);
        assert!(wheel("8A") < wheel("8B") && wheel("8B") < wheel("9A") && wheel("9A") < wheel("10A") && wheel("").is_none());
    }
    #[test]
    fn days_of_releases_are_told_apart_as_numbers() {
        let n = |d: u32| (d - 16_000_000.min(d)) as f32;
        assert!(n(20110304) < n(20110305) && n(19980000) < n(19980101) && n(20261231) < n(20270101));
        i18n::set(i18n::Language::English);
        assert_eq!((day_label(20110304), day_label(19980000)), ("Mar 4, 2011".into(), "1998".into()));
    }
    #[test]
    fn own_plays_are_read_once_and_counted_on() {
        let mut own = Own::default();
        own.add("a", true, 7, 0);
        assert_eq!(own.of("a"), 0, "nobody asked yet");
        let wait = |own: &mut Own, lines: u64, songs: &[(&str, u32)]| {
            let songs: Counted = (songs.iter().map(|(u, n)| (mark(u), (*n, 6))).collect(), Some(5));
            for _ in 0..500 {
                let songs = songs.clone();
                own.look(lines, move || songs);
                if !own.waits() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(2))
            }
            panic!("it never came")
        };
        wait(&mut own, 1, &[("a", 2)]);
        assert_eq!((own.plays("a"), own.plays("b")), (Some((2, Some(6))), Some((0, None))));
        own.add("a", true, 9, 1);
        own.add("b", false, 9, 2);
        assert_eq!(own.plays("a"), Some((3, Some(9))));
        assert_eq!((own.of("a"), own.of("b"), own.lines), (3, 0, Some(3)));
        // Something else wrote to the file: it is read again.
        wait(&mut own, 9, &[("a", 40)]);
        assert_eq!((own.of("a"), own.since), (40, Some(5)));
    }
    #[test]
    fn what_failed_is_asked_for_again_later() {
        let mut f = Facts::default();
        let songs = ["spotify:track:a", "spotify:track:b", "spotify:local:c", "spotify:track:a"];
        assert_eq!(f.missing(DAYS, songs.into_iter()), ["spotify:track:a", "spotify:track:b"]);
        assert!(f.missing(DAYS, songs.into_iter()).is_empty());
        let all: Vec<Track> = songs[..2].iter().map(|u| Track { uri: u.to_string(), ..Default::default() }).collect();
        assert!(f.coming(DAYS, &all) && !f.coming(TEMPOS, &all));
        f.answered(DAYS, vec![mark(songs[0])], true);
        f.answered(DAYS, vec![mark(songs[1])], false);
        assert!(!f.coming(DAYS, &all));
        assert!(f.missing(DAYS, songs.into_iter()).is_empty(), "not at once");
        f.failed[DAYS] = None;
        assert_eq!(f.missing(DAYS, songs.into_iter()), ["spotify:track:b"]);
    }
}
