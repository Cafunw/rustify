//! Playlists that fill themselves: with the songs of several lists together, those of them that rules let through, in
//! an order and up to a number. While Rustify runs they are looked after every hour. What the listener has put into one
//! of them by hand stays in it, and what was taken out of it does not come back.
use super::*;
use changes::Change;
use columns::{mark, DAYS};
use dials::Side;
use focus::{today, Part, Sections};
use rules::{Kind, Rules};
use rust_glass::geometry::lerp;
use serde::{Deserialize, Serialize};
use sheet::{comes, words, What, LINE};
use std::{path::PathBuf, rc::Rc, sync::mpsc};
use tokio::sync::oneshot;

/// The first look at them after the start, when everything else is there, and the next ones.
const BEGINS: Duration = Duration::from_secs(25);
const AGAIN: Duration = Duration::from_secs(3600);
/// Until all of the listener's playlists are known.
const SOON: Duration = Duration::from_secs(60);
/// After something was changed that they are made of.
const AFTER_EDIT: Duration = Duration::from_secs(45);
/// After Spotify did not answer.
const LATER: Duration = Duration::from_secs(900);
/// So long nothing new has to be heard about songs before what is still not known counts as such.
const QUIET: Duration = Duration::from_secs(30);
/// And so long after the question for the lists there is no use in waiting.
const PATIENCE: Duration = Duration::from_secs(300);
/// The pause between two lists that Spotify is asked for.
const PAUSE: Duration = Duration::from_millis(400);
/// Of so many of the newest releases there are songs.
const ALBUMS: usize = 30;
/// How many songs a playlist can be told to have.
const COUNTS: [usize; 4] = [25, 50, 100, 250];
/// Spotify takes no more for one.
const FULL: usize = 10_000;
/// Fewer songs than this may always go without a question.
const FEW: usize = 5;
/// What the button of the message stands for that a playlist waits for a yes.
pub const SHOW: u64 = u64::MAX - 5;
/// Height of the line on the page of such a playlist, and the space over it.
const HIGH: f32 = 40.;
const ABOVE: f32 = 14.;

/// Where songs come from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Liked,
    /// A playlist: its address and its name.
    List(String, String),
    /// All that was played on this computer.
    Played,
    /// All that has stars or tags.
    Noted,
    /// The new releases of the artists that the listener follows.
    New,
}
impl Source {
    pub fn of(uri: &str, name: &str) -> Self {
        if pages::is_liked(uri) { Self::Liked } else { Self::List(uri.into(), name.into()) }
    }
    fn label(&self) -> &str {
        match self {
            Self::Liked => tr("Liked Songs"),
            Self::List(_, name) => name,
            Self::Played => tr("Songs you played"),
            Self::Noted => tr("Songs with stars or tags"),
            Self::New => tr("New releases of artists you follow"),
        }
    }
    /// The list that has them, if it is one.
    fn list(&self) -> Option<&str> {
        match self {
            Self::Liked => Some(LIKED),
            Self::List(uri, _) => Some(uri),
            _ => None,
        }
    }
    fn same(&self, other: &Self) -> bool {
        self == other || self.list().is_some() && self.list() == other.list()
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// What is there stays where it is.
    #[default]
    Last,
    Newest,
    Plays,
    Stars,
    Released,
    /// Another one each day.
    Mixed,
}
impl Order {
    const ALL: [Self; 6] = [Self::Last, Self::Newest, Self::Plays, Self::Stars, Self::Released, Self::Mixed];
    fn label(self) -> &'static str {
        match self {
            Self::Last => tr("New songs at the end"),
            Self::Newest => tr("Recently added first"),
            Self::Plays => tr("Most played by you first"),
            Self::Stars => tr("Most stars first"),
            Self::Released => tr("Newest releases first"),
            Self::Mixed => tr("A new order every day"),
        }
    }
}
/// A playlist that fills itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Smart {
    pub uri: String,
    pub name: String,
    /// Whose it is, as a number.
    user: u64,
    pub from: Vec<Source>,
    pub rules: Rules,
    pub order: Order,
    /// So many songs at most. With 0 there can be any number.
    pub most: usize,
    /// Nothing changes before the listener has seen it.
    pub asks: bool,
}
impl Smart {
    /// Whether the songs of this list have something to do with it.
    fn needs(&self, uri: &str) -> bool {
        let list = |r: &rules::Rule| matches!(&r.test, rules::Test::In(u, _) if u == uri);
        self.from.iter().any(|s| s.list() == Some(uri)) || self.rules.all.iter().any(list)
    }
    fn notes(&self) -> bool {
        self.from.contains(&Source::Noted) || self.order == Order::Stars || self.rules.asks(Kind::Tags) || self.rules.asks(Kind::Stars)
    }
}
/// What is remembered of one of them from one look to the next, all songs as numbers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Past {
    /// Those that the rules have put there. All others are from the listener.
    put: HashSet<u64>,
    /// Those that the listener has taken out.
    out: HashSet<u64>,
    /// When that was, in seconds since 1970.
    at: u64,
}
/// What becomes of a playlist.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    songs: Vec<Track>,
    comes: Vec<Track>,
    goes: Vec<Track>,
    moves: bool,
    past: Past,
    /// So many songs are not known well enough yet.
    open: usize,
}
impl Plan {
    /// `now` has the songs that are there, and `wanted` those that shall be, each with whether that is sure. `sort` puts
    /// these in their order.
    fn new(now: &[Track], wanted: Vec<(Track, bool)>, past: Option<&Past>, order: Order, most: usize, sort: impl Fn(&mut Vec<Track>)) -> Self {
        let there: HashSet<u64> = now.iter().map(|t| mark(&t.uri)).collect();
        let is_there = |t: &Track| there.contains(&mark(&t.uri));
        let open = wanted.iter().filter(|w| !w.1).count();
        // What nobody knows yet about a song neither brings it nor takes it away.
        let mut wanted: Vec<Track> = wanted.into_iter().filter(|(t, sure)| *sure || is_there(t)).map(|w| w.0).collect();
        let (mut mine, out): (HashSet<u64>, HashSet<u64>) = match past {
            Some(p) => (there.difference(&p.put).copied().collect(), p.out.union(&p.put).copied().filter(|s| !there.contains(s)).collect()),
            None => {
                let all: HashSet<u64> = wanted.iter().map(|t| mark(&t.uri)).collect();
                (there.difference(&all).copied().collect(), HashSet::new())
            }
        };
        wanted.retain(|t| !out.contains(&mark(&t.uri)) && !mine.contains(&mark(&t.uri)));
        sort(&mut wanted);
        if order == Order::Last {
            wanted.sort_by_cached_key(|t| !is_there(t))
        }
        wanted.truncate(if most == 0 { FULL } else { most });
        let put: HashSet<u64> = wanted.iter().map(|t| mark(&t.uri)).collect();
        if past.is_none() {
            // What the listener had there before stays, however many songs there shall be.
            mine.extend(there.difference(&put))
        }
        let songs = if order == Order::Last {
            let stays = now.iter().filter(|t| mine.contains(&mark(&t.uri)) || put.contains(&mark(&t.uri))).cloned();
            stays.chain(wanted.into_iter().filter(|t| !is_there(t))).collect()
        } else {
            wanted.extend(now.iter().filter(|t| mine.contains(&mark(&t.uri))).cloned());
            sort(&mut wanted);
            wanted
        };
        let comes: Vec<Track> = songs.iter().filter(|t| !is_there(t)).cloned().collect();
        let goes: Vec<Track> = now.iter().filter(|t| !mine.contains(&mark(&t.uri)) && !put.contains(&mark(&t.uri))).cloned().collect();
        let moves = !now.is_empty() && !songs.iter().map(|t| &t.uri).eq(now.iter().map(|t| &t.uri));
        Self { comes, goes, moves, past: Past { put, out, at: session::now_ms() / 1000 }, open, songs }
    }
    fn nothing(&self) -> bool {
        self.comes.is_empty() && self.goes.is_empty() && !self.moves
    }
    /// It takes so much out of a playlist that had `now` songs that something may be wrong.
    fn large(&self, now: usize) -> bool {
        self.goes.len() > FEW && self.goes.len() * 2 > now || self.songs.is_empty() && now > 0
    }
    fn told(&self) -> String {
        let one = |n: usize, one, many| (n > 0).then(|| i18n::tn(one, many, n as u64));
        let all: Vec<String> = [one(self.comes.len(), "{count} song to add", "{count} songs to add"), one(self.goes.len(), "{count} song to remove", "{count} songs to remove")].into_iter().flatten().collect();
        match (all.is_empty(), self.moves) {
            (true, true) => tr("Only the order changes").into(),
            (true, false) => tr("Nothing changes").into(),
            _ => all.join(", "),
        }
    }
    /// The same afterwards.
    fn done(&self, name: &str) -> String {
        let one = |n: usize, one, many| (n > 0).then(|| i18n::tn(one, many, n as u64));
        let all: Vec<String> = [one(self.comes.len(), "{count} song added", "{count} songs added"), one(self.goes.len(), "{count} song removed", "{count} songs removed")].into_iter().flatten().collect();
        let what = if all.is_empty() { tr("new order").to_owned() } else { all.join(", ") };
        tf("“{name}”: {what}", &[("name", &ellipsize(name, 30)), ("what", &what)])
    }
    /// Another number for something else that comes and goes.
    fn sign(&self) -> u64 {
        let sum = |all: &[Track]| all.iter().map(|t| mark(&t.uri)).fold(0u64, u64::wrapping_add);
        sum(&self.comes).wrapping_mul(3).wrapping_add(sum(&self.goes)).wrapping_add(self.moves as u64)
    }
}

