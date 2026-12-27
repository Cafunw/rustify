//! What the listener notes about songs: stars, and tags of their own. That is kept on this computer, in a file next
//! to the settings with a line for each time that a song was given others. The songs have only a number here.
use super::*;
use columns::mark;
use dials::{Side, STARS};
use rust_glass::geometry::lerp;
use serde::{Deserialize, Serialize};
use sheet::What;
use stats::Piece;
use std::io::Write;
use std::path::Path;

/// The most letters that a tag has.
const LETTERS: usize = 40;

/// What was noted about a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub stars: u8,
    pub tags: Vec<Arc<str>>,
}
/// A line of the file. The last one of a song counts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    #[serde(flatten)]
    song: Piece,
    stars: u8,
    tags: Vec<String>,
}
impl Line {
    fn note(&self) -> Note {
        Note { stars: self.stars.min(STARS), tags: self.tags.iter().map(|t| t.as_str().into()).collect() }
    }
    fn empty(&self) -> bool {
        self.stars == 0 && self.tags.is_empty()
    }
}
/// The file changes at one place at a time.
static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// The last line of each song in the order they came, and how many lines there are.
fn read(file: &Path) -> (Vec<Line>, usize) {
    let text = std::fs::read(file).unwrap_or_default();
    let mut places: HashMap<String, usize> = HashMap::new();
    let (mut all, mut n) = (Vec::<Line>::new(), 0);
    for line in text.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice::<Line>(l).ok()).filter(|l| !l.song.uri.is_empty()) {
        n += 1;
        match places.get(&line.song.uri) {
            Some(at) => all[*at] = line,
            None => {
                places.insert(line.song.uri.clone(), all.len());
                all.push(line)
            }
        }
    }
    (all, n)
}
fn text(lines: &[Line]) -> String {
    lines.iter().filter_map(|l| serde_json::to_string(l).ok()).map(|l| l + "\n").collect()
}
fn append(file: &Path, lines: &[Line]) -> std::io::Result<()> {
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?
    }
    std::fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(text(lines).as_bytes())
}
/// All that was noted, for another computer. Files of this one stay out of it.
pub fn for_others(file: &Path) -> Vec<Line> {
    let (mut all, _) = read(file);
    all.retain(|l| !l.empty() && l.song.uri.starts_with("spotify:") && !local_files::is_local_uri(&l.song.uri));
    all.iter_mut().filter(|l| !l.song.art.starts_with("https://")).for_each(|l| l.song.art.clear());
    all
}
/// Takes in what was noted on another computer, where that is newer. Returns the file as it was.
pub fn merge(file: &Path, new: Vec<Line>) -> std::io::Result<Vec<u8>> {
    let old = std::fs::read(file).unwrap_or_default();
    let there: HashMap<String, u64> = read(file).0.into_iter().map(|l| (l.song.uri, l.song.at)).collect();
    let fits = |l: &Line| l.song.uri.starts_with("spotify:") && l.stars <= STARS && l.tags.iter().all(|t| tag_name(t).as_deref() == Some(t));
    let new: Vec<Line> = new.into_iter().filter(|l| fits(l) && there.get(&l.song.uri).is_none_or(|at| *at < l.song.at)).collect();
    append(file, &new)?;
    Ok(old)
}
/// Puts the file back as it was.
pub fn unmerge(file: &Path, old: &[u8]) {
    let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let _ = user_data::write_settings(file, old);
}
/// A tag as it is written, or nothing if it is none.
fn tag_name(typed: &str) -> Option<String> {
    let name = typed.split_whitespace().collect::<Vec<_>>().join(" ").trim_start_matches('#').to_owned();
    (!name.is_empty() && name.chars().count() <= LETTERS && !name.chars().any(char::is_control)).then_some(name)
}

