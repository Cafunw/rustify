//! Adds up what was listened to: over the last days, over a month or a year next to the one before it, and for one song.
use super::*;
use stats::Piece;
use std::collections::BTreeMap;

/// How many songs, artists and albums are listed.
pub const TOP: usize = 10;
/// And how many songs can be played or go into a playlist.
const MIX: usize = 50;
/// The fewest and the most months that are shown. Of a longer time there is a bar for each year.
const MONTHS: (i64, i64) = (6, 36);
/// The weeks whose days have a place of their own.
pub const WEEKS: i64 = 26;

/// What was played most: an artist, or an album.
#[derive(Clone, Debug, Default)]
pub struct Fan {
    pub who: ArtistRef,
    pub plays: u64,
    pub ms: u64,
    /// Whose album it is.
    pub by: Option<ArtistRef>,
    /// The cover of the album, or of the song of this artist that was played most.
    pub art: ImageSet,
}
/// What a bar stands for. It begins on the day that it has.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Step {
    #[default]
    Day,
    Month,
    Year,
}
impl Step {
    fn of(self, day: i64) -> i64 {
        match self {
            Step::Day => day,
            Step::Month => month_of(day),
            Step::Year => civil_from_days(day).0,
        }
    }
    fn first(self, n: i64) -> i64 {
        match self {
            Step::Day => n,
            Step::Month => first_of(n),
            Step::Year => days_from_civil(n, 1, 1),
        }
    }
}
/// What was heard in one of the periods.
#[derive(Clone, Default)]
pub struct Sum {
    pub ms: u64,
    pub plays: u64,
    pub songs: usize,
    pub artists: usize,
    pub albums: usize,
    pub top: Vec<Track>,
    pub fans: Vec<Fan>,
    pub records: Vec<Fan>,
    /// The time of each day, month or year.
    pub bars: Vec<(i64, u64)>,
    pub step: Step,
    /// The time in each hour of the day, and on each day of the week from Monday on.
    pub hours: [u64; 24],
    pub week: [u64; 7],
    /// The day with most of it.
    pub best: Option<(i64, u64)>,
    /// How many days had music, and how many of them followed each other at most.
    pub days: usize,
    pub row: usize,
}
#[derive(Clone, Default)]
pub struct Sums {
    /// The last 7 days, the last 30 days, and all of it.
    pub periods: [Sum; 3],
    /// The days around this one in an earlier year, and how many years ago that is.
    pub then: Option<(i64, Sum)>,
    pub since: Option<i64>,
    /// The time of each of the last days, beginning with a Monday.
    pub heat: Vec<(i64, u64)>,
    /// How many plays Spotify told of, and the days of the first and the last one.
    pub past: Option<(u64, i64, i64)>,
}

pub fn month_of(day: i64) -> i64 {
    let (y, m, _) = civil_from_days(day);
    y * 12 + m - 1
}
/// The first day of a month.
pub fn first_of(month: i64) -> i64 {
    days_from_civil(month.div_euclid(12), month.rem_euclid(12) + 1, 1)
}
/// 0 for a Monday. The first day of 1970 was a Thursday.
pub fn weekday(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}

