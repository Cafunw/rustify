//! Songs that were moved, added or taken away are not just somewhere else in the next picture. Their rows go to
//! the new places with a motion, in the manner of the version that is shown: Glass swings a little, Spotify is
//! short and straight, and Music is calm. Taking an edit back does the same, and so does one that failed.
use super::*;
use library::Rows;
use rust_glass::animation::{Spring, Spring2d};
use rust_glass::geometry::smoothstep;
use std::{collections::VecDeque, hash::Hash, ops::Range};

/// The motions of a version: of the rows that make room, of those that go somewhere else, of what comes, and of
/// what leaves.
struct Pace {
    rows: Tuning,
    moved: Tuning,
    comes: Tuning,
    leaves: Tuning,
    /// How far above its place a new row begins, in rows.
    above: f32,
}
fn pace() -> Pace {
    match css::skin() {
        Skin::Glass => Pace { rows: Tuning::new(0.46, 0.68), moved: Tuning::new(0.5, 0.78), comes: Tuning::new(0.42, 1.), leaves: Tuning::new(0.2, 1.), above: 0.45 },
        Skin::Spotify => Pace { rows: Tuning::new(0.26, 1.), moved: Tuning::new(0.3, 1.), comes: Tuning::new(0.24, 1.), leaves: Tuning::new(0.16, 1.), above: 0. },
        Skin::Apple => Pace { rows: Tuning::new(0.5, 1.), moved: Tuning::new(0.56, 1.), comes: Tuning::new(0.52, 1.), leaves: Tuning::new(0.22, 1.), above: 0.25 },
    }
}
/// How close to its place a row has to be to lie still there, in points.
const STILL: f32 = 0.05;

/// The rows of the track table that was drawn last which are on their way.
#[derive(Default)]
pub struct Glide {
    /// That table, and the frame it was drawn in.
    list: String,
    frame: u64,
    /// It as it was before an edit that is not shown yet.
    was: Option<Arc<Page>>,
    /// The ids of the rows that were moved, and whether they were put where they are by hand.
    moved: HashSet<String>,
    laid: bool,
    /// Set right before an edit that is made by hand.
    pub by_hand: bool,
    ways: Vec<(usize, Way)>,
    gone: Vec<Gone>,
    /// The frame in which they set out.
    since: u64,
    /// What the songs were filtered by when they were drawn last.
    sieve: find::Sieve,
    /// The order they were in, and which songs that were.
    order: Vec<usize>,
    songs: (usize, usize),
}
/// How far a row still is from its place, and how much of it is there.
#[derive(Clone, Copy)]
struct Way {
    off: Spring,
    shown: Spring,
    moved: bool,
}
/// A row that is not in the list any more, or too far away in it to be seen.
struct Gone {
    at: usize,
    track: Track,
    y: Spring,
    to: f32,
    shown: Spring,
}
/// Where the row `i` is drawn, from the top of the table.
pub struct Place {
    pub i: usize,
    pub y: f32,
    pub shown: f32,
    /// How far it is above the others, which it passes over.
    pub lift: f32,
    /// The song of a row that leaves. Those of the others are in the list.
    pub gone: Option<Track>,
}

impl Place {
    /// What its content is drawn with. A row that leaves is disabled, which makes everything fainter.
    pub fn opacity(&self) -> f32 {
        if self.gone.is_some() { self.shown / 0.4 } else { self.shown }
    }
}

