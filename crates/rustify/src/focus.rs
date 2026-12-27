//! Filters that stack up over the songs of a list. Each can be turned round to everything but that, and all of them
//! together can be kept to be used again. What they ask is in [`rules`], and here is what the listener sees of them:
//! a line above the songs, and a window to choose them in.
use super::*;
use columns::{mark, DAYS, TAGS, TEMPOS};
use dials::{Side, CHIP};
use rules::{Kind, Rule, Rules, Song, Test};
use rust_glass::{animation::Spring, geometry::lerp, widgets::scroll::{scroll_on, scroll_position}};
use serde::{Deserialize, Serialize};
use sheet::What;
use std::rc::Rc;

/// Filters that the listener has kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub name: String,
    pub rules: Rules,
}
/// Which songs of a list are meant, and how many that are.
pub struct Fits {
    pub all: Vec<Option<bool>>,
    pub some: usize,
    /// So many are not known well enough yet.
    pub open: usize,
}
impl Fits {
    fn of(all: Vec<Option<bool>>) -> Self {
        let count = |what: Option<bool>| all.iter().filter(|f| **f == what).count();
        Self { some: count(Some(true)), open: count(None), all }
    }
    pub fn has(&self, i: usize) -> bool {
        self.all.get(i) == Some(&Some(true))
    }
}
/// One thing in the line above the songs: which it is, its words, whether it is turned round, and its place there.
type Worn = (Id, String, bool, Rect);
/// The line above the songs as it was drawn last.
#[derive(Default)]
struct Strip {
    list: String,
    frame: u64,
    all: Vec<Worn>,
    /// What has left it, and when.
    gone: Vec<(Worn, f64)>,
    /// Where its end was, and what was said there.
    end: (Rect, String),
}
#[derive(Default)]
pub struct State {
    /// The filters of each list that has some. They are there until Rustify is closed.
    on: HashMap<String, Arc<Rules>>,
    /// Somebody wants to know how often songs were played.
    pub counts: bool,
    /// The songs of those lists that are not the listener's own, as marks.
    lists: HashMap<String, (usize, HashSet<u64>)>,
    strip: Strip,
    /// The filters that were kept before the last change, and the message that offers them.
    back: Option<(u64, usize, Saved)>,
    none: Arc<Rules>,
}
/// A part of a window that opens for what there is to choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Rule(Kind),
    Other(&'static str),
}
/// How far a window is where rules are chosen.
#[derive(Default)]
pub struct Sections {
    open: Option<Part>,
    /// When it was opened or got more to say, and how tall it is.
    since: f64,
    tall: f32,
    /// How much of it is out of sight below.
    below: f32,
    /// What a playlist is looked for by.
    typed: String,
}
/// The window for the filters of a list.
pub struct Open {
    list: String,
    about: String,
    parts: Sections,
    name: String,
    typing: bool,
    tall: f32,
}
impl Open {
    pub fn head(&self, deep: bool) -> (String, String, f32) {
        if deep { (tr("Save filter").into(), self.about.clone(), 262.) } else { (tr("Filter songs").into(), self.about.clone(), self.tall) }
    }
}
/// The days that can be chosen for when a song was played or added.
const SPANS: [u32; 5] = [7, 30, 90, 180, 365];
const TIMES: [u32; 5] = [1, 5, 10, 25, 50];
/// Bars in a chart, at most.
const BARS: usize = 64;

pub fn today() -> i64 {
    stats::day_of(session::now_ms() / 1000)
}
/// From where to where these values go, and how many there are along the way.
fn chart(values: &[u16]) -> Option<((u16, u16), Vec<usize>)> {
    let all = (*values.iter().min()?, *values.iter().max()?);
    let wide = (all.1 - all.0) as usize + 1;
    let mut bars = vec![0; wide.clamp(1, BARS)];
    let n = bars.len();
    values.iter().for_each(|v| bars[(v - all.0) as usize * n / wide] += 1);
    Some((all, bars))
}
fn single(kind: Kind) -> bool {
    matches!(kind, Kind::Years | Kind::Stars | Kind::Heard | Kind::Plays | Kind::Added | Kind::Tempo)
}
/// What a rule is found again by in the line above the songs.
fn sign(r: &Rule) -> Id {
    let kind = r.test.kind();
    match &r.test {
        Test::In(uri, _) => Id::new((kind, uri)),
        _ if single(kind) => Id::new(kind),
        test => Id::new(test),
    }
}

