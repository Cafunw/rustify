//! What is in the listener's own playlists, kept on this computer: which of them have a song, and how each of them
//! was before it was changed. A playlist has one small file, which says what Spotify called its state the last time.
//! So only those that were changed since then are asked for again, one after the other and with long pauses.
use super::*;
use columns::mark;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

/// The first look at the playlists begins this long after the start, in seconds, when everything else is there.
const BEGINS: f64 = 20.;
/// The next ones, and the one after an edit here.
const AGAIN: f64 = 3600.;
const AFTER_EDIT: f64 = 60.;
/// After Spotify did not answer.
const LATER: f64 = 900.;
/// The pause between two playlists.
const PAUSE: Duration = Duration::from_millis(2500);
/// Where Spotify does not tell what was changed, a playlist is asked for again after this, in seconds.
const TRUSTED: u64 = 3 * 86_400;
/// What is done to a playlist within this time is one version of it, as long as no song is lost.
const TOGETHER: u64 = 3600;
/// How many versions of a playlist are kept, and how many rows in all of them.
const VERSIONS: usize = 50;
const ROWS: usize = 200_000;

/// A song as it is written down.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub uri: String,
    pub title: String,
    pub by: String,
    pub album: String,
    pub ms: u64,
}
impl Song {
    pub fn of(t: &Track) -> Self {
        Self {
            uri: t.uri.clone(),
            title: t.title.clone(),
            by: t.artist_names.clone(),
            album: t.album.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
            ms: t.duration_ms,
        }
    }
    pub fn track(&self) -> Track {
        Track {
            uri: self.uri.clone(),
            title: self.title.clone(),
            artist_names: self.by.clone(),
            album: (!self.album.is_empty()).then(|| AlbumRef { name: self.album.clone(), ..Default::default() }),
            duration_ms: self.ms,
            playable: true,
            ..Default::default()
        }
    }
}
/// The songs of a playlist at one time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Version {
    /// When it was seen like this first and last, in seconds since 1970.
    pub from: u64,
    pub at: u64,
    /// The place of each song among those of the file.
    pub rows: Vec<u32>,
}
/// The file of a playlist.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub uri: String,
    pub name: String,
    /// What Spotify calls the state it is in. Empty after it was changed here.
    rev: String,
    /// It is not among the listener's playlists any more.
    gone: bool,
    pub songs: Vec<Song>,
    /// When the songs of the last version were added, in seconds since 1970.
    added: Vec<u64>,
    /// The oldest one is the first.
    pub versions: Vec<Version>,
}
impl Kept {
    /// Takes in how the playlist is `now`. Returns whether there is something to write down.
    fn take(&mut self, l: &PlaylistPage, rev: Option<&str>, now: u64) -> bool {
        // Without ids Spotify gave only a part of it.
        if l.uids.len() != l.tracks.len() {
            return false;
        }
        let mut write = self.gone || self.name != l.title || self.uri != l.uri;
        (self.gone, self.name, self.uri) = (false, l.title.clone(), l.uri.clone());
        let mut places: HashMap<String, u32> = self.songs.iter().enumerate().map(|(i, s)| (s.uri.clone(), i as u32)).collect();
        let mut rows = Vec::with_capacity(l.tracks.len());
        for t in &l.tracks {
            let at = *places.entry(t.uri.clone()).or_insert_with(|| {
                self.songs.push(Song::of(t));
                self.songs.len() as u32 - 1
            });
            // One that is gone from Spotify comes back without its name.
            if !t.title.is_empty() && t.duration_ms > 0 {
                self.songs[at as usize] = Song::of(t)
            }
            rows.push(at)
        }
        self.added = l.tracks.iter().map(|t| parse_iso_seconds(&t.added_at).unwrap_or(0).max(0) as u64).collect();
        let day = |s: u64| s / 86_400;
        match self.versions.last_mut() {
            Some(last) if last.rows == rows => {
                write |= day(last.at) != day(now);
                last.at = now;
                if let Some(rev) = rev.filter(|r| *r != self.rev) {
                    self.rev = rev.to_owned();
                    write = true
                }
                return write;
            }
            Some(last) if now.saturating_sub(last.from) < TOGETHER && !loses(&last.rows, &rows) => (last.at, last.rows) = (now, rows),
            _ => self.versions.push(Version { from: now, at: now, rows }),
        }
        // Back to what it was before.
        if let [.., before, last] = &mut self.versions[..] {
            if before.rows == last.rows {
                before.at = now;
                self.versions.pop();
            }
        }
        self.rev = rev.unwrap_or_default().to_owned();
        self.trim();
        true
    }
    /// Lets go of the oldest versions, and of the songs that only they had.
    fn trim(&mut self) {
        let mut rows = 0;
        let fit = self.versions.iter().rev().take_while(|v| {
            rows += v.rows.len();
            rows <= ROWS
        });
        let keeps = fit.count().clamp(1, VERSIONS);
        self.versions.drain(..self.versions.len().saturating_sub(keeps));
        let mut used = vec![false; self.songs.len()];
        self.versions.iter().flat_map(|v| &v.rows).for_each(|i| used[*i as usize] = true);
        if used.iter().all(|u| *u) {
            return;
        }
        let mut to = 0;
        let places: Vec<u32> = used.iter().map(|u| (to, to += *u as u32).0).collect();
        self.versions.iter_mut().flat_map(|v| &mut v.rows).for_each(|i| *i = places[*i as usize]);
        let mut used = used.iter();
        self.songs.retain(|_| used.next() == Some(&true))
    }
    pub fn tracks(&self, v: &Version) -> Vec<Track> {
        v.rows.iter().filter_map(|i| self.songs.get(*i as usize)).map(Song::track).collect()
    }
    /// The last version, and when each of its songs was added.
    pub fn now(&self) -> Vec<(&Song, u64)> {
        let rows = self.versions.last().map_or(&[][..], |v| &v.rows);
        rows.iter().enumerate().filter_map(|(n, i)| Some((self.songs.get(*i as usize)?, self.added.get(n).copied().unwrap_or(0)))).collect()
    }
    /// Whether Spotify still calls its state like this.
    pub fn is(&self, rev: &str) -> bool {
        !rev.is_empty() && self.rev == rev && !self.versions.is_empty()
    }
    fn held(&self) -> Held {
        let mut songs: Vec<u64> = self.now().iter().map(|s| mark(&s.0.uri)).collect();
        songs.sort_unstable();
        songs.dedup();
        Held { uri: self.uri.clone(), name: self.name.clone(), rev: self.rev.clone(), at: self.versions.last().map_or(0, |v| v.at), songs }
    }
}
/// Whether a song is missing in `new` that was in `old`, or there less often.
fn loses(old: &[u32], new: &[u32]) -> bool {
    let mut left: HashMap<u32, usize> = HashMap::new();
    for i in new {
        *left.entry(*i).or_default() += 1
    }
    old.iter().any(|i| left.get_mut(i).filter(|n| **n > 0).map(|n| *n -= 1).is_none())
}