/// The songs that playlists are made of, as they are now.
struct Came {
    pages: HashMap<String, Arc<Page>>,
    songs: Arc<[Track]>,
    /// Some of it could not be loaded.
    missing: bool,
}
enum News {
    Past(HashMap<String, Past>),
    /// The answer to the question with this number.
    Came(u64, Came),
}
/// What is asked for.
struct Ask {
    from: Vec<Source>,
    /// Other lists that have to be known.
    more: Vec<String>,
    /// What is here already and new enough.
    have: HashMap<String, Arc<Page>>,
    /// Where the songs that were played are written down, and those with stars or tags.
    heard: Option<PathBuf>,
    noted: Option<oneshot::Receiver<Vec<Track>>>,
}
async fn gather(jobs: Jobs, mut ask: Ask) -> Came {
    let mut missing = false;
    let mut asked = 0;
    let mut lists: Vec<String> = ask.from.iter().filter_map(Source::list).map(str::to_owned).collect();
    lists.append(&mut ask.more);
    let whole = lists.clone();
    let mut albums: Vec<String> = Vec::new();
    if ask.from.contains(&Source::New) {
        match jobs.fetch_fresh(&Route::Home(WHATS_NEW.into())).await {
            Ok(Page::Home(h)) => {
                let cards = h.sections.iter().flat_map(|s| &s.cards).filter(|c| c.uri.starts_with("spotify:album:"));
                albums.extend(cards.map(|c| c.uri.clone()).take(ALBUMS));
                lists.extend(albums.iter().cloned())
            }
            _ => missing = true,
        }
    }
    for uri in lists {
        if ask.have.contains_key(&uri) {
            continue;
        }
        if asked > 0 {
            #[cfg(feature = "lab")]
            let wait = if lab::fixture::active() { Duration::ZERO } else { PAUSE };
            #[cfg(not(feature = "lab"))]
            let wait = PAUSE;
            tokio::time::sleep(wait).await
        }
        asked += 1;
        match jobs.fetch_fresh(&Route::item(&uri)).await {
            Ok(page) => drop(ask.have.insert(uri, Arc::new(page))),
            Err(_) => missing = true,
        }
    }
    missing |= whole.iter().filter_map(|u| ask.have.get(u)).any(|p| partial(p));
    let of = |uri: &str| ask.have.get(uri).and_then(|p| p.playback()).map(|p| p.2.to_vec());
    let mut seen = HashSet::new();
    let mut songs = Vec::new();
    for source in &ask.from {
        let some = match source {
            Source::Liked => of(LIKED),
            Source::List(uri, _) => of(uri),
            Source::Played => {
                let file = ask.heard.take();
                tokio::task::spawn_blocking(move || stats::heard(file)).await.ok()
            }
            Source::Noted => match ask.noted.take() {
                Some(noted) => noted.await.ok(),
                None => None,
            },
            Source::New => Some(albums.iter().filter_map(|a| record(ask.have.get(a)?)).flatten().collect()),
        };
        missing |= some.is_none();
        songs.extend(some.into_iter().flatten().filter(|t| t.uri.starts_with("spotify:track:") && seen.insert(mark(&t.uri))))
    }
    Came { pages: ask.have, songs: songs.into(), missing }
}
/// Whether some songs of a playlist may be missing. When Spotify does not answer as usual they come one by one, and
/// without the ids of their rows.
fn partial(page: &Page) -> bool {
    matches!(page, Page::List(l) if !pages::is_liked(&l.uri) && (l.uids.len() != l.tracks.len() || l.tracks.is_empty() && l.total_tracks > 0))
}
/// The songs of an album, each with what only the page of it says.
fn record(page: &Arc<Page>) -> Option<Vec<Track>> {
    let Page::Album(a) = page.as_ref() else { return None };
    let whole = |t: &Track| Track {
        art: if t.art.pick(64).is_some() { t.art.clone() } else { a.art.clone() },
        album: t.album.clone().or_else(|| Some(AlbumRef { uri: a.uri.clone(), name: a.title.clone() })),
        ..t.clone()
    };
    Some(a.tracks.iter().map(whole).collect())
}

/// One look at a playlist.
struct Run {
    n: u64,
    smart: Smart,
    /// The listener wants it now, and has seen what changes.
    by_hand: bool,
    since: Instant,
    came: Option<Came>,
    /// What was known about songs when they were looked through, how many are not clear, and since when that is all.
    known: Option<u64>,
    open: Vec<Track>,
    quiet: Instant,
    /// One of its lists was edited since the songs were asked for.
    old: bool,
}
/// What becomes true once an edit is saved: the playlist, what is remembered of it, and what is said then.
struct Waits {
    uri: String,
    past: Past,
    said: String,
    /// The playlist is a new one, which opens now.
    new: bool,
}
pub struct State {
    /// Whether they are looked after without being asked.
    pub on: bool,
    /// Where that is written to what is remembered.
    pub file: Option<PathBuf>,
    began: Instant,
    past: HashMap<String, Past>,
    read: bool,
    next: HashMap<String, Instant>,
    run: Option<Run>,
    /// Those that wait for a yes: what would change, and a number for that.
    held: HashMap<String, (String, u64)>,
    /// The one that the last message was about.
    told: String,
    /// A new one that has no address yet, and what is remembered of it.
    born: Option<(Option<Smart>, Past, String)>,
    waits: Option<Waits>,
    back: Option<(u64, usize, Smart)>,
    /// The number of the last question.
    asked: u64,
    /// The new releases do not change any more.
    albums: HashMap<String, Arc<Page>>,
    stars: u64,
    alarm: Option<Instant>,
    write: Option<mpsc::Sender<Vec<u8>>>,
    tx: mpsc::Sender<News>,
    rx: mpsc::Receiver<News>,
}
impl Default for State {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        // Tests have playlists too.
        let file = (!cfg!(test)).then(|| user_data::data_dir().join("smart.json"));
        Self {
            on: !cfg!(test),
            file,
            began: Instant::now(),
            past: HashMap::new(),
            read: false,
            next: HashMap::new(),
            run: None,
            held: HashMap::new(),
            told: String::new(),
            born: None,
            waits: None,
            back: None,
            asked: 0,
            albums: HashMap::new(),
            stars: 0,
            alarm: None,
            write: None,
            tx,
            rx,
        }
    }
}
impl State {
    fn write(&mut self) {
        let Some(file) = &self.file else { return };
        let Ok(text) = serde_json::to_vec(&self.past) else { return };
        let to = self.write.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<Vec<u8>>();
            let file = file.clone();
            std::thread::spawn(move || rx.into_iter().for_each(|text| _ = user_data::write_settings(&file, &text)));
            tx
        });
        let _ = to.send(text);
    }
    /// The songs that are being saved are those of a new one.
    pub fn brings(&self) -> bool {
        self.waits.as_ref().is_some_and(|w| w.new)
    }
    fn soon(&mut self, uri: &str, wait: Duration) {
        let at = Instant::now() + wait;
        let next = self.next.entry(uri.to_owned()).or_insert(at);
        *next = at.min(*next)
    }
}
#[cfg(test)]
impl State {
    /// As if the hour were over for this one.
    pub fn hurry(&mut self, uri: &str) {
        self.on = true;
        self.next.insert(uri.to_owned(), Instant::now());
    }
    pub fn rests(&self) -> bool {
        self.run.is_none() && self.waits.is_none()
    }
    pub fn held(&self, uri: &str) -> Option<&str> {
        self.held.get(uri).map(|h| h.0.as_str())
    }
}
/// What a menu asks for.
pub enum Wish {
    New,
    /// One that is made of this list: its address and its name.
    Of(String, String),
    Edit(String, String),
    Now(String),
}