/// Where each row of `new` was in `old`, and where each one of `old` is in `new`. A row is its id and its song.
/// The id is empty where there is none yet.
fn pairs(old: &[(&str, &str)], new: &[(&str, &str)]) -> (Vec<Option<usize>>, Vec<Option<usize>>) {
    let ids: HashMap<&str, usize> = old.iter().enumerate().filter(|(_, r)| !r.0.is_empty()).map(|(i, r)| (r.0, i)).collect();
    // Equal songs without an id stay in their order.
    let mut songs: HashMap<&str, VecDeque<usize>> = HashMap::new();
    for (i, r) in old.iter().enumerate().filter(|(_, r)| r.0.is_empty()) {
        songs.entry(r.1).or_default().push_back(i)
    }
    let mut to = vec![None; old.len()];
    let from = new.iter().enumerate().map(|(i, r)| {
        let at = ids.get(r.0).copied().or_else(|| songs.get_mut(r.1)?.pop_front())?;
        to[at] = Some(i);
        Some(at)
    });
    (from.collect(), to)
}
/// The rows of a list in the order they are shown in.
fn keys<'a>(tracks: &'a [Track], uids: &'a [String], order: Option<&[usize]>) -> Vec<(&'a str, &'a str)> {
    let id = |n: usize| if uids.len() == tracks.len() { uids[n].as_str() } else { "" };
    let row = |n: usize| tracks.get(n).map_or(("", ""), |t| (id(n), t.uri.as_str()));
    match order {
        Some(order) => order.iter().map(|n| row(*n)).collect(),
        None => (0..tracks.len()).map(row).collect(),
    }
}

