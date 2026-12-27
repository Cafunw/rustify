//! Playlists as tables that other programs can open, and playlists made from the links in such a file. Every list is
//! a file of its own. What was not changed since this computer looked at it last is taken from there, and the rest is
//! asked for one after the other.
use super::*;
use care::News as Care;
use library::settings_hit_any;
use rustify_core::downloads::export_file_base;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The number of the button in the message that the files are there.
pub const SHOW: u64 = u64::MAX - 2;
/// The pause between two lists that Spotify is asked for, and after it did not answer.
const PAUSE: Duration = Duration::from_millis(1500);
const REST: Duration = Duration::from_secs(20);
/// Larger files are no lists of songs.
const MOST: u64 = 32 << 20;

pub enum News {
    /// The folder for all lists, or for the one with this address and this name.
    To(Option<(String, String)>, String),
    /// So many of all lists are done, and this one comes now.
    Step(usize, usize, String),
    Done(Option<Done>),
    /// The name of a file and the links to songs in it.
    Read(Option<(String, Vec<String>)>),
    /// What Spotify knows of them, and how many there were.
    Songs(String, usize, Vec<Track>),
}
pub struct Done {
    /// The folder with the files, or the only one.
    at: PathBuf,
    saved: usize,
    missed: usize,
    one: bool,
}
#[derive(Default)]
pub struct Tables {
    task: Option<tokio::task::AbortHandle>,
    done: usize,
    all: usize,
    name: String,
    at: Option<PathBuf>,
    /// The songs of a file, and where the listener was when they came.
    brings: Option<(Arc<[Track]>, Route)>,
}

