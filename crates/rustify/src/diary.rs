//! The window about what was listened to, as files: plays that Spotify has written down come in, and everything that
//! was counted goes out as a table, or in the form of Spotify itself that other services can read.
use super::*;
use history::News;
use serde_json::json;
use stats::Piece;
use std::io::Write;
use std::path::Path;

/// The numbers of the buttons in messages: that takes back what was added or removed, and that shows the file.
pub const BACK: u64 = u64::MAX - 21;
pub const SHOW: u64 = u64::MAX - 22;
pub const ADD: &str = "Add your Spotify history";
/// Where Spotify can be asked for the files.
const PRIVACY: &str = "https://www.spotify.com/account/privacy/";

#[derive(Default)]
pub struct Diary {
    /// Something is read or written.
    pub busy: bool,
    /// Spotify is asked for more about the songs, or it has told all it knows.
    asks: Option<tokio::task::JoinHandle<()>>,
    known: bool,
    /// How many plays came from Spotify, and the days of the first and the last one.
    there: Option<(u64, i64, i64)>,
    pub saved: Option<PathBuf>,
    /// What was left of files that were removed is gone.
    tidy: bool,
}
impl Diary {
    pub fn there(&mut self, there: Option<(u64, i64, i64)>) {
        self.there = there
    }
    /// The first and the last year that Spotify told of.
    pub fn years(&self) -> Option<(i64, i64)> {
        self.there.map(|(_, a, b)| (civil_from_days(a).0, civil_from_days(b).0))
    }
    pub fn show(&self) {
        if let Some(at) = &self.saved {
            css::show_folder(at)
        }
    }
}
fn span((from, to): (i64, i64)) -> String {
    if from == to { from.to_string() } else { format!("{from}–{to}") }
}

/// Buttons next to each other. In Spotify the usual ones have the color of the window, so they get a line around them.
fn choices(ui: &mut Ui, all: &[(&str, Icon)]) -> Option<usize> {
    if !css::spotify() {
        return api::buttons(ui, all);
    }
    let widths: Vec<f32> = all.iter().map(|b| button_width(ui, b.0, 14., 34., 0.)).collect();
    let at = flow(&widths, 8., ui.available_width());
    let a = row(ui, 36. + 44. * at.last().map_or(0, |p| p.1) as f32);
    (0..all.len()).filter(|&n| outline(ui, all[n].0, sub(a, at[n].0, at[n].1 as f32 * 44., widths[n], 36.), all[n].0)).last()
}

/// Everything that was heard as a table.
fn table(all: impl Iterator<Item = Piece>) -> String {
    let link = |uri: &str| if uri.starts_with("spotify:") && !local_files::is_local_uri(uri) { menus::web_link(uri) } else { String::new() };
    let row = |p: Piece| {
        let by = p.by.iter().map(|a| a.1.as_str()).collect::<Vec<_>>().join(", ");
        let time = session::iso(stats::local(p.at) * 1000);
        let time = time.get(..19).unwrap_or(&time).replace('T', " ");
        [time, link(&p.uri), p.title, by, p.album.1, (p.ms / 1000).to_string(), if p.play { "yes" } else { "no" }.into()]
    };
    let rows = all.map(row).map(|[time, link, title, by, album, seconds, play]| [time, title, by, album, seconds, play, link]);
    tables::table(["Time", "Title", "Artist", "Album", "Seconds", "Counted", "Link"], rows)
}
/// The same as Spotify writes it. Such a file can be added again, here or on another computer.
fn write_entries(all: impl Iterator<Item = Piece>, out: &mut impl Write) -> std::io::Result<()> {
    out.write_all(b"[")?;
    for (n, p) in all.enumerate() {
        let known = p.uri.starts_with("spotify:") && !local_files::is_local_uri(&p.uri);
        let uri = known.then_some(&p.uri);
        let by = p.by.first().map(|a| &a.1);
        let mut e = json!({
            "ts": session::iso(p.at * 1000 + p.ms).get(..19).map(|t| format!("{t}Z")),
            "ms_played": p.ms,
            "reason_end": if p.play { "trackdone" } else { "endplay" },
        });
        let more = if p.speech {
            json!({"episode_name": p.title, "episode_show_name": by, "spotify_episode_uri": uri})
        } else {
            json!({"master_metadata_track_name": p.title, "master_metadata_album_artist_name": by, "master_metadata_album_album_name": Some(&p.album.1).filter(|a| !a.is_empty()), "spotify_track_uri": uri})
        };
        if let (Some(e), serde_json::Value::Object(more)) = (e.as_object_mut(), more) {
            e.extend(more)
        }
        out.write_all(if n == 0 { b"\n" } else { b",\n" })?;
        serde_json::to_writer(&mut *out, &e)?
    }
    out.write_all(b"\n]\n")
}
fn save(stats: PathBuf, folder: &Path, plain: bool) -> Option<PathBuf> {
    let mut all: Vec<Piece> = stats::all(Some(stats)).collect();
    all.sort_by_key(|p| p.at);
    let name = |what: &str| format!("Rustify {what} {}", stats::today());
    if plain {
        let at = tables::free(folder, &name("listening history"), ".csv");
        return std::fs::write(&at, table(all.into_iter())).is_ok().then_some(at);
    }
    // Others look for this beginning of its name.
    let at = tables::free(folder, &format!("Streaming_History_Audio_{}", name("")), ".json");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&at).ok()?);
    let done = write_entries(all.into_iter(), &mut out).and_then(|()| out.flush());
    if done.is_err() {
        _ = std::fs::remove_file(&at)
    }
    done.is_ok().then_some(at)
}
pub fn head() -> (String, String, f32) {
    (tr("Listening history").into(), tr("All of it stays on this computer.").into(), 452.)
}