/// What the thread that has the file is asked to do.
enum Ask {
    Write(Vec<Line>),
    /// Hands on the songs that something is noted about.
    Songs(Box<dyn FnOnce(Vec<Track>) + Send>),
}
fn work(file: PathBuf, asks: mpsc::Receiver<Ask>, out: mpsc::Sender<HashMap<u64, Note>>) {
    let (all, lines) = read(&file);
    let _ = out.send(all.iter().filter(|l| !l.empty()).map(|l| (mark(&l.song.uri), l.note())).collect());
    // Most of them were written over since.
    let kept: Vec<Line> = all.into_iter().filter(|l| !l.empty()).collect();
    if lines > 2 * kept.len() + 200 {
        let _one = FILE.lock().unwrap_or_else(|e| e.into_inner());
        let _ = user_data::write_settings(&file, text(&kept).as_bytes());
    }
    drop(kept);
    for ask in asks {
        match ask {
            Ask::Write(lines) => _ = append(&file, &lines),
            Ask::Songs(to) => to(read(&file).0.iter().filter(|l| !l.empty()).map(|l| Track { playcount: None, ..l.song.track(0) }).collect()),
        }
    }
}

/// What is noted about all songs.
pub struct Stars {
    /// Where that is written to. Without a file it is forgotten with the end of the program.
    pub file: Option<PathBuf>,
    songs: HashMap<u64, Note>,
    /// Another number for each change.
    pub version: u64,
    asks: Option<mpsc::Sender<Ask>>,
    coming: Option<mpsc::Receiver<HashMap<u64, Note>>>,
    /// What takes the last change back, with its number.
    back: Option<(u64, Vec<(Track, Note)>)>,
}
impl Default for Stars {
    fn default() -> Self {
        let file = (!cfg!(test)).then(|| user_data::data_dir().join("stars.jsonl"));
        Self { file, songs: HashMap::new(), version: 0, asks: None, coming: None, back: None }
    }
}
static NOTHING: Note = Note { stars: 0, tags: Vec::new() };
impl Stars {
    pub fn of(&self, uri: &str) -> &Note {
        self.songs.get(&mark(uri)).unwrap_or(&NOTHING)
    }
    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }
    /// The number that takes the last change back.
    pub fn given(&self) -> Option<u64> {
        self.back.as_ref().map(|b| b.0)
    }
    /// Whether the file was read.
    pub fn ready(&self) -> bool {
        self.file.is_none() || self.asks.is_some() && self.coming.is_none()
    }
    /// Reads the file once.
    pub fn look(&mut self) {
        if let (Some(file), None) = (&self.file, &self.asks) {
            let ((asks, rx), (tx, coming)) = (mpsc::channel(), mpsc::channel());
            let file = file.clone();
            std::thread::spawn(move || work(file, rx, tx));
            (self.asks, self.coming) = (Some(asks), Some(coming))
        }
        if let Some(read) = self.coming.as_ref().and_then(|c| c.try_recv().ok()) {
            self.coming = None;
            for (song, note) in read {
                // What was noted in the meantime is newer.
                self.songs.entry(song).or_insert(note);
            }
            self.version += 1
        }
    }
    /// The file has something else in it now.
    pub fn reread(&mut self) {
        *self = Self { file: self.file.take(), version: self.version + 1, ..Default::default() }
    }
    /// The songs that something is noted about.
    pub fn all_songs(&self, to: impl FnOnce(Vec<Track>) + Send + 'static) {
        match &self.asks {
            Some(asks) => _ = asks.send(Ask::Songs(Box::new(to))),
            None => to(Vec::new()),
        }
    }
    /// The tags there are, those of the most songs first.
    pub fn tags(&self) -> Vec<(Arc<str>, usize)> {
        let mut all: HashMap<&Arc<str>, usize> = HashMap::new();
        self.songs.values().flat_map(|n| &n.tags).for_each(|t| *all.entry(t).or_default() += 1);
        let mut all: Vec<_> = all.into_iter().map(|(t, n)| (t.clone(), n)).collect();
        all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
        all
    }
    /// The way a tag is written that was typed. One that is there already keeps its letters.
    fn tag(&self, typed: &str) -> Option<Arc<str>> {
        let name = tag_name(typed)?;
        let low = name.to_lowercase();
        let there = self.songs.values().flat_map(|n| &n.tags).find(|t| t.to_lowercase() == low);
        Some(there.cloned().unwrap_or_else(|| name.as_str().into()))
    }
    /// Changes what is noted about these songs.
    fn change(&mut self, songs: &[Track], how: impl Fn(usize, &mut Note)) {
        let mut lines = Vec::new();
        for (n, t) in songs.iter().enumerate().filter(|(_, t)| !t.uri.is_empty()) {
            let note = self.songs.entry(mark(&t.uri)).or_default();
            let old = note.clone();
            how(n, note);
            if *note != old {
                let song = Piece { at: session::now_ms() / 1000, ..Piece::of(t) };
                lines.push(Line { song, stars: note.stars, tags: note.tags.iter().map(|t| t.to_string()).collect() })
            }
        }
        // Before the file was read it has to be known that there is nothing any more.
        if self.coming.is_none() {
            self.songs.retain(|_, n| *n != NOTHING)
        }
        if !lines.is_empty() {
            self.version += 1;
            if let Some(asks) = &self.asks {
                let _ = asks.send(Ask::Write(lines));
            }
        }
    }
    /// How many of these songs have the tag.
    fn count(&self, songs: &[Track], tag: &str) -> usize {
        songs.iter().filter(|t| self.of(&t.uri).tags.iter().any(|t| **t == *tag)).count()
    }
}
/// So many stars in words.
pub fn told(n: u8) -> String {
    if n == 0 { tr("No stars").into() } else { i18n::tn("{count} star", "{count} stars", n as u64) }
}