#[derive(Default)]
struct Count {
    ms: u64,
    plays: u64,
    songs: HashMap<String, (Piece, u64, u64)>,
    fans: HashMap<String, Fan>,
    records: HashMap<String, (Fan, u64)>,
    days: BTreeMap<i64, u64>,
    hours: [u64; 24],
    week: [u64; 7],
}
fn key<'a>(uri: &'a str, name: &'a str) -> &'a str {
    if uri.is_empty() { name } else { uri }
}
impl Count {
    fn add(&mut self, p: &Piece, day: i64) {
        let plays = p.play as u64;
        self.ms += p.ms;
        *self.days.entry(day).or_default() += p.ms;
        self.week[weekday(day)] += p.ms;
        self.hours[(stats::local(p.at) / 3600 % 24) as usize] += p.ms;
        if p.speech {
            return;
        }
        self.plays += plays;
        let s = match self.songs.get_mut(&p.uri) {
            Some(s) => s,
            None => self.songs.entry(p.uri.clone()).or_insert_with(|| (p.clone(), 0, 0)),
        };
        (s.1, s.2) = (s.1 + plays, s.2 + p.ms);
        if s.0.art.is_empty() {
            s.0.art = p.art.clone()
        }
        for (uri, name) in &p.by {
            let f = self.fans.entry(key(uri, name).to_owned()).or_default();
            f.who = ArtistRef { uri: uri.clone(), name: name.clone() };
            (f.plays, f.ms) = (f.plays + plays, f.ms + p.ms)
        }
        let (uri, name) = &p.album;
        if !name.is_empty() {
            let by = p.by.first();
            let id = if uri.is_empty() { format!("{name}\n{}", by.map_or("", |a| &a.1)) } else { uri.clone() };
            let (r, most) = self.records.entry(id).or_default();
            (r.plays, r.ms) = (r.plays + plays, r.ms + p.ms);
            if s.1 > *most || r.who.name.is_empty() {
                // The song that was played most says whose it is, as others can have guests.
                *most = s.1;
                r.who = ArtistRef { uri: uri.clone(), name: name.clone() };
                r.by = by.map(|(uri, name)| ArtistRef { uri: uri.clone(), name: name.clone() });
                r.art = art(&p.art)
            }
        }
    }
    /// `bars` are the numbers of the days, months or years that are shown.
    fn sum(self, step: Step, bars: impl Iterator<Item = i64>) -> Sum {
        let mut time: HashMap<i64, u64> = HashMap::new();
        self.days.iter().for_each(|(day, ms)| *time.entry(step.of(*day)).or_default() += ms);
        let bars = bars.map(|n| (step.first(n), time.get(&n).copied().unwrap_or(0))).collect();
        let mut songs: Vec<_> = self.songs.into_values().filter(|s| s.1 > 0).collect();
        songs.sort_by(|a, b| (b.1, b.2).cmp(&(a.1, a.2)).then_with(|| a.0.title.cmp(&b.0.title)));
        let sorted = |all: &mut dyn Iterator<Item = Fan>| {
            let mut all: Vec<Fan> = all.filter(|f| f.plays > 0).collect();
            let known = all.len();
            all.sort_by(|a, b| (b.plays, b.ms).cmp(&(a.plays, a.ms)).then_with(|| a.who.name.cmp(&b.who.name)));
            all.truncate(MIX);
            (all, known)
        };
        let (mut fans, artists) = sorted(&mut self.fans.into_values());
        let (records, albums) = sorted(&mut self.records.into_values().map(|r| r.0));
        for f in fans.iter_mut().take(TOP) {
            let own = songs.iter().find(|s| !s.0.art.is_empty() && s.0.by.iter().any(|a| key(&a.0, &a.1) == key(&f.who.uri, &f.who.name)));
            f.art = own.map(|s| art(&s.0.art)).unwrap_or_default()
        }
        let (mut row, mut most, mut last) = (0, 0, i64::MIN);
        for day in self.days.keys() {
            row = if last + 1 == *day { row + 1 } else { 1 };
            most = most.max(row);
            last = *day
        }
        Sum {
            ms: self.ms,
            plays: self.plays,
            songs: songs.len(),
            artists,
            albums,
            top: songs.iter().take(MIX).map(|s| s.0.track(s.1)).collect(),
            fans,
            records,
            bars,
            step,
            hours: self.hours,
            week: self.week,
            best: self.days.iter().max_by_key(|d| d.1).map(|d| (*d.0, *d.1)),
            days: self.days.len(),
            row: most,
        }
    }
}
fn art(url: &str) -> ImageSet {
    let source = |url: &str| ImageSource { url: url.into(), width: None, height: None };
    ImageSet { sources: Some(url).filter(|u| !u.is_empty()).map(source).into_iter().collect() }
}
/// Adds up the lines of the file for somebody who looks at them on the day `today`.
pub fn sums(pieces: impl Iterator<Item = Piece>, today: i64) -> Sums {
    let mut all: [Count; 3] = Default::default();
    let mut years: BTreeMap<i64, Count> = Default::default();
    let mut since: Option<i64> = None;
    let mut past = None;
    let monday = today - weekday(today) as i64 - (WEEKS - 1) * 7;
    let mut heat = vec![0; (today - monday + 1) as usize];
    for p in pieces {
        since = Some(since.map_or(p.day, |s| s.min(p.day)));
        if p.past && p.play {
            let (n, from, to) = past.unwrap_or((0, p.day, p.day));
            past = Some((n + 1, from.min(p.day), to.max(p.day)))
        }
        // A clock that was wrong for a while must not hide what was heard then.
        let day = p.day.min(today);
        for (n, c) in all.iter_mut().enumerate() {
            if day > today - [7, 30, i64::MAX / 2][n] {
                c.add(&p, day)
            }
        }
        if let Some(ago) = once::years_back(day, today) {
            years.entry(ago).or_default().add(&p, day)
        }
        if let Some(ms) = usize::try_from(day - monday).ok().and_then(|n| heat.get_mut(n)) {
            *ms += p.ms
        }
    }
    let first = since.unwrap_or(today).min(today);
    let now = month_of(today);
    let from = month_of(first).min(now - MONTHS.0 + 1);
    let [week, month, whole] = all;
    let whole = if now - from < MONTHS.1 { whole.sum(Step::Month, from..=now) } else { whole.sum(Step::Year, civil_from_days(first).0..=civil_from_days(today).0) };
    // The last year in which enough was played.
    let then = years.into_iter().find_map(|(ago, c)| {
        let day = once::back(today, ago);
        let s = c.sum(Step::Day, day - once::AROUND..=day + once::AROUND);
        once::enough(s.songs).then_some((ago, s))
    });
    let heat = heat.into_iter().enumerate().map(|(n, ms)| (monday + n as i64, ms)).collect();
    Sums { periods: [week.sum(Step::Day, today - 6..=today), month.sum(Step::Day, today - 29..=today), whole], then, since, heat, past }
}