impl Sections {
    pub fn at(open: Option<Part>) -> Self {
        Self { open, ..Default::default() }
    }
    /// One of the parts, of which only one is open at a time. `body` also gets what is typed there.
    pub fn part(&mut self, ui: &mut Ui, part: Part, name: &str, value: &str, body: impl FnOnce(&mut Ui, &mut String)) {
        let here = self.open == Some(part);
        let top = ui.next_pos().y;
        let typed = &mut self.typed;
        let (pressed, bottom) = fold(ui, ("part", part), name, value, here, |ui| body(ui, typed));
        if pressed {
            (self.open, self.since) = ((!here).then_some(part), ui.ctx.time);
            self.typed.clear();
            self.tall = 0.
        } else if here {
            if bottom - top > std::mem::replace(&mut self.tall, bottom - top) + 1. {
                self.since = ui.ctx.time
            }
            // It is seen as a whole.
            if ui.ctx.time - self.since < 0.4 {
                self.below = (bottom - ui.clip.bottom() + 14.).min(top - ui.clip.top() - 6.)
            }
        }
    }
    /// Scrolls the area `id` to the part that was just opened.
    pub fn show(&mut self, ui: &mut Ui, id: &'static str) {
        let below = std::mem::take(&mut self.below);
        if below > 1. {
            let at = scroll_position(ui, id).y;
            scroll_on(ui, id, vec2(0., at + below))
        }
    }
}
impl State {
    /// How many songs were left in the list that was filtered last.
    #[cfg(test)]
    pub fn shown(&self) -> usize {
        self.strip.end.1.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0)
    }
    fn here(&self, list: &str) -> Arc<Rules> {
        self.on.get(list).unwrap_or(&self.none).clone()
    }
}
impl Desk {
    /// The list of the page that is open, if there are songs in it to filter.
    pub fn focus_list(&self) -> Option<&str> {
        if css::apple() && apple::Place::of(&self.route) == Some(apple::Place::Songs) {
            return Some(LIKED);
        }
        match self.pages.get(&self.route).map(AsRef::as_ref) {
            Some(Page::List(l)) if pages::is_liked(&l.uri) => Some(LIKED),
            Some(Page::List(l)) => Some(&l.uri),
            _ => None,
        }
    }
    /// The filters that are on for it.
    pub fn focus_here(&self) -> Arc<Rules> {
        self.focus_list().map_or_else(|| self.v.focus.none.clone(), |list| self.v.focus.here(list))
    }
    fn set_focus(&mut self, list: &str, rules: Rules) {
        if rules.is_empty() {
            self.v.focus.on.remove(list);
        } else {
            self.v.focus.on.insert(list.to_owned(), Arc::new(rules));
        }
    }
    /// Shows all songs of this page again.
    pub fn forget_focus(&mut self) {
        if let Some(list) = self.focus_list().map(str::to_owned) {
            self.set_focus(&list, Rules::default())
        }
    }
    /// Whether a list has a song, if that is known.
    fn within(&self, list: &str, song: &str) -> Option<bool> {
        if pages::is_liked(list) {
            return (!self.likes.is_empty() || self.pages.contains_key(&Route::item(LIKED))).then(|| self.saved(song));
        }
        let song = mark(song);
        let known = || self.v.focus.lists.get(list).map(|l| l.1.contains(&song));
        // A list that is not there any more has none.
        self.v.keep.has(list, song).or_else(known).or_else(|| self.errors.contains_key(&Route::item(list)).then_some(false))
    }
    /// What is known about a song.
    fn told_of<'a>(&'a self, t: &'a Track, within: &'a dyn Fn(&str) -> Option<bool>) -> Song<'a> {
        let note = self.v.stars.of(&t.uri);
        // Spotify knows nothing about a file of the listener.
        let real = t.uri.starts_with("spotify:track:");
        Song {
            added: parse_iso_seconds(&t.added_at).map(|s| stats::day_of(s.max(0) as u64)),
            released: if real { self.v.facts.day(&t.uri) } else { Some(None) },
            moods: if real { self.v.moods.tags.get(&t.uri).map(Vec::as_slice) } else { Some(&[]) },
            tags: &note.tags,
            stars: note.stars,
            plays: self.v.meter.own.plays(&t.uri),
            tempo: match self.tempo(&t.uri) {
                Some(tempo) => Some(Some(tempo)),
                None => (!real || self.v.facts.said(TEMPOS, &t.uri)).then_some(None),
            },
            within,
        }
    }
    /// Which of these songs the rules mean, one after the other.
    pub fn sift(&self, rules: &Rules, tracks: &[Track]) -> Fits {
        let by = rules::Sieve::new(rules, today());
        let fits = |t: &Track| by.fits(&self.told_of(t, &|list| self.within(list, &t.uri)));
        Fits::of(tracks.iter().map(fits).collect())
    }
    /// Another number whenever something about songs has become known.
    pub fn known(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let v = &self.v;
        (v.facts.version, v.stars.version, v.moods.tags.len(), self.mixer.tempos.len(), v.meter.own.version, self.likes.len(), v.keep.sign()).hash(&mut h);
        (v.focus.lists.values().map(|l| l.0).fold(0, usize::wrapping_add), v.membership.len(), today()).hash(&mut h);
        h.finish()
    }
    /// The page that has exactly these songs, if they are those of one.
    pub fn page_with(&self, tracks: &[Track]) -> Option<Same> {
        let mine = |p: &&Arc<Page>| p.playback().is_some_and(|(_, _, ts)| std::ptr::eq(ts, tracks));
        [&self.route, &Route::item(LIKED)].into_iter().filter_map(|r| self.pages.get(r)).find(mine).cloned().map(Same)
    }
    /// The same as [`Self::sift`], kept from frame to frame.
    pub fn fitting(&self, ctx: &mut Context, rules: &Arc<Rules>, tracks: &[Track]) -> Rc<Fits> {
        let place = (tracks.as_ptr() as usize, tracks.len());
        // While the songs close up, those that were there before are asked for as well.
        let id = Id::new(("fitting", *rules == self.focus_here()));
        remember(ctx, id, (self.page_with(tracks), place, rules.clone(), self.known()), || self.sift(rules, tracks))
    }
    /// Those songs of `order` that the filters of the page let through.
    pub fn in_focus(&self, ctx: &mut Context, tracks: &[Track], mut order: Vec<usize>) -> Vec<usize> {
        let rules = self.focus_here();
        if !rules.is_empty() {
            let fits = self.fitting(ctx, &rules, tracks);
            order.retain(|i| fits.has(*i))
        }
        order
    }
    /// Sees to it that what the rules ask about these songs becomes known.
    pub fn find_out(&mut self, ctx: &mut Context, rules: &Rules, tracks: &[Track]) {
        for (what, kinds) in [(DAYS, &[Kind::Years][..]), (TEMPOS, &[Kind::Tempo, Kind::Keys]), (TAGS, &[Kind::Moods])] {
            if kinds.iter().any(|k| rules.asks(*k)) {
                self.ask_facts(what, tracks)
            }
        }
        self.v.focus.counts |= rules.asks(Kind::Heard) || rules.asks(Kind::Plays);
        for r in rules.of(Kind::Lists) {
            let Test::In(uri, _) = &r.test else { continue };
            if !pages::is_liked(uri) && self.v.keep.has(uri, 0).is_none() {
                self.know_list(uri)
            }
        }
        // What failed is asked for again after a while.
        ctx.request_repaint_after(Duration::from_secs(5))
    }
    /// Takes in which songs a list has that is not the listener's own.
    fn know_list(&mut self, uri: &str) {
        let key = Route::item(uri);
        match self.pages.get(&key).cloned() {
            Some(page) => self.take_list(uri, &page),
            None if self.v.focus.lists.contains_key(uri) => (),
            None => self.ensure(&key),
        }
    }
    pub fn take_list(&mut self, uri: &str, page: &Arc<Page>) {
        let at = Arc::as_ptr(page) as *const u8 as usize;
        if self.v.focus.lists.get(uri).is_some_and(|l| l.0 == at) {
            return;
        }
        if let Some((_, _, tracks)) = page.playback() {
            self.v.focus.lists.insert(uri.to_owned(), (at, tracks.iter().map(|t| mark(&t.uri)).collect()));
        }
    }

    // ----- above the songs -----

    /// The button for the window, next to the order of a list.
    pub fn filter_button(&mut self, ui: &mut Ui, a: Rect) {
        let on = !self.focus_here().is_empty();
        if self.focus_list().is_some() && icon(ui, "filter-here", a, Icon::Decrease, tr("Filter songs"), on) && !self.v.rendering_old {
            self.open_focus(ui.ctx)
        }
    }
    /// The filters that are on, above the songs of a page. Each can be turned round or taken away. Above the Liked
    /// Songs are those that were kept, for as long as there is none.
    pub fn filter_strip(&mut self, ui: &mut Ui, tracks: &[Track]) {
        const BELOW: f32 = 12.;
        let Some(list) = self.focus_list().map(str::to_owned) else { return };
        let rules = self.v.focus.here(&list);
        let mut strip = std::mem::take(&mut self.v.focus.strip);
        // Another page has it there at once.
        let fresh = strip.list != list || strip.frame + 1 < ui.ctx.frame;
        if fresh {
            strip = Strip { list: list.clone(), ..Default::default() }
        }
        if !self.v.rendering_old {
            strip.frame = ui.ctx.frame
        }
        let kept = rules.is_empty() && list == LIKED && !self.v.rendering_old;
        let on = !rules.is_empty();
        let all: Vec<(Id, String, bool)> = if on {
            rules.all.iter().map(|r| (sign(r), r.label(), r.not)).collect()
        } else {
            self.extra.filters.iter().filter(|_| kept).map(|s| (Id::new(("kept", &s.name)), s.name.clone(), false)).collect()
        };
        let there = !all.is_empty();
        let (id, w) = (ui.make_id(("filters", &list)), ui.available_width());
        let most = w.min(340.);
        let mut widths: Vec<f32> = all.iter().map(|c| if on { dials::worn_width(ui, &c.1, most) } else { dials::choice_width(ui, &c.1, most) }).collect();
        let mut waits = false;
        if on {
            let fits = self.fitting(ui.ctx, &rules, tracks);
            waits = fits.open > 0;
            if waits {
                self.find_out(ui.ctx, &rules, tracks)
            }
            strip.end.1 = tf("{count} of {all} songs", &[("count", &fits.some.to_string()), ("all", &tracks.len().to_string())]);
            let clear = dials::choice_width(ui, tr("Clear"), most);
            widths.extend([CHIP, clear, ui.ctx.measure(&strip.end.1, 13., Weight::Medium).x.ceil() + 28.])
        }
        let places = flow(&widths, 8., w);
        let lines = places.last().map_or(0, |p| p.1 + 1);
        let tall = if there { lines as f32 * (CHIP + 8.) - 8. + BELOW } else { 0. };
        let h = dials::follow(ui.ctx, id, tall, dials::motion()).max(0.);
        let line = row(ui, h);
        let now = ui.ctx.time;
        strip.gone.retain(|g| now - g.1 < 0.18);
        if h < 0.5 && !there || !line.expand(80.).intersects(&ui.clip) {
            strip.all.clear();
            self.v.focus.strip = strip;
            return;
        }
        let clip = ui.clip;
        ui.clip = clip.intersect(Rect { min: line.min - vec2(12., 6.), max: line.max + vec2(12., 0.) });
        let old = ui.opacity;
        for worn in std::mem::take(&mut strip.all) {
            if !all.iter().any(|c| c.0 == worn.0) {
                strip.gone.push((worn, now))
            }
        }
        let mut new: Option<Rules> = None;
        for (n, (sign, words, not)) in all.iter().enumerate() {
            let me = id.with(*sign);
            let to = rect(places[n].0, places[n].1 as f32 * (CHIP + 8.), widths[n], CHIP);
            if fresh {
                ui.ctx.set(me.with("there"), Spring::new(1.))
            } else if ui.ctx.try_get::<u64>(me.with("seen")).is_none_or(|f| f + 1 < ui.ctx.frame) {
                ui.ctx.set(me.with("there"), Spring::new(0.));
                for (k, v) in [("x", to.left()), ("y", to.top()), ("w", to.width())] {
                    ui.ctx.set(me.with(k), Spring::new(v))
                }
            }
            if !self.v.rendering_old {
                ui.ctx.set(me.with("seen"), ui.ctx.frame)
            }
            let t = ui.ctx.animate_bool(me.with("there"), true, dials::motion());
            let [x, y, w] = [("x", to.left()), ("y", to.top()), ("w", to.width())].map(|(k, v)| dials::follow(ui.ctx, me.with(k), v, dials::motion()));
            let at = rect(x, y, w, CHIP);
            strip.all.push((*sign, words.clone(), *not, at));
            let grown = if css::skin() == Skin::Glass { lerp(0.8, 1., t) } else { 1. };
            let b = at.translate(line.min).scale_from_center(grown, grown);
            ui.opacity = old * t.clamp(0., 1.);
            if !on {
                if dials::choice(ui, ("kept", *sign), b, words, Side::Off) {
                    new = self.extra.filters.get(n).map(|s| s.rules.clone())
                }
                continue;
            }
            match dials::worn(ui, ("worn", *sign), b, words, *not) {
                Some(turned) => {
                    let mut r = (*rules).clone();
                    if turned { r.all[n].not ^= true } else { _ = r.all.remove(n) }
                    new = Some(r)
                }
                None => continue,
            }
        }
        for ((_, words, not, at), since) in &strip.gone {
            ui.opacity = old * (1. - ((now - since) / 0.18) as f32).clamp(0., 1.);
            dials::worn_shape(ui, at.translate(line.min), words, *not, 0.);
            ui.ctx.request_repaint()
        }
        // What can be done with all of them stays behind the last one.
        let t = if fresh { on as u8 as f32 } else { ui.ctx.animate_bool(id.with("end"), on, dials::motion()) }.clamp(0., 1.);
        if fresh {
            ui.ctx.set(id.with("end"), Spring::new(t))
        }
        if t > 0.01 {
            if on {
                let at = places[all.len()];
                strip.end.0 = rect(at.0, at.1 as f32 * (CHIP + 8.), 0., CHIP)
            }
            let x = dials::follow(ui.ctx, id.with("end-x"), strip.end.0.left(), dials::motion());
            let y = dials::follow(ui.ctx, id.with("end-y"), strip.end.0.top(), dials::motion());
            let (opacity, enabled) = (old * t, ui.enabled);
            (ui.opacity, ui.enabled) = (opacity, enabled && on);
            let from = line.min + vec2(x, y);
            let place = |n: usize| places.get(all.len() + n).filter(|_| on).copied().unwrap_or(places.last().copied().unwrap_or_default());
            let part = |n: usize, w: f32| {
                let (a, b) = (place(0), place(n));
                rect(from.x + b.0 - a.0, from.y + (b.1 as f32 - a.1 as f32) * (CHIP + 8.), w, CHIP)
            };
            if on {
                if icon(ui, "filter-more", part(0, CHIP), Icon::Plus, tr("Add a filter"), false) && !self.v.rendering_old {
                    self.open_focus(ui.ctx)
                }
                if dials::choice(ui, "filter-clear", part(1, widths[all.len() + 1]), tr("Clear"), Side::Off) {
                    new = Some(Rules::default())
                }
            }
            let c = part(2, 400.);
            let k = ui.ctx.animate_bool(id.with("waits"), waits, Tuning::SMOOTH).clamp(0., 1.);
            if k > 0.01 {
                sized_spinner(ui, vec2(c.left() + 9., c.center().y), 0.8 * k, 6.)
            }
            text(ui, sub(c, 4. + 18. * k, 0., 380., CHIP), &strip.end.1, 13., Weight::Medium, muted_color());
            ui.enabled = enabled
        }
        (ui.opacity, ui.clip) = (old, clip);
        self.v.focus.strip = strip;
        if let Some(rules) = new.filter(|_| !self.v.rendering_old) {
            self.set_focus(&list, rules);
            ui.ctx.request_repaint()
        }
    }
    /// Says that no song is left, below the list that is empty now.
    pub fn none_fits(&mut self, ui: &mut Ui, tracks: &[Track]) {
        let rules = self.focus_here();
        if self.fitting(ui.ctx, &rules, tracks).open > 0 {
            let a = row(ui, 120.);
            return spinner(ui, a.center(), 1.);
        }
        if state(ui, Icon::Decrease, tr("No song fits these filters"), "", Some((tr("Clear filters"), Icon::Close))) {
            self.forget_focus();
            ui.ctx.request_repaint()
        }
    }

    // ----- the window -----

    pub fn open_focus(&mut self, ctx: &mut Context) {
        let Some(list) = self.focus_list().map(str::to_owned) else {
            return ctx.toast(Some(Icon::Info), tr("Open a playlist or your Liked Songs first"));
        };
        if list == LIKED {
            // The mood that is on becomes one of the filters, where it can be turned round and kept.
            let on = self.v.moods.on.take();
            if let Some(m) = self.v.moods.chips.iter().find(|c| on.as_ref() == Some(&c.query)) {
                let mut rules = (*self.v.focus.here(&list)).clone();
                let test = Test::Mood(m.title.clone(), m.query.clone());
                if rules.state(&test).is_none() {
                    rules.turn(test)
                }
                self.set_focus(&list, rules)
            }
        }
        self.v.focus.counts = true;
        let parts = Sections::at(self.v.focus.here(&list).all.last().map(|r| Part::Rule(r.test.kind())));
        self.open_sheet(ctx, What::Focus(Open { list, about: String::new(), parts, name: String::new(), typing: false, tall: 600. }))
    }
    /// Draws the window. Returns whether that is all.
    pub fn focus_sheet(&mut self, ui: &mut Ui, o: &mut Open, deep: &mut bool, inner: bool) -> bool {
        let key = Route::item(&o.list);
        let Some(page) = self.pages.get(&key).cloned() else {
            self.ensure(&key);
            let a = ui.available();
            spinner(ui, a.center(), 1.);
            return false;
        };
        let Page::List(l) = page.as_ref() else { return true };
        let rules = self.v.focus.here(&o.list);
        if inner {
            return self.keep_filter(ui, o, deep, &rules);
        }
        let mut new = (*rules).clone();
        let fits = self.fitting(ui.ctx, &rules, &l.tracks);
        o.about = if rules.is_empty() { i18n::tn("{count} song", "{count} songs", l.tracks.len() as u64) } else { tf("{count} of {all} songs", &[("count", &fits.some.to_string()), ("all", &l.tracks.len().to_string())]) };
        let foot = 58.;
        let h = ui.available_height() - foot;
        let mut tall = 0.;
        ScrollArea::new().id("focus").height(h).fade(8., 18.).show(ui, |ui| {
            ui.spacing = 0.;
            let top = ui.next_pos().y;
            if !self.extra.filters.is_empty() {
                ui.space(4.);
                let sides: Vec<Side> = self.extra.filters.iter().map(|s| if s.rules == new { Side::On } else { Side::Off }).collect();
                if let Some(n) = dials::choices(ui, "kept", self.extra.filters.iter().map(|s| s.name.as_str()).zip(sides.iter().copied())) {
                    new = if sides[n] == Side::On { Rules::default() } else { self.extra.filters[n].rules.clone() }
                }
                ui.space(10.)
            }
            self.sections(ui, &mut new, &mut o.parts, &l.tracks, &o.list);
            tall = ui.next_pos().y - top
        });
        o.parts.show(ui, "focus");
        if new.all != rules.all || new.every != rules.every {
            self.set_focus(&o.list, new);
            ui.ctx.request_repaint()
        }
        o.tall = (tall + foot + 68. + 44.).clamp(420., 660.);
        let a = row(ui, foot);
        let kept = self.extra.filters.iter().position(|s| s.rules == *rules);
        let ready = !rules.is_empty();
        let shown = ui.ctx.animate_bool(ui.make_id("filter-ready"), ready, Tuning::SMOOTH).clamp(0., 1.);
        let (enabled, old) = (ui.enabled, ui.opacity);
        (ui.enabled, ui.opacity) = (enabled && ready, old * lerp(OFF, 1., shown));
        let labels = [tr("Clear"), if kept.is_some() { tr("Delete filter") } else { tr("Save filter") }, tr("Make a playlist")];
        let mut widths = [0, 1, 2].map(|n| button_width(ui, labels[n], 14., if n == 0 { 30. } else { 51. }, 76.).ceil());
        let room = a.width() - 16.;
        let over = widths.iter().sum::<f32>() / room;
        if over > 1. {
            widths = widths.map(|w| w / over)
        }
        let y = foot - 40.;
        if pill(ui, "filter-none", sub(a, 0., y, widths[0], 38.), labels[0], None, false) {
            self.set_focus(&o.list, Rules::default())
        }
        let mut done = false;
        if pill(ui, "filter-keep", sub(a, a.width() - widths[1] - widths[2] - 8., y, widths[1], 38.), labels[1], Some(if kept.is_some() { Icon::Trash } else { Icon::Star }), false) {
            match kept {
                Some(n) => self.forget_filter(ui.ctx, n),
                None => {
                    (o.name, o.typing) = (ellipsize(&rules.label(), 60), false);
                    *deep = true
                }
            }
        }
        if pill(ui, "filter-list", sub(a, a.width() - widths[2], y, widths[2], 38.), labels[2], Some(Icon::Plus), true) {
            self.new_smart(ui.ctx, vec![smart::Source::of(&o.list, &l.title)], (*rules).clone(), ellipsize(&rules.label(), 60));
            done = true
        }
        (ui.enabled, ui.opacity) = (enabled, old);
        done
    }
    /// The step where filters get a name.
    fn keep_filter(&mut self, ui: &mut Ui, o: &mut Open, deep: &mut bool, rules: &Rules) -> bool {
        ui.space(4.);
        let a = row(ui, 44.);
        let field = ui.in_rect("filter-name", sub(a, 0., 0., a.width(), 40.), |ui| ui.add(TextEdit::new(&mut o.name).hint(tr("Name")).width(a.width())));
        self.v.editing |= field.focused;
        // Enter takes the focus from the field before it gets here.
        let entered = std::mem::replace(&mut o.typing, field.focused) && ui.ctx.input.take_key(Key::Enter);
        ui.space(8.);
        para(ui, tr("The filter is above your Liked Songs, and in this window for every playlist. It always shows what fits at the moment."));
        ui.space(10.);
        let a = row(ui, 40.);
        let w = button_width(ui, tr("Save"), 14., 51., 86.).ceil();
        let name = o.name.trim().to_owned();
        let old = ui.enabled;
        ui.enabled = old && !name.is_empty();
        let pressed = pill(ui, "filter-save", sub(a, a.width() - w, 0., w, 38.), tr("Save"), Some(Icon::Check), true);
        ui.enabled = old;
        if (pressed || entered) && !name.is_empty() {
            let all = &mut self.extra.filters;
            // The same name again is the same filter with other rules.
            all.retain(|s| s.name != name);
            all.push(Saved { name, rules: rules.clone() });
            self.save();
            ui.ctx.toast(Some(Icon::Check), tr("Filter saved"));
            *deep = false
        }
        false
    }
    fn forget_filter(&mut self, ctx: &mut Context, n: usize) {
        if let Some((n, ..)) = self.v.focus.back.take() {
            ctx.close_toast(n)
        }
        let number = self.v.undo_number;
        self.v.undo_number += 1;
        let gone = self.extra.filters.remove(n);
        self.save();
        ctx.toast_action(Some(Icon::Trash), tf("“{name}” deleted", &[("name", &ellipsize(&gone.name, 30))]), tr("Undo"), number);
        self.v.focus.back = Some((number, n, gone))
    }
    /// The number of the filter that was forgotten last, while it can be brought back.
    pub fn filter_deed(&self) -> Option<u64> {
        self.v.focus.back.as_ref().map(|b| b.0)
    }
    /// Takes back that a filter was forgotten, if that is what `number` stands for, or, without one, if it was the
    /// last thing done.
    pub fn undo_filter(&mut self, ctx: &mut Context, number: Option<u64>) -> bool {
        let Some(n) = self.filter_deed() else { return false };
        let last = self.pending.is_none() && self.last_deed() == Some(n);
        if !number.map_or(last, |x| x == n) {
            return false;
        }
        if let Some((_, at, filter)) = self.v.focus.back.take() {
            let all = &mut self.extra.filters;
            // One that was saved since then may have its name.
            if !all.iter().any(|s| s.name == filter.name) {
                all.insert(at.min(all.len()), filter)
            }
        }
        self.save();
        ctx.close_toast(n);
        ctx.request_repaint();
        true
    }

    // ----- choosing rules -----

    /// Every kind of rule in a line of its own, which opens for what there is to choose. `own` is the list that
    /// these are for.
    pub fn sections(&mut self, ui: &mut Ui, rules: &mut Rules, o: &mut Sections, tracks: &[Track], own: &str) {
        for kind in Kind::ALL {
            if o.open == Some(Part::Rule(kind)) {
                // What it is chosen from may not be there yet.
                let asks = Rules { all: vec![Rule { test: asked(kind), not: false }], ..Default::default() };
                if kind != Kind::Lists {
                    self.find_out(ui.ctx, &asks, tracks)
                }
            }
            let told = rules.told(kind);
            o.part(ui, Part::Rule(kind), kind.label(), &told, |ui, typed| self.section(ui, kind, rules, typed, tracks, own))
        }
    }
    fn section(&mut self, ui: &mut Ui, kind: Kind, rules: &mut Rules, typed: &mut String, tracks: &[Track], own: &str) {
        let ends = [tracks.first(), tracks.last()].map(|t| t.map_or(0, |t| mark(&t.uri)));
        let place = (tracks.as_ptr() as usize, tracks.len(), ends);
        match kind {
            Kind::Years | Kind::Tempo => {
                let years = kind == Kind::Years;
                let seen = remember(ui.ctx, Id::new(("focus-chart", years)), (self.page_with(tracks), place, self.v.facts.version, self.mixer.tempos.len()), || {
                    let of = |t: &Track| if years { self.v.facts.day(&t.uri)?.map(|d| (d / 10_000) as u16) } else { self.tempo(&t.uri).map(|t| t.bpm.round() as u16) };
                    chart(&tracks.iter().filter_map(of).collect::<Vec<_>>())
                });
                let now = rules.of(kind).next().cloned();
                let set = now.as_ref().and_then(|r| match r.test {
                    Test::Years(a, b) | Test::Tempo(a, b) => Some((a, b)),
                    _ => None,
                });
                if let Some((all, bars)) = seen.as_ref() {
                    let a = row(ui, dials::RANGE);
                    let shown = set.map_or(*all, |s| (s.0.clamp(all.0, all.1), s.1.clamp(all.0, all.1)));
                    if let Some(new) = dials::range(ui, "range", a, bars, *all, shown, kind.label()) {
                        let test = if years { Test::Years(new.0, new.1) } else { Test::Tempo(new.0, new.1) };
                        rules.only(kind, (new != *all).then(|| Rule { test, not: now.is_some_and(|r| r.not) }))
                    }
                    ui.space(8.)
                } else if self.v.facts.waiting(if years { DAYS } else { TEMPOS }) {
                    let a = row(ui, dials::RANGE);
                    spinner(ui, a.center(), 1.)
                } else if !years {
                    para(ui, tr("The tempo of these songs is not known."));
                    ui.space(8.)
                }
                let last = civil_from_days(today()).0 as u16;
                let all = seen.as_ref().as_ref().map_or((1960, last), |s| s.0);
                // Decades, or what one walks, runs and dances to.
                let steps: Vec<(u16, u16)> = if years { (all.0 / 10..=all.1 / 10).rev().take(10).map(|d| (d * 10, d * 10 + 9)).collect() } else { vec![(60, 89), (90, 109), (110, 127), (128, 149), (150, 199)] };
                let tests: Vec<Test> = steps.into_iter().map(|(a, b)| if years { Test::Years(a, b) } else { Test::Tempo(a, b) }).collect();
                let words: Vec<String> = tests.iter().map(|t| Rule { test: t.clone(), not: false }.label()).collect();
                if let Some(n) = dials::choices(ui, "steps", words.iter().map(String::as_str).zip(tests.iter().map(|t| rules.state(t).into()))) {
                    rules.turn_only(tests[n].clone())
                }
            }
            Kind::Moods => {
                if self.v.moods.chips.is_empty() && self.v.moods.since.is_none_or(|t| t.elapsed() > Duration::from_secs(20)) {
                    self.v.moods.since = Some(Instant::now());
                    self.jobs.moods(true, Vec::new())
                }
                let mut all: Vec<Test> = self.v.moods.chips.iter().map(|m| Test::Mood(m.title.clone(), m.query.clone())).collect();
                all.extend(rules.of(kind).map(|r| r.test.clone()).filter(|t| !all.contains(t)).collect::<Vec<_>>());
                if all.is_empty() {
                    let a = row(ui, 60.);
                    return spinner(ui, a.center(), 1.);
                }
                pick(ui, rules, &all, kind)
            }
            Kind::Tags => {
                let mut all: Vec<Test> = self.v.stars.tags().into_iter().map(|t| Test::Tag(t.0.to_string())).collect();
                all.extend(rules.of(kind).map(|r| r.test.clone()).filter(|t| !all.contains(t)).collect::<Vec<_>>());
                if all.is_empty() {
                    return para(ui, tr("You have no tags yet. The menu of a song has “Stars and tags”."));
                }
                pick(ui, rules, &all, kind)
            }
            Kind::Stars => {
                let now = rules.of(kind).next().cloned();
                let least = now.as_ref().filter(|r| !r.not).map(|r| match r.test {
                    Test::Stars(n) => n,
                    _ => 0,
                });
                let a = row(ui, 44.);
                if let Some(n) = dials::stars(ui, "least", sub(a, -4., 0., 220., 44.), 40., Some(least.unwrap_or(0)), 1., tr("Your stars")) {
                    rules.only(kind, (n > 0).then_some(Rule { test: Test::Stars(n), not: false }))
                }
                let none = Rule { test: Test::Stars(1), not: true };
                let w = dials::choice_width(ui, tr("Without stars"), 260.);
                if dials::choice(ui, "none", sub(a, a.width() - w, 7., w, CHIP), tr("Without stars"), if now.as_ref() == Some(&none) { Side::On } else { Side::Off }) {
                    rules.only(kind, (now.as_ref() != Some(&none)).then_some(none))
                }
            }
            Kind::Heard | Kind::Added | Kind::Plays => {
                let of = |n: u32| match kind {
                    Kind::Heard => Test::Heard(n),
                    Kind::Added => Test::Added(n),
                    _ => Test::Plays(n),
                };
                let never = kind == Kind::Plays;
                let steps = if never { TIMES } else { SPANS };
                let words: Vec<String> = steps.iter().map(|n| if never { i18n::tn("{count} time or more", "{count} times or more", *n as u64) } else { rules::span(*n, ["{count} day", "{count} days"], ["{count} month", "{count} months"]) }).collect();
                let sides = steps.iter().map(|n| match rules.state(&of(*n)) {
                    // That has a choice of its own.
                    Some(true) if never && *n == 1 => Side::Off,
                    s => s.into(),
                });
                let none = Rule { test: Test::Plays(1), not: true };
                let gone = never && rules.of(kind).next() == Some(&none);
                let all = words.iter().map(String::as_str).zip(sides).chain(never.then_some((tr("Never played"), if gone { Side::On } else { Side::Off })));
                match dials::choices(ui, "steps", all.collect::<Vec<_>>().into_iter()) {
                    Some(n) if n == steps.len() => rules.only(kind, (!gone).then_some(none)),
                    Some(0) if gone => rules.only(kind, Some(Rule { test: Test::Plays(1), not: false })),
                    Some(n) => rules.turn_only(of(steps[n])),
                    None => (),
                }
                if kind != Kind::Added {
                    ui.space(10.);
                    let since = self.v.meter.own.since.map(|d| pages::day(&iso_day(d), true)).filter(|d| !d.is_empty());
                    para(ui, &since.map_or_else(|| tr("Only what was played in Rustify on this computer counts.").to_owned(), |d| tf("Only what was played in Rustify on this computer counts, since {date}.", &[("date", &d)])))
                }
            }
            Kind::Keys => {
                // One line for each half of the wheel, so that what is next to each other sounds well together.
                let a = row(ui, 2. * (CHIP + 6.));
                let step = a.width() / 12.;
                for n in 0..24 {
                    let test = Test::Key(format!("{}{}", n % 12 + 1, if n < 12 { "A" } else { "B" }));
                    let Test::Key(name) = &test else { continue };
                    let b = sub(a, (n % 12) as f32 * step, (n / 12) as f32 * (CHIP + 6.), step - 4., CHIP);
                    if dials::choice(ui, ("key", n), b, name, rules.state(&test).into()) {
                        rules.turn(test)
                    }
                }
            }
            Kind::Lists => {
                let mut all: Vec<Test> = Vec::new();
                if own != LIKED {
                    all.push(Test::In(LIKED.into(), tr("Liked Songs").into()))
                }
                all.extend(self.lists_to_choose(own).into_iter().map(|(uri, name)| Test::In(uri, name)));
                all.extend(rules.of(kind).map(|r| r.test.clone()).filter(|t| rules.state(t).is_some() && !all.iter().any(|a| a.same(t))).collect::<Vec<_>>());
                if all.len() > 12 {
                    let a = row(ui, 48.);
                    let field = ui.in_rect("look", sub(a, 0., 0., a.width(), 38.), |ui| ui.add(TextEdit::new(typed).search().hint(tr("Find in playlists")).width(a.width())));
                    self.v.editing |= field.focused;
                    let q = typed.trim().to_lowercase();
                    // Those that are chosen stay in sight.
                    all.retain(|t| rules.state(t).is_some() || matches!(t, Test::In(_, name) if name.to_lowercase().contains(&q)));
                    all.sort_by_key(|t| rules.state(t).is_none());
                    all.truncate(60)
                }
                pick(ui, rules, &all, kind)
            }
        }
    }
}
/// A rule of this kind, to ask for what it would have to know.
fn asked(kind: Kind) -> Test {
    match kind {
        Kind::Years => Test::Years(0, 0),
        Kind::Moods => Test::Mood(String::new(), String::new()),
        Kind::Tags => Test::Tag(String::new()),
        Kind::Stars => Test::Stars(1),
        Kind::Heard => Test::Heard(1),
        Kind::Plays => Test::Plays(1),
        Kind::Added => Test::Added(1),
        Kind::Tempo => Test::Tempo(0, 0),
        Kind::Keys => Test::Key(String::new()),
        Kind::Lists => Test::In(String::new(), String::new()),
    }
}
/// Choices of which several can be taken, and below them whether a song has to have all of these.
fn pick(ui: &mut Ui, rules: &mut Rules, all: &[Test], kind: Kind) {
    let words: Vec<String> = all.iter().map(|t| Rule { test: t.clone(), not: false }.label()).collect();
    if let Some(n) = dials::choices(ui, "pick", words.iter().map(String::as_str).zip(all.iter().map(|t| rules.state(t).into()))) {
        rules.turn(all[n].clone())
    }
    let more = kind.joins() && rules.of(kind).filter(|r| !r.not).count() > 1;
    let t = ui.ctx.animate_bool(ui.make_id("every"), more, dials::motion()).clamp(0., 1.);
    if t < 0.01 {
        return;
    }
    let every = rules.every.contains(&kind);
    let a = row(ui, 44. * t);
    let (clip, old) = (ui.clip, ui.opacity);
    (ui.clip, ui.opacity) = (clip.intersect(a.expand2(vec2(8., 0.))), old * t);
    let labels = [tr("Any of them"), tr("All of them")];
    let widths = labels.map(|l| dials::choice_width(ui, l, 220.));
    let items = [(sub(a, 0., 13., widths[0], CHIP), labels[0]), (sub(a, widths[0] + 6., 13., widths[1], CHIP), labels[1])];
    if choose(ui, Choices::Chips, &items, 12.8, Some(every as usize)).is_some_and(|n| (n == 1) != every) {
        rules.toggle_every(kind)
    }
    (ui.clip, ui.opacity) = (clip, old)
}
/// A day like `2026-12-27`.
fn iso_day(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}
/// A line that opens for what is below it. Returns whether it was pressed, and where it ends.
pub fn fold(ui: &mut Ui, key: impl std::hash::Hash, name: &str, value: &str, open: bool, body: impl FnOnce(&mut Ui)) -> (bool, f32) {
    let id = ui.make_id(&key);
    let a = row(ui, 46.);
    let said = if value.is_empty() { name.to_owned() } else { format!("{name}: {value}") };
    let (r, h) = hit_line(ui, &key, a, &said);
    if let Some(n) = ui.ctx.access_edit(r.id) {
        n.expanded(open);
    }
    let down = press(ui, &r);
    ui.painter().fill(a.shrink(down * 1.5), if css::spotify() { 4. } else { 12. }, Color::white(0.075 * h));
    let t = dials::follow(ui.ctx, id.with("open"), open as u8 as f32, dials::motion());
    let set = dials::follow(ui.ctx, id.with("set"), !value.is_empty() as u8 as f32, Tuning::SNAP).clamp(0., 1.);
    let w = ui.ctx.measure(name, 14.5, Weight::Semibold).x.ceil();
    text(ui, sub(a, 12., 0., a.width() - 50., a.height()), name, 14.5, Weight::Semibold, text_color());
    if set > 0.01 {
        let left = 12. + w + 16.;
        right(ui, sub(a, left, 0., a.width() - left - 40., a.height()), value, 13.5, Weight::Medium, accent_color().fade(set))
    }
    let c = vec2(a.right() - 20., a.center().y);
    let (up, muted) = (t.clamp(0., 1.), muted_color());
    let mut p = ui.painter();
    p.icon(c, 15., Icon::ChevronDown, muted.fade(1. - up));
    p.icon(c, 15., Icon::ChevronUp, muted.fade(up));
    let tall: f32 = ui.ctx.get(id.with("tall"));
    let there = row(ui, tall * t.max(0.));
    if t > 0.005 || open {
        let (clip, old, enabled) = (ui.clip, ui.opacity, ui.enabled);
        ui.clip = clip.intersect(there.expand2(vec2(8., 0.)));
        ui.opacity = old * up;
        ui.enabled = enabled && open;
        let measured = ui.in_rect(id.with("in"), rect(there.left() + 12., there.top(), there.width() - 24., 6000.), |ui| {
            ui.spacing = 0.;
            let top = ui.next_pos().y;
            ui.space(4.);
            body(ui);
            ui.space(14.);
            ui.next_pos().y - top
        });
        (ui.clip, ui.opacity, ui.enabled) = (clip, old, enabled);
        if (measured - tall).abs() > 0.1 {
            ui.ctx.set(id.with("tall"), measured);
            ui.ctx.request_repaint()
        }
        return (r.clicked(), there.top() + measured);
    }
    (r.clicked(), there.bottom())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chart_has_a_bar_for_each_year_until_there_are_too_many() {
        let (all, bars) = chart(&[1990, 1992, 1992, 1995]).unwrap();
        assert_eq!((all, bars), ((1990, 1995), vec![1, 0, 2, 0, 0, 1]));
        let (all, bars) = chart(&[1900, 1964, 2026]).unwrap();
        assert_eq!((all, bars.len(), bars.iter().sum::<usize>()), ((1900, 2026), BARS, 3));
        assert_eq!((bars[0], bars[BARS - 1]), (1, 1));
        assert_eq!(chart(&[7]).unwrap(), ((7, 7), vec![1]));
        assert!(chart(&[]).is_none());
    }
    #[test]
    fn a_rule_keeps_its_place_when_it_is_set_to_something_else() {
        let rule = |test, not| Rule { test, not };
        assert_eq!(sign(&rule(Test::Years(1990, 1999), false)), sign(&rule(Test::Years(1980, 1989), true)));
        assert_ne!(sign(&rule(Test::Tag("a".into()), false)), sign(&rule(Test::Tag("b".into()), false)));
        assert_eq!(sign(&rule(Test::In("a".into(), "Old".into()), false)), sign(&rule(Test::In("a".into(), "New".into()), false)));
    }
}
