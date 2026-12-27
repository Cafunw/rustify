//! What can be put right in a playlist: songs that are in it twice, songs that seem to be the same in two editions, and
//! songs that Spotify does not play any more. Nothing is chosen from the start, and nothing is done to the playlist
//! before the listener says so.
use super::*;
use changes::Change;
use rust_glass::geometry::lerp;
use sheet::{comes, line, words, What, LINE};
use std::sync::Arc;

pub struct Clean {
    uri: String,
    name: String,
    came: f64,
    /// What was found. Nothing until the playlist is here.
    found: Option<Found>,
    search: Option<Search>,
}
/// Looks for other editions as long as somebody is there to choose them.
struct Search(tokio::task::AbortHandle);
impl Drop for Search {
    fn drop(&mut self) {
        self.0.abort()
    }
}
#[derive(Default)]
struct Found {
    list: Arc<[Track]>,
    ids: Vec<String>,
    twice: Vec<Twice>,
    alike: Vec<Alike>,
    lost: Vec<Lost>,
}
/// The rows of one song, and whether only the first of them stays.
struct Twice {
    rows: Vec<usize>,
    picked: bool,
}
/// Songs with the same name by the same artist, each with whether it stays. Without one that does nothing goes.
struct Alike {
    rows: Vec<(usize, bool)>,
}
/// A song that does not play, what can take its place once that was looked for, and whether it shall.
struct Lost {
    row: usize,
    found: Option<Option<Track>>,
    /// That is in the playlist already.
    there: bool,
    picked: bool,
}