impl Glide {
    /// Keeps what the table shows before `c` changes it. `old` has the pages as they were.
    pub fn edited(&mut self, c: &changes::Change, old: &Pages) {
        let hand = std::mem::take(&mut self.by_hand);
        let Some(was) = old.values().find(|p| self.shows(p)) else { return };
        self.laid = hand;
        self.moved = if let Page::List(l) = &**was { c.moved_rows(l) } else { HashSet::new() };
        self.was.get_or_insert_with(|| was.clone());
    }
    /// Keeps it before an edit that failed is taken out of `pages` again. `back` has the pages without it.
    pub fn reverted(&mut self, back: &Pages, pages: &Pages) {
        let now = back.iter().find(|(_, p)| self.shows(p)).and_then(|(r, _)| pages.get(r));
        if let Some(now) = now {
            self.was = Some(now.clone());
            self.laid = false
        }
    }
    fn shows(&self, p: &Page) -> bool {
        !self.list.is_empty() && matches!(p, Page::List(l) if canonical_uri(&l.uri) == self.list)
    }
    /// Sends the rows from where they were drawn to where they are now. `view` is what is seen of the table,
    /// and `old` and `new` are its rows with the songs `tracks` of the old ones.
    fn start(&mut self, old: &[(&str, &str)], new: &[(&str, &str)], track: impl Fn(usize) -> Option<Track>, step: f32, view: Range<f32>, still: bool) {
        let (from, to) = pairs(old, new);
        let seen = |y: f32| y + step > view.start && y < view.end;
        let tall = view.end - view.start + step;
        let outside = view.start - 2. * step..view.end + step;
        let ways: HashMap<usize, Way> = self.ways.drain(..).collect();
        let was = |o: usize| step * o as f32 + ways.get(&o).map_or(0., |w| w.off.value);
        let moved = |r: &(&str, &str)| !r.0.is_empty() && self.moved.contains(r.0);
        let spring = |value: f32, velocity: f32| {
            let mut s = Spring::new(value);
            s.velocity = velocity;
            s
        };
        for (i, row) in new.iter().enumerate() {
            let y = step * i as f32;
            let Some(o) = from[i] else {
                if seen(y) {
                    let off = Spring::new(if still { 0. } else { -pace().above * step });
                    self.ways.push((i, Way { off, shown: Spring::new(0.), moved: false }))
                }
                continue;
            };
            let (moved, before) = (moved(row), was(o));
            let old = ways.get(&o).copied();
            // The plate it was carried on sets it down here.
            if moved && self.laid {
                if seen(y) {
                    self.ways.push((i, Way { off: Spring::new(0.), shown: Spring::new(0.), moved: false }))
                }
                continue;
            }
            if !seen(y) && !seen(before) {
                continue;
            }
            let shift = before - y;
            if !seen(y) && (moved || shift.abs() > tall) {
                if let Some(track) = track(o) {
                    let to = y.clamp(outside.start, outside.end);
                    self.gone.push(Gone { at: o, track, y: Spring::new(before), to, shown: Spring::new(1.) })
                }
                continue;
            }
            let shift = if moved { before.clamp(outside.start, outside.end) - y } else { shift.clamp(-tall, tall) };
            let shown = old.map_or(Spring::new(1.), |w| w.shown);
            let off = if still { Spring::new(0.) } else { spring(shift, old.map_or(0., |w| w.off.velocity)) };
            if off.value.abs() > STILL || shown.value < 1. {
                self.ways.push((i, Way { off, shown, moved }))
            }
        }
        for o in (0..old.len()).filter(|o| to[*o].is_none()) {
            let y = was(o);
            if let Some(track) = track(o).filter(|_| seen(y)) {
                // A row that is dragged away is half gone already.
                let shown = ways.get(&o).map_or(1., |w| w.shown.value) * if self.laid { 0.5 } else { 1. };
                self.gone.push(Gone { at: o, track, y: Spring::new(y), to: y, shown: Spring::new(shown) })
            }
        }
    }
    /// Moves everything on by one frame.
    fn step(&mut self, ctx: &mut Context) {
        let p = pace();
        let [rows, moved, comes, leaves] = [p.rows, p.moved, p.comes, p.leaves].map(|t| ctx.tuning(t));
        let (dt, mut moving) = (ctx.dt, false);
        self.ways.retain_mut(|(_, w)| {
            let goes = w.off.step_within(0., if w.moved { moved } else { rows }, dt, STILL) | w.shown.step(1., comes, dt);
            moving |= goes;
            goes
        });
        self.gone.retain_mut(|g| {
            let goes = g.y.step_within(g.to, moved, dt, STILL) | g.shown.step(0., leaves, dt);
            moving |= goes;
            goes && g.shown.value > 0.004
        });
        if moving {
            ctx.request_repaint()
        }
    }
    /// The rows to draw of those that are seen, `rows` of them in their places. What leaves lies below the others
    /// and what is moved above them.
    fn places(&self, rows: Range<usize>, n: usize, step: f32, view: Range<f32>) -> Vec<Place> {
        let plain = |i: usize| Place { i, y: step * i as f32, shown: 1., lift: 0., gone: None };
        if self.ways.is_empty() && self.gone.is_empty() {
            return rows.map(plain).collect();
        }
        let ways: HashMap<usize, &Way> = self.ways.iter().map(|(i, w)| (*i, w)).collect();
        let mut all: Vec<usize> = rows.chain(ways.keys().copied().filter(|i| *i < n)).collect();
        all.sort_unstable();
        all.dedup();
        let place = |i: usize| match ways.get(&i) {
            Some(w) => Place {
                y: step * i as f32 + w.off.value,
                // The others make room first.
                shown: smoothstep(0.25, 1., w.shown.value),
                lift: if w.moved { smoothstep(0., 0.8, w.off.value.abs() / step) } else { 0. },
                ..plain(i)
            },
            None => plain(i),
        };
        let gone = self.gone.iter().map(|g| Place { i: g.at, y: g.y.value, shown: g.shown.value.clamp(0., 1.), lift: 0., gone: Some(g.track.clone()) });
        let mut out: Vec<Place> = gone.chain(all.into_iter().map(place)).filter(|p| p.y + step > view.start && p.y < view.end).collect();
        out.sort_by_key(|p| p.gone.is_none() as u8 + (p.lift > 0.) as u8);
        out
    }
}
impl Desk {
    /// Where the rows of the table `list` in `area` are drawn, each `step` tall and `n` of them. `rows` are those
    /// that are in view.
    pub fn row_places(&mut self, ui: &mut Ui, list: &Rows, area: Rect, step: f32, n: usize, rows: Range<usize>) -> Vec<Place> {
        let view = ui.clip.top() - area.top()..ui.clip.bottom() - area.top();
        let edits = list.own.is_some() || matches!(list.uri, LIKED | LIKED_SONGS_URI);
        if self.v.rendering_old || !edits && self.find_hint().is_empty() {
            return Glide::default().places(rows, n, step, view);
        }
        self.v.rows_top = area.top();
        let key = canonical_uri(list.uri);
        let sieve = self.sieve();
        let mut g = std::mem::take(&mut self.v.glide);
        if g.list != key || g.frame + 1 < ui.ctx.frame {
            g = Glide { list: key, by_hand: g.by_hand, sieve: sieve.clone(), ..Default::default() }
        }
        g.frame = ui.ctx.frame;
        // Songs that are looked for close up, and make room again for the others.
        if g.sieve != sieve {
            let was = std::mem::replace(&mut g.sieve, sieve);
            if g.was.is_none() {
                let uids = list.own.map_or(&[][..], |l| &l.uids);
                let whole = self.whole_order(list);
                let before = self.sieved(ui.ctx, &was, list.tracks, whole.as_deref()).or(whole);
                let (old, new) = (keys(list.tracks, uids, before.as_deref()), keys(list.tracks, uids, list.order));
                let track = |o: usize| list.tracks.get(before.as_ref().map_or(Some(o), |b| b.get(o).copied())?).cloned();
                g.moved.clear();
                g.laid = false;
                g.since = g.frame;
                g.start(&old, &new[..n.min(new.len())], track, step, view.clone(), ui.ctx.theme.reduce_motion)
            }
        }
        // Sorted anew, or by something that came only now. Glass fades from one order that was chosen to the next.
        let songs = (list.tracks.as_ptr() as usize, list.tracks.len());
        let order = list.order.unwrap_or_default();
        if g.order != order {
            let was = std::mem::replace(&mut g.order, order.to_vec());
            if g.songs == songs && g.was.is_none() && g.since != g.frame && self.v.list_old.is_none() {
                let uids = list.own.map_or(&[][..], |l| &l.uids);
                let whole: Vec<usize>;
                let sorted = |o: Vec<usize>| if o.is_empty() { (0..list.tracks.len()).collect() } else { o };
                let was = sorted(was);
                whole = sorted(order.to_vec());
                let (old, new) = (keys(list.tracks, uids, Some(&was)), keys(list.tracks, uids, Some(&whole)));
                g.moved.clear();
                g.laid = false;
                g.since = g.frame;
                g.start(&old, &new[..n.min(new.len())], |o| list.tracks.get(*was.get(o)?).cloned(), step, view.clone(), ui.ctx.theme.reduce_motion)
            }
        }
        g.songs = songs;
        if let Some(Page::List(was)) = g.was.take().as_deref() {
            let order = self.shown_order(ui.ctx, was);
            let old = keys(&was.tracks, &was.uids, Some(&order));
            let new = keys(list.tracks, list.own.map_or(&[], |l| &l.uids), list.order);
            let track = |o: usize| order.get(o).and_then(|n| was.tracks.get(*n)).cloned();
            g.since = g.frame;
            g.start(&old, &new[..n.min(new.len())], track, step, view.clone(), ui.ctx.theme.reduce_motion)
        }
        g.step(ui.ctx);
        let out = g.places(rows, n, step, view);
        self.v.glide = g;
        out
    }
    /// The order the page shows all songs of `list` in, whatever is looked for in it.
    fn whole_order(&self, list: &Rows) -> Option<Vec<usize>> {
        match self.pages.get(&self.route).map(AsRef::as_ref) {
            Some(Page::List(l)) if std::ptr::eq(&l.tracks[..], list.tracks) => {
                let order = self.playlist_order(l);
                Some(if l.uri == LIKED { self.in_mood(&l.tracks, order) } else { order })
            }
            Some(Page::Album(a)) if std::ptr::eq(&a.tracks[..], list.tracks) => self.album_order(a),
            _ => None,
        }
    }
    /// The order the page of the playlist `l` shows its songs in.
    fn shown_order(&self, ctx: &mut Context, l: &PlaylistPage) -> Vec<usize> {
        let mut order = self.playlist_order(l);
        if l.uri == LIKED {
            order = self.in_mood(&l.tracks, order)
        }
        self.found_in_page(ctx, &l.tracks, Some(&order)).unwrap_or(order)
    }
    /// Lifts a row at `b` off the others while it passes over them, `t` of the way. It has a plate then, and a
    /// layer of its own, because the words of a layer are above everything else in it.
    pub fn lifted_row(&mut self, ui: &mut Ui, id: Id, b: Rect, round: f32, t: f32) {
        if t < 0.01 {
            return;
        }
        // The one that was made last is on top.
        ui.layer = ui.ctx.layer(Id::new(("row-on-its-way", self.v.glide.since)), Order::Content);
        let mut g = Glass::new(b, Corner::Radius(round), ui.ctx.theme.thick.over_text()).presence(t);
        ui.ctx.prepare_glass(id, &mut g, false);
        ui.painter().glass(&g)
    }
}