/// The window where one of them is set up.
pub struct Open {
    smart: Smart,
    /// How it was before, if it was one.
    was: Option<Smart>,
    /// It goes on filling itself, and does not only get these songs now.
    stays: bool,
    parts: Sections,
    typing: bool,
    entered: bool,
    tall: f32,
    about: String,
    /// Where the songs were asked for from, and the number of that question.
    asked: Option<(u64, Vec<Source>)>,
    pages: HashMap<String, Arc<Page>>,
    songs: Option<Arc<[Track]>>,
    missing: bool,
    /// Since when the songs are looked at.
    seen: Option<f64>,
}
impl Open {
    fn new(smart: Smart, was: Option<Smart>) -> Self {
        let parts = Sections::at(smart.from.is_empty().then_some(Part::Other("from")));
        Self { smart, was, stays: true, parts, typing: false, entered: false, tall: 600., about: String::new(), asked: None, pages: HashMap::new(), songs: None, missing: false, seen: None }
    }
    pub fn head(&self, deep: bool) -> (String, String, f32) {
        let new = self.smart.uri.is_empty();
        let title = match (deep, new) {
            (true, true) => tr("Songs in it"),
            (true, false) => tr("What changes"),
            _ => tr("Smart playlist"),
        };
        (title.into(), self.about.clone(), if deep { 600. } else { self.tall })
    }
    /// The songs that are in the playlist now.
    fn now(&self) -> &[Track] {
        self.pages.get(&self.smart.uri).and_then(|p| p.playback()).map_or(&[], |p| p.2)
    }
}

impl Desk {
    /// What this playlist is made of, if it fills itself.
    pub fn smart_of(&self, uri: &str) -> Option<&Smart> {
        let me = mark(&self.jobs.user);
        self.extra.smart.iter().find(|s| s.uri == uri && s.user == me)
    }

    // ----- in the background -----