/// Where the file of a playlist is.
fn file(dir: &Path, uri: &str) -> PathBuf {
    let id: String = uri.rsplit(':').next().unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || "_-".contains(*c)).collect();
    dir.join(format!("{id}.json"))
}
/// Nothing if there is none. One that is there and cannot be read is not written over by [`write`], and one that makes
/// no sense is put aside.
pub fn read(dir: &Path, uri: &str) -> Option<Kept> {
    let file = file(dir, uri);
    let text = user_data::read_settings(&file)?;
    let kept = serde_json::from_slice(&text);
    if kept.is_err() {
        let _ = std::fs::write(file.with_extension("json.bak"), &text);
    }
    kept.ok()
}
pub fn write(dir: &Path, k: &Kept) {
    if let Ok(text) = serde_json::to_vec(k) {
        let _ = user_data::write_settings(&file(dir, &k.uri), &text);
    }
}
/// What the thread that has the files is asked to do, one after the other.
enum Ask {
    Read,
    Take(Arc<Page>, Option<String>),
    Gone(String),
    Show(String),
}
/// Works on the files in `dir` until nobody asks any more.
fn work(dir: PathBuf, asks: mpsc::Receiver<Ask>, jobs: Jobs) {
    for ask in asks {
        match ask {
            Ask::Read => {
                let files = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json"));
                let kept = files.filter_map(|p| serde_json::from_slice::<Kept>(&std::fs::read(p).ok()?).ok());
                jobs.send(Event::Care(care::News::Held(kept.filter(|k| !k.gone && !k.uri.is_empty()).map(|k| k.held()).collect())))
            }
            Ask::Take(page, rev) => {
                if let Page::List(l) = page.as_ref() {
                    let mut kept = read(&dir, &l.uri).unwrap_or_default();
                    if kept.take(l, rev.as_deref(), session::now_ms() / 1000) {
                        write(&dir, &kept)
                    }
                }
            }
            Ask::Gone(uri) => {
                if let Some(mut kept) = read(&dir, &uri).filter(|k| !k.gone) {
                    kept.gone = true;
                    write(&dir, &kept)
                }
            }
            Ask::Show(uri) => {
                let kept = read(&dir, &uri).unwrap_or_default();
                jobs.send(Event::Care(care::News::Kept(uri, Box::new(kept))))
            }
        }
    }
}

