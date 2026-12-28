//! How a playlist was before. Each version that this computer has seen is on a line of its time, with what went since
//! then, and the playlist can be made like that again.
use super::*;
use changes::{Position, Step};
use keep::{Kept, Version};
use rust_glass::geometry::lerp;
use sheet::{comes, line, words, What, LINE};
use std::sync::Arc;

pub struct Versions {
    uri: String,
    name: String,
    /// The version that was picked, and all of them, the newest first. Nothing until their file was read.
    open: usize,
    all: Option<Vec<Seen>>,
    came: f64,
}
/// A version, seen from what is in the playlist now.
struct Seen {
    from: u64,
    songs: Vec<(Mark, Track)>,
    /// How many of its songs are gone now, and how many of the songs from now were not there yet.
    gone: usize,
    new: usize,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    Same,
    /// It would come back, or go.
    Back,
    Goes,
}

/// The songs of `then` in their order, those that are only in `now` after them, and how many there are of both kinds.
fn compare(then: Vec<Track>, now: &[Track]) -> (Vec<(Mark, Track)>, usize, usize) {
    let mut left: HashMap<&str, usize> = HashMap::new();
    for t in now {
        *left.entry(&t.uri).or_default() += 1
    }
    let mut there = |uri: &str| left.get_mut(uri).filter(|n| **n > 0).map(|n| *n -= 1).is_some();
    let mut songs: Vec<(Mark, Track)> = then.into_iter().map(|t| (if there(&t.uri) { Mark::Same } else { Mark::Back }, t)).collect();
    // From the end, because songs are added there.
    let mut goes: Vec<(Mark, Track)> = now.iter().rev().filter(|t| there(&t.uri)).map(|t| (Mark::Goes, t.clone())).collect();
    goes.reverse();
    let (gone, new) = (songs.iter().filter(|s| s.0 == Mark::Back).count(), goes.len());
    songs.extend(goes);
    (songs, gone, new)
}
fn seen(kept: &Kept) -> Vec<Seen> {
    let now = kept.versions.last().map(|v| kept.tracks(v)).unwrap_or_default();
    let one = |v: &Version| {
        let (songs, gone, new) = compare(kept.tracks(v), &now);
        Seen { from: v.from, songs, gone, new }
    };
    kept.versions.iter().rev().filter(|v| !v.rows.is_empty() || kept.versions.len() == 1).map(one).collect()
}
/// The rows that already follow each other, as many of them as there can be. All others have to go to another place.
fn steady(rows: &[usize]) -> Vec<bool> {
    // For each length the row that such a sequence can end with at best.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let at = ends.partition_point(|e| rows[*e] < *row);
        before.push(at.checked_sub(1).map(|b| ends[b]));
        if at == ends.len() { ends.push(i) } else { ends[at] = i }
    }
    let mut stays = vec![false; rows.len()];
    let mut at = ends.last().copied();
    while let Some(i) = at {
        stays[i] = true;
        at = before[i]
    }
    stays
}
/// The row of `l` that each of the songs `want` has there, and the rows that none of them has.
fn kept_rows(l: &PlaylistPage, want: &[Track]) -> (Vec<Option<usize>>, Vec<usize>) {
    let mut free: HashMap<&str, std::collections::VecDeque<usize>> = HashMap::new();
    for (i, t) in l.tracks.iter().enumerate() {
        free.entry(&t.uri).or_default().push_back(i)
    }
    let kept = want.iter().map(|t| free.get_mut(t.uri.as_str())?.pop_front()).collect();
    let mut goes: Vec<usize> = free.into_values().flatten().collect();
    goes.sort_unstable();
    (kept, goes)
}
/// The songs `want`, which were made from the list `from`, with what was done to that list since then, which has the
/// songs `now`: those that came stay below the song that is above them there, or at the end, and those that went do not
/// come back.
pub fn with_since(now: &[Track], from: &[Track], want: &[Track]) -> Vec<Track> {
    fn count(all: &[Track]) -> HashMap<&str, usize> {
        let mut n = HashMap::new();
        for t in all {
            *n.entry(t.uri.as_str()).or_default() += 1
        }
        n
    }
    let (there, was, wanted) = (count(now), count(from), count(want));
    let of = |n: &HashMap<&str, usize>, uri: &str| n.get(uri).copied().unwrap_or(0);
    // Songs are mostly added at the end, so the last rows of one are those that came.
    let mut left = HashMap::new();
    let mut came: Vec<bool> = now.iter().rev().map(|t| {
        let n = left.entry(t.uri.as_str()).or_insert_with(|| of(&there, &t.uri).saturating_sub(of(&was, &t.uri).max(of(&wanted, &t.uri))));
        let new = *n > 0;
        *n -= new as usize;
        new
    }).collect();
    came.reverse();
    let mut gone: HashMap<&str, usize> = wanted.iter().map(|(u, n)| (*u, (*n).min(of(&was, u)).saturating_sub(of(&there, u)))).collect();
    let mut stays: Vec<bool> = want.iter().rev().map(|t| gone.get_mut(t.uri.as_str()).filter(|n| **n > 0).map(|n| *n -= 1).is_none()).collect();
    stays.reverse();
    let end = came.iter().rposition(|new| !new).map_or(0, |i| i + 1);
    let mut places: HashMap<&str, std::collections::VecDeque<usize>> = HashMap::new();
    for (i, t) in want.iter().enumerate() {
        places.entry(&t.uri).or_default().push_back(i)
    }
    // What came above the first of them, and behind each of them.
    let mut behind: Vec<Vec<&Track>> = vec![Vec::new(); want.len() + 1];
    let mut at = 0;
    for (t, new) in now[..end].iter().zip(&came) {
        if *new {
            behind[at].push(t)
        } else if let Some(i) = places.get_mut(t.uri.as_str()).and_then(|p| p.pop_front()) {
            at = i + 1
        }
    }
    let mut out: Vec<Track> = behind[0].iter().map(|t| (*t).clone()).collect();
    for (i, t) in want.iter().enumerate() {
        out.extend(stays[i].then(|| t.clone()));
        out.extend(behind[i + 1].iter().map(|t| (*t).clone()))
    }
    out.extend(now[end..].iter().cloned());
    out
}
/// What has to be done so that the list `l` has the songs `want` and no others, in this order. Rows whose song stays are
/// kept, so that they do not lose the day they were added. What goes does so at last, so that no song is missing if not
/// all of it can be done. Nothing if the rows have no ids.
pub fn steps_to(l: &PlaylistPage, want: &[Track]) -> Vec<Step> {
    if l.uids.len() != l.tracks.len() || l.uids.iter().any(String::is_empty) {
        return Vec::new();
    }
    let (kept, goes) = kept_rows(l, want);
    let mut steps = Vec::new();
    let goes = (!goes.is_empty()).then(|| Step::Remove(goes.into_iter().map(|i| l.uids[i].clone()).collect()));
    // There may be no room for the old songs and the new ones together.
    let (first, last) = if l.tracks.len() + kept.iter().filter(|k| k.is_none()).count() > queue::MOST { (goes, None) } else { (None, goes) };
    steps.extend(first);
    let rows: Vec<usize> = kept.iter().copied().flatten().collect();
    let after = |row: Option<usize>| row.map_or(Position::Top, |i| Position::AfterUid(l.uids[i].clone()));
    let mut above: Option<usize> = None;
    // Rows that go to the same place in the order they have now need one request.
    let mut moved: Vec<usize> = Vec::new();
    let mut to = None;
    for (row, stays) in rows.iter().copied().zip(steady(&rows)) {
        if !moved.is_empty() && (stays || moved.last() > Some(&row)) {
            steps.push(Step::Move(moved.drain(..).map(|i| l.uids[i].clone()).collect(), after(to)))
        }
        if !stays {
            if moved.is_empty() {
                to = above
            }
            moved.push(row)
        }
        above = Some(row)
    }
    if !moved.is_empty() {
        steps.push(Step::Move(moved.into_iter().map(|i| l.uids[i].clone()).collect(), after(to)))
    }
    // All rows are in their places now, and what is new goes between them.
    let mut above = None;
    let mut new: Vec<Track> = Vec::new();
    for (t, row) in want.iter().zip(kept) {
        let Some(row) = row else {
            new.push(t.clone());
            continue;
        };
        if !new.is_empty() {
            steps.push(Step::Add(std::mem::take(&mut new), after(above)))
        }
        above = Some(row)
    }
    if !new.is_empty() {
        let end = above.is_none_or(|i| rows.last() == Some(&i));
        steps.push(Step::Add(new, if end { Position::Bottom } else { after(above) }))
    }
    steps.extend(last);
    steps
}
/// How many songs a playlist moves in one request.
const MOVES_AT_ONCE: usize = 100;
/// Brings rows that lie in the order `rows` shall have, but by their numbers, to that order by putting some of them behind
/// all others again and again, like cards that are sorted by one digit after the other. In a long list that is mixed up as
/// a whole that takes far fewer requests than putting each row in its place. Nothing for a list where it does not.
fn deals(rows: &[usize], most: usize) -> Vec<Vec<usize>> {
    let n = rows.len();
    let mut now: Vec<usize> = (0..n).collect();
    now.sort_by_key(|i| rows[*i]);
    // From here on a row is its place in the new order.
    let plan = |base: usize| {
        let (mut now, mut unit, mut out) = (now.clone(), 1, Vec::new());
        while unit < n {
            let mut digits = vec![Vec::new(); base];
            now.iter().for_each(|i| digits[i / unit % base].push(*i));
            now = digits.concat();
            out.extend(digits.into_iter().skip(1).filter(|d| !d.is_empty()));
            unit *= base
        }
        out
    };
    let requests = |d: &[Vec<usize>]| d.iter().map(|d| d.len().div_ceil(MOVES_AT_ONCE)).sum::<usize>();
    let bases = 2..=((n as f32).sqrt() as usize + 1);
    let best = bases.map(plan).min_by_key(|d| requests(d)).filter(|d| requests(d) < most);
    best.unwrap_or_default().into_iter().map(|d| d.into_iter().map(|i| rows[i]).collect()).collect()
}
/// The same as [`steps_to`] in as few requests as that can be done.
pub fn sent_to(l: &PlaylistPage, want: &[Track]) -> Vec<Step> {
    let steps = steps_to(l, want);
    let moves = steps.iter().filter(|s| matches!(s, Step::Move(..))).count();
    if moves < 5 {
        return steps;
    }
    let rows = kept_rows(l, want).0.into_iter().flatten().collect::<Vec<_>>();
    let deals = deals(&rows, moves);
    if deals.is_empty() {
        return steps;
    }
    let at = steps.iter().position(|s| matches!(s, Step::Move(..))).unwrap_or(0);
    let mut steps: Vec<Step> = steps.into_iter().filter(|s| !matches!(s, Step::Move(..))).collect();
    steps.splice(at..at, deals.into_iter().map(|d| Step::Move(d.into_iter().map(|i| l.uids[i].clone()).collect(), Position::Bottom)));
    steps
}
/// Makes the page look as if that was done, all at once.
pub fn show_as(l: &mut PlaylistPage, want: &[Track]) {
    if l.uids.len() == l.tracks.len() && !l.uids.iter().any(String::is_empty) {
        let kept = kept_rows(l, want).0;
        l.added_by = match l.added_by.len() == l.tracks.len() {
            true => kept.iter().map(|row| row.map_or_else(Default::default, |i| l.added_by[i].clone())).collect(),
            false => Vec::new(),
        };
        (l.uids, l.tracks) = want.iter().zip(kept).map(|(t, row)| row.map_or_else(|| (String::new(), t.clone()), |i| (l.uids[i].clone(), l.tracks[i].clone()))).unzip()
    }
}
/// When a version began, by the clock of this computer.
pub fn when(at: u64) -> String {
    let local = stats::local(at);
    let now = stats::local(session::now_ms() / 1000);
    let year = |s: u64| session::iso(s * 1000)[..4].to_owned();
    let day = pages::day(&session::iso(local * 1000), year(local) != year(now));
    format!("{day}, {}:{:02}", local / 3600 % 24, local / 60 % 60)
}