    /// Looks after them. This goes on while the window is hidden.
    pub fn smart_tick(&mut self, ctx: &mut Context) {
        while let Ok(news) = self.v.smart.rx.try_recv() {
            match news {
                News::Past(past) => {
                    let s = &mut self.v.smart;
                    s.read = true;
                    for (uri, p) in past {
                        s.past.entry(uri).or_insert(p);
                    }
                }
                News::Came(n, came) => self.smart_came(ctx, n, came),
            }
        }
        if self.jobs.user.is_empty() || self.extra.smart.is_empty() && self.v.smart.run.is_none() {
            return;
        }
        if !self.v.smart.read {
            match &self.v.smart.file {
                // Asked for once.
                Some(_) if self.v.smart.alarm.is_some() => (),
                Some(file) => {
                    let (file, tx) = (file.clone(), self.v.smart.tx.clone());
                    std::thread::spawn(move || {
                        let past = user_data::read_settings(&file).and_then(|b| serde_json::from_slice(&b).ok());
                        let _ = tx.send(News::Past(past.unwrap_or_default()));
                        tray::wake()
                    });
                    self.v.smart.alarm = Some(Instant::now())
                }
                None => self.v.smart.read = true,
            }
            return;
        }
        if self.v.smart.run.is_some() {
            return self.smart_run(ctx);
        }
        if self.v.smart.on {
            self.smart_next()
        }
    }
    /// Begins with the one whose time has come.
    fn smart_next(&mut self) {
        let me = mark(&self.jobs.user);
        let stars = self.v.stars.version;
        let noted = std::mem::replace(&mut self.v.smart.stars, stars) != stars;
        let first = self.v.smart.began + BEGINS;
        for s in self.extra.smart.iter().filter(|s| s.user == me) {
            self.v.smart.next.entry(s.uri.clone()).or_insert(first);
            if noted && s.notes() {
                self.v.smart.soon(&s.uri, AFTER_EDIT)
            }
        }
        let due = self.extra.smart.iter().filter(|s| s.user == me).filter_map(|s| Some((*self.v.smart.next.get(&s.uri)?, s))).min_by_key(|s| s.0);
        let Some((at, smart)) = due else { return };
        let now = Instant::now();
        if now < at {
            // A window that is hidden has no frames that would look at the clock.
            if self.v.smart.alarm.is_none_or(|a| a <= now || a > at) {
                self.v.smart.alarm = Some(at);
                tokio::spawn(async move {
                    tokio::time::sleep_until(at.into()).await;
                    tray::wake()
                });
            }
            return;
        }
        if self.pending.is_some() || self.v.sheet.is_some() || !self.pages.contains_key(&Route::library()) {
            return;
        }
        let smart = smart.clone();
        // One that was deleted somewhere else is left alone. In a folder it is not to be seen in the library at once.
        if !self.own_lists().any(|i| i.uri == smart.uri) {
            let wait = match self.v.keep.owns(&smart.uri) {
                Some(true) => return self.smart_begin(smart, false),
                Some(false) => AGAIN,
                None => SOON,
            };
            self.v.smart.next.insert(smart.uri, now + wait);
            return;
        }
        self.smart_begin(smart, false)
    }
    /// Asks for all songs that this one is made of. Returns the number of the question.
    fn smart_ask(&mut self, smart: &Smart, mut have: HashMap<String, Arc<Page>>) -> u64 {
        let mut more: Vec<String> = Some(smart.uri.clone()).filter(|u| !u.is_empty()).into_iter().collect();
        for r in smart.rules.of(Kind::Lists) {
            if let rules::Test::In(uri, _) = &r.test {
                let known = if pages::is_liked(uri) { !self.likes.is_empty() } else { self.v.keep.has(uri, 0).is_some() };
                if !known {
                    more.push(uri.clone())
                }
            }
        }
        have.extend(self.v.smart.albums.iter().map(|(u, p)| (u.clone(), p.clone())));
        // Nothing was really saved there, so what is on the pages is how it is now.
        #[cfg(feature = "lab")]
        if self.v.edits_are_saved {
            have.extend(self.pages.iter().filter(|p| matches!(p.1.as_ref(), Page::List(_))).map(|(r, p)| (r.uri().to_owned(), p.clone())))
        }
        let noted = smart.from.contains(&Source::Noted).then(|| {
            let (tx, rx) = oneshot::channel();
            self.v.stars.all_songs(move |songs| _ = tx.send(songs));
            rx
        });
        self.v.focus.counts |= smart.order == Order::Plays || smart.rules.asks(Kind::Heard) || smart.rules.asks(Kind::Plays);
        self.v.smart.asked += 1;
        let ask = Ask { from: smart.from.clone(), more, have, heard: self.v.meter.file.clone(), noted };
        let (n, jobs, tx) = (self.v.smart.asked, self.jobs.clone(), self.v.smart.tx.clone());
        tokio::spawn(async move {
            let _ = tx.send(News::Came(n, gather(jobs, ask).await));
            tray::wake()
        });
        n
    }
    fn smart_begin(&mut self, smart: Smart, by_hand: bool) {
        let n = self.smart_ask(&smart, HashMap::new());
        let now = Instant::now();
        self.v.smart.run = Some(Run { n, smart, by_hand, since: now, came: None, known: None, open: Vec::new(), quiet: now, old: false })
    }
    fn smart_came(&mut self, ctx: &mut Context, n: u64, came: Came) {
        for (uri, p) in &came.pages {
            match p.as_ref() {
                Page::Album(_) => _ = self.v.smart.albums.insert(uri.clone(), p.clone()),
                Page::List(l) if pages::is_liked(uri) && self.likes.is_empty() => self.likes = l.tracks.iter().map(|t| t.uri.clone()).collect(),
                Page::List(_) => self.take_list(uri, p),
                _ => (),
            }
        }
        if let Some(run) = self.v.smart.run.as_mut().filter(|r| r.n == n) {
            (run.came, run.quiet) = (Some(came), Instant::now());
        } else if let Some(What::Smart(o)) = self.v.sheet.as_mut().map(|s| &mut s.what) {
            if o.asked.as_ref().is_some_and(|a| a.0 == n) {
                (o.songs, o.missing) = (Some(came.songs), came.missing);
                o.pages.extend(came.pages)
            }
        }
        ctx.request_repaint()
    }
    /// Which of the songs shall be in it, each with whether that is sure, and those that are not clear yet.
    fn smart_sift(&self, smart: &Smart, songs: &[Track]) -> (Vec<(Track, bool)>, Vec<Track>) {
        let fits = self.sift(&smart.rules, songs);
        let (mut all, mut open) = (Vec::new(), Vec::new());
        let ordered = |t: &Track| match smart.order {
            Order::Released => self.v.facts.day(&t.uri).is_some(),
            Order::Plays => self.v.meter.own.plays(&t.uri).is_some(),
            _ => true,
        };
        for (t, fits) in songs.iter().zip(&fits.all) {
            let sure = *fits == Some(true);
            if fits.is_none() || sure && !ordered(t) {
                open.push(t.clone())
            }
            // One that does not play for a while does not lose its place.
            if *fits != Some(false) {
                all.push((t.clone(), sure && t.is_playable()))
            }
        }
        (all, open)
    }
    fn smart_plan(&self, smart: &Smart, songs: &[Track], now: &[Track]) -> Plan {
        let (wanted, open) = self.smart_sift(smart, songs);
        let sort = |songs: &mut Vec<Track>| self.smart_sort(smart, songs);
        // There is nothing to remember of a playlist that did not fill itself before.
        let past = self.v.smart.past.get(&smart.uri).filter(|_| self.smart_of(&smart.uri).is_some());
        Plan { open: open.len(), ..Plan::new(now, wanted, past, smart.order, smart.most, sort) }
    }
    fn smart_sort(&self, smart: &Smart, songs: &mut Vec<Track>) {
        use std::cmp::Reverse;
        match smart.order {
            Order::Last => (),
            Order::Newest => songs.sort_by_cached_key(|t| Reverse(parse_iso_seconds(&t.added_at))),
            Order::Plays => songs.sort_by_cached_key(|t| Reverse(self.v.meter.own.of(&t.uri))),
            Order::Stars => songs.sort_by_cached_key(|t| Reverse(self.v.stars.of(&t.uri).stars)),
            Order::Released => songs.sort_by_cached_key(|t| Reverse(self.v.facts.day(&t.uri).flatten())),
            Order::Mixed => {
                let day = today();
                songs.sort_by_cached_key(|t| mark(&format!("{day} {}", t.uri)))
            }
        }
    }
    /// Asks for what is not known about these songs.
    fn smart_find(&mut self, ctx: &mut Context, smart: &Smart, songs: &[Track]) {
        self.find_out(ctx, &smart.rules, songs);
        if smart.order == Order::Released {
            self.ask_facts(DAYS, songs)
        }
    }
    /// Goes on with the look at a playlist, up to its end.
    fn smart_run(&mut self, ctx: &mut Context) {
        // Another person may be there by now.
        let me = mark(&self.jobs.user);
        let Some(mut run) = self.v.smart.run.take().filter(|r| r.smart.user == me) else { return };
        // What was loaded does not have the last edit of the listener, and would take it back.
        if run.old && self.pending.is_none() {
            return self.smart_begin(run.smart, run.by_hand);
        }
        let uri = run.smart.uri.clone();
        let again = |d: &mut Self, wait| _ = d.v.smart.next.insert(uri.clone(), Instant::now() + wait);
        let Some(came) = &run.came else {
            if run.since.elapsed() < PATIENCE {
                self.v.smart.run = Some(run);
                return ctx.request_repaint_after(Duration::from_millis(300));
            }
            return again(self, LATER);
        };
        let page = came.pages.get(&uri).cloned();
        let Some(Page::List(now)) = page.as_deref().filter(|_| !came.missing) else {
            if run.by_hand {
                ctx.toast(Some(Icon::Warning), tr("Not all songs could be loaded. Nothing was changed."))
            }
            return again(self, LATER);
        };
        let songs = came.songs.clone();
        let known = Some(self.known());
        if run.known != known {
            (run.known, run.quiet) = (known, Instant::now());
            run.open = self.smart_sift(&run.smart, &songs).1
        }
        let mut waits = !run.open.is_empty() && run.quiet.elapsed() < QUIET;
        // Without their file nothing has stars, which is not the same as knowing that.
        waits |= run.smart.notes() && !self.v.stars.ready();
        if waits {
            self.smart_find(ctx, &run.smart, &run.open)
        }
        if waits || self.pending.is_some() || !run.by_hand && (self.v.sheet.is_some() || self.v.menu.is_some()) {
            self.v.smart.run = Some(run);
            return ctx.request_repaint_after(Duration::from_millis(300));
        }
        let plan = self.smart_plan(&run.smart, &songs, &now.tracks);
        again(self, if plan.open > 0 { LATER } else { AGAIN });
        if run.by_hand || plan.nothing() || !run.smart.asks && !plan.large(now.tracks.len()) {
            self.v.smart.held.remove(&uri);
        }
        if plan.nothing() {
            if self.smart_of(&uri).is_some() {
                self.v.smart.past.insert(uri, plan.past);
                self.v.smart.write()
            }
            if run.by_hand {
                ctx.toast(Some(Icon::Check), tr("The playlist is up to date"))
            }
            return;
        }
        if !run.by_hand && (run.smart.asks || plan.large(now.tracks.len())) {
            return self.smart_hold(ctx, &run.smart, &plan);
        }
        // It is what the edit begins with, and what taking it back leads to.
        let mut page = page.clone().unwrap_or_else(|| Arc::new(Page::List(now.clone())));
        if !self.extra.playlist_covers.is_empty() {
            apply_playlist_covers(Arc::make_mut(&mut page), &self.extra.playlist_covers)
        }
        self.pages.insert(Route::item(&uri), page);
        self.v.smart.waits = Some(Waits { uri: uri.clone(), said: plan.done(&run.smart.name), past: plan.past, new: false });
        let (from, behind) = (now.tracks.clone().into(), !run.by_hand);
        self.change(ctx, Change::Put(uri, plan.songs.into(), from, tr("The playlist is up to date")));
        if let Some(p) = &mut self.pending {
            p.behind = behind
        }
    }
    /// Waits for a yes. The same is said only once.
    fn smart_hold(&mut self, ctx: &mut Context, smart: &Smart, plan: &Plan) {
        // Nobody sees it while the window is away, so it is said at the next look.
        let (told, sign) = (plan.told(), if self.v.behind { 0 } else { plan.sign().max(1) });
        let old = self.v.smart.held.insert(smart.uri.clone(), (told.clone(), sign));
        if old.is_some_and(|o| o.1 == sign) || self.v.behind {
            return;
        }
        self.v.smart.told = smart.uri.clone();
        ctx.close_toast(SHOW);
        ctx.toast_action(Some(Icon::Layers), tf("“{name}”: {what}", &[("name", &ellipsize(&smart.name, 30)), ("what", &told)]), tr("Show"), SHOW)
    }
    /// Shows what the last message was about.
    pub fn show_smart(&mut self, ctx: &mut Context) {
        let uri = self.v.smart.told.clone();
        if self.smart_of(&uri).is_some() {
            self.open_smart(ctx, &uri, "", true)
        }
    }
    /// An edit was saved, `songs` come into the new playlist. Returns what is said about it, if that is something else
    /// than usual.
    pub fn smart_saved(&mut self, what: &Change, songs: bool) -> Option<String> {
        let lists: Vec<String> = what.keys().iter().map(|k| k.uri().to_owned()).filter(|u| !u.is_empty()).collect();
        if let Some(run) = &mut self.v.smart.run {
            run.old |= lists.iter().any(|u| *u == run.smart.uri || run.smart.needs(u))
        }
        for uri in &lists {
            let needs: Vec<String> = self.extra.smart.iter().filter(|s| s.needs(uri)).map(|s| s.uri.clone()).collect();
            needs.iter().for_each(|s| self.v.smart.soon(s, AFTER_EDIT))
        }
        match what {
            Change::Delete(uri) => {
                let all = self.extra.smart.len();
                self.extra.smart.retain(|s| s.uri != *uri);
                if self.extra.smart.len() < all {
                    self.v.smart.past.remove(uri);
                    self.v.smart.write();
                    self.save()
                }
            }
            Change::Edit(uri, name, _) => {
                if let Some(s) = self.extra.smart.iter_mut().find(|s| s.uri == *uri) {
                    s.name = name.clone();
                    self.save()
                }
            }
            // What is put into a new one comes right after it, and then there is something to say.
            Change::Create(..) if self.v.smart.born.is_some() && songs => return Some(String::new()),
            Change::Create(..) => return self.v.smart.born.as_ref().map(|b| b.2.clone()),
            Change::Put(uri, ..) | Change::Add(uri, _) if self.v.smart.waits.as_ref().is_some_and(|w| w.uri == *uri) => {
                let w = self.v.smart.waits.take()?;
                if self.smart_of(uri).is_some() {
                    self.v.smart.past.insert(w.uri.clone(), w.past);
                    self.v.smart.write()
                }
                if w.new {
                    self.go(Route::item(uri))
                }
                return Some(w.said);
            }
            _ => (),
        }
        None
    }
    pub fn smart_failed(&mut self) {
        self.v.smart.born = None;
        if let Some(w) = self.v.smart.waits.take() {
            self.v.smart.soon(&w.uri, LATER)
        }
    }
    /// A new playlist has its address, and `songs` come into it next.
    pub fn smart_born(&mut self, uri: &str, songs: bool) {
        let Some((smart, past, said)) = self.v.smart.born.take() else { return };
        if let Some(smart) = smart {
            self.extra.smart.push(Smart { uri: uri.into(), ..smart });
            self.v.smart.next.insert(uri.into(), Instant::now() + AGAIN);
            self.save()
        }
        if songs {
            self.v.smart.waits = Some(Waits { uri: uri.into(), past, said, new: true })
        }
    }