impl Desk {
    pub fn open_diary(&mut self, ctx: &mut Context) {
        self.open_sheet(ctx, sheet::What::Diary)
    }
    pub fn diary(&mut self, ui: &mut Ui) {
        let part = |ui: &mut Ui, s: &str| {
            let a = row(ui, 28.);
            mark_heading(ui, a, s);
            text(ui, a, s, 15.5, Weight::Bold, text_color());
            ui.space(2.)
        };
        ScrollArea::new().id("diary").height(ui.available_height()).fade(8., 14.).show(ui, |ui| {
            ui.spacing = 0.;
            ui.space(6.);
            part(ui, tr("What you played before"));
            para(ui, tr("Spotify knows what you played in all the years before and sends it when asked. Ask for the extended streaming history on its privacy page. The mail with the file can take up to 30 days. Then choose that ZIP file here."));
            ui.space(10.);
            // What is there already comes in above the buttons, and goes out of there.
            let id = ui.make_id("history-there");
            let there = self.v.diary.there;
            if there.is_some() {
                ui.ctx.set(id.with("was"), there)
            }
            let t = ui.ctx.animate_bool(id, there.is_some(), stats::motion().0).max(0.);
            if t > 0.01 {
                let a = row(ui, 62. * t);
                let (clip, opacity) = (ui.clip, ui.opacity);
                (ui.clip, ui.opacity) = (clip.intersect(a), opacity * t.min(1.));
                let b = sub(a, 0., 0., a.width(), 52.);
                stats::card(ui, b);
                let (n, from, to) = ui.ctx.get::<Option<(u64, i64, i64)>>(id.with("was")).unwrap_or_default();
                let label = tr("Remove");
                let w = button_width(ui, label, 14., 32., 84.);
                let years = span((civil_from_days(from).0, civil_from_days(to).0));
                sheet::words(ui, b, 16., w + 28., &i18n::tn("{count} play from Spotify", "{count} plays from Spotify", n), &years, text_color());
                if outline(ui, "history-remove", sub(b, b.width() - w - 12., 10., w, 32.), label) {
                    self.drop_history()
                }
                (ui.clip, ui.opacity) = (clip, opacity)
            }
            let busy = self.v.diary.busy;
            let mut pressed = None;
            ui.add_enabled(!busy, |ui| {
                pressed = choices(ui, &[(tr("Choose the files"), Icon::Folder), (tr("Open the privacy page"), Icon::Link)]);
                false
            });
            match pressed {
                Some(0) => self.pick_history(ui.ctx),
                Some(_) => ui.ctx.host_commands.push(rust_glass::context::HostCommand::OpenUrl(PRIVACY.into())),
                None => {}
            }
            let id = ui.make_id("history-busy");
            let t = ui.ctx.animate_bool(id, busy, Tuning::SMOOTH).clamp(0., 1.);
            if t > 0.01 {
                let a = row(ui, 34. * t);
                let opacity = ui.opacity;
                ui.opacity *= t;
                sized_spinner(ui, vec2(a.left() + 9., a.bottom() - 11.), 0.8, 7.);
                text(ui, rect(a.left() + 28., a.bottom() - 22., a.width() - 28., 22.), tr("One moment…"), 13., Weight::Medium, MUTED);
                ui.opacity = opacity
            }
            ui.space(24.);
            part(ui, tr("Take it with you"));
            para(ui, tr("Every play with its time: as a table for spreadsheets, or as Spotify writes it, for other services and other computers."));
            ui.space(10.);
            let mut pressed = None;
            ui.add_enabled(!busy, |ui| {
                pressed = choices(ui, &[(tr("Save as CSV"), Icon::Download), (tr("Save as JSON"), Icon::Download)]);
                false
            });
            if let Some(n) = pressed {
                self.ask_diary_folder(ui.ctx, n == 0)
            }
        });
    }
    fn pick_history(&mut self, ctx: &mut Context) {
        if self.can_pick(ctx) {
            let (j, file) = (self.jobs.clone(), self.v.meter.file.clone());
            tokio::task::spawn_blocking(move || {
                let files = native::pick_history();
                if let Some(file) = file.filter(|_| !files.is_empty()) {
                    add(&j, &file, &files)
                }
            });
        }
    }
    /// Adds these files, as if they had been picked.
    #[cfg(feature = "lab")]
    pub fn add_history(&mut self, files: Vec<String>) {
        if let Some(file) = self.v.meter.file.clone() {
            let j = self.jobs.clone();
            tokio::task::spawn_blocking(move || add(&j, &file, &files));
        }
    }
    fn change_history(&mut self, change: impl FnOnce(&Path) -> bool + Send + 'static) {
        if let Some(file) = self.v.meter.file.clone().filter(|_| !std::mem::replace(&mut self.v.diary.busy, true)) {
            let j = self.jobs.clone();
            tokio::task::spawn_blocking(move || j.send(Event::Past(News::Changed(change(&file)))));
        }
    }
    fn drop_history(&mut self) {
        self.change_history(history::put_away)
    }
    /// Undoes the last change of it.
    pub fn take_history_back(&mut self) {
        self.change_history(|file| {
            history::take_back(file);
            false
        })
    }
    fn ask_diary_folder(&mut self, ctx: &mut Context, plain: bool) {
        if self.can_pick(ctx) {
            let j = self.jobs.clone();
            let file = self.v.meter.file.clone();
            tokio::task::spawn_blocking(move || {
                if let (Some(folder), Some(file)) = (native::pick_folder(), file) {
                    j.send(Event::Past(News::Reads));
                    j.send(Event::Past(News::Saved(save(file, Path::new(&folder), plain))))
                }
            });
        }
    }
    /// Asks Spotify for the covers and the artists of the songs that it told of, if that was not done yet.
    pub fn know_past(&mut self) {
        let d = &mut self.v.diary;
        if let Some(file) = self.v.meter.file.clone().filter(|_| !d.known && d.asks.as_ref().is_none_or(|a| a.is_finished())) {
            d.asks = Some(self.jobs.know_past(file))
        }
    }
    /// Deletes what was removed the last time. Nobody can take that back any more.
    pub fn tidy_history(&mut self) {
        if let Some(file) = self.v.meter.file.clone().filter(|_| !std::mem::replace(&mut self.v.diary.tidy, true)) {
            std::thread::spawn(move || history::tidy(&file));
        }
    }
    /// All that shows what was heard has to look again.
    fn heard_more(&mut self) {
        self.v.meter.grew();
        self.past_changed()
    }
    pub fn diary_news(&mut self, ctx: &mut Context, news: News) {
        match news {
            News::Reads => self.v.diary.busy = true,
            News::Added(added) => {
                self.v.diary.busy = false;
                match added {
                    None => ctx.toast(Some(Icon::Info), tr("There are no plays in these files")),
                    Some(Err(_)) => ctx.toast(Some(Icon::Warning), tr("Couldn’t save the history")),
                    Some(Ok(a)) if a.plays == 0 => ctx.toast(Some(Icon::Info), tr("These plays are all there already")),
                    Some(Ok(a)) => {
                        let text = i18n::tn_with("{count} play added ({years})", "{count} plays added ({years})", a.plays as u64, &[("years", &span(a.years))]);
                        ctx.toast_action(Some(Icon::Check), &text, tr("Undo"), BACK);
                        // Those that Spotify was asked for before know nothing of the new ones.
                        if let Some(asks) = self.v.diary.asks.take() {
                            asks.abort()
                        }
                        self.v.diary.known = false;
                        // The last days are not in them.
                        if self.v.stats.period < 2 {
                            self.v.stats.period = 2
                        }
                        self.heard_more();
                        self.know_past()
                    }
                }
            }
            News::Known(all) => {
                self.v.diary.known |= all;
                if self.v.diary.there.is_some() {
                    self.heard_more()
                }
            }
            News::Changed(gone) => {
                (self.v.diary.busy, self.v.diary.known) = (false, false);
                if gone {
                    self.v.diary.there = None;
                    ctx.toast_action(Some(Icon::Check), tr("Spotify history removed"), tr("Undo"), BACK)
                }
                self.heard_more()
            }
            News::Saved(None) => {
                self.v.diary.busy = false;
                ctx.toast(Some(Icon::Warning), tr("Couldn’t write to this folder"))
            }
            News::Saved(Some(at)) => {
                self.v.diary.busy = false;
                let name = at.file_name().unwrap_or_default().to_string_lossy();
                ctx.toast_action(Some(Icon::Check), &tf("Saved as “{name}”", &[("name", &name)]), tr("Open folder"), SHOW);
                self.v.diary.saved = Some(at)
            }
        }
        ctx.request_repaint()
    }
}
fn add(j: &Jobs, stats: &Path, files: &[String]) {
    j.send(Event::Past(News::Reads));
    j.send(Event::Past(News::Added(history::add(stats, files, session::now_ms() / 1000))));
    tray::wake()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_that_was_heard_can_be_taken_along() {
        let dir = std::env::temp_dir().join(format!("rustify-diary-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let id = |c: char| c.to_string().repeat(22);
        let piece = |at: u64, uri: String, title: &str, ms: u64| Piece { at, day: stats::day_of(at), ms, play: ms >= 30_000, uri, title: title.into(), by: vec![(String::new(), "Vera, Lund".into()), (String::new(), "Oda".into())], album: (String::new(), "Salt".into()), ..Default::default() };
        let all = [
            piece(1_700_000_600, format!("spotify:track:{}", id('b')), "Undertow", 200_000),
            piece(1_700_000_000, format!("spotify:track:{}", id('a')), "=Tide", 5_000),
            Piece { speech: true, ..piece(1_700_001_000, format!("spotify:episode:{}", id('c')), "Talk", 600_000) },
            piece(1_700_002_000, "spotify:local:Me::Mine:100".into(), "Mine", 90_000),
        ];
        let file = dir.join("listening.jsonl");
        std::fs::write(&file, all.iter().map(|p| serde_json::to_string(p).unwrap() + "\n").collect::<String>()).unwrap();

        let csv = std::fs::read_to_string(save(file.clone(), &dir, true).unwrap()).unwrap();
        let rows: Vec<&str> = csv.lines().collect();
        assert_eq!((rows.len(), rows[0]), (5, "\u{feff}Time,Title,Artist,Album,Seconds,Counted,Link"));
        assert!(rows[1].ends_with(&format!(",'=Tide,\"Vera, Lund, Oda\",Salt,5,no,https://open.spotify.com/track/{}", id('a'))), "the oldest one first: {}", rows[1]);
        assert!(rows[4].ends_with(",Mine,\"Vera, Lund, Oda\",Salt,90,yes,"), "{}", rows[4]);

        let json = save(file.clone(), &dir, false).unwrap();
        assert!(json.file_name().unwrap().to_string_lossy().starts_with("Streaming_History_Audio_"));
        // On another computer it is what Spotify would have sent.
        let other = dir.join("other.jsonl");
        let added = history::add(&other, &[json.to_string_lossy().into_owned()], 1_800_000_000).unwrap().unwrap();
        assert_eq!(added.plays, 4);
        let back: Vec<Piece> = stats::all(Some(other)).collect();
        let short = |p: &Piece| (p.at, p.ms, p.play, p.title.clone(), p.speech);
        let mut want: Vec<_> = all.iter().map(short).collect();
        want.sort();
        // What is speech is never a song that counts.
        assert_eq!(back.iter().map(short).map(|p| (p.0, p.1, p.3, p.4)).collect::<Vec<_>>(), want.iter().cloned().map(|p| (p.0, p.1, p.3, p.4)).collect::<Vec<_>>());
        // Here nothing of it is new.
        history::add(&file, &[json.to_string_lossy().into_owned()], 1_800_000_000);
        assert_eq!(stats::all(Some(file)).filter(|p| p.past).count(), 0);
        std::fs::remove_dir_all(dir).unwrap()
    }
}