/// A field as a table has it. What begins like a formula would be worked out by a spreadsheet, so it gets a mark in
/// front that makes it text.
fn cell(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t']) { format!("'{s}") } else { s.to_owned() };
    if s.contains([',', ';', '"', '\n', '\r']) || s.trim() != s { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}
/// The names of the columns stay English, because other services look for them.
pub fn table<const N: usize>(names: [&str; N], rows: impl Iterator<Item = [String; N]>) -> String {
    // Without the mark at its beginning a spreadsheet takes other letters than Latin ones for something else.
    let mut out = format!("\u{feff}{}\r\n", names.join(","));
    for r in rows {
        out += &r.iter().map(|c| cell(c)).collect::<Vec<_>>().join(",");
        out += "\r\n"
    }
    out
}
fn day(seconds: u64) -> String {
    if seconds == 0 { String::new() } else { session::iso(stats::local(seconds) * 1000)[..10].to_owned() }
}
fn songs<'a>(rows: impl Iterator<Item = (&'a keep::Song, u64)>) -> String {
    let link = |uri: &str| if uri.starts_with("spotify:local:") { String::new() } else { menus::web_link(uri) };
    table(["Title", "Artist", "Album", "Length", "Added", "Link"], rows.map(|(s, added)| [s.title.clone(), s.by.clone(), s.album.clone(), format_ms(s.ms), day(added), link(&s.uri)]))
}
fn seconds(iso: &str) -> u64 {
    parse_iso_seconds(iso).unwrap_or(0).max(0) as u64
}
fn of_page(l: &PlaylistPage) -> String {
    let all: Vec<_> = l.tracks.iter().map(|t| (keep::Song::of(t), seconds(&t.added_at))).collect();
    songs(all.iter().map(|(s, at)| (s, *at)))
}
fn of_albums(all: &[LibraryItem]) -> String {
    let year = |i: &LibraryItem| i.year.map_or(String::new(), |y| y.to_string());
    table(["Album", "Artist", "Year", "Added", "Link"], all.iter().map(|i| [i.name.clone(), i.subtitle.clone(), year(i), day(seconds(&i.added_at)), menus::web_link(&i.uri)]))
}
/// A path in `dir` that is free, for something that is called like this.
pub fn free(dir: &Path, name: &str, end: &str) -> PathBuf {
    let base = export_file_base(&Track { title: name.to_owned(), ..Default::default() });
    let mut names = std::iter::once(format!("{base}{end}")).chain((2..).map(|n| format!("{base} ({n}){end}"))).map(|n| dir.join(n));
    names.find(|at| !at.exists()).unwrap_or_default()
}
/// The links to songs in a text, each row's only once: some tables have the address of a song in two ways.
fn links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for row in text.lines() {
        let from = out.len();
        for uri in clips::links(row) {
            if !out[from..].contains(&uri) {
                out.push(uri)
            }
        }
    }
    out
}
fn read(at: &Path) -> Option<(String, Vec<String>)> {
    let meta = std::fs::metadata(at).ok()?;
    if !meta.is_file() || meta.len() > MOST {
        return None;
    }
    let bytes = std::fs::read(at).ok()?;
    let text = match bytes.as_slice() {
        // A spreadsheet may write two bytes for every letter.
        [0xff, 0xfe, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        _ => String::from_utf8_lossy(&bytes).into_owned(),
    };
    Some((at.file_stem()?.to_string_lossy().trim().to_owned(), links(&text))).filter(|f| !f.1.is_empty())
}

/// A list that becomes a file.
struct List {
    uri: String,
    name: String,
    /// It is here already.
    page: Option<Arc<Page>>,
    /// What Spotify calls the state it is in, if it tells.
    rev: String,
}
struct Work {
    folder: PathBuf,
    lists: Vec<List>,
    albums: Vec<LibraryItem>,
    /// Where the playlists are that this computer keeps.
    kept: Option<PathBuf>,
    one: bool,
}
impl Work {
    async fn text(&self, jobs: &Jobs, l: &List) -> Option<String> {
        if let Some(Page::List(p)) = l.page.as_deref() {
            return Some(of_page(p));
        }
        if let Some(dir) = self.kept.as_ref().filter(|_| !l.rev.is_empty()) {
            if let Some(kept) = keep::read(dir, &l.uri).filter(|k| k.is(&l.rev)) {
                return Some(songs(kept.now().into_iter()));
            }
        }
        let (pause, rest) = (PAUSE, REST);
        #[cfg(feature = "lab")]
        let (pause, rest) = if lab::fixture::active() { (lab::fixture::LATENCY / 4, lab::fixture::LATENCY / 4) } else { (pause, rest) };
        for wait in [pause, rest] {
            tokio::time::sleep(wait).await;
            if let Ok(Page::List(p)) = jobs.fetch_fresh(&Route::item(&l.uri)).await {
                return Some(of_page(&p));
            }
        }
        None
    }
    /// Writes one file after the other. Without a result nothing could be written.
    async fn run(mut self, jobs: Jobs) -> Option<Done> {
        #[cfg(feature = "lab")]
        let asks = !self.one && !lab::fixture::active();
        #[cfg(not(feature = "lab"))]
        let asks = !self.one;
        if asks {
            // This also has those that are in folders.
            for own in SpClient::new(jobs.api.clone()).own_playlists(&jobs.user).await.unwrap_or_default() {
                match self.lists.iter_mut().find(|l| l.uri == own.uri) {
                    Some(l) => l.rev = own.revision,
                    None => self.lists.push(List { uri: own.uri, name: own.name, page: None, rev: own.revision }),
                }
            }
        }
        let mut at = self.folder.clone();
        if !self.one {
            at = free(&self.folder, &format!("Rustify playlists {}", day(session::now_ms() / 1000)), "");
            std::fs::create_dir_all(&at).ok()?
        }
        let mut done = Done { at: at.clone(), saved: 0, missed: 0, one: self.one };
        let all = self.lists.len() + !self.albums.is_empty() as usize;
        if !self.albums.is_empty() {
            std::fs::write(free(&at, "Saved albums", ".csv"), of_albums(&self.albums)).ok()?;
            done.saved += 1
        }
        let mut failed = 0;
        for l in &self.lists {
            jobs.send(Event::Care(Care::Tables(News::Step(done.saved + done.missed, all, l.name.clone()))));
            // Spotify has enough of the questions, or there is no way to it.
            let text = if failed < 3 { self.text(&jobs, l).await } else { None };
            let Some(text) = text else {
                failed += 1;
                done.missed += 1;
                continue;
            };
            failed = 0;
            let file = free(&at, &l.name, ".csv");
            std::fs::write(&file, text).ok()?;
            done.saved += 1;
            if self.one {
                done.at = file
            }
        }
        Some(done)
    }
}

pub const GROUP: &str = "Playlists as files";
const SAVE: &str = "Save all playlists";
const LOAD: &str = "Playlist from a file";

impl Desk {
    pub fn table_settings(&mut self, ui: &mut Ui, q: &str) {
        if !settings_hit_any(q, &[GROUP, SAVE, LOAD, "backup", "import", "export", "CSV"]) {
            return;
        }
        if !q.is_empty() {
            library::settings_mark()
        }
        para(ui, tr("Every playlist, Liked Songs and your saved albums as tables that spreadsheets and other music services can read."));
        ui.space(4.);
        let busy = self.v.tables.task.is_some();
        let mut pressed = None;
        ui.add_enabled(!busy, |ui| {
            pressed = api::buttons(ui, &[(tr(SAVE), Icon::Download), (tr(LOAD), Icon::Folder)]);
            false
        });
        match pressed {
            Some(0) => self.ask_tables(ui.ctx, None),
            Some(_) => self.ask_list_file(ui.ctx),
            None => {}
        }
        // How far it is comes in below the buttons.
        let id = ui.make_id("tables");
        let there = ui.ctx.animate_bool(id, busy, Tuning::SMOOTH).clamp(0., 1.);
        if there < 0.01 {
            return;
        }
        let a = row(ui, 58. * there);
        let (clip, opacity) = (ui.clip, ui.opacity);
        (ui.clip, ui.opacity) = (clip.intersect(a.expand2(vec2(4., 0.))), opacity * there);
        let t = &self.v.tables;
        let label = tf("Saving {done} of {total}", &[("done", &(t.done + 1).min(t.all).to_string()), ("total", &t.all.to_string())]);
        let label = if t.all == 0 { tr("Saving…").to_owned() } else { format!("{label} · {}", t.name) };
        let part = if t.all == 0 { 0. } else { t.done as f32 / t.all as f32 };
        let w = button_width(ui, tr("Cancel"), 14., 32., 84.);
        text(ui, sub(a, 0., 10., a.width() - w - 12., 24.), &label, 13., Weight::Medium, text_color());
        let bar = sub(a, 0., 42., a.width() - w - 12., 4.);
        let part = ui.ctx.animate(id.with("part"), if busy { part } else { 1. }, Tuning::SMOOTH).clamp(0., 1.);
        ui.painter().fill(bar, 2., text_color().fade(0.14));
        ui.painter().fill(sub(bar, 0., 0., (bar.width() * part).max(4.), 4.), 2., accent_color());
        let stops = busy && outline(ui, "tables-stop", sub(a, a.width() - w, 14., w, 32.), tr("Cancel"));
        (ui.clip, ui.opacity) = (clip, opacity);
        if stops {
            if let Some(task) = self.v.tables.task.take() {
                task.abort()
            }
            ui.ctx.toast(Some(Icon::Info), tr("Saving stopped. The files that were done stay."))
        }
    }
    /// Asks for a folder for all lists, or for the one with this address and this name.
    pub fn ask_tables(&mut self, ctx: &mut Context, one: Option<(String, String)>) {
        if self.v.tables.task.is_none() && self.can_pick(ctx) {
            let j = self.jobs.clone();
            tokio::task::spawn_blocking(move || {
                if let Some(folder) = native::pick_folder() {
                    j.send(Event::Care(Care::Tables(News::To(one, folder))))
                }
            });
        }
    }
    /// Asks for a file with links to songs.
    pub fn ask_list_file(&mut self, ctx: &mut Context) {
        if self.can_pick(ctx) {
            let j = self.jobs.clone();
            tokio::task::spawn_blocking(move || {
                if let Some(at) = native::pick_table() {
                    j.send(Event::Care(Care::Tables(News::Read(read(Path::new(&at))))))
                }
            });
        }
    }
    pub fn save_tables(&mut self, one: Option<(String, String)>, folder: String) {
        if self.v.tables.task.is_some() {
            return;
        }
        let list = |uri: &str, name: &str| List { uri: uri.to_owned(), name: name.to_owned(), page: None, rev: String::new() };
        let mut work = Work { folder: folder.into(), lists: Vec::new(), albums: Vec::new(), kept: self.v.keep.dir.clone(), one: one.is_some() };
        if let Some((uri, name)) = &one {
            work.lists.push(List { page: self.pages.get(&Route::item(uri)).cloned(), ..list(uri, name) })
        } else {
            work.lists.push(list(LIKED, tr("Liked Songs")));
            for i in self.library() {
                match i.kind {
                    LibraryKind::Playlist if i.uri.starts_with("spotify:playlist:") => work.lists.push(list(&i.uri, &i.name)),
                    // One that is not out yet has no songs to write down.
                    LibraryKind::Album if !rustify_core::prerelease::is_uri(&i.uri) => work.albums.push(i.clone()),
                    _ => {}
                }
            }
        }
        let j = self.jobs.clone();
        let task = tokio::spawn(async move {
            let done = work.run(j.clone()).await;
            j.send(Event::Care(Care::Tables(News::Done(done))));
            // Nobody else would tell a window that is hidden.
            tray::wake()
        });
        self.v.tables = Tables { task: Some(task.abort_handle()), brings: self.v.tables.brings.take(), ..Default::default() }
    }
    /// Opens the playlist that has the songs of a file by now, unless the listener went on to something else.
    pub fn open_brought(&mut self, c: &changes::Change) {
        let changes::Change::Add(uri, songs) = c else { return };
        if let Some((_, from)) = self.v.tables.brings.take_if(|b| Arc::ptr_eq(&b.0, songs)) {
            if self.route == from {
                self.go(Route::item(uri))
            }
        }
    }
    /// Shows the files that were written last.
    pub fn show_tables(&self) {
        if let Some(at) = &self.v.tables.at {
            css::show_folder(at)
        }
    }
    pub fn tables_news(&mut self, ctx: &mut Context, news: News) {
        match news {
            News::To(one, folder) => self.save_tables(one, folder),
            // One that was still on its way when it was stopped tells nothing any more.
            News::Step(..) | News::Done(_) if self.v.tables.task.is_none() => {}
            News::Step(done, all, name) => {
                let t = &mut self.v.tables;
                (t.done, t.all, t.name) = (done, all, name)
            }
            News::Done(done) => {
                self.v.tables.task = None;
                let Some(done) = done else { return ctx.toast(Some(Icon::Warning), tr("Couldn’t write to this folder")) };
                if done.saved == 0 {
                    return ctx.toast(Some(Icon::Warning), tr("Couldn’t load this playlist"));
                }
                let name = done.at.file_name().unwrap_or_default().to_string_lossy();
                let text = match (done.one, done.missed) {
                    (true, _) => tf("Saved as “{name}”", &[("name", &name)]),
                    (_, missed) => {
                        let saved = i18n::tn("{count} list saved", "{count} lists saved", done.saved as u64);
                        if missed == 0 { saved } else { format!("{saved} · {}", tf("{count} couldn’t be loaded", &[("count", &i18n::format_count(missed as u64))])) }
                    }
                };
                ctx.toast_action(Some(if done.missed > 0 { Icon::Warning } else { Icon::Check }), &text, tr("Open folder"), SHOW);
                self.v.tables.at = Some(done.at)
            }
            News::Read(None) => ctx.toast(Some(Icon::Info), tr("There are no links to songs in this file")),
            News::Read(Some((name, links))) => {
                ctx.toast(Some(Icon::Search), tr("Looking up the songs…"));
                let j = self.jobs.clone();
                tokio::spawn(async move {
                    let n = links.len();
                    let songs = j.songs(links, HashMap::new()).await;
                    j.send(Event::Care(Care::Tables(News::Songs(name, n, songs))))
                });
            }
            News::Songs(name, n, songs) => {
                if songs.is_empty() {
                    return ctx.toast(Some(Icon::Info), tr("Spotify does not know these songs"));
                }
                let missing = n - songs.len().min(n);
                if missing > 0 {
                    ctx.toast(Some(Icon::Info), &i18n::tn("{count} song was not found", "{count} songs were not found", missing as u64))
                }
                let songs: Arc<[Track]> = songs.into();
                self.v.tables.brings = Some((songs.clone(), self.route.clone()));
                self.new_list_of(ctx, songs, name)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_can_be_read_again() {
        let song = |id: char, title: &str, by: &str| Track {
            uri: format!("spotify:track:{}", id.to_string().repeat(22)),
            title: title.into(),
            artist_names: by.into(),
            duration_ms: 185_000,
            added_at: "2026-12-24T12:00:00Z".into(),
            ..Default::default()
        };
        let tracks = vec![song('a', "Rain, \"again\"", "Ода"), song('b', "=1+1", "A; B"), song('a', "Two\nlines", ""), Track { uri: "spotify:local:x".into(), ..song('c', "Mine", "Me") }];
        let text = of_page(&PlaylistPage { tracks, ..Default::default() });
        let mut rows = text.split("\r\n");
        assert_eq!(rows.next(), Some("\u{feff}Title,Artist,Album,Length,Added,Link"));
        assert_eq!(rows.next().unwrap(), format!("\"Rain, \"\"again\"\"\",Ода,,3:05,2026-12-24,https://open.spotify.com/track/{}", "a".repeat(22)));
        assert!(rows.next().unwrap().starts_with("'=1+1,\"A; B\","), "a spreadsheet shall not work it out");
        assert_eq!(links(&text).iter().map(|u| u.chars().last().unwrap()).collect::<String>(), "aba", "a song can be there twice");
        assert!(text.ends_with("Mine,Me,,3:05,2026-12-24,\r\n"))
    }
    #[test]
    fn files_of_others_are_read_too() {
        let dir = std::env::temp_dir().join(format!("rustify-tables-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = ("a".repeat(22), "b".repeat(22));
        let text = format!("Track URI;Name;Link\r\nspotify:track:{a};Rain;https://open.spotify.com/track/{a}?si=1\r\nspotify:track:{b};Snow;\r\n");
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        std::fs::write(dir.join("Rainy days.csv"), &text).unwrap();
        std::fs::write(dir.join("Wide.txt"), wide).unwrap();
        std::fs::write(dir.join("Nothing.csv"), "Album\r\nhttps://open.spotify.com/album/x").unwrap();
        let want = vec![format!("spotify:track:{a}"), format!("spotify:track:{b}")];
        assert_eq!(read(&dir.join("Rainy days.csv")), Some(("Rainy days".into(), want.clone())));
        assert_eq!(read(&dir.join("Wide.txt")).unwrap().1, want);
        assert!(read(&dir.join("Nothing.csv")).is_none() && read(&dir).is_none());
        assert_eq!(free(&dir, "Rainy days", ".csv").file_name().unwrap(), "Rainy days (2).csv");
        assert_eq!(free(&dir, "Rock / Pop: 80s?", ".csv").file_name().unwrap(), "Rock _ Pop_ 80s_.csv");
        std::fs::remove_dir_all(dir).unwrap()
    }
}