/// How much longer one edition of a song can be than another, in milliseconds.
fn close(a: u64, b: u64) -> bool {
    a.abs_diff(b) <= (a.max(b) / 25).max(4000)
}
/// The name of a song without what tells its editions apart. Another way to play it is another song: that stays.
pub fn plain(title: &str) -> String {
    const EDITION: [&str; 16] = ["remaster", "feat", "ft.", "ft ", "with ", "explicit", "clean", "single version", "album version", "original version", "mono", "stereo", "deluxe", "bonus track", "radio edit", "from \""];
    const OTHER: [&str; 12] = ["live", "remix", "acoustic", "instrumental", "demo", "karaoke", "sped", "slowed", "cover", "orchestral", "reprise", "a cappella"];
    let low = title.to_lowercase();
    let edition = |s: &str| EDITION.iter().any(|e| s.contains(e)) && !OTHER.iter().any(|o| s.contains(o));
    let mut out = String::new();
    let mut rest = low.as_str();
    while let Some(at) = rest.find(['(', '[']) {
        let end = rest[at..].find([')', ']']).map_or(rest.len(), |e| at + e + 1);
        out += &rest[..at];
        if !edition(&rest[at..end]) {
            out += &rest[at..end]
        }
        rest = &rest[end..]
    }
    out += rest;
    if let Some(at) = out.find(" - ").filter(|at| *at > 0) {
        if edition(&out[at..]) {
            out.truncate(at)
        }
    }
    let letters: String = out.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let short = letters.split_whitespace().collect::<Vec<_>>().join(" ");
    if short.is_empty() { low } else { short }
}
/// Who sings first.
fn artist(t: &Track) -> String {
    t.artists.first().map(|a| a.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(t.artist_names.split(", ").next().unwrap_or_default()).to_lowercase()
}
fn twice(list: &[Track]) -> Vec<Twice> {
    let mut places: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, t) in list.iter().enumerate().filter(|(_, t)| !t.uri.is_empty() && !local_files::is_local_uri(&t.uri)) {
        places.entry(&t.uri).or_default().push(i)
    }
    let mut out: Vec<Twice> = places.into_values().filter(|rows| rows.len() > 1).map(|rows| Twice { rows, picked: false }).collect();
    out.sort_by_key(|t| t.rows[0]);
    out
}
fn alike(list: &[Track]) -> Vec<Alike> {
    let mut seen = HashSet::new();
    let mut named: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, t) in list.iter().enumerate() {
        if !t.title.is_empty() && !artist(t).is_empty() && t.is_playable() && !local_files::is_local_uri(&t.uri) && seen.insert(t.uri.as_str()) {
            named.entry((plain(&t.title), artist(t))).or_default().push(i)
        }
    }
    let mut out = Vec::new();
    for mut rows in named.into_values().filter(|r| r.len() > 1) {
        rows.sort_by_key(|i| list[*i].duration_ms);
        for some in rows.chunk_by(|a, b| close(list[*a].duration_ms, list[*b].duration_ms)).filter(|s| s.len() > 1) {
            let mut some: Vec<(usize, bool)> = some.iter().map(|i| (*i, false)).collect();
            some.sort_unstable();
            out.push(Alike { rows: some })
        }
    }
    out.sort_by_key(|a| a.rows[0].0);
    out
}
/// The one among `songs` that is the song `t` in an edition that plays.
fn instead(t: &Track, songs: Vec<Track>) -> Option<Track> {
    let (name, by) = (plain(&t.title), artist(t));
    let fits = |s: &Track| s.is_playable() && s.uri != t.uri && s.uri.starts_with("spotify:track:") && artist(s) == by && plain(&s.title) == name && (t.duration_ms == 0 || close(s.duration_ms, t.duration_ms));
    songs.into_iter().filter(fits).min_by_key(|s| s.duration_ms.abs_diff(t.duration_ms))
}
/// Looks for songs that can take the place of `lost`, one after the other and without haste.
fn search(jobs: &Jobs, list: String, lost: Vec<Track>) -> Search {
    let jobs = jobs.clone();
    let task = tokio::spawn(async move {
        let (sp, pf) = (SpClient::new(jobs.api.clone()), Pathfinder::new(jobs.api.clone()));
        for t in lost {
            let tell = |found, sure| jobs.send(Event::Care(care::News::Instead(list.clone(), t.uri.clone(), found, sure)));
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                tell(instead(&t, lab::fixture::all_tracks()), true);
                continue;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
            // Spotify may know another edition itself.
            if let Some(uri) = sp.resolved_track_uri(&t.uri).await.filter(|u| *u != t.uri) {
                if let Some(one) = load_tracks(&jobs.api, &[uri]).await.into_iter().find(|s| s.duration_ms > 0 && s.is_playable()) {
                    tell(Some(one), true);
                    continue;
                }
            }
            let words = format!("{} {}", t.title, artist(&t));
            let there = if t.title.is_empty() { Some(Vec::new()) } else { load_search(&pf, &words).await.map(|s| s.tracks).ok() };
            let sure = there.is_some();
            tell(instead(&t, there.unwrap_or_default()), sure)
        }
    });
    Search(task.abort_handle())
}
impl Found {
    fn of(l: &PlaylistPage) -> Self {
        let list: Arc<[Track]> = l.tracks.clone().into();
        let lost = list.iter().enumerate().filter(|(_, t)| !t.is_playable() && t.uri.starts_with("spotify:track:")).map(|(row, _)| Lost { row, found: None, there: false, picked: false });
        Self { lost: lost.collect(), twice: twice(&list), alike: alike(&list), ids: l.uids.clone(), list }
    }
    fn nothing(&self) -> bool {
        self.twice.is_empty() && self.alike.is_empty() && self.lost.is_empty()
    }
    /// The rows that go, and the songs that come in the place of others.
    fn chosen(&self) -> (HashSet<usize>, HashMap<usize, &Track>) {
        let mut goes: HashSet<usize> = self.twice.iter().filter(|t| t.picked).flat_map(|t| t.rows[1..].iter().copied()).collect();
        for a in self.alike.iter().filter(|a| a.rows.iter().any(|r| r.1)) {
            for (row, _) in a.rows.iter().filter(|r| !r.1) {
                goes.extend((0..self.list.len()).filter(|i| self.list[*i].uri == self.list[*row].uri))
            }
        }
        let mut comes = HashMap::new();
        // A song that is there already, or that takes another place, does not come once more.
        let mut there: HashSet<&str> = self.list.iter().enumerate().filter(|(i, _)| !goes.contains(i)).map(|(_, t)| t.uri.as_str()).collect();
        for l in self.lost.iter().filter(|l| l.picked) {
            match &l.found {
                Some(Some(t)) if there.insert(&t.uri) => drop(comes.insert(l.row, t)),
                _ => drop(goes.insert(l.row)),
            }
        }
        (goes, comes)
    }
    /// Takes in what was found for the song with the address `song`.
    fn know(&mut self, song: &str, with: &Option<Track>) {
        let there = with.as_ref().is_some_and(|w| self.list.iter().any(|t| t.uri == w.uri));
        for l in self.lost.iter_mut().filter(|l| self.list[l.row].uri == song) {
            (l.found, l.there) = (Some(with.clone()), there)
        }
    }
    /// The songs of the playlist once that is done.
    fn result(&self) -> Vec<Track> {
        let (goes, comes) = self.chosen();
        self.list.iter().enumerate().filter(|(i, _)| !goes.contains(i)).map(|(i, t)| comes.get(&i).map_or(t, |t| *t).clone()).collect()
    }
}
impl Clean {
    pub fn head(&self) -> (String, String, f32) {
        let tall = self.found.as_ref().map_or(330., |f| {
            let lines = f.twice.len() + f.lost.len() + f.alike.iter().map(|a| a.rows.len()).sum::<usize>();
            if f.nothing() { 330. } else { (lines as f32 * LINE + 330.).min(640.) }
        });
        let mut about = self.name.clone();
        if let Some(f) = &self.found {
            let (goes, comes) = f.chosen();
            for (n, one, many) in [(goes.len(), "{count} song to remove", "{count} songs to remove"), (comes.len(), "{count} song to replace", "{count} songs to replace")] {
                if n > 0 {
                    about += " · ";
                    about += &i18n::tn(one, many, n as u64)
                }
            }
        }
        (tr("Clean up").into(), about, tall)
    }
}
/// The name of a part of what was found, with a button at its end for all of it.
fn part(ui: &mut Ui, name: &str, help: &str, all: Option<bool>) -> bool {
    ui.space(6.);
    let a = row(ui, 46.);
    let w = all.map_or(0., |on| button_width(ui, if on { tr("Choose none") } else { tr("Choose all") }, 12.5, 26., 60.));
    let b = sub(a, 0., 2., a.width() - w - 10., 22.);
    mark_heading(ui, b, name);
    text_snug(ui, b, name, 15.5, Weight::Bold, text_color());
    text_snug(ui, sub(a, 0., 22., a.width() - w - 10., 18.), help, 12.5, Weight::Regular, MUTED);
    all.is_some_and(|on| chip(ui, ("clean-all", name), sub(a, a.width() - w, 8., w, 28.), if on { tr("Choose none") } else { tr("Choose all") }, 12.5, false))
}