/// The entries of a list that is not a track table, such as the library or the queue. Each of them is found
/// again by its id, and goes on from where it was drawn last once the list has changed.
#[derive(Default)]
pub struct Seats {
    frame: u64,
    /// What the list is, and what is in it.
    place: Option<Id>,
    sign: u64,
    all: HashMap<Id, usize>,
    /// The same before the last change, in the frame that is it.
    was: HashMap<Id, usize>,
    last: HashMap<Id, Seat>,
    next: HashMap<Id, Seat>,
    goes: bool,
    scattered: bool,
    /// Whether any of them is on its way.
    busy: bool,
    /// Until when something that is dragged in the list is on its way to its place by itself.
    held: f64,
}
#[derive(Clone, Copy)]
struct Seat {
    at: Vec2,
    off: Spring2d,
    shown: Spring,
}
impl Seats {
    /// Begins a frame of the list `place`. Another `sign` stands for other entries, whose ids are `keys`, in
    /// their order. Another list, or one that was not there in the last frame, is just there.
    pub fn begin(&mut self, ctx: &Context, place: Id, sign: u64, keys: impl FnOnce() -> Vec<Id>) {
        if self.frame != ctx.frame {
            self.last = std::mem::take(&mut self.next);
            self.busy = self.last.values().any(|s| s.off.value() != Vec2::ZERO)
        }
        // Songs that are carried in from elsewhere do not move the entries, and the others do that by themselves.
        if ctx.dragged_id().is_some() && ctx.dragged::<library::Carried>().is_none() {
            self.held = ctx.time + 0.6
        }
        let same = self.place == Some(place) && self.frame + 1 >= ctx.frame;
        self.frame = ctx.frame;
        self.goes = false;
        self.scattered = false;
        self.was.clear();
        if same && self.sign == sign {
            return;
        }
        let keys = keys();
        if same && ctx.time >= self.held {
            self.goes = true;
            self.busy = true;
            self.was = std::mem::take(&mut self.all);
            // With an entry or two that go elsewhere the others stay in their order. Everything at once, as when
            // the queue is shuffled, would only be a tangle.
            let was: Vec<Vec2> = keys.iter().filter_map(|k| Some(self.last.get(k)?.at)).collect();
            self.scattered = was.windows(2).filter(|w| (w[1].y, w[1].x) < (w[0].y, w[0].x)).count() > 2
        }
        if !same {
            self.last.clear()
        }
        self.place = Some(place);
        self.sign = sign;
        self.all = keys.into_iter().enumerate().map(|(n, k)| (k, n)).collect()
    }
    /// How many entries out of view may still be on their way through it, or into it.
    pub fn spare(&self) -> usize {
        if self.busy { 24 } else { 0 }
    }
    /// How far the entry `id`, which belongs `at` this place in the list and is `tall`, still is from there, and how
    /// much of it is seen. `place` is where the entry of a number is, for one that was out of view before.
    pub fn seat(&mut self, ctx: &mut Context, id: Id, at: Vec2, tall: f32, place: impl Fn(usize) -> Vec2) -> (Vec2, f32) {
        let p = pace();
        let mut s = self.now(ctx, id, at, tall, place);
        let (rows, comes, dt) = (ctx.tuning(p.rows), ctx.tuning(p.comes), ctx.dt);
        if s.off.step_within(Vec2::ZERO, rows, dt, STILL) | s.shown.step(1., comes, dt) {
            ctx.request_repaint()
        }
        self.next.insert(id, s);
        (s.off.value(), smoothstep(0.1, 1., s.shown.value))
    }
    /// How far that entry is from there without another step on its way.
    pub fn way(&self, ctx: &Context, id: Id, at: Vec2, tall: f32, place: impl Fn(usize) -> Vec2) -> Vec2 {
        self.next.get(&id).copied().unwrap_or_else(|| self.now(ctx, id, at, tall, place)).off.value()
    }
    fn now(&self, ctx: &Context, id: Id, at: Vec2, tall: f32, place: impl Fn(usize) -> Vec2) -> Seat {
        let p = pace();
        let still = ctx.theme.reduce_motion;
        match self.last.get(&id).copied() {
            Some(s) if self.goes && self.scattered => Seat { at, off: Spring2d::new(Vec2::ZERO), shown: Spring::new(s.shown.value * 0.3) },
            Some(mut s) => {
                let shift = s.at - at;
                if self.goes && !still && shift.length() > 1. {
                    s.off.x.value += shift.x;
                    s.off.y.value += shift.y
                }
                s.at = at;
                s
            }
            None if self.goes => match self.was.get(&id).map(|n| place(*n) - at) {
                Some(shift) if !still && !self.scattered && shift.length() < 24. * tall => Seat { at, off: Spring2d::new(shift), shown: Spring::new(1.) },
                Some(_) => Seat { at, off: Spring2d::new(Vec2::ZERO), shown: Spring::new(1.) },
                None => {
                    let above = if still { 0. } else { p.above * tall };
                    Seat { at, off: Spring2d::new(vec2(0., -above)), shown: Spring::new(0.) }
                }
            },
            None => Seat { at, off: Spring2d::new(Vec2::ZERO), shown: Spring::new(1.) },
        }
    }
}
/// A sign for [`Seats::begin`] that is another one for other entries, or in another order.
pub fn sign<T: Hash>(all: impl Iterator<Item = T>) -> u64 {
    use std::hash::Hasher;
    let mut h = std::hash::DefaultHasher::new();
    all.for_each(|x| x.hash(&mut h));
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(s: &str) -> Vec<(&str, &str)> {
        s.split_whitespace().map(|r| r.split_once(':').unwrap()).collect()
    }
    fn track(_: usize) -> Option<Track> {
        Some(Track::default())
    }
    fn glide(old: &str, new: &str, moved: &str, view: Range<f32>) -> Glide {
        let mut g = Glide { moved: moved.split_whitespace().map(str::to_owned).collect(), ..Default::default() };
        g.start(&rows(old), &rows(new), track, 10., view, false);
        g
    }
    fn offsets(g: &Glide) -> Vec<(usize, f32)> {
        g.ways.iter().map(|(i, w)| (*i, w.off.value)).collect()
    }

    #[test]
    fn rows_are_found_again_by_id_and_songs_without_one_in_their_order() {
        let (from, to) = pairs(&rows("1:a 2:b 3:a"), &rows("3:a 1:a 4:b"));
        assert_eq!(from, [Some(2), Some(0), None]);
        assert_eq!(to, [Some(1), None, Some(0)]);
        // Liked Songs have none at all.
        let (from, _) = pairs(&rows(":a :b :a :c"), &rows(":a :a :c"));
        assert_eq!(from, [Some(0), Some(2), Some(3)]);
        // Saving gives a new row its id.
        let (from, _) = pairs(&rows("1:a :b"), &rows("1:a 2:b"));
        assert_eq!(from, [Some(0), Some(1)]);
    }
    #[test]
    fn moving_a_row_shifts_only_those_between() {
        let g = glide("1:a 2:b 3:c 4:d 5:e", "1:a 3:c 4:d 2:b 5:e", "2", 0.0..50.);
        assert_eq!(offsets(&g), [(1, 10.), (2, 10.), (3, -20.)]);
        assert!(g.ways[2].1.moved && !g.ways[0].1.moved && g.gone.is_empty());
        // It passes over the others, so it is drawn last.
        let order: Vec<usize> = g.places(0..5, 5, 10., 0.0..50.).iter().map(|p| p.i).collect();
        assert_eq!(order, [0, 1, 2, 4, 3]);
    }
    #[test]
    fn a_row_that_leaves_fades_and_the_rest_moves_up() {
        let g = glide("1:a 2:b 3:c 4:d", "1:a 3:c 4:d", "", 0.0..40.);
        assert_eq!(offsets(&g), [(1, 10.), (2, 10.)]);
        assert_eq!((g.gone.len(), g.gone[0].at, g.gone[0].y.value), (1, 1, 10.));
        // Back again it comes in, and the others make room.
        let g = glide("1:a 3:c 4:d", "1:a 9:b 3:c 4:d", "", 0.0..40.);
        assert_eq!(g.ways.iter().map(|w| w.0).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(g.ways[0].1.shown.value == 0. && g.ways[1].1.off.value == -10.);
    }
    #[test]
    fn far_ways_begin_and_end_right_outside_of_the_view() {
        let ids: Vec<String> = (0..100).map(|i| format!("{i}:s{i}")).collect();
        let old = ids.join(" ");
        let mut there = ids.clone();
        let one = there.remove(1);
        there.insert(90, one);
        let there = there.join(" ");
        // Down there it is out of sight, and it leaves over the lower edge.
        let g = glide(&old, &there, "1", 0.0..50.);
        assert_eq!((g.gone.len(), g.gone[0].to), (1, 60.));
        let g = glide(&there, &old, "1", 0.0..50.);
        let back = g.ways.iter().find(|w| w.1.moved).unwrap();
        assert_eq!((back.0, back.1.off.value), (1, 50.));
        // What is not seen before and after has no motion at all.
        assert!(g.ways.len() <= 6);
    }
    /// Draws a list with these entries, 10 tall, and says where each is and how much of it is seen.
    fn drawn(s: &mut Seats, ctx: &mut Context, list: &str) -> String {
        let mut out = Vec::new();
        ctx.begin_frame(vec2(100., 100.), 1., ctx.time, &[]);
        let id = |c: char| Id::new(c);
        s.begin(ctx, Id::new("list"), sign(list.chars()), || list.chars().map(id).collect());
        for (n, c) in list.chars().enumerate() {
            let y = n as f32 * 10.;
            let (off, shown) = s.seat(ctx, id(c), vec2(0., y), 10., |n| vec2(0., n as f32 * 10.));
            out.push(format!("{c}{}{}", (y + off.y).round(), if shown < 0.5 { "?" } else { "" }))
        }
        ctx.end_frame();
        out.join(" ")
    }
    #[test]
    fn entries_go_on_from_where_they_were() {
        css::set_skin(Skin::Spotify);
        let (mut s, mut ctx) = (Seats::default(), Context::new());
        assert_eq!(drawn(&mut s, &mut ctx, "abcd"), "a0 b10 c20 d30");
        assert_eq!(drawn(&mut s, &mut ctx, "acd"), "a0 c20 d30");
        assert_eq!(drawn(&mut s, &mut ctx, "axcd"), "a0 x10? c20 d30");
        // Everything in another order is not a way to go for each of them.
        assert_eq!(drawn(&mut s, &mut ctx, "dcxa"), "d0? c10? x20? a30?");
        css::set_skin(Skin::Glass)
    }
    #[test]
    fn another_edit_goes_on_from_where_the_rows_are() {
        let mut g = glide("1:a 2:b 3:c", "2:b 3:c 1:a", "1", 0.0..30.);
        for (_, w) in &mut g.ways {
            w.off.value *= 0.5
        }
        let before: Vec<f32> = [2, 0, 1].iter().map(|i| 10. * *i as f32 + g.ways.iter().find(|w| w.0 == *i).unwrap().1.off.value).collect();
        g.start(&rows("2:b 3:c 1:a"), &rows("1:a 2:b 3:c"), track, 10., 0.0..30., false);
        let after: Vec<f32> = [0, 1, 2].iter().map(|i| 10. * *i as f32 + g.ways.iter().find(|w| w.0 == *i).map_or(0., |w| w.1.off.value)).collect();
        assert_eq!(before, after);
    }
}