/// A year, or one of its months.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub year: i64,
    /// From 1 to 12.
    pub month: Option<i64>,
}
impl Span {
    /// Its first and its last day.
    pub fn days(self) -> (i64, i64) {
        match self.month {
            Some(m) => (days_from_civil(self.year, m, 1), first_of(self.year * 12 + m) - 1),
            None => (days_from_civil(self.year, 1, 1), days_from_civil(self.year + 1, 1, 1) - 1),
        }
    }
    pub fn before(self) -> Self {
        match self.month {
            Some(1) => Self { year: self.year - 1, month: Some(12) },
            Some(m) => Self { month: Some(m - 1), ..self },
            None => Self { year: self.year - 1, month: None },
        }
    }
}
/// The place that something had before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Moved {
    New,
    Up(usize),
    Down(usize),
    Same,
}
/// A year or a month, next to the one before it.
#[derive(Clone, Default)]
pub struct Recap {
    pub span: Span,
    pub now: Sum,
    /// The one before. While this one goes on, only as much of that as has passed of this.
    pub before: Option<Sum>,
    /// Whether it goes on.
    pub runs: bool,
    /// How the places of the songs, artists and albums that are listed have changed.
    pub moved: [Vec<Option<Moved>>; 3],
    /// Artists that were heard for the first time, and the one of them that was played most.
    pub new: usize,
    pub find: Option<Fan>,
    /// The months of this year in which something was heard, and the first and the last year with something.
    pub months: [bool; 12],
    pub years: (i64, i64),
    pub heat: Vec<(i64, u64)>,
}
pub fn recap(pieces: impl Iterator<Item = Piece>, span: Span, today: i64) -> Recap {
    let (from, to) = span.days();
    let runs = (from..=to).contains(&today);
    let (from_before, mut to_before) = span.before().days();
    if runs {
        to_before = to_before.min(from_before + today - from)
    }
    let (mut now, mut before) = (Count::default(), Count::default());
    // When each artist was heard first.
    let mut first: HashMap<String, i64> = HashMap::new();
    let mut months = [false; 12];
    let mut years: Option<(i64, i64)> = None;
    for p in pieces {
        let day = p.day.min(today);
        let year = civil_from_days(day).0;
        years = Some(years.map_or((year, year), |(a, b)| (a.min(year), b.max(year))));
        if year == span.year {
            months[month_of(day).rem_euclid(12) as usize] = true
        }
        if !p.speech && p.play {
            for (uri, name) in &p.by {
                match first.get_mut(key(uri, name)) {
                    Some(f) => *f = day.min(*f),
                    None => _ = first.insert(key(uri, name).to_owned(), day),
                }
            }
        }
        if (from..=to).contains(&day) {
            now.add(&p, day)
        } else if (from_before..=to_before).contains(&day) {
            before.add(&p, day)
        }
    }
    let years = years.unwrap_or((span.year, span.year));
    let heat = (from..=to).map(|d| (d, now.days.get(&d).copied().unwrap_or(0))).collect();
    let now = match span.month {
        Some(_) => now.sum(Step::Day, from..=to),
        None => now.sum(Step::Month, month_of(from)..=month_of(to)),
    };
    let before = Some(before.sum(Step::Day, 0..=0)).filter(|b| b.plays > 0);
    // In the first year of all everybody is new.
    let known = first.values().any(|d| *d < from);
    let new = |f: &&Fan| known && first.get(key(&f.who.uri, &f.who.name)).is_some_and(|d| *d >= from);
    let find = now.fans.iter().find(new).cloned();
    let new = if known { first.values().filter(|d| (from..=to).contains(d)).count() } else { 0 };
    fn places<'a>(now: impl Iterator<Item = &'a str>, before: Option<Vec<&'a str>>) -> Vec<Option<Moved>> {
        let moved = |(n, id): (usize, &str)| {
            Some(match before.as_ref()?.iter().position(|b| *b == id) {
                None => Moved::New,
                Some(b) if b > n => Moved::Up(b - n),
                Some(b) if b < n => Moved::Down(n - b),
                Some(_) => Moved::Same,
            })
        };
        now.take(TOP).enumerate().map(moved).collect()
    }
    fn ids(all: &[Fan]) -> impl Iterator<Item = &str> {
        all.iter().map(|f| key(&f.who.uri, &f.who.name))
    }
    let b = before.as_ref();
    let moved = [
        places(now.top.iter().map(|t| t.uri.as_str()), b.map(|b| b.top.iter().map(|t| t.uri.as_str()).collect())),
        places(ids(&now.fans), b.map(|b| ids(&b.fans).collect())),
        places(ids(&now.records), b.map(|b| ids(&b.records).collect())),
    ];
    Recap { span, now, runs, moved, new, find, months, years, heat, before }
}