impl Desk {
    pub fn open_clean(&mut self, ctx: &mut Context, uri: &str, name: &str) {
        self.ensure(&Route::item(uri));
        self.open_sheet(ctx, What::Clean(Clean { uri: uri.into(), name: name.into(), came: ctx.time, found: None, search: None }))
    }
    /// Something was found for a song that does not play, or nothing.
    pub fn found_instead(&mut self, list: &str, song: String, with: Option<Track>, sure: bool) {
        if let Some(What::Clean(c)) = self.v.sheet.as_mut().map(|s| &mut s.what) {
            if let Some(f) = c.found.as_mut().filter(|_| c.uri == list) {
                f.know(&song, &with)
            }
        }
        // Nobody has to ask for it again when the window opens the next time.
        if sure {
            self.v.instead.insert(song, with);
        }
    }
    /// What tells the editions of a song apart.
    fn edition(&self, t: &Track) -> String {
        let own = self.v.meter.own.of(&t.uri);
        let plays = t.playcount.map(|n| i18n::tn("{count} play", "{count} plays", n));
        let own = (own > 0).then(|| i18n::tn("You played it {count} time", "You played it {count} times", own as u64));
        [Some(format_ms(t.duration_ms)), t.album.as_ref().map(|a| a.name.clone()).filter(|a| !a.is_empty()), own.or(plays)].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
    /// Draws what was found. Returns whether it is done.
    pub fn clean(&mut self, ui: &mut Ui, c: &mut Clean) -> bool {
        if c.found.is_none() {
            let page = self.pages.get(&Route::item(&c.uri)).cloned();
            if let Some(Page::List(l)) = page.as_deref() {
                let mut f = Found::of(l);
                if pages::is_liked(&c.uri) {
                    // There is no place there that another song could take.
                    f.lost.clear()
                }
                let mut asked = HashSet::new();
                let mut lost: Vec<Track> = f.lost.iter().map(|l| f.list[l.row].clone()).filter(|t| asked.insert(t.uri.clone())).collect();
                lost.retain(|t| match self.v.instead.get(&t.uri) {
                    Some(with) => {
                        f.know(&t.uri, with);
                        false
                    }
                    None => true,
                });
                c.search = (!lost.is_empty()).then(|| search(&self.jobs, c.uri.clone(), lost));
                self.v.meter.count_songs();
                (c.found, c.came) = (Some(f), ui.ctx.time)
            }
        }
        let Some(f) = c.found.as_mut() else {
            let a = ui.available();
            if self.errors.contains_key(&Route::item(&c.uri)) {
                center(ui, a, tr("Couldn’t load this playlist"), 15., Weight::Regular, MUTED)
            } else {
                spinner(ui, a.center(), 1.)
            }
            return false;
        };
        if f.nothing() {
            state(ui, Icon::Check, tr("Nothing to clean up"), tr("No song is in this playlist twice, and all of them play."), None);
            return false;
        }
        let foot = 58.;
        let (h, age) = (ui.available_height() - foot, ui.ctx.time - c.came);
        let round = if css::spotify() { 4. } else { 12. };
        ScrollArea::new().id("clean").height(h).fade(10., 22.).show(ui, |ui| {
            ui.spacing = 0.;
            let mut n = 0;
            // A line comes in after the one above it, and what is far out of sight is not drawn.
            let mut next = |ui: &mut Ui| {
                let a = row(ui, LINE);
                n += 1;
                let t = comes(ui, age, n - 1);
                (a.translate(vec2(0., lerp(14., 0., t))), t.clamp(0., 1.), ui.clip.expand(LINE).intersects(&a))
            };
            if !f.twice.is_empty() {
                let all = f.twice.iter().all(|t| t.picked);
                if part(ui, tr("The same song more than once"), tr("The first one stays, with its date."), Some(all)) {
                    f.twice.iter_mut().for_each(|t| t.picked = !all)
                }
                for (i, d) in f.twice.iter_mut().enumerate() {
                    let (a, there, seen) = next(ui);
                    if !seen {
                        continue;
                    }
                    let t = &f.list[d.rows[0]];
                    let old = ui.opacity;
                    ui.opacity *= there;
                    let (pressed, h) = line(ui, ("twice", i), a, &t.title);
                    d.picked ^= pressed;
                    let on = ui.ctx.animate_bool(ui.make_id(("twice-on", i)), d.picked, picking::mark_motion());
                    picking::mark(ui, vec2(a.left() + 21., a.center().y), 1., on, h, text_color());
                    let places = d.rows.iter().map(|r| (r + 1).to_string()).collect::<Vec<_>>().join(", ");
                    words(ui, a, 46., 118., &t.title, &t.artist_names, text_color());
                    right(ui, sub(a, a.width() - 116., 0., 106., a.height()), &tf("Rows {places}", &[("places", &places)]), 12.5, Weight::Regular, MUTED);
                    ui.opacity = old
                }
            }
            if !f.alike.is_empty() {
                part(ui, tr("Probably the same song"), tr("Choose what stays. The others in the group are removed."), None);
                for (i, g) in f.alike.iter_mut().enumerate() {
                    let some = g.rows.iter().any(|r| r.1);
                    // What belongs together lies on one piece.
                    let top = ui.next_pos();
                    let all = rect(top.x, top.y + 3., ui.available_width(), g.rows.len() as f32 * LINE - 2.);
                    ui.painter().fill(all, round, Color::white(0.05));
                    for (n, (row, stays)) in g.rows.iter_mut().enumerate() {
                        let (a, there, seen) = next(ui);
                        if !seen {
                            continue;
                        }
                        let t = &f.list[*row];
                        let id = ui.make_id(("alike-on", i, n));
                        let goes = ui.ctx.animate_bool(id.with("goes"), some && !*stays, Tuning::SMOOTH).clamp(0., 1.);
                        let old = ui.opacity;
                        ui.opacity *= there * lerp(1., 0.5, goes);
                        let (pressed, h) = line(ui, ("alike", i, n), a.shrink2(vec2(0., 2.)), &format!("{}, {}", t.title, self.edition(t)));
                        *stays ^= pressed;
                        let on = ui.ctx.animate_bool(id, *stays, picking::mark_motion());
                        let mid = vec2(a.left() + 21., a.center().y);
                        picking::mark(ui, mid, 1. - goes, on, h, text_color());
                        ui.painter().icon(mid, 15., Icon::Minus, muted_color().fade(goes));
                        words(ui, a, 46., 14., &t.title, &self.edition(t), text_color());
                        ui.opacity = old
                    }
                    ui.space(8.)
                }
            }
            if !f.lost.is_empty() {
                let known = f.lost.iter().any(|l| matches!(l.found, Some(Some(_))));
                let all = f.lost.iter().filter(|l| matches!(l.found, Some(Some(_)))).all(|l| l.picked);
                if part(ui, tr("Songs that no longer play"), tr("Spotify may have the same song in another edition."), known.then_some(all)) {
                    f.lost.iter_mut().filter(|l| matches!(l.found, Some(Some(_)))).for_each(|l| l.picked = !all)
                }
                for (i, l) in f.lost.iter_mut().enumerate() {
                    let (a, there, seen) = next(ui);
                    if !seen {
                        continue;
                    }
                    let t = &f.list[l.row];
                    let title = if t.title.is_empty() { tr("Untitled") } else { &t.title };
                    let old = ui.opacity;
                    ui.opacity *= there;
                    let (pressed, h) = line(ui, ("lost", i), a, title);
                    l.picked ^= pressed && l.found.is_some();
                    let id = ui.make_id(("lost-on", i));
                    let on = ui.ctx.animate_bool(id, l.picked, picking::mark_motion());
                    let known = ui.ctx.animate_bool(id.with("known"), l.found.is_some(), Tuning::SMOOTH).clamp(0., 1.);
                    let mid = vec2(a.left() + 21., a.center().y);
                    picking::mark(ui, mid, known, on, h, text_color());
                    if known < 1. {
                        sized_spinner(ui, mid, 0.8 * (1. - known), 6.)
                    }
                    let detail = match &l.found {
                        None => tr("Looking for another edition…").to_owned(),
                        Some(None) => tr("No other edition found · Remove").to_owned(),
                        Some(Some(_)) if l.there => tr("Another edition is in the playlist already. Take this one out").to_owned(),
                        Some(Some(s)) => tf("Replace it with the one from {album}", &[("album", s.album.as_ref().map_or(&s.title, |a| &a.name))]),
                    };
                    words(ui, a, 46., 14., &if t.artist_names.is_empty() { title.to_owned() } else { format!("{title} – {}", t.artist_names) }, &detail, text_color());
                    ui.opacity = old
                }
            }
        });
        let a = row(ui, foot);
        let (goes, new) = f.chosen();
        let liked = pages::is_liked(&c.uri);
        // Rows without ids cannot be told apart.
        let ready = (!goes.is_empty() || !new.is_empty()) && (liked || f.ids.len() == f.list.len());
        let there = ui.ctx.animate_bool(ui.make_id("clean-ready"), ready, Tuning::SMOOTH).clamp(0., 1.);
        let (enabled, old) = (ui.enabled, ui.opacity);
        (ui.enabled, ui.opacity) = (enabled && ready, old * lerp(OFF, 1., there));
        let (label, copy) = (tr("Clean up"), tr("Make a clean copy"));
        let w = button_width(ui, label, 14., 54., 120.);
        let done = pill(ui, "clean-up", sub(a, a.width() - w, foot - 38., w, 38.), label, Some(Icon::Sparkles), true);
        let room = a.width() - w - 10.;
        let w = button_width(ui, copy, 14., 54., 120.).min(room);
        let copied = pill(ui, "clean-copy", sub(a, room - w, foot - 38., w, 38.), copy, Some(Icon::Copy), false);
        (ui.enabled, ui.opacity) = (enabled, old);
        if copied {
            if !self.can_edit(ui.ctx) {
                return false;
            }
            let Some(songs) = queue::savable(ui.ctx, f.result()) else { return false };
            self.v.create_add_track = Some(songs.into());
            self.change(ui.ctx, Change::Create(tf("{name} (clean)", &[("name", &c.name)]), false))
        } else if done && liked {
            self.change(ui.ctx, Change::Likes(goes.iter().map(|i| f.list[*i].clone()).collect(), false))
        } else if done && new.is_empty() {
            // Only these rows go, whatever else was done to the playlist somewhere else.
            let mut goes: Vec<usize> = goes.into_iter().collect();
            goes.sort_unstable();
            self.change(ui.ctx, Change::Remove(c.uri.clone(), goes.into_iter().filter_map(|i| f.ids.get(i).cloned()).collect()))
        } else if done {
            self.change(ui.ctx, Change::Put(c.uri.clone(), f.result().into(), f.list.clone(), tr("Playlist cleaned up")))
        }
        done || copied
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(uri: &str, title: &str, seconds: u64) -> Track {
        Track { uri: format!("spotify:track:{uri}"), title: title.into(), artist_names: "Oda, Mira".into(), duration_ms: seconds * 1000, playable: true, ..Default::default() }
    }
    #[test]
    fn editions_of_a_song_have_one_name() {
        for title in ["Rain", "Rain (feat. Mira)", "Rain - Remastered 2011", "Rain - 2009 Remaster", "RAIN [Explicit]", "Rain (Deluxe Edition) - Single Version", "Rain - Radio Edit"] {
            assert_eq!(plain(title), "rain", "{title}")
        }
        for title in ["Rain (Live)", "Rain - Acoustic", "Rain (Mira Remix)", "Rain - Live / Remastered 2011", "Rain 2", "Rain (Part 2)", "(Rain"] {
            let same = plain(title) == "rain";
            assert_eq!(same, title == "(Rain", "{title}")
        }
        assert_eq!(plain("..."), "...", "it needs some name");
        assert_eq!(plain("Remaster (Deluxe)"), "remaster");
    }
    #[test]
    fn what_is_there_twice_is_found_and_only_what_was_chosen_goes() {
        let mut list = vec![song("a", "Rain", 200), song("b", "Snow", 180), song("a", "Rain", 200), song("c", "Rain - Remastered", 204), song("d", "Rain", 260), song("b", "Snow", 180), song("b", "Snow", 180)];
        list.push(Track { playable: false, ..song("e", "Hail", 100) });
        list.push(Track { playable: false, ..song("f", "Fog", 100) });
        let page = PlaylistPage { uids: (0..list.len()).map(|i| i.to_string()).collect(), tracks: list, ..Default::default() };
        let mut f = Found::of(&page);
        assert_eq!(f.twice.iter().map(|t| t.rows.clone()).collect::<Vec<_>>(), [vec![0, 2], vec![1, 5, 6]]);
        assert_eq!(f.alike.iter().map(|a| a.rows.clone()).collect::<Vec<_>>(), [vec![(0, false), (3, false)]], "the longer one is another song");
        assert_eq!(f.lost.iter().map(|l| l.row).collect::<Vec<_>>(), [7, 8]);
        assert_eq!(f.result().len(), page.tracks.len(), "nothing by itself");
        let left = |f: &Found| f.result().iter().map(|t| t.uri.rsplit(':').next().unwrap().to_owned()).collect::<String>();
        f.twice[1].picked = true;
        assert_eq!(left(&f), "abacdef");
        // All rows of the edition that does not stay go.
        f.alike[0].rows[1].1 = true;
        assert_eq!(left(&f), "bcdef");
        f.alike[0].rows[0].1 = true;
        assert_eq!(left(&f), "abacdef", "both of them stay");
        f.lost[0].found = Some(instead(&page.tracks[7], vec![song("x", "Hail (Live)", 100), song("y", "Hail", 190), song("z", "Hail (Mono)", 101)]));
        f.lost[1].found = Some(None);
        (f.lost[0].picked, f.lost[1].picked) = (true, true);
        assert_eq!(left(&f), "abacdz");
        let (goes, comes) = f.chosen();
        assert_eq!((goes.len(), comes.len()), (3, 1))
    }
    #[test]
    fn a_song_does_not_come_when_it_is_there_already() {
        let gone = |uri: &str, title: &str| Track { playable: false, ..song(uri, title, 100) };
        let list = vec![song("a", "Rain", 200), gone("x", "Rain"), gone("y", "Fog"), gone("y", "Fog")];
        let mut f = Found::of(&PlaylistPage { uids: (0..list.len()).map(|i| i.to_string()).collect(), tracks: list, ..Default::default() });
        f.know("spotify:track:x", &Some(song("a", "Rain", 200)));
        f.know("spotify:track:y", &Some(song("b", "Fog", 101)));
        assert_eq!(f.lost.iter().map(|l| l.there).collect::<Vec<_>>(), [true, false, false]);
        f.lost.iter_mut().for_each(|l| l.picked = true);
        assert_eq!(f.result().iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Rain", "Fog"]);
        assert!(f.result().iter().all(Track::is_playable))
    }
}