/// The window for the stars and tags of some songs.
pub struct Open {
    songs: Arc<[Track]>,
    /// What was noted about them when it was opened.
    before: Vec<Note>,
    /// The tags to choose from. They keep their places while it is open, and one that no song has any more stays.
    tags: Vec<Arc<str>>,
    typed: String,
    typing: bool,
    tall: f32,
}
impl Open {
    pub fn head(&self) -> (String, String, f32) {
        let about = match &self.songs[..] {
            [t] if t.artist_names.is_empty() => t.title.clone(),
            [t] => format!("{} · {}", t.title, t.artist_names),
            all => i18n::tn("{count} song", "{count} songs", all.len() as u64),
        };
        (tr("Stars and tags").into(), about, self.tall)
    }
}

impl Desk {
    pub fn open_stars(&mut self, ctx: &mut Context, mut songs: Vec<Track>) {
        let mut seen = HashSet::new();
        songs.retain(|t| !t.uri.is_empty() && !rustify_player::is_speech(t) && seen.insert(t.uri.clone()));
        if songs.is_empty() {
            return ctx.toast(Some(Icon::Info), tr("Point at a song or select some first"));
        }
        let before = songs.iter().map(|t| self.v.stars.of(&t.uri).clone()).collect();
        let tags = self.v.stars.tags().into_iter().map(|t| t.0).collect();
        self.open_sheet(ctx, What::Stars(Open { songs: songs.into(), before, tags, typed: String::new(), typing: false, tall: 380. }))
    }
    /// The window with them has closed.
    pub fn stars_left(&mut self, ctx: &mut Context, o: Open) {
        let changed: Vec<(Track, Note)> = o.songs.iter().cloned().zip(o.before).filter(|(t, old)| self.v.stars.of(&t.uri) != old).collect();
        if changed.is_empty() {
            return;
        }
        let one = changed.len() == 1;
        self.can_unstar(ctx, changed, if one { tr("Stars and tags saved").into() } else { i18n::tn("Saved for {count} song", "Saved for {count} songs", o.songs.len() as u64) })
    }
    fn can_unstar(&mut self, ctx: &mut Context, old: Vec<(Track, Note)>, said: String) {
        if let Some((n, _)) = self.v.stars.back.take() {
            ctx.close_toast(n)
        }
        let n = self.v.undo_number;
        self.v.undo_number += 1;
        self.v.stars.back = Some((n, old));
        ctx.toast_action(Some(Icon::Star), said, tr("Undo"), n)
    }
    /// Gives one song other stars, from its line in a list.
    pub fn give_stars(&mut self, ctx: &mut Context, t: &Track, n: u8) {
        let old = self.v.stars.of(&t.uri).clone();
        self.v.stars.change(std::slice::from_ref(t), |_, note| note.stars = n);
        self.can_unstar(ctx, vec![(t.clone(), old)], format!("{} · {}", t.title, told(n)))
    }
    /// Takes the last change back if that is what `number` stands for, or, without one, if it was the last thing done.
    pub fn undo_stars(&mut self, ctx: &mut Context, number: Option<u64>) -> bool {
        let Some(n) = self.v.stars.back.as_ref().map(|b| b.0) else { return false };
        let last = self.pending.is_none() && self.last_deed() == Some(n);
        if !number.map_or(last, |x| x == n) {
            return false;
        }
        let (songs, notes): (Vec<Track>, Vec<Note>) = self.v.stars.back.take().map(|b| b.1).unwrap_or_default().into_iter().unzip();
        self.v.stars.change(&songs, |n, note| *note = notes[n].clone());
        ctx.close_toast(n);
        ctx.request_repaint();
        true
    }
    pub fn stars_sheet(&mut self, ui: &mut Ui, o: &mut Open) {
        let songs = o.songs.clone();
        let first = self.v.stars.of(&songs[0].uri).stars;
        let same = songs.iter().all(|t| self.v.stars.of(&t.uri).stars == first).then_some(first);
        let top = ui.next_pos().y;
        ui.space(6.);
        let a = row(ui, 46.);
        let mut given = dials::stars(ui, "stars", sub(a, -4., 0., 220., 46.), 42., same, 1., tr("Your stars"));
        if !o.typing {
            for n in 0..=STARS {
                if ui.ctx.input.take_key(Key::Char((b'0' + n) as char)) {
                    given = Some(n)
                }
            }
        }
        if let Some(n) = given {
            self.v.stars.change(&songs, |_, note| note.stars = n)
        }
        right(ui, sub(a, 220., 0., a.width() - 220., 46.), &same.map_or_else(|| tr("Different stars").into(), told), 13.5, Weight::Medium, MUTED);
        ui.space(12.);
        let a = row(ui, 26.);
        mark_heading(ui, a, tr("Tags"));
        ui_kit::text(ui, a, tr("Tags"), 15.5, Weight::Bold, text_color());
        ui.space(6.);
        let a = row(ui, 42.);
        let new = self.v.stars.tag(&o.typed);
        let add = button_width(ui, tr("Add"), 14., 51., 86.).ceil();
        let there = ui.ctx.animate_bool(ui.make_id("adds"), new.is_some(), dials::motion()).clamp(0., 1.);
        let w = a.width() - (add + 10.) * there;
        let field = ui.in_rect("tag", sub(a, 0., 0., w, 40.), |ui| ui.add(TextEdit::new(&mut o.typed).hint(tr("New tag, such as late night")).width(w)));
        self.v.editing |= field.focused;
        // Enter takes the focus from the field before it gets here.
        let entered = std::mem::replace(&mut o.typing, field.focused) && ui.ctx.input.take_key(Key::Enter);
        let mut pressed = false;
        if there > 0.02 {
            let old = ui.opacity;
            ui.opacity *= there;
            pressed = pill(ui, "tag-add", sub(a, a.width() - add * lerp(0.8, 1., there), 2., add, 36.), tr("Add"), Some(Icon::Plus), true);
            ui.opacity = old
        }
        if let Some(tag) = new.filter(|_| entered || pressed) {
            self.v.stars.change(&songs, |_, note| {
                if !note.tags.contains(&tag) {
                    note.tags.push(tag.clone())
                }
            });
            if !o.tags.contains(&tag) {
                o.tags.insert(0, tag)
            }
            o.typed.clear();
            ui.ctx.set_focus(Some(field.id))
        }
        ui.space(10.);
        // Those of other songs, too. What is typed looks for them.
        let mut all = o.tags.clone();
        let typed = o.typed.trim().trim_start_matches('#').to_lowercase();
        if !typed.is_empty() {
            all.retain(|t| t.to_lowercase().contains(&typed))
        }
        let above = ui.next_pos().y - top;
        let tall = if all.is_empty() {
            let words = if typed.is_empty() { tr("Tags are your own words for songs. Lists can be filtered by them, and they stay on this computer.") } else { tr("No tag is called like that yet.") };
            let a = ui.next_pos();
            para(ui, words);
            ui.next_pos().y - a.y
        } else {
            let h = ui.available_height();
            let mut tall = 0.;
            ScrollArea::new().id("tags").height(h).fade(0., 14.).show(ui, |ui| {
                ui.spacing = 0.;
                let from = ui.next_pos().y;
                let sides: Vec<Side> = all
                    .iter()
                    .map(|t| match self.v.stars.count(&songs, t) {
                        0 => Side::Off,
                        n if n < songs.len() => Side::Some,
                        _ => Side::On,
                    })
                    .collect();
                if let Some(n) = dials::choices(ui, "tag", all.iter().map(|t| &**t).zip(sides.iter().copied())) {
                    let (tag, on) = (&all[n], sides[n] != Side::On);
                    self.v.stars.change(&songs, |_, note| {
                        note.tags.retain(|t| t != tag);
                        if on {
                            note.tags.push(tag.clone())
                        }
                    })
                }
                tall = ui.next_pos().y - from
            });
            tall
        };
        // Its head and its edges.
        o.tall = (above + tall + 68. + 44. + 6.).clamp(300., 560.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Track {
        Track { uri: format!("spotify:track:{id}"), title: id.into(), artist_names: "Vera".into(), artists: vec![ArtistRef { uri: "spotify:artist:v".into(), name: "Vera".into() }], duration_ms: 1000, ..Default::default() }
    }
    fn wait(s: &mut Stars, done: impl Fn(&Stars) -> bool) {
        for _ in 0..500 {
            s.look();
            if done(s) {
                return;
            }
            std::thread::sleep(Duration::from_millis(4))
        }
        panic!("it never came")
    }
    #[test]
    fn stars_and_tags_are_there_again_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("rustify-stars-{}", uuid::Uuid::new_v4().simple()));
        let new = || Stars { file: Some(dir.join("stars.jsonl")), ..Default::default() };
        let mut s = new();
        let (a, b, late) = (song("a"), song("b"), Arc::<str>::from("Late night"));
        // Before the file was read.
        s.change(&[a.clone(), b.clone()], |_, n| n.stars = 4);
        wait(&mut s, |s| s.coming.is_none());
        s.change(&[a.clone(), b.clone()], |_, n| n.tags.push(late.clone()));
        s.change(std::slice::from_ref(&b), |_, n| n.stars = 0);
        assert_eq!(s.tag("  #late   NIGHT ").as_deref(), Some("Late night"), "one that is there keeps its letters");
        assert_eq!((s.tag(" "), s.tag(&"x".repeat(41))), (None, None));
        let (tx, rx) = mpsc::channel();
        s.all_songs(move |all| _ = tx.send(all));
        let all = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(all.iter().map(|t| (t.uri.as_str(), t.artist_names.as_str())).collect::<Vec<_>>(), [("spotify:track:a", "Vera"), ("spotify:track:b", "Vera")]);
        let mut again = new();
        wait(&mut again, |s| s.songs.len() == 2);
        assert_eq!((again.of(&a.uri).stars, again.of(&b.uri).stars), (4, 0));
        assert_eq!(again.tags(), [(late.clone(), 2)]);
        // Nothing noted is nothing kept.
        again.change(&[a.clone(), b.clone()], |_, n| *n = Note::default());
        assert!(again.is_empty() && again.tags().is_empty());
        let (tx, rx) = mpsc::channel();
        again.all_songs(move |all| _ = tx.send(all.len()));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn what_was_noted_elsewhere_comes_in_where_it_is_newer() {
        let dir = std::env::temp_dir().join(format!("rustify-stars-{}", uuid::Uuid::new_v4().simple()));
        let at = dir.join("stars.jsonl");
        let line = |uri: &str, at: u64, stars: u8, tag: &str| Line { song: Piece { at, uri: uri.into(), art: "C:/covers/a.jpg".into(), ..Default::default() }, stars, tags: vec![tag.into()] };
        append(&at, &[line("spotify:track:a", 10, 3, "car"), line("spotify:track:b", 10, 3, "car"), line("spotify:local:x", 10, 1, "car")]).unwrap();
        let new = vec![line("spotify:track:a", 20, 5, "home"), line("spotify:track:b", 5, 1, "home"), line("spotify:track:c", 1, 2, "home"), line("spotify:track:d", 9, 9, "home"), line("file:///x.mp3", 9, 1, "home")];
        let old = merge(&at, new).unwrap();
        let all: Vec<_> = for_others(&at).into_iter().map(|l| (l.song.uri, l.stars, l.song.art)).collect();
        assert_eq!(all, [("spotify:track:a".into(), 5, String::new()), ("spotify:track:b".into(), 3, String::new()), ("spotify:track:c".into(), 2, String::new())]);
        unmerge(&at, &old);
        assert_eq!(for_others(&at).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