/// What the listener has had with one song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bond {
    pub plays: u64,
    pub ms: u64,
    /// The day it was heard first, and the last one.
    pub first: i64,
    pub last: i64,
    /// How often it was played in each of the last months, from the first of them on.
    pub months: Vec<(i64, u64)>,
}
pub fn bond(pieces: impl Iterator<Item = Piece>, uri: &str, today: i64) -> Option<Bond> {
    let mut b = Bond { first: i64::MAX, last: i64::MIN, ..Default::default() };
    let mut months: HashMap<i64, u64> = HashMap::new();
    for p in pieces.filter(|p| p.uri == uri) {
        let day = p.day.min(today);
        b.ms += p.ms;
        if p.play {
            b.plays += 1;
            (b.first, b.last) = (b.first.min(day), b.last.max(day));
            *months.entry(month_of(day)).or_default() += 1
        }
    }
    let now = month_of(today);
    let from = month_of(b.first.min(today)).clamp(now - 35, now - 11);
    b.months = (from..=now).map(|m| (first_of(m), months.get(&m).copied().unwrap_or(0))).collect();
    (b.plays > 0).then_some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(uri: &str, by: &str, day: i64, ms: u64, play: bool) -> Piece {
        Piece {
            at: (day * 86_400) as u64,
            day,
            ms,
            play,
            uri: uri.into(),
            title: uri.into(),
            by: vec![(format!("artist:{by}"), by.into())],
            album: (String::new(), format!("album of {by}")),
            art: format!("cover of {uri}"),
            len: 200_000,
            ..Default::default()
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
        assert_eq!((week.plays, week.songs, week.artists, week.albums, week.ms), (2, 2, 2, 2, 860_000));
        assert_eq!((week.bars.len(), week.bars[6], week.bars[0]), (7, (today, 760_000), (today - 6, 100_000)));
        assert_eq!((week.best, week.days, week.row), (Some((today, 760_000)), 2, 1));
        assert_eq!((month.plays, month.bars.len(), month.bars[0].1, month.row), (4, 30, 100_000, 2));
        assert_eq!(month.top.iter().map(|t| t.uri.as_str()).collect::<Vec<_>>(), ["b", "a", "c"], "by plays, then by time");
        assert_eq!((whole.plays, whole.songs, d.since, whole.step), (5, 3, Some(today - 200), Step::Month));
        assert_eq!(whole.bars.len(), 8, "August to March");
        assert_eq!(whole.bars[0], (days_from_civil(2025, 8, 1), 100_000));
        assert_eq!((whole.fans[0].who.name.as_str(), whole.records[0].who.name.as_str()), ("x", "album of x"));
        assert_eq!(whole.fans[0].art.sources[0].url, "cover of c", "of the song of this artist that was played most");
        assert!(whole.fans.iter().chain(&whole.records).all(|f| !f.who.name.contains("host")));
        // The tenth was a Tuesday.
        assert_eq!((weekday(today), week.week[1], week.week[2]), (1, 760_000, 100_000));
        assert_eq!(week.hours.iter().sum::<u64>(), week.ms);
        assert_eq!((weekday(d.heat[0].0), d.heat.len(), d.heat.last()), (0, 25 * 7 + 2, Some(&(today, 760_000))));
        assert_eq!(sums(std::iter::empty(), today).periods[2].bars.len(), 6);
        let old = sums([song("a", "x", days_from_civil(2019, 5, 1), 9, true)].into_iter(), today);
        assert_eq!((old.periods[2].step, old.periods[2].bars.len(), old.periods[2].bars[0]), (Step::Year, 8, (days_from_civil(2019, 1, 1), 9)));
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
    fn a_year_stands_next_to_as_much_of_the_one_before() {
        let day = days_from_civil;
        let today = day(2026, 3, 10);
        let all = || {
            [
                song("a", "x", day(2025, 1, 5), 1000, true),
                song("a", "x", day(2025, 1, 6), 1000, true),
                song("b", "y", day(2025, 3, 10), 1000, true),
                // Later in the year than today.
                song("c", "z", day(2025, 3, 11), 1000, true),
                song("b", "y", day(2026, 1, 1), 2000, true),
                song("b", "y", day(2026, 1, 2), 2000, true),
                song("a", "x", day(2026, 3, 10), 2000, true),
                song("d", "new", day(2026, 3, 10), 1000, true),
            ]
            .into_iter()
        };
        let r = recap(all(), Span { year: 2026, month: None }, today);
        let before = r.before.as_ref().unwrap();
        assert_eq!((r.runs, r.now.plays, before.plays, r.now.bars.len(), r.heat.len()), (true, 4, 3, 12, 365));
        assert_eq!(r.moved[0], [Some(Moved::Up(1)), Some(Moved::Down(1)), Some(Moved::New)]);
        assert_eq!((r.new, r.find.as_ref().map(|f| f.who.name.as_str())), (1, Some("new")));
        assert_eq!((r.years, &r.months[..4]), ((2025, 2026), &[true, false, true, false][..]));
        let r = recap(all(), Span { year: 2025, month: None }, today);
        assert_eq!((r.runs, r.now.plays, r.before.is_none(), r.new), (false, 4, true, 0), "the first year has nothing before it");
        assert_eq!(r.moved[0], [None; 3]);
        // A month, and the one before it as far as it had got by then.
        let r = recap(all(), Span { year: 2026, month: Some(1) }, today);
        assert_eq!((r.runs, r.now.plays, r.now.bars.len(), r.before.is_none()), (false, 2, 31, true));
        let january = Span { year: 2026, month: Some(1) };
        assert_eq!((january.before(), january.days().1), (Span { year: 2025, month: Some(12) }, day(2026, 1, 31)));
        assert_eq!(Span { year: 2028, month: Some(2) }.days(), (day(2028, 2, 1), day(2028, 2, 29)));
    }
    #[test]
    fn a_song_has_a_past_of_its_own() {
        let today = days_from_civil(2026, 3, 10);
        let all = [song("a", "x", today - 400, 1000, true), song("a", "x", today, 1000, true), song("a", "x", today, 500, false), song("b", "x", today, 1000, true)];
        let b = bond(all.clone().into_iter(), "a", today).unwrap();
        assert_eq!((b.plays, b.ms, b.first, b.last), (2, 2500, today - 400, today));
        assert_eq!((b.months.len(), b.months[0].1, b.months.last().unwrap().1), (14, 1, 1));
        assert_eq!(bond(all.into_iter(), "b", today).unwrap().months.len(), 12, "a year at least");
        assert_eq!(bond(std::iter::empty(), "b", today), None);
    }
}