/// What a menu does with a song in one of the lists that have it.
pub enum Of {
    Open(String),
    TakeOut(Box<Track>),
}
/// The songs of a playlist as numbers, in their order, to find one quickly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held {
    pub uri: String,
    pub name: String,
    rev: String,
    at: u64,
    songs: Vec<u64>,
}
impl Held {
    fn has(&self, song: u64) -> bool {
        self.songs.binary_search(&song).is_ok()
    }
}
pub struct Keep {
    /// Whether anything is asked for and written down.
    pub on: bool,
    /// Where the files are. Usually with the settings.
    pub dir: Option<PathBuf>,
    /// Whose playlists these are.
    user: String,
    asks: Option<mpsc::Sender<Ask>>,
    held: Vec<Held>,
    /// The files were read, and Spotify was asked after that.
    read: bool,
    looked: bool,
    /// When the next look begins.
    next: Option<f64>,
    looking: Option<tokio::task::AbortHandle>,
}
impl Default for Keep {
    fn default() -> Self {
        Self { on: !cfg!(test), dir: None, user: String::new(), asks: None, held: Vec::new(), read: false, looked: false, next: None, looking: None }
    }
}
impl Keep {
    /// Whether one of the listener's own playlists has a song. Nothing if it was not looked through yet.
    pub fn has(&self, list: &str, song: u64) -> Option<bool> {
        self.held.iter().find(|h| h.uri == list).map(|h| h.has(song))
    }
    /// Whether this is one of the listener's own playlists, wherever it lies in the library. Nothing before Spotify was asked.
    pub fn owns(&self, list: &str) -> Option<bool> {
        self.looked.then(|| self.held.iter().any(|h| h.uri == list))
    }
    /// Another number once there is something else in them.
    pub fn sign(&self) -> u64 {
        self.held.iter().flat_map(|h| h.songs.iter().copied().chain([mark(&h.uri)])).fold(0, u64::wrapping_add)
    }
}
#[cfg(test)]
impl Keep {
    /// As if this playlist had never been seen.
    pub fn forget(&mut self, uri: &str) {
        self.held.retain(|h| h.uri != uri)
    }
}

/// Asks which playlists were changed since the last time, and then for these. `known` is what is here of them, and
/// `library` has the addresses of those that everybody can see are the listener's own.
async fn look(jobs: Jobs, known: HashMap<String, (String, u64)>, library: Vec<String>) {
    let news = |n| jobs.send(Event::Care(n));
    #[cfg(feature = "lab")]
    let own = if lab::fixture::active() { Ok(Vec::new()) } else { SpClient::new(jobs.api.clone()).own_playlists(&jobs.user).await };
    #[cfg(not(feature = "lab"))]
    let own = SpClient::new(jobs.api.clone()).own_playlists(&jobs.user).await;
    let own = own.unwrap_or_default();
    let mut lists: Vec<(String, Option<String>)> = own.into_iter().map(|o| (o.uri, Some(o.revision))).collect();
    if lists.is_empty() {
        lists.extend(library.into_iter().map(|u| (u, None)))
    } else {
        let mut all: Vec<String> = lists.iter().map(|l| l.0.clone()).collect();
        all.extend(library);
        news(care::News::Own(all))
    }
    let now = session::now_ms() / 1000;
    lists.retain(|(uri, rev)| match (known.get(uri), rev) {
        (Some((old, _)), Some(rev)) => old != rev,
        (Some((_, at)), None) => now.saturating_sub(*at) > TRUSTED,
        (None, _) => true,
    });
    // Those that nobody knows anything about come first.
    lists.sort_by_key(|(uri, _)| known.contains_key(uri));
    let mut failed = 0;
    for (uri, rev) in lists {
        #[cfg(feature = "lab")]
        let pause = if lab::fixture::active() { lab::fixture::LATENCY / 2 } else { PAUSE };
        #[cfg(not(feature = "lab"))]
        let pause = PAUSE;
        tokio::time::sleep(pause).await;
        match jobs.fetch_fresh(&Route::item(&uri)).await {
            Ok(page) => {
                failed = 0;
                news(care::News::Seen(Arc::new(page), rev))
            }
            Err(e) => {
                failed += 1;
                // It has enough of the questions, or there is no way to it.
                if failed == 3 || matches!(e, SpotifyError::Status { status: 429, .. }) {
                    return news(care::News::Looked(false));
                }
            }
        }
    }
    news(care::News::Looked(true))
}