impl Versions {
    pub fn head(&self, deep: bool) -> (String, String, f32) {
        let v = self.all.as_ref().and_then(|all| all.get(self.open)).filter(|_| deep);
        match v {
            Some(v) => (when(v.from), self.differs(v), 620.),
            None => (tr("Earlier versions").into(), self.name.clone(), self.all.as_ref().map_or(330., |a| (a.len() as f32 * LINE + 126.).clamp(330., 620.))),
        }
    }
    /// What is different about a version, in words.
    fn differs(&self, v: &Seen) -> String {
        let songs = i18n::tn("{count} song", "{count} songs", (v.songs.len() - v.new) as u64);
        let gone = (v.gone > 0).then(|| i18n::tn("{count} removed since|one", "{count} removed since", v.gone as u64));
        let new = (v.new > 0).then(|| i18n::tn("{count} added since|one", "{count} added since", v.new as u64));
        let order = (v.gone + v.new == 0).then(|| tr("Another order").to_owned());
        [Some(songs), gone, new, order].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}
impl Desk {
    pub fn open_versions(&mut self, ctx: &mut Context, uri: &str, name: &str) {
        self.ask_kept(uri);
        // It has to be here to be changed.
        self.ensure(&Route::item(uri));
        let v = Versions { uri: uri.into(), name: name.into(), open: 0, all: None, came: ctx.time };
        self.open_sheet(ctx, What::Versions(v))
    }
    pub fn versions_read(&mut self, ctx: &Context, uri: &str, kept: &Kept) {
        if let Some(What::Versions(v)) = self.v.sheet.as_mut().map(|s| &mut s.what) {
            if v.uri == uri {
                (v.all, v.came) = (Some(seen(kept)), ctx.time)
            }
        }
    }
    /// The versions one below the other, or the songs of the one that was picked. Returns whether it is done.
    pub fn versions(&mut self, ui: &mut Ui, v: &mut Versions, deep: &mut bool, inner: bool) -> bool {
        let Some(all) = &v.all else {
            let a = ui.available();
            spinner(ui, a.center(), 1.);
            return false;
        };
        if !inner {
            if all.len() < 2 {
                state(ui, Icon::Clock, tr("No earlier versions yet"), tr("From now on this computer remembers how the playlist was before each change."), None);
                return false;
            }
            let age = ui.ctx.time - v.came;
            let mut picked = None;
            ScrollArea::new().id("versions").fade(10., 26.).show_rows(ui, LINE, all.len(), |ui, rows| {
                for i in rows {
                    let a = row(ui, LINE);
                    // One after the other, along the line of time.
                    let t = comes(ui, age, i);
                    let old = ui.opacity;
                    ui.opacity *= t.clamp(0., 1.);
                    let b = a.translate(vec2(0., lerp(14., 0., t)));
                    let title = if i == 0 { tr("Now").to_owned() } else { when(all[i].from) };
                    let detail = if i == 0 { i18n::tn("{count} song", "{count} songs", all[i].songs.len() as u64) } else { v.differs(&all[i]) };
                    let mut lit = 0.;
                    if i > 0 {
                        let (pressed, h) = line(ui, ("version", i), b, &title);
                        lit = h;
                        if pressed {
                            picked = Some(i)
                        }
                    }
                    let (x, y) = (b.left() + 19., b.center().y);
                    let mut p = ui.painter();
                    let thread = Color::white(0.14);
                    if i > 0 {
                        p.fill(rect(x - 1., a.top(), 2., y - a.top() - 9.), 0., thread)
                    }
                    if i + 1 < all.len() {
                        p.fill(rect(x - 1., y + 9., 2., a.bottom() - y - 9.), 0., thread)
                    }
                    let dot = Rect::from_center_size(vec2(x, y), Vec2::splat(9. + 3. * lit));
                    p.fill(dot, Corner::Capsule, if i == 0 { accent_color() } else { Color::white(0.32).lerp(accent_color(), lit) });
                    words(ui, b, 40., 34., &title, &detail, text_color());
                    if i > 0 {
                        ui.painter().icon(vec2(b.right() - 18. + 2. * lit, y), 14., Icon::ChevronRight, muted_color().fade(0.5 + 0.5 * lit))
                    }
                    ui.opacity = old
                }
            });
            if let Some(i) = picked {
                (v.open, *deep) = (i, true)
            }
            return false;
        }
        let Some(one) = all.get(v.open) else { return false };
        let foot = 58.;
        let h = ui.available_height() - foot;
        ScrollArea::new().id("version-songs").height(h).fade(10., 22.).show_rows(ui, LINE - 4., one.songs.len(), |ui, rows| {
            for i in rows {
                let a = row(ui, LINE - 4.);
                let (mark, t) = &one.songs[i];
                let mid = vec2(a.left() + 19., a.center().y);
                let old = ui.opacity;
                match mark {
                    Mark::Same => center(ui, Rect::from_center_size(mid, vec2(38., 20.)), &(i + 1).to_string(), 13., Weight::Regular, MUTED),
                    Mark::Back => {
                        ui.painter().fill(a.expand2(vec2(0., -1.)), if css::spotify() { 4. } else { 12. }, accent_color().fade(0.12));
                        ui.painter().icon(mid, 15., Icon::Plus, accent_color())
                    }
                    Mark::Goes => {
                        ui.opacity *= 0.5;
                        ui.painter().icon(mid, 15., Icon::Minus, muted_color())
                    }
                }
                words(ui, a, 44., 62., &t.title, &t.artist_names, text_color());
                right(ui, sub(a, a.width() - 60., 0., 52., a.height()), &format_ms(t.duration_ms), 12.5, Weight::Regular, MUTED);
                ui.opacity = old
            }
        });
        let a = row(ui, foot);
        let label = tr("Restore this version");
        let w = button_width(ui, label, 14., 54., 150.);
        let b = sub(a, a.width() - w, foot - 38., w, 38.);
        let there = matches!(self.pages.get(&Route::item(&v.uri)).map(AsRef::as_ref), Some(Page::List(_)));
        if one.gone > 0 {
            let words = tr("Songs that come back count as added today.");
            let l = clamp(ui, words, 12.5, Weight::Regular, a.width() - w - 16., 2);
            ui.painter().text(vec2(a.left(), b.center().y - l.size.y * 0.5), &l, muted_color())
        }
        if !there {
            sized_spinner(ui, b.center(), 1., 8.);
            return false;
        }
        if !pill(ui, "restore", b, label, Some(Icon::Undo), true) {
            return false;
        }
        let songs: Arc<[Track]> = one.songs.iter().filter(|s| s.0 != Mark::Goes).map(|s| s.1.clone()).collect();
        let now = one.songs.iter().filter(|s| s.0 != Mark::Back).map(|s| s.1.clone()).collect();
        self.restore_version(ui.ctx, &v.uri, songs, now);
        true
    }
    fn restore_version(&mut self, ctx: &mut Context, uri: &str, mut songs: Arc<[Track]>, now: Arc<[Track]>) {
        // The file has no pictures, but the pages that are here may.
        let mut known: HashMap<&str, &Track> = HashMap::new();
        for page in self.pages.values() {
            if let Page::List(PlaylistPage { tracks, .. }) | Page::Album(AlbumPage { tracks, .. }) = page.as_ref() {
                known.extend(tracks.iter().map(|t| (t.uri.as_str(), t)))
            }
        }
        for t in Arc::make_mut(&mut songs) {
            if let Some(k) = known.get(t.uri.as_str()) {
                *t = Track { added_at: String::new(), ..(*k).clone() }
            }
        }
        if self.route.uri() != uri {
            self.go(Route::item(uri))
        }
        self.change(ctx, changes::Change::Put(uri.to_owned(), songs, now, tr("Version restored")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(c: char) -> Track {
        Track { uri: c.to_string(), ..Default::default() }
    }
    fn list(songs: &str) -> PlaylistPage {
        PlaylistPage { tracks: songs.chars().map(song).collect(), uids: songs.char_indices().map(|(i, c)| format!("{c}{i}")).collect(), ..Default::default() }
    }
    fn named(l: &PlaylistPage) -> String {
        l.tracks.iter().map(|t| t.uri.as_str()).collect()
    }
    /// Does what it takes on the page, and returns how many requests that were.
    fn put(l: &mut PlaylistPage, want: &str) -> usize {
        let want: Vec<Track> = want.chars().map(song).collect();
        let steps = steps_to(l, &want);
        let n = steps.len();
        // Both ways to say it to Spotify come to the same, and so does the picture of it.
        let (mut sent, mut shown) = (l.clone(), l.clone());
        sent_to(l, &want).into_iter().for_each(|s| s.show(&mut sent));
        show_as(&mut shown, &want);
        steps.into_iter().for_each(|s| s.show(l));
        assert_eq!((named(&sent), &sent.uids), (named(l), &l.uids));
        assert_eq!((named(&shown), &shown.uids), (named(l), &l.uids));
        n
    }
    #[test]
    fn what_was_done_elsewhere_since_stays() {
        let named = |all: Vec<Track>| all.iter().map(|t| t.uri.as_str()).collect::<String>();
        for (now, from, want, there) in [
            ("abcd", "abcd", "dcba", "dcba"),
            // Added at the end, between two songs, on top, and behind one that goes.
            ("abcdx", "abcd", "dcba", "dcbax"),
            ("abxcd", "abcd", "dcba", "dcbxa"),
            ("xabcd", "abcd", "dcba", "xdcba"),
            ("abxcd", "abcd", "cda", "cdax"),
            ("xy", "", "ab", "abxy"),
            // One that was there already came once more.
            ("abca", "abc", "cba", "cbaa"),
            ("aabxa", "aab", "ba", "baxa"),
            // It came here and there, so once is enough.
            ("abx", "ab", "xab", "xab"),
            // One went, and stays away. What is brought back was not there before.
            ("acd", "abcd", "dcba", "dca"),
            ("ab", "ab", "abcc", "abcc"),
            ("", "ab", "ba", ""),
        ] {
            let [now, from, want] = [now, from, want].map(|s| list(s).tracks);
            assert_eq!(named(with_since(&now, &from, &want)), there, "{}", named(now))
        }
    }
    #[test]
    fn nothing_goes_before_the_rest_is_there() {
        let l = list("abcd");
        let want: Vec<Track> = "xdba".chars().map(song).collect();
        let steps = sent_to(&l, &want);
        assert!(matches!(steps.last(), Some(Step::Remove(ids)) if ids.len() == 1) && steps.len() > 2);
        // Spotify has no room for all of them.
        let track = |i: usize| Track { uri: format!("song{i}"), ..Default::default() };
        let l = PlaylistPage { tracks: (0..9000).map(track).collect(), uids: (0..9000).map(|i| i.to_string()).collect(), ..Default::default() };
        let want: Vec<Track> = (5000..11_000).map(track).collect();
        assert!(matches!(steps_to(&l, &want)[..], [Step::Remove(_), Step::Add(..)]))
    }
    #[test]
    fn a_long_list_that_is_mixed_up_needs_few_requests() {
        for (n, most) in [(12, 12), (100, 20), (500, 60), (3000, 100)] {
            let track = |i: usize| Track { uri: format!("song{i}"), ..Default::default() };
            let mut l = PlaylistPage { tracks: (0..n).map(track).collect(), uids: (0..n).map(|i| i.to_string()).collect(), ..Default::default() };
            // 7919 is a prime, so each song comes once.
            let want: Vec<Track> = (0..n).map(|i| track(i * 7919 % n)).collect();
            let steps = sent_to(&l, &want);
            let requests: usize = steps.iter().map(|s| if let Step::Move(ids, _) = s { ids.len().div_ceil(MOVES_AT_ONCE) } else { 1 }).sum();
            println!("{n} songs: {requests} requests instead of {}", steps_to(&l, &want).len());
            assert!(requests <= most, "{n} songs: {requests}");
            steps.into_iter().for_each(|s| s.show(&mut l));
            assert!(l.tracks.iter().map(|t| &t.uri).eq(want.iter().map(|t| &t.uri)), "{n}")
        }
        // One song that moves is still one request.
        let l = list("abcdefghij");
        assert_eq!(sent_to(&l, &"jabcdefghi".chars().map(song).collect::<Vec<_>>()).len(), 1);
    }
    #[test]
    fn a_list_becomes_what_it_was() {
        for (from, to, requests) in [
            ("abc", "abc", 0),
            ("abc", "", 1),
            ("", "abc", 1),
            ("abcd", "acd", 1),
            ("acd", "abcd", 1),
            ("abcdef", "fabcde", 1),
            ("abcdef", "efabcd", 1),
            ("abcdef", "abxycdef", 1),
            ("aabbcc", "abcabc", 3),
            ("abcdefgh", "hgfedcba", 7),
            ("abcd", "xbyaz", 5),
        ] {
            let mut l = list(from);
            let n = put(&mut l, to);
            assert_eq!(named(&l), to, "from {from}");
            assert!(n <= requests, "{from} to {to} took {n}")
        }
        // Whatever it is, it ends as it should, and rows whose song stays are the same ones.
        let mut seed = 7u32;
        let mut any = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % n
        };
        for _ in 0..300 {
            let mut some = || (0..any(14)).map(|_| char::from(b'a' + any(9) as u8)).collect::<String>();
            let (from, to) = (some(), some());
            let mut l = list(&from);
            put(&mut l, &to);
            assert_eq!(named(&l), to, "from {from}");
            let new = l.uids.iter().filter(|u| u.is_empty()).count();
            let mut left: Vec<char> = from.chars().collect();
            let missing = to.chars().filter(|c| left.iter().position(|x| x == c).map(|i| left.remove(i)).is_none()).count();
            assert_eq!(new, missing, "{from} to {to}")
        }
        // Rows without ids cannot be told apart.
        assert!(steps_to(&PlaylistPage { uids: Vec::new(), ..list("ab") }, &[song('a')]).is_empty());
    }
    #[test]
    fn a_version_tells_what_went_and_what_came() {
        let songs = |s: &str| s.chars().map(song).collect::<Vec<_>>();
        let (all, gone, new) = compare(songs("abca"), &songs("bcadd"));
        assert_eq!((gone, new), (1, 2));
        assert_eq!(all.iter().map(|s| (s.0, s.1.uri.as_str())).collect::<Vec<_>>(), [(Mark::Same, "a"), (Mark::Same, "b"), (Mark::Same, "c"), (Mark::Back, "a"), (Mark::Goes, "d"), (Mark::Goes, "d")]);
        assert_eq!(steady(&[2, 0, 1, 3]), [false, true, true, true]);
        assert!(steady(&[]).is_empty());
    }
}
