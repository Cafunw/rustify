//! The own past of the listener: what was played around this day in an earlier year, and the albums of the library
//! that came out on it. Both are shelves on Home, and the first is a period of its own among the stats.
use super::*;
use rustify_core::released::RELEASED_BATCH;

/// Days before and after the day itself that belong to it.
pub const AROUND: i64 = 3;
/// With fewer songs a year is not worth a shelf.
const SONGS: usize = 5;
/// A birthday is told for this many days.
const TOLD: i64 = 6;
const CARDS: usize = 20;
/// Where the shelves are on Home, below those that people go to every day.
const PLACE: usize = 2;
/// What the shelves are called in the list of a page.
pub const PLAYED: &str = "rustify:once:played";
const BORN: &str = "rustify:once:born";

/// An album, how old it is, and for how many days.
#[derive(Clone, Debug, PartialEq)]
pub struct Birthday {
    uri: String,
    years: i64,
    ago: i64,
}
pub enum News {
    /// The songs of an earlier year, and how long that is ago.
    Songs(Option<(i64, Vec<Track>)>),
    Albums(Vec<Birthday>),
}
/// What is known of the past for one day.
#[derive(Default)]
pub struct Once {
    songs_of: Option<i64>,
    albums_of: Option<i64>,
    songs: Option<(i64, Vec<Track>)>,
    albums: Vec<Birthday>,
}

/// The same day `years` earlier.
pub fn back(today: i64, years: i64) -> i64 {
    let (y, m, d) = civil_from_days(today);
    days_from_civil(y - years, m, d)
}
/// How many years ago something was, if that was around the day of today.
pub fn years_back(day: i64, today: i64) -> Option<i64> {
    let years = ((today - day) as f64 / 365.2425).round() as i64;
    (years > 0 && (day - back(today, years)).abs() <= AROUND).then_some(years)
}
/// Whether so many songs of a year are enough to show.
pub fn enough(songs: usize) -> bool {
    songs >= SONGS
}
pub fn title(years: i64) -> String {
    if years == 1 { tr("A year ago").into() } else { i18n::tn("{count} year ago", "{count} years ago", years as u64) }
}
/// How old something is that came out on `day`, a number like 20110304, and since how many days it is.
fn birthday(day: u32, today: i64) -> Option<(i64, i64)> {
    let (year, month, day) = ((day / 10_000) as i64, (day / 100 % 100) as i64, (day % 100) as i64);
    if month == 0 || day == 0 {
        return None;
    }
    let now = civil_from_days(today).0;
    // In the first days of January it may have been last year.
    [now, now - 1].into_iter().map(|y| (y - year, today - days_from_civil(y, month, day))).find(|(years, ago)| *years > 0 && (0..=TOLD).contains(ago))
}

impl Jobs {
    fn past_songs(&self, file: Option<PathBuf>, today: i64) {
        let j = self.clone();
        std::thread::spawn(move || j.send(Event::Once(News::Songs(stats::songs_back_then(file, today)))));
    }
    /// Looks for birthdays among these albums. The days they came out are kept, as they never change.
    fn birthdays(&self, albums: Vec<String>, today: i64) {
        let j = self.clone();
        let sp = rustify_core::SpClient::new(self.api.clone());
        tokio::spawn(async move {
            let file = cover_cache::dir().with_file_name("albums-released.json");
            let from = file.clone();
            let kept = tokio::task::spawn_blocking(move || serde_json::from_slice(&std::fs::read(from).ok()?).ok()).await;
            let mut days: HashMap<String, u32> = kept.ok().flatten().unwrap_or_default();
            let new: Vec<String> = albums.iter().filter(|u| !days.contains_key(*u)).cloned().collect();
            for some in new.chunks(RELEASED_BATCH) {
                #[cfg(feature = "lab")]
                if lab::fixture::active() {
                    days.extend(lab::fixture::albums_released(some, today));
                    continue;
                }
                let Ok(found) = sp.albums_released(some).await else { break };
                // Those that nobody knows the day of are not asked for again.
                days.extend(some.iter().map(|u| (u.clone(), found.get(u).copied().unwrap_or(0))))
            }
            let mut all: Vec<Birthday> = albums.iter().filter_map(|u| birthday(*days.get(u)?, today).map(|(years, ago)| Birthday { uri: u.clone(), years, ago })).collect();
            all.sort_by_key(|b| (b.ago, -b.years));
            j.send(Event::Once(News::Albums(all)));
            if !new.is_empty() && !cfg!(test) {
                let _ = tokio::task::spawn_blocking(move || std::fs::write(file, serde_json::to_vec(&days).unwrap_or_default())).await;
            }
        });
    }
}