    // ----- setting it up -----

    pub fn wish_smart(&mut self, ctx: &mut Context, wish: Wish) {
        match wish {
            Wish::New => self.new_smart(ctx, Vec::new(), Rules::default(), String::new()),
            Wish::Of(uri, name) => {
                let title = item_title(&uri, &name).to_owned();
                self.new_smart(ctx, vec![Source::of(&uri, &name)], Rules::default(), title)
            }
            Wish::Edit(uri, name) => self.open_smart(ctx, &uri, &name, false),
            Wish::Now(uri) => {
                if let Some(s) = self.smart_of(&uri).cloned() {
                    self.smart_begin(s, true)
                }
            }
        }
    }
    pub fn new_smart(&mut self, ctx: &mut Context, from: Vec<Source>, rules: Rules, name: String) {
        let smart = Smart { name, user: mark(&self.jobs.user), from, rules, ..Default::default() };
        self.open_sheet(ctx, What::Smart(Box::new(Open::new(smart, None))))
    }
    /// Opens the window for a playlist that is there. `deep` shows what would change.
    fn open_smart(&mut self, ctx: &mut Context, uri: &str, name: &str, deep: bool) {
        let was = self.smart_of(uri).cloned();
        let smart = was.clone().unwrap_or_else(|| Smart { uri: uri.into(), name: name.into(), user: mark(&self.jobs.user), ..Default::default() });
        self.open_sheet(ctx, What::Smart(Box::new(Open::new(smart, was))));
        if let Some(s) = self.v.sheet.as_mut() {
            s.deep = deep
        }
    }
    /// Draws the window. Returns whether that is all.
    pub fn smart_sheet(&mut self, ui: &mut Ui, o: &mut Open, deep: &mut bool, inner: bool) -> bool {
        let new = o.smart.uri.is_empty();
        if o.asked.as_ref().is_none_or(|a| a.1 != o.smart.from) {
            let mut have = o.pages.clone();
            for uri in o.smart.from.iter().filter_map(Source::list) {
                if let Some(p) = self.pages.get(&Route::item(uri)) {
                    have.entry(uri.into()).or_insert_with(|| p.clone());
                }
            }
            o.asked = Some((self.smart_ask(&o.smart, have), o.smart.from.clone()));
            o.songs = None
        }
        let plan: Option<Rc<Plan>> = o.songs.clone().map(|songs| {
            // Each question has another number, so that what came for one of them is known by it.
            let key = (o.asked.as_ref().map(|a| a.0), o.smart.clone(), self.known());
            remember(ui.ctx, Id::new("smart-plan"), key, || self.smart_plan(&o.smart, &songs, o.now()))
        });
        let waits = plan.as_ref().is_none_or(|p| p.open > 0);
        if let Some(songs) = o.songs.clone().filter(|_| waits) {
            self.smart_find(ui.ctx, &o.smart.clone(), &songs)
        }
        let told = match &plan {
            _ if o.smart.from.is_empty() => tr("Choose where the songs come from").to_owned(),
            _ if o.missing => tr("Not all songs could be loaded").to_owned(),
            None => tr("Looking for the songs…").to_owned(),
            Some(p) if new => i18n::tn("{count} song", "{count} songs", p.songs.len() as u64),
            Some(p) => p.told(),
        };
        o.about = if new { told.clone() } else { format!("{} · {told}", o.smart.name) };
        let foot = 58.;
        let h = ui.available_height() - foot;
        if inner {
            self.smart_songs(ui, o, plan.as_deref(), h)
        } else {
            let mut tall = 0.;
            let songs = o.songs.clone().unwrap_or_else(|| Arc::new([]));
            ScrollArea::new().id("smart").height(h).fade(8., 18.).show(ui, |ui| {
                ui.spacing = 0.;
                let top = ui.next_pos().y;
                self.smart_parts(ui, o, &songs);
                tall = ui.next_pos().y - top
            });
            o.parts.show(ui, "smart");
            o.tall = (tall + foot + 68. + 44.).clamp(420., 680.)
        }
        self.smart_foot(ui, o, deep, inner, plan.as_deref(), waits, foot)
    }
    fn smart_foot(&mut self, ui: &mut Ui, o: &mut Open, deep: &mut bool, inner: bool, plan: Option<&Plan>, waits: bool, foot: f32) -> bool {
        let new = o.smart.uri.is_empty();
        let a = row(ui, foot);
        let y = foot - 40.;
        // The same with other words is no other playlist.
        let changed = o.was.as_ref() != Some(&o.smart) || !o.stays;
        let label = match (new, changed) {
            (true, _) => tr("Create playlist"),
            (_, true) => tr("Save"),
            _ => tr("Update now"),
        };
        let named = !o.smart.name.trim().is_empty();
        // Letting go of it needs no songs.
        let ends = o.was.is_some() && !o.stays;
        let some = plan.is_some_and(|p| !p.songs.is_empty() || o.stays);
        let ready = ends || named && some && !o.missing && !o.smart.from.is_empty();
        let w = button_width(ui, label, 14., 51., 110.).ceil();
        let t = ui.ctx.animate_bool(ui.make_id("smart-ready"), ready, Tuning::SMOOTH).clamp(0., 1.);
        let (enabled, old) = (ui.enabled, ui.opacity);
        (ui.enabled, ui.opacity) = (enabled && ready, old * lerp(OFF, 1., t));
        let mut done = pill(ui, "smart-done", sub(a, a.width() - w, y, w, 38.), label, Some(if new { Icon::Plus } else { Icon::Check }), true);
        done |= std::mem::take(&mut o.entered) && ready;
        (ui.enabled, ui.opacity) = (enabled, old);
        if !inner {
            let there = plan.is_some_and(|p| !p.songs.is_empty() || !p.nothing());
            let show = if new { tr("Show the songs") } else { tr("Show what changes") };
            let w = button_width(ui, show, 14., 30., 90.).ceil().min(a.width() - w - 10. - 26.);
            let t = ui.ctx.animate_bool(ui.make_id("smart-there"), there, Tuning::SMOOTH).clamp(0., 1.);
            (ui.enabled, ui.opacity) = (enabled && there, old * lerp(OFF, 1., t));
            if pill(ui, "smart-show", sub(a, 0., y, w, 38.), show, None, false) {
                (*deep, o.seen) = (true, None)
            }
            (ui.enabled, ui.opacity) = (enabled, old);
            let k = ui.ctx.animate_bool(ui.make_id("smart-waits"), waits && !o.missing, Tuning::SMOOTH).clamp(0., 1.);
            if k > 0.01 {
                sized_spinner(ui, vec2(a.left() + w + 18., a.top() + y + 19.), 0.8 * k, 6.)
            }
        }
        // A new one stays in the window until it can be made.
        if !(done && ready) || new && !self.can_edit(ui.ctx) {
            return false;
        }
        self.smart_done(ui.ctx, o, plan.cloned().unwrap_or_default());
        true
    }
    /// Does what the window was opened for.
    fn smart_done(&mut self, ctx: &mut Context, o: &Open, plan: Plan) {
        let smart = Smart { name: o.smart.name.trim().to_owned(), ..o.smart.clone() };
        if smart.uri.is_empty() {
            let said = if o.stays { tr("Smart playlist created") } else { tr("Playlist created") };
            self.v.create_add_track = Some(plan.songs).filter(|s| !s.is_empty()).map(Into::into);
            self.v.smart.born = Some((o.stays.then(|| smart.clone()), plan.past, said.into()));
            return self.change(ctx, Change::Create(smart.name, false));
        }
        if o.was.is_some() && !o.stays {
            return self.end_smart(ctx, &smart.uri);
        }
        if o.stays && o.was.as_ref() != Some(&smart) {
            match self.extra.smart.iter_mut().find(|s| s.uri == smart.uri) {
                Some(s) => *s = smart.clone(),
                None => {
                    // What the listener had there stays, and what the rules want belongs to them from now on.
                    self.v.smart.past.remove(&smart.uri);
                    self.extra.smart.push(smart.clone())
                }
            }
            self.save()
        }
        self.smart_begin(smart, true)
    }
    /// Makes it a playlist like all others.
    fn end_smart(&mut self, ctx: &mut Context, uri: &str) {
        if let Some((n, ..)) = self.v.smart.back.take() {
            ctx.close_toast(n)
        }
        let number = self.v.undo_number;
        self.v.undo_number += 1;
        if let Some(at) = self.extra.smart.iter().position(|s| s.uri == uri) {
            self.v.smart.back = Some((number, at, self.extra.smart.remove(at)))
        }
        self.v.smart.held.remove(uri);
        if self.v.smart.run.as_ref().is_some_and(|r| r.smart.uri == uri) {
            self.v.smart.run = None
        }
        self.save();
        ctx.toast_action(Some(Icon::Check), tr("It no longer updates by itself"), tr("Undo"), number)
    }
    /// Takes that back, if it is what `number` stands for, or, without one, if it was the last thing done.
    pub fn undo_smart(&mut self, ctx: &mut Context, number: Option<u64>) -> bool {
        let Some(n) = self.smart_deed() else { return false };
        let last = self.pending.is_none() && self.last_deed() == Some(n);
        if !number.map_or(last, |x| x == n) {
            return false;
        }
        if let Some((_, at, smart)) = self.v.smart.back.take() {
            let all = &mut self.extra.smart;
            // It may have been made one again since then.
            if !all.iter().any(|s| s.uri == smart.uri) {
                all.insert(at.min(all.len()), smart)
            }
        }
        self.save();
        ctx.close_toast(n);
        ctx.request_repaint();
        true
    }
    /// The number of the last one that was made a playlist like all others, while that can be taken back.
    pub fn smart_deed(&self) -> Option<u64> {
        self.v.smart.back.as_ref().map(|b| b.0)
    }
    /// Everything that can be set, one below the other.
    fn smart_parts(&mut self, ui: &mut Ui, o: &mut Open, songs: &Arc<[Track]>) {
        if o.smart.uri.is_empty() {
            let a = row(ui, 52.);
            let field = ui.in_rect("smart-name", sub(a, 0., 4., a.width(), 40.), |ui| ui.add(TextEdit::new(&mut o.smart.name).hint(tr("Name of the playlist")).width(a.width())));
            self.v.editing |= field.focused;
            // Enter takes the focus from the field before it gets here.
            o.entered = std::mem::replace(&mut o.typing, field.focused) && ui.ctx.input.take_key(Key::Enter)
        }
        let from = o.smart.from.iter().map(Source::label).collect::<Vec<_>>().join(", ");
        let smart = &mut o.smart;
        o.parts.part(ui, Part::Other("from"), tr("Songs from"), &from, |ui, typed| self.smart_from(ui, smart, typed));
        caption(ui, tr("Only songs that fit"));
        let own = o.smart.uri.clone();
        self.sections(ui, &mut o.smart.rules, &mut o.parts, songs, &own);
        caption(ui, tr("In the playlist"));
        let smart = &mut o.smart;
        o.parts.part(ui, Part::Other("order"), tr("Order"), smart.order.label(), |ui, _| {
            let sides = Order::ALL.map(|w| if w == smart.order { Side::On } else { Side::Off });
            if let Some(n) = dials::choices(ui, "order", Order::ALL.iter().map(|w| w.label()).zip(sides)) {
                smart.order = Order::ALL[n]
            }
        });
        let count = |n: usize| if n == 0 { tr("All songs").to_owned() } else { i18n::tn("{count} song", "{count} songs", n as u64) };
        o.parts.part(ui, Part::Other("most"), tr("How many songs"), &count(smart.most), |ui, _| {
            let all: Vec<usize> = COUNTS.into_iter().chain([0]).collect();
            let labels: Vec<String> = all.iter().map(|n| count(*n)).collect();
            let sides = all.iter().map(|n| if *n == smart.most { Side::On } else { Side::Off });
            if let Some(n) = dials::choices(ui, "most", labels.iter().map(String::as_str).zip(sides)) {
                smart.most = all[n]
            }
        });
        switch(ui, "stays", tr("Keep it up to date"), tr("While Rustify runs, once an hour"), &mut o.stays);
        let id = ui.make_id("asks");
        let t = dials::follow(ui.ctx, id, o.stays as u8 as f32, dials::motion()).clamp(0., 1.);
        if t > 0.01 {
            let (clip, old, enabled) = (ui.clip, ui.opacity, ui.enabled);
            let top = ui.next_pos();
            let a = rect(top.x, top.y, ui.available_width(), SWITCH * t);
            (ui.clip, ui.opacity, ui.enabled) = (clip.intersect(a.expand2(vec2(8., 0.))), old * t, enabled && o.stays);
            ui.in_rect("asks-in", rect(a.left(), a.top(), a.width(), SWITCH), |ui| switch(ui, "asks", tr("Ask before it changes"), tr("Otherwise it asks only when more than half would be removed"), &mut o.smart.asks));
            (ui.clip, ui.opacity, ui.enabled) = (clip, old, enabled);
            row(ui, SWITCH * t);
        }
    }
    /// Where the songs come from. Each can be on.
    fn smart_from(&mut self, ui: &mut Ui, smart: &mut Smart, typed: &mut String) {
        let mut all = vec![Source::Liked, Source::Played, Source::Noted, Source::New];
        let lists = self.lists_to_choose(&smart.uri);
        let many = lists.len() > 12;
        all.extend(lists.into_iter().map(|(uri, name)| Source::List(uri, name)));
        let on = |s: &Source| smart.from.iter().any(|f| f.same(s));
        // A list that is not in the library any more is still one of them.
        let gone: Vec<Source> = smart.from.iter().filter(|f| !all.iter().any(|s| s.same(f))).cloned().collect();
        all.extend(gone);
        if many {
            let a = row(ui, 48.);
            let field = ui.in_rect("look", sub(a, 0., 0., a.width(), 38.), |ui| ui.add(TextEdit::new(typed).search().hint(tr("Find in playlists")).width(a.width())));
            self.v.editing |= field.focused;
            let q = typed.trim().to_lowercase();
            all.retain(|s| on(s) || s.label().to_lowercase().contains(&q));
            // Those that are chosen stay in sight.
            all.sort_by_key(|s| !on(s));
            all.truncate(60)
        }
        let sides: Vec<Side> = all.iter().map(|s| if on(s) { Side::On } else { Side::Off }).collect();
        if let Some(n) = dials::choices(ui, "from", all.iter().map(Source::label).zip(sides)) {
            match smart.from.iter().position(|f| f.same(&all[n])) {
                Some(at) => _ = smart.from.remove(at),
                None => smart.from.push(all[n].clone()),
            }
        }
        ui.space(10.);
        para(ui, tr("All songs from these together, each only once. To get only the songs that two playlists share, choose one here and the other below, in “In playlists”."))
    }
    /// The songs that come and go, or all of a new one.
    fn smart_songs(&mut self, ui: &mut Ui, o: &mut Open, plan: Option<&Plan>, h: f32) {
        let Some(plan) = plan else {
            let a = row(ui, h);
            return spinner(ui, a.center(), 1.);
        };
        let new = o.smart.uri.is_empty();
        let began = *o.seen.get_or_insert(ui.ctx.time);
        let age = ui.ctx.time - began;
        ScrollArea::new().id("smart-songs").height(h).fade(10., 22.).show(ui, |ui| {
            ui.spacing = 0.;
            if plan.comes.is_empty() && plan.goes.is_empty() {
                let detail = if plan.moves { tr("The same songs stay, in another order.") } else { tr("It has all songs that fit already.") };
                state(ui, Icon::Check, &plan.told(), detail, None);
                return;
            }
            let mut n = 0;
            for (songs, goes) in [(&plan.comes, false), (&plan.goes, true)] {
                if songs.is_empty() {
                    continue;
                }
                if !new {
                    caption(ui, if goes { tr("Will be removed") } else { tr("Will be added") })
                }
                let all = row(ui, songs.len() as f32 * LINE);
                let from = ((ui.clip.top() - all.top()) / LINE).floor().max(0.) as usize;
                for (i, t) in songs.iter().enumerate().skip(from) {
                    let a = sub(all, 0., i as f32 * LINE, all.width(), LINE);
                    if a.top() > ui.clip.bottom() {
                        break;
                    }
                    let k = comes(ui, age, n + i);
                    let old = ui.opacity;
                    ui.opacity = old * k.clamp(0., 1.) * if goes { 0.6 } else { 1. };
                    let a = a.translate(vec2(0., lerp(14., 0., k)));
                    if !new {
                        let (icon, color) = if goes { (Icon::Minus, muted_color()) } else { (Icon::Plus, accent_color()) };
                        ui.painter().icon(vec2(a.left() + 16., a.center().y), 15., icon, color)
                    }
                    let x = if new { 4. } else { 36. };
                    self.cover(ui, sub(a, x, 7., 40., 40.), &t.art, false, Icon::Music);
                    words(ui, a, x + 52., 10., &t.title, &t.artist_names, text_color());
                    ui.opacity = old
                }
                n += songs.len()
            }
        })
    }