impl Desk {
    /// Looks after the playlists when it is time for that.
    pub fn keep_lists(&mut self, ctx: &Context) {
        if !self.v.keep.on || self.jobs.user.is_empty() {
            return;
        }
        if self.v.keep.user != self.jobs.user {
            if let Some(task) = self.v.keep.looking.take() {
                task.abort()
            }
            // Everybody has a folder of their own, which does not tell whose it is.
            let dir = self.v.keep.dir.take().unwrap_or_else(|| user_data::data_dir().join("playlists").join(format!("{:016x}", mark(&self.jobs.user))));
            let (asks, rx) = mpsc::channel();
            let (jobs, to) = (self.jobs.clone(), dir.clone());
            std::thread::spawn(move || work(to, rx, jobs));
            let _ = asks.send(Ask::Read);
            self.v.keep = Keep { on: true, dir: Some(dir), user: self.jobs.user.clone(), asks: Some(asks), ..Default::default() };
            return;
        }
        let k = &mut self.v.keep;
        if !k.read || k.looking.is_some() {
            return;
        }
        if ctx.time < *k.next.get_or_insert(ctx.time + BEGINS) || !self.pages.contains_key(&Route::library()) {
            return;
        }
        let library = self.own_lists().map(|i| i.uri.clone()).collect();
        let known = self.v.keep.held.iter().map(|h| (h.uri.clone(), (h.rev.clone(), h.at))).collect();
        self.v.keep.looking = Some(tokio::spawn(look(self.jobs.clone(), known, library)).abort_handle())
    }
    /// The listener's own playlists in the library.
    pub fn own_lists(&self) -> impl Iterator<Item = &LibraryItem> {
        self.library().iter().filter(|i| i.kind == LibraryKind::Playlist && i.subtitle == "You" && i.uri.starts_with("spotify:playlist:"))
    }
    /// The playlists something can be made of, but for `except`, by their addresses and names: the listener's own ones first,
    /// also those in folders, and then all others of the library.
    pub fn lists_to_choose(&self, except: &str) -> Vec<(String, String)> {
        let of = |i: &LibraryItem| (i.uri.clone(), i.name.clone());
        let rest = self.library().iter().filter(|i| i.kind == LibraryKind::Playlist && i.uri.starts_with("spotify:playlist:"));
        let all = self.own_lists().map(of).chain(self.v.keep.held.iter().map(|h| (h.uri.clone(), h.name.clone()))).chain(rest.map(of));
        let mut seen = HashSet::from([except.to_owned()]);
        all.filter(|l| seen.insert(l.0.clone())).collect()
    }
    pub fn lists_read(&mut self, held: Vec<Held>) {
        let k = &mut self.v.keep;
        k.read = true;
        for h in held {
            // A page that came in the meantime is newer.
            if !k.held.iter().any(|o| o.uri == h.uri) {
                k.held.push(h)
            }
        }
    }
    pub fn lists_looked(&mut self, ctx: &Context, all: bool) {
        let k = &mut self.v.keep;
        k.looking = None;
        k.looked = true;
        k.next = Some(ctx.time + if all { AGAIN } else { LATER })
    }
    /// Forgets playlists that are not among `own`, which has all of them in their order.
    pub fn only_lists(&mut self, own: Vec<String>) {
        let place: HashMap<String, usize> = own.into_iter().enumerate().rev().map(|(i, u)| (u, i)).collect();
        let k = &mut self.v.keep;
        for h in k.held.iter().filter(|h| !place.contains_key(&h.uri)) {
            if let Some(asks) = &k.asks {
                let _ = asks.send(Ask::Gone(h.uri.clone()));
            }
        }
        k.held.retain(|h| place.contains_key(&h.uri));
        k.held.sort_by_key(|h| place[&h.uri])
    }
    /// Takes in one of the listener's own playlists as it is now. `rev` is what Spotify calls that.
    pub fn keep_page(&mut self, page: &Arc<Page>, rev: Option<String>) {
        let Page::List(l) = page.as_ref() else { return };
        if l.owner != "You" || !l.uri.starts_with("spotify:playlist:") {
            return;
        }
        let k = &mut self.v.keep;
        let mut songs: Vec<u64> = l.tracks.iter().map(|t| mark(&t.uri)).collect();
        songs.sort_unstable();
        songs.dedup();
        let at = match k.held.iter().position(|h| h.uri == l.uri) {
            Some(at) => at,
            None => {
                k.held.push(Held { uri: l.uri.clone(), ..Default::default() });
                k.held.len() - 1
            }
        };
        let held = &mut k.held[at];
        // What was changed here has another name at Spotify, which only the next look tells.
        held.rev = rev.clone().unwrap_or_else(|| if held.songs == songs { std::mem::take(&mut held.rev) } else { String::new() });
        (held.songs, held.name, held.at) = (songs, l.title.clone(), session::now_ms() / 1000);
        if let Some(asks) = &k.asks {
            let _ = asks.send(Ask::Take(page.clone(), rev));
        }
    }
    /// An edit was saved.
    pub fn keep_edit(&mut self, ctx: &Context, c: &changes::Change) {
        use changes::Change as Did;
        match c {
            Did::Add(uri, ts) => {
                if let Some(h) = self.v.keep.held.iter_mut().find(|h| h.uri == *uri) {
                    h.songs.extend(ts.iter().map(|t| mark(&t.uri)));
                    h.songs.sort_unstable();
                    h.songs.dedup();
                    h.rev.clear()
                }
            }
            Did::Delete(uri) => {
                let k = &mut self.v.keep;
                k.held.retain(|h| h.uri != *uri);
                if let Some(asks) = &k.asks {
                    let _ = asks.send(Ask::Gone(uri.clone()));
                }
            }
            Did::Remove(..) | Did::Move(..) | Did::Restore(..) | Did::Put(..) | Did::Create(..) | Did::Edit(..) => (),
            _ => return,
        }
        for key in c.keys() {
            if let Some(page) = self.pages.get(&key).cloned() {
                self.keep_page(&page, None)
            }
        }
        if let Some(next) = self.v.keep.next.as_mut() {
            *next = next.min(ctx.time + AFTER_EDIT)
        }
    }
    /// The listener's lists that have this song: their addresses and their names.
    pub fn lists_with(&self, uri: &str) -> Vec<(String, String)> {
        let song = mark(uri);
        let liked = self.likes.contains(uri).then(|| (LIKED.to_owned(), tr("Liked Songs").to_owned()));
        let own = self.v.keep.held.iter().filter(|h| h.has(song)).map(|h| (h.uri.clone(), h.name.clone()));
        liked.into_iter().chain(own).collect()
    }
    /// The menu with them, where each opens at the song or lets go of it.
    pub fn held_rows(&self, ui: &mut Ui, t: &Track) -> Option<(String, Of)> {
        let lists = self.lists_with(&t.uri);
        let mut picked = None;
        ScrollArea::new().id("held").show(ui, |ui| {
            ui.spacing = 0.;
            for (n, (uri, name)) in lists.iter().enumerate() {
                let r = menus::submenu_row(ui, ("held", n), name, Some(if pages::is_liked(uri) { Icon::Heart } else { Icon::Music }), false);
                let b = r.area;
                let near = self.over(ui, b) || ui.ctx.shows_focus(ui.make_id(("held-out", n)));
                let there = ui.ctx.animate_bool(Id::new(("held-near", n)), near, Tuning::SNAP).clamp(0., 1.);
                let old = ui.opacity;
                ui.opacity *= there;
                let label = if pages::is_liked(uri) { tr("Remove from Liked Songs") } else { tr("Remove from playlist") };
                let out = icon(ui, ("held-out", n), sub(b, b.width() - 34., (b.height() - 30.) * 0.5, 30., 30.), Icon::Trash, label, false);
                ui.opacity = old;
                if out {
                    picked = Some((uri.clone(), Of::TakeOut(Box::new(t.clone()))))
                } else if r.clicked && picked.is_none() {
                    picked = Some((uri.clone(), Of::Open(t.uri.clone())))
                }
            }
            if lists.is_empty() || self.lists_missing() {
                let there = if self.lists_missing() { tr("Looking through your playlists…") } else { tr("Not in your playlists") };
                menus::submenu_label_row(ui, there);
                // The next one can come any time.
                ui.ctx.request_repaint_after(Duration::from_millis(200))
            }
        });
        picked
    }
    /// The listener's playlists that a song is in, but for the one that is open.
    fn others_with(&self, uri: &str) -> impl Iterator<Item = &Held> {
        let (song, here) = (mark(uri), self.route.uri());
        self.v.keep.held.iter().filter(move |h| h.uri != here && h.has(song))
    }
    pub fn lists_count(&self, uri: &str) -> usize {
        self.others_with(uri).count()
    }
    /// How many those are, and what the first of them are called.
    pub fn labels(&self, uri: &str) -> (usize, String) {
        let mut names = String::new();
        let mut n = 0;
        for h in self.others_with(uri) {
            if n > 0 && n < 4 {
                names += ", "
            }
            if n < 4 {
                names += &h.name
            }
            n += 1
        }
        (n, names)
    }
    pub fn has_labels(&self) -> bool {
        !self.v.keep.held.is_empty()
    }
    /// Whether some playlists were not looked through yet.
    pub fn lists_missing(&self) -> bool {
        let k = &self.v.keep;
        k.on && !k.looked && (!k.read || self.own_lists().any(|i| !k.held.iter().any(|h| h.uri == i.uri)))
    }
    /// Somebody wants to know it now.
    pub fn hurry_lists(&mut self, ctx: &Context) {
        if self.lists_missing() && self.v.keep.next.is_some() {
            self.v.keep.next = Some(ctx.time)
        }
    }
    /// Asks for the versions of a playlist that were kept.
    pub fn ask_kept(&self, uri: &str) {
        if let Some(asks) = &self.v.keep.asks {
            let _ = asks.send(Ask::Show(uri.to_owned()));
        }
    }
    /// Opens a list and goes to a song in it.
    pub fn open_at(&mut self, ctx: &mut Context, list: &str, song: &str) {
        self.open(ctx, list);
        self.jump_to(ctx, song.to_owned(), 0)
    }
    /// Takes a song out of a playlist, which may have to be loaded first to know which row that is.
    pub fn take_out(&mut self, ctx: &mut Context, list: &str, song: &Track) {
        if pages::is_liked(list) {
            if self.saved(&song.uri) {
                self.like(ctx, song)
            }
            return;
        }
        if let Some(page) = self.pages.get(&Route::item(list)).cloned() {
            return self.take_out_of(ctx, &page, &song.uri);
        }
        let (jobs, route, song) = (self.jobs.clone(), Route::item(list), song.uri.clone());
        tokio::spawn(async move {
            let page = jobs.fetch_fresh(&route).await.ok().map(Arc::new);
            jobs.send(Event::Care(care::News::TakeOut(route, page, song)))
        });
    }
    pub fn take_out_of(&mut self, ctx: &mut Context, page: &Arc<Page>, song: &str) {
        let Page::List(l) = page.as_ref() else { return };
        let ids: Vec<String> = l.tracks.iter().zip(&l.uids).filter(|(t, id)| t.uri == song && !id.is_empty()).map(|r| r.1.clone()).collect();
        if ids.is_empty() {
            ctx.toast(Some(Icon::Warning), tr("Couldn’t save changes. Refreshing from Spotify."));
            return self.reload(Route::item(&l.uri));
        }
        self.change(ctx, changes::Change::Remove(l.uri.clone(), ids))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A playlist with a song for every letter.
    fn list(songs: &str) -> PlaylistPage {
        let song = |c: char| Track { uri: format!("spotify:track:{c}"), title: c.to_uppercase().collect(), duration_ms: 1000, added_at: "2026-12-24T10:00:00Z".into(), ..Default::default() };
        PlaylistPage {
            uri: "spotify:playlist:p".into(),
            title: "Mix".into(),
            owner: "You".into(),
            uids: songs.char_indices().map(|(i, c)| format!("{c}{i}")).collect(),
            tracks: songs.chars().map(song).collect(),
            ..Default::default()
        }
    }
    fn versions(k: &Kept) -> Vec<String> {
        k.versions.iter().map(|v| k.tracks(v).iter().map(|t| t.title.to_lowercase()).collect()).collect()
    }
    #[test]
    fn versions_of_a_playlist_are_kept_when_a_song_goes() {
        let (mut k, day) = (Kept::default(), 86_400);
        assert!(k.take(&list("abc"), Some("one"), day));
        assert!(!k.take(&list("abc"), Some("one"), day + 60), "nothing new");
        // Songs that come one after the other are one version.
        assert!(k.take(&list("abcd"), None, day + 120));
        assert!(k.take(&list("dabce"), Some("two"), day + 180));
        assert_eq!(versions(&k), ["dabce"]);
        assert_eq!((k.rev.as_str(), k.versions[0].from, k.versions[0].at), ("two", day, day + 180));
        // One that goes is not forgotten, nor is one that is there less often.
        assert!(k.take(&list("dabe"), None, day + 240));
        assert_eq!((versions(&k), k.rev.as_str()), (vec!["dabce".into(), "dabe".into()], ""));
        assert!(k.take(&list("dabce"), None, day + 300), "taken back");
        assert_eq!(versions(&k), ["dabce"]);
        assert!(k.take(&list("dabcee"), None, 3 * day));
        assert!(k.take(&list("dabce"), None, 3 * day + 9));
        assert_eq!(versions(&k), ["dabce", "dabcee", "dabce"], "the second one of a song went");
        assert!(k.take(&list("edabc"), None, 5 * day), "another day is another version");
        assert_eq!(versions(&k).len(), 4);
        // A part of it is not the playlist.
        assert!(!k.take(&PlaylistPage { uids: Vec::new(), ..list("a") }, None, 6 * day));
        assert_eq!(k.now().len(), 5);
        assert_eq!(k.now()[0].1, 1_798_106_400);
    }
    #[test]
    fn old_versions_go_with_the_songs_only_they_had() {
        let mut k = Kept::default();
        for n in 0..60u64 {
            let c = char::from_u32('a' as u32 + n as u32 % 26).unwrap();
            assert!(k.take(&list(&format!("{c}xyz")), None, n * 86_400));
        }
        assert_eq!(k.versions.len(), VERSIONS);
        assert_eq!(versions(&k).last().unwrap(), "hxyz");
        let mut k = Kept::default();
        k.take(&list("abc"), None, 0);
        k.take(&list("bcd"), None, 86_400);
        k.versions.remove(0);
        k.trim();
        assert_eq!((versions(&k), k.songs.len()), (vec!["bcd".to_owned()], 3));
    }
    #[test]
    fn a_playlist_is_found_in_its_file_again() {
        let dir = std::env::temp_dir().join(format!("rustify-keep-{}", std::process::id()));
        let mut k = Kept::default();
        k.take(&list("abca"), Some("one"), 86_400);
        write(&dir, &k);
        assert_eq!(read(&dir, "spotify:playlist:p").as_ref(), Some(&k));
        assert!(read(&dir, "spotify:playlist:q").is_none());
        // One that was cut off makes no sense, and is still there for somebody who can read it.
        let half = &serde_json::to_vec(&k).unwrap()[..40];
        std::fs::write(file(&dir, "spotify:playlist:p"), half).unwrap();
        assert!(read(&dir, "spotify:playlist:p").is_none());
        assert_eq!(std::fs::read(dir.join("p.json.bak")).unwrap(), half);
        assert_eq!(file(&dir, "spotify:playlist:../../x"), dir.join("x.json"), "an address leads nowhere else");
        let held = k.held();
        assert_eq!((held.songs.len(), held.rev.as_str()), (3, "one"));
        assert!(held.has(mark("spotify:track:b")) && !held.has(mark("spotify:track:d")));
        std::fs::remove_dir_all(&dir).unwrap()
    }
}