impl Desk {
    /// Looks once a day what there is, for somebody who is on Home.
    pub fn look_back(&mut self) {
        let home = Route::home();
        if self.extra.no_past || self.route != home || !self.pages.contains_key(&home) {
            return;
        }
        let today = stats::day_of(session::now_ms() / 1000);
        if self.v.once.songs_of.replace(today) != Some(today) {
            self.jobs.past_songs(self.v.meter.file.clone(), today)
        }
        if self.v.once.albums_of != Some(today) && self.pages.contains_key(&Route::library()) {
            self.v.once.albums_of = Some(today);
            let albums: Vec<String> = self.library().iter().filter(|i| i.kind == LibraryKind::Album).map(|i| i.uri.clone()).collect();
            if !albums.is_empty() {
                self.jobs.birthdays(albums, today)
            }
        }
    }
    /// The stats are not those from before: some came from elsewhere, or all are gone.
    pub fn past_changed(&mut self) {
        self.v.once = Default::default();
        self.put_past_on_home()
    }
    pub fn past_news(&mut self, ctx: &mut Context, news: News) {
        match news {
            News::Songs(songs) => self.v.once.songs = songs,
            News::Albums(all) => self.v.once.albums = all,
        }
        self.put_past_on_home();
        ctx.request_repaint()
    }
    /// Puts the shelves into the page of Home, or takes them out of it.
    pub fn put_past_on_home(&mut self) {
        let shelves = if self.extra.no_past { Vec::new() } else { self.past_shelves() };
        let Some(page) = self.pages.get_mut(&Route::home()) else { return };
        let Page::Home(h) = page.as_ref() else { return };
        let own = |s: &HomeSection| s.uri == PLAYED || s.uri == BORN;
        if shelves.is_empty() && !h.sections.iter().any(own) {
            return;
        }
        let Page::Home(h) = Arc::make_mut(page) else { return };
        h.sections.retain(|s| !own(s));
        let at = PLACE.min(h.sections.len());
        // A Home without shelves says so instead of showing these.
        if at > 0 {
            h.sections.splice(at..at, shelves);
        }
    }
    fn past_shelves(&self) -> Vec<HomeSection> {
        let o = &self.v.once;
        let shelf = |uri: &str, title: String, cards: Vec<Card>| HomeSection { uri: uri.into(), title, cards, ..Default::default() };
        let mut all = Vec::new();
        if let Some((years, songs)) = &o.songs {
            let cards: Vec<Card> = songs.iter().filter(|t| !self.track_blocked(t)).take(CARDS).map(as_card).collect();
            if enough(cards.len()) {
                all.push(shelf(PLAYED, title(*years), cards))
            }
        }
        let library: HashMap<&str, &LibraryItem> = self.library().iter().map(|i| (i.uri.as_str(), i)).collect();
        let card = |b: &Birthday| {
            let mut c = library::item_card(library.get(b.uri.as_str())?);
            let day = if b.ago == 0 { tr("Today").into() } else { pages::day(&stats::iso(stats::day_of(session::now_ms() / 1000) - b.ago), false) };
            c.subtitle = format!("{}, {day}", i18n::tn("{count} year", "{count} years", b.years as u64));
            Some(c)
        };
        let cards: Vec<Card> = o.albums.iter().filter_map(card).take(CARDS).collect();
        // One card alone would become a recommendation among others.
        if cards.len() > 1 {
            all.push(shelf(BORN, tr("Album birthdays").into(), cards))
        }
        all
    }
    pub fn past_settings(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Your memories on Home"), !self.extra.no_past) {
            self.extra.no_past ^= true;
            self.put_past_on_home();
            self.save()
        }
        if self.v.settings_query.trim().is_empty() {
            let style = TextStyle::new(14.).wrap(ui.available_width());
            ui.styled_text(tr("What you played around this day in an earlier year, and birthdays of your albums."), style, muted_color());
        }
    }
    /// Next to the title of the top songs: plays them, or makes a playlist of them.
    pub fn top_song_buttons(&mut self, ui: &mut Ui, a: Rect, songs: &[Track], date: Option<String>) {
        const LABEL: &str = "Top songs";
        let name = tr(LABEL);
        let on = self.audio.context_uri.is_empty() && self.audio.context_label == name && self.audio.now_playing.as_ref().is_some_and(|n| songs.iter().any(|t| t.uri == n.uri));
        let plays = on && self.audio.is_playing();
        let (label, i) = if plays { (tr("Pause"), Icon::Pause) } else { (tr("Play"), Icon::Play) };
        let w = button_width(ui, label, 14., 51., 0.);
        if pill(ui, "play-top", sub(a, a.width() - w, 0., w, 32.), label, Some(i), plays) {
            if on { self.toggle() } else { self.start(name, "", songs, 0) }
        }
        let b = sub(a, a.width() - w - 40., 0., 32., 32.);
        if icon(ui, "save-top", b, Icon::PlusCircle, tr("Save as a playlist"), false) {
            let name = date.map_or(name.into(), |d| format!("{name}, {d}"));
            self.new_playlist(ui.ctx, songs.to_vec(), name, b)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_comes_back_every_year_with_some_days_around_it() {
        let day = days_from_civil;
        let today = day(2026, 12, 27);
        assert_eq!(years_back(day(2025, 12, 27), today), Some(1));
        assert_eq!([day(2025, 12, 24), day(2025, 12, 30), day(2025, 12, 23), day(2025, 12, 31)].map(|d| years_back(d, today)), [Some(1), Some(1), None, None]);
        assert_eq!(years_back(day(2016, 12, 28), today), Some(10));
        assert_eq!([today, today + 365, day(2026, 6, 27)].map(|d| years_back(d, today)), [None; 3], "nothing of this year or of a day to come");
        assert_eq!(years_back(day(2025, 12, 30), day(2027, 1, 1)), Some(1), "over the end of a year");
        assert_eq!(back(day(2028, 2, 29), 1), day(2027, 3, 1));
    }
    #[test]
    fn birthdays_are_told_for_a_week() {
        let today = days_from_civil(2027, 1, 2);
        assert_eq!(birthday(20170102, today), Some((10, 0)));
        assert_eq!(birthday(19971230, today), Some((29, 3)), "last year already");
        assert_eq!([20170103, 20161226, 20270102, 20170000, 20170100, 0].map(|d| birthday(d, today)), [None; 6]);
    }
}