    // ----- on its page -----

    /// Says on the page of such a playlist that it fills itself, and what waits for a yes.
    pub fn smart_line(&mut self, ui: &mut Ui, page: &Page) {
        let Page::List(l) = page else { return };
        if self.v.rendering_old {
            return;
        }
        let there = self.smart_of(&l.uri).is_some();
        let id = Id::new(("smart-line", &l.uri));
        let k = dials::follow(ui.ctx, id, there as u8 as f32, dials::motion()).clamp(0., 1.);
        if k < 0.01 {
            return;
        }
        let line = row(ui, (ABOVE + HIGH) * k);
        if !line.intersects(&ui.clip) {
            return;
        }
        let runs = self.v.smart.run.as_ref().is_some_and(|r| r.smart.uri == l.uri) || self.v.smart.waits.as_ref().is_some_and(|w| w.uri == l.uri);
        let held = self.v.smart.held.get(&l.uri).map(|h| h.0.clone());
        let at = self.v.smart.past.get(&l.uri).map_or(0, |p| p.at);
        let title = tr("Smart playlist");
        let status = match &held {
            _ if runs => tr("Updating…").to_owned(),
            Some(told) => told.clone(),
            None if at > 0 => tf("Updated {when}", &[("when", &added_at_within(&session::iso(at * 1000)))]),
            None => tr("Not updated yet").to_owned(),
        };
        let (size, small, left, end) = (14., 13., 42., 42.);
        let first = ui.ctx.measure(title, size, Weight::Semibold).x.ceil() + 1.;
        let second = ui.ctx.measure(&status, small, Weight::Regular).x.ceil() + 1.;
        let w = dials::follow(ui.ctx, id.with("w"), left + first + 10. + second + end, dials::motion()).min(line.width());
        let a = sub(line, 0., line.height() - HIGH, w, HIGH);
        let (old, enabled) = (ui.opacity, ui.enabled);
        ui.opacity = old * ((k - 0.7) / 0.3).clamp(0., 1.);
        ui.enabled = enabled && there;
        let (r, _) = hit_line(ui, "smart-open", a, &format!("{title}, {status}"));
        let on = ui.ctx.animate_bool(id.with("held"), held.is_some() && !runs, Tuning::SMOOTH).clamp(0., 1.);
        let (gel, color) = bezel(ui, &r, Tone::Main, on);
        let b = Rect::from_center_size(gel.rect.center(), a.size());
        ui.painter().icon(vec2(b.left() + 22., b.center().y), 17., Icon::Layers, color);
        text_snug(ui, sub(b, left, 0., first.min(w - left - end), HIGH), title, size, Weight::Semibold, color);
        let room = w - left - first - 10. - end;
        if room > 24. {
            text(ui, sub(b, left + first + 10., 0., room, HIGH), &status, small, Weight::Regular, color.fade(0.68))
        }
        let turn = ui.ctx.animate_bool(id.with("runs"), runs, Tuning::SMOOTH).clamp(0., 1.);
        let c = sub(b, w - 36., 5., 30., 30.);
        if turn > 0.01 {
            sized_spinner(ui, c.center(), 0.9 * turn, 6.)
        }
        ui.opacity *= 1. - turn;
        ui.enabled &= !runs;
        let (again, h) = hit(ui, "smart-now", c, tr("Update now"));
        let mut p = ui.painter();
        p.fill(c, Corner::Capsule, color.fade(0.14 * h));
        p.icon(c.center(), 16., Icon::Repeat, color.fade(lerp(0.7, 1., h)));
        if again.hovered {
            tooltip(ui.ctx, again.id, c, tr("Update now"))
        }
        let now = again.clicked();
        (ui.opacity, ui.enabled) = (old, enabled);
        if now {
            self.wish_smart(ui.ctx, Wish::Now(l.uri.clone()))
        } else if r.clicked() {
            self.open_smart(ui.ctx, &l.uri, &l.title, held.is_some())
        }
    }
}
/// The name of what is below it.
fn caption(ui: &mut Ui, s: &str) {
    ui.space(8.);
    let a = row(ui, 32.);
    let a = sub(a, 12., 0., a.width() - 24., a.height());
    mark_heading(ui, a, s);
    text(ui, a, s, 12.5, Weight::Semibold, muted_color())
}
/// Height of a line with a switch.
const SWITCH: f32 = 56.;
fn switch(ui: &mut Ui, key: &'static str, label: &str, detail: &str, on: &mut bool) {
    let a = row(ui, SWITCH);
    let size = if css::spotify() { 36. } else { 52. };
    let line = ui.interact(ui.make_id((key, "line")), a, Sense::Click);
    if line.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer
    }
    *on ^= line.clicked();
    words(ui, a, 12., size + 24., label, detail, text_color());
    let y = if css::spotify() { 18. } else { 14. };
    let r = ui.in_rect(key, sub(a, a.width() - 8. - size, y, size, 32.), |ui| ui.add(Toggle::new(on).scale(0.86).tint(accent_color())));
    ui.ctx.access_label(r.id, label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Track {
        Track { uri: format!("spotify:track:{id}"), title: id.into(), playable: true, ..Default::default() }
    }
    fn songs(all: &str) -> Vec<Track> {
        all.split_whitespace().map(song).collect()
    }
    fn sure(all: &str) -> Vec<(Track, bool)> {
        songs(all).into_iter().map(|t| (t, true)).collect()
    }
    fn names(all: &[Track]) -> String {
        all.iter().map(|t| t.title.as_str()).collect::<Vec<_>>().join(" ")
    }
    fn by_name(all: &mut Vec<Track>) {
        all.sort_by(|a, b| a.title.cmp(&b.title))
    }

    #[test]
    fn what_the_listener_did_by_hand_stays() {
        let first = Plan::new(&[], sure("a b c d"), None, Order::Last, 0, |_| ());
        assert_eq!((names(&first.songs), names(&first.comes), first.goes.len()), ("a b c d".into(), "a b c d".into(), 0));
        // The listener takes b out and puts x in, and d does not fit any more.
        let next = Plan::new(&songs("a c x d"), sure("e a b c"), Some(&first.past), Order::Last, 0, |_| ());
        assert_eq!(names(&next.songs), "a c x e");
        assert_eq!((names(&next.comes), names(&next.goes)), ("e".into(), "d".into()));
        // Another look finds nothing to do, and still knows both.
        let again = Plan::new(&next.songs, sure("e a b c"), Some(&next.past), Order::Last, 0, |_| ());
        assert!(again.nothing() && again.past.put == next.past.put && again.past.out == next.past.out);
        // A song that was taken out and put back is the listener's own.
        let back = Plan::new(&songs("a c x e b"), sure("e a c"), Some(&next.past), Order::Last, 0, |_| ());
        assert!(back.nothing() && back.past.out.is_empty(), "{back:?}");
    }
    #[test]
    fn a_playlist_that_was_there_before_only_gets_more() {
        let plan = Plan::new(&songs("x a y"), sure("a b"), None, Order::Last, 0, |_| ());
        assert_eq!((names(&plan.songs), plan.goes.len()), ("x a y b".into(), 0));
        let next = Plan::new(&plan.songs, sure("b"), Some(&plan.past), Order::Last, 0, |_| ());
        assert_eq!(names(&next.goes), "a", "it came from the rules");
    }
    #[test]
    fn a_number_of_songs_takes_none_that_were_there_before() {
        let plan = Plan::new(&songs("x a b c y"), sure("a b c d"), None, Order::Last, 2, |_| ());
        assert!(plan.nothing(), "{plan:?}");
        let sorted = Plan::new(&songs("c x b a"), sure("a b c d"), None, Order::Newest, 2, by_name);
        assert_eq!((names(&sorted.songs), sorted.goes.len()), ("a b c x".into(), 0));
        // The rules only have put two of them, and c stays also when it does not fit any more.
        let next = Plan::new(&sorted.songs, sure("d"), Some(&sorted.past), Order::Newest, 2, by_name);
        assert_eq!((names(&next.songs), names(&next.goes)), ("c d x".into(), "a b".into()));
    }
    #[test]
    fn a_list_without_its_rows_is_not_taken_for_the_whole() {
        let page = |tracks: &str, ids: usize, total: u64| Page::List(PlaylistPage { uri: "spotify:playlist:a".into(), tracks: songs(tracks), uids: vec!["1".into(); ids], total_tracks: total, ..Default::default() });
        assert!(partial(&page("a b", 0, 3)) && partial(&page("", 0, 3)));
        assert!(!partial(&page("a b", 2, 2)) && !partial(&page("", 0, 0)));
    }
    #[test]
    fn a_full_playlist_keeps_what_it_has_or_the_first_of_its_order() {
        let first = Plan::new(&[], sure("c d e"), None, Order::Last, 2, |_| ());
        assert_eq!(names(&first.songs), "c d");
        let next = Plan::new(&first.songs, sure("a c d e"), Some(&first.past), Order::Last, 2, |_| ());
        assert!(next.nothing());
        let sorted = Plan::new(&first.songs, sure("e d c a"), Some(&first.past), Order::Newest, 2, by_name);
        assert_eq!((names(&sorted.songs), names(&sorted.goes)), ("a c".into(), "d".into()));
        // What was added by hand is on top of the number, and has its place in the order.
        let own = Plan::new(&songs("a c b"), sure("a c d"), Some(&sorted.past), Order::Newest, 2, by_name);
        assert_eq!(names(&own.songs), "a b c");
        assert!(own.moves && own.comes.is_empty() && own.goes.is_empty() && !own.nothing());
        assert_eq!(own.told(), "Only the order changes");
    }
    #[test]
    fn what_is_not_known_neither_comes_nor_goes() {
        let past = Plan::new(&[], sure("a b"), None, Order::Last, 0, |_| ()).past;
        let unsure = |all: &str| songs(all).into_iter().map(|t| (t, false)).collect::<Vec<_>>();
        let plan = Plan::new(&songs("a b"), unsure("a b c"), Some(&past), Order::Last, 0, |_| ());
        assert!(plan.nothing() && plan.open == 3);
        assert!(!plan.large(2));
        let empty = Plan::new(&songs("a b"), Vec::new(), Some(&past), Order::Last, 0, |_| ());
        assert!(empty.large(2), "nothing would be left");
        assert!(!Plan { goes: songs("a b c d e"), songs: songs("f"), ..Default::default() }.large(6), "that is not much");
        assert!(Plan { goes: songs("a b c d e g"), songs: songs("f"), ..Default::default() }.large(7));
    }
    #[test]
    fn they_are_read_again_and_later_ones_are_left_out() {
        #[derive(Deserialize)]
        struct All {
            #[serde(deserialize_with = "rules::known")]
            smart: Vec<Smart>,
        }
        let one = Smart { uri: "spotify:playlist:a".into(), name: "A".into(), from: vec![Source::Liked, Source::List("spotify:playlist:b".into(), "B".into())], order: Order::Mixed, most: 50, ..Default::default() };
        let mut later = serde_json::to_value(&one).unwrap();
        later["from"] = serde_json::json!(["liked", "the_moon"]);
        let text = serde_json::json!({ "smart": [later, one] }).to_string();
        assert_eq!(serde_json::from_str::<All>(&text).unwrap().smart, [one.clone()]);
        assert!(one.needs(LIKED) && one.needs("spotify:playlist:b") && !one.needs("spotify:playlist:a"));
    }
}
