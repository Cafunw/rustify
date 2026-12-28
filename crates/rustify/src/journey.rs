//! The page that finds a path between two songs: the listener picks where it begins and where it ends, and gets the
//! songs that lie between them as a list, with a picture of how the tempo goes over from one to the other.
use super::*;
use menus::Menu;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::widgets::popup::tooltip;
use rustify_core::catalog::{load_search_page, SearchGroup};
use rustify_core::path::{explore, Land, Stop};
use std::sync::Arc;

/// So many songs can lie between the two.
const LENGTHS: [usize; 3] = [10, 20, 40];
const USUAL: usize = 1;
/// Songs that are shown for what was typed.
const FOUND: usize = 6;
const ROW: f32 = 56.;
const PICTURE: f32 = 236.;
/// A search begins this long after the last letter, in seconds.
const TYPED: f64 = 0.25;

/// What comes back from the work that was asked for with a number.
pub enum News {
    Songs(String, Option<Vec<Track>>),
    /// So many songs were found by now.
    Told(u64, usize),
    Land(u64, Result<Arc<Land>, &'static str>),
    Way(u64, Vec<usize>),
}

#[derive(Default)]
pub struct Journey {
    /// The first song and the last.
    pub ends: [Option<Track>; 2],
    /// Which of them is being looked for.
    pub asks: Option<usize>,
    focus: bool,
    typing: bool,
    query: String,
    typed: f64,
    /// What Spotify was asked for, and the songs with the words they were found for.
    asked: String,
    found: Option<(String, Vec<Track>)>,
    at: usize,
    length: Option<usize>,
    /// The number of the work whose answer is waited for, and since when.
    request: u64,
    busy: Option<f64>,
    told: usize,
    missed: Option<&'static str>,
    land: Option<Arc<Land>>,
    pub way: Vec<usize>,
    /// All songs of the path, with the first and the last.
    pub songs: Arc<Vec<Track>>,
    /// Those that were handed to the player. The page may show another path between the same two by now.
    playing: Arc<Vec<Track>>,
    /// A path has its own order. Shuffle was on before it, and is again with the next list: the name of the path, and
    /// whether it was heard yet.
    shuffled: Option<(String, bool)>,
    /// The paths before it, for the way back.
    before: Vec<Vec<usize>>,
    /// Songs that the listener did not want.
    refused: HashSet<usize>,
    /// When it was shown first, and when a song of it was exchanged.
    born: f64,
    fresh: HashMap<usize, f64>,
    /// The song the pointer is on, in the list or in the picture.
    lit: Option<usize>,
}
impl Journey {
    fn length(&self) -> usize {
        LENGTHS[self.length.unwrap_or(USUAL)]
    }
    fn stop<'a>(&self, land: &'a Land, n: usize) -> &'a Stop {
        match n.checked_sub(1) {
            None => &land.from,
            Some(n) => self.way.get(n).and_then(|i| land.between.get(*i)).unwrap_or(&land.to),
        }
    }
    fn set(&mut self, way: Vec<usize>) {
        let Some(land) = self.land.clone() else { return };
        self.way = way;
        self.songs = Arc::new((0..self.way.len() + 2).map(|n| self.stop(&land, n).track.clone()).collect())
    }
    /// Forgets the path. The songs it is for stay.
    fn clear(&mut self) {
        let old = std::mem::take(self);
        *self = Self { ends: old.ends, length: old.length, request: old.request + 1, asks: old.asks, focus: old.focus, playing: old.playing, shuffled: old.shuffled, ..Default::default() }
    }
}

#[cfg(feature = "lab")]
pub struct Fixture;
#[cfg(feature = "lab")]
impl rustify_core::path::Guide for Fixture {
    async fn radio(&self, seed: &str) -> Result<Vec<Track>, SpotifyError> {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let all = lab::fixture::all_tracks();
        let at = all.iter().position(|t| t.uri == seed || t.artists.iter().any(|a| a.uri == seed)).unwrap_or(0);
        Ok((0..all.len() / 3).map(|n| all[(at + n * 5) % all.len()].clone()).collect())
    }
    async fn tempos(&self, uris: &[String]) -> HashMap<String, rustify_core::mix::Tempo> {
        let mut all = lab::fixture::tempos(uris);
        for t in all.values_mut() {
            t.bpm = 84. + (t.bpm - 118.) * 5.5
        }
        all
    }
    async fn tags(&self, uris: &[String]) -> HashMap<String, Vec<String>> {
        lab::fixture::tags(uris)
    }
}

impl Jobs {
    fn find_songs(&self, query: String) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                let q = query.to_lowercase();
                let all = lab::fixture::all_tracks().into_iter().filter(|t| t.title.to_lowercase().contains(&q) || t.artist_names.to_lowercase().contains(&q));
                let found = all.take(FOUND).collect();
                return j.send(Event::Journey(News::Songs(query, Some(found))));
            }
            let pf = Pathfinder::new(j.api.clone());
            let found = tokio::time::timeout(Duration::from_secs(15), load_search_page(&pf, &query, SearchGroup::Tracks, 0)).await;
            j.send(Event::Journey(News::Songs(query, found.ok().and_then(Result::ok).map(|d| d.tracks))))
        });
    }
    /// Looks for what lies between two songs, and for the path with `steps` songs through it.
    fn find_path(&self, request: u64, from: Track, to: Track, blocked: Vec<String>, steps: usize) {
        let j = self.clone();
        tokio::spawn(async move {
            let fits = |t: &Track| !t.artists.iter().any(|a| blocked.contains(&a.uri));
            let told = |n| j.send(Event::Journey(News::Told(request, n)));
            #[cfg(feature = "lab")]
            let made_up = if lab::fixture::active() { Some(explore(&Fixture, &from, &to, fits, told).await.ok()) } else { None };
            #[cfg(not(feature = "lab"))]
            let made_up: Option<Option<rustify_core::path::Land>> = None;
            let land = match made_up {
                Some(land) => land,
                None => tokio::time::timeout(Duration::from_secs(60), explore(&SpClient::new(j.api.clone()), &from, &to, fits, told)).await.ok().and_then(Result::ok),
            };
            let Some(land) = land else {
                return j.send(Event::Journey(News::Land(request, Err(tr("The path did not load.")))));
            };
            if land.between.is_empty() {
                return j.send(Event::Journey(News::Land(request, Err(tr("Spotify knows no songs that lie between these two.")))));
            }
            let land = Arc::new(land);
            j.send(Event::Journey(News::Land(request, Ok(land.clone()))));
            j.walk(request, land, steps, HashSet::new())
        });
    }
    fn walk(&self, request: u64, land: Arc<Land>, steps: usize, not: HashSet<usize>) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || j.send(Event::Journey(News::Way(request, land.walk(steps, &not)))));
    }
}

/// The curve through these points at `x`, counted in points. It never goes beyond two that are next to each other.
fn through(ys: &[f32], x: f32) -> f32 {
    let i = (x.max(0.) as usize).min(ys.len().saturating_sub(2));
    let at = |n: usize| ys.get(n).copied().unwrap_or(0.);
    let slope = |n: usize| {
        if n == 0 || n + 1 >= ys.len() {
            return 0.;
        }
        let (a, b) = (at(n) - at(n - 1), at(n + 1) - at(n));
        if a * b <= 0. { 0. } else { 2. * a * b / (a + b) }
    };
    let (t, a, b) = ((x - i as f32).clamp(0., 1.), at(i), at(i + 1));
    let (t2, t3) = (t * t, t * t * t);
    a * (2. * t3 - 3. * t2 + 1.) + slope(i) * (t3 - 2. * t2 + t) + b * (3. * t2 - 2. * t3) + slope(i + 1) * (t3 - t2)
}
/// The tempos of a path. One that is not known lies between its neighbors.
fn tempos(known: &[Option<f32>]) -> Option<Vec<f32>> {
    known.iter().flatten().next()?;
    let one = |i: usize| {
        let before = (0..=i).rev().find_map(|n| Some((n, known[n]?)));
        let after = (i..known.len()).find_map(|n| Some((n, known[n]?)));
        match (before, after) {
            (Some((a, x)), Some((b, y))) if b > a => lerp(x, y, (i - a) as f32 / (b - a) as f32),
            (Some((_, x)), _) | (_, Some((_, x))) => x,
            _ => 0.,
        }
    };
    Some((0..known.len()).map(one).collect())
}
fn motion() -> Tuning {
    match css::skin() {
        Skin::Glass => Tuning::new(0.5, 0.78),
        Skin::Spotify => Tuning::new(0.2, 1.),
        Skin::Apple => Tuning::new(0.46, 1.),
    }
}
fn corner() -> f32 {
    match css::skin() {
        Skin::Glass => 18.,
        Skin::Spotify => 6.,
        Skin::Apple => 12.,
    }
}

impl Desk {
    /// Opens the page with this song as one of the two. The other one is asked for, if it is not there yet.
    pub fn open_journey(&mut self, song: Option<Track>) {
        let j = &mut self.v.journey;
        if let Some(t) = song {
            // The first song waits for the last. With both of them there a new path begins.
            let to = j.ends[0].as_ref().is_some_and(|a| a.uri != t.uri) && j.ends[1].is_none();
            if !to {
                j.ends = [None, None]
            }
            j.ends[to as usize] = Some(t);
            j.clear()
        }
        j.asks = j.ends.iter().position(Option::is_none);
        j.focus = j.asks.is_some();
        self.find_journey();
        self.go(Route::Journey)
    }
    /// Whether the menu of this song offers to end the path there that was begun with another one.
    pub fn journey_ends_with(&self, t: &Track) -> bool {
        matches!(&self.v.journey.ends, [Some(a), None] if a.uri != t.uri)
    }
    fn find_journey(&mut self) {
        let steps = self.v.journey.length();
        let [Some(from), Some(to)] = self.v.journey.ends.clone() else { return };
        if self.v.journey.land.is_some() || self.v.journey.busy.is_some() {
            return;
        }
        let blocked = self.extra.blocked_artists.iter().cloned().collect();
        let j = &mut self.v.journey;
        j.request += 1;
        (j.busy, j.told, j.missed) = (Some(0.), 0, None);
        self.jobs.find_path(j.request, from, to, blocked, steps)
    }
    /// Another path through what was found.
    fn walk_again(&mut self, not: HashSet<usize>) {
        let j = &mut self.v.journey;
        let Some(land) = j.land.clone() else { return };
        j.request += 1;
        self.jobs.walk(j.request, land, j.length(), not)
    }
    pub fn journey_news(&mut self, ctx: &mut Context, news: News) {
        let j = &mut self.v.journey;
        match news {
            News::Songs(query, songs) => {
                if query == j.asked {
                    j.found = Some((query, songs.unwrap_or_default()));
                    j.at = 0
                }
            }
            News::Told(n, _) | News::Land(n, _) | News::Way(n, _) if n != j.request => (),
            News::Told(_, songs) => j.told = songs,
            News::Land(_, Ok(land)) => j.land = Some(land),
            News::Land(_, Err(why)) => (j.busy, j.missed) = (None, Some(why)),
            News::Way(_, way) => {
                if j.busy.take().is_some() {
                    (j.born, j.before) = (ctx.time, Vec::new())
                } else if way != j.way {
                    let old = std::mem::take(&mut j.way);
                    j.fresh.extend(way.iter().filter(|n| !old.contains(n)).map(|n| (*n, ctx.time)));
                    j.before.push(old)
                }
                j.set(way)
            }
        }
        ctx.request_repaint()
    }
    fn pick_journey(&mut self, end: usize, t: Track) {
        let j = &mut self.v.journey;
        // The same song at both ends leads nowhere.
        if j.ends[1 - end].as_ref().is_some_and(|o| o.uri == t.uri) {
            j.ends[1 - end] = None
        }
        j.ends[end] = Some(t);
        j.clear();
        j.asks = j.ends.iter().position(Option::is_none);
        j.focus = j.asks.is_some();
        self.find_journey()
    }
    fn play_journey(&mut self, at: usize) {
        let songs = self.v.journey.songs.clone();
        let Some(t) = songs.get(at) else { return };
        if self.current(&t.uri) && self.in_journey() {
            return self.toggle();
        }
        let label = self.journey_name();
        // The song that plays goes on where it is.
        let ms = if at == 0 && self.current(&t.uri) { self.audio.position_ms } else { 0 };
        self.start_at(&label, "", &songs, at, ms);
        self.v.journey.playing = songs;
        if self.local.shuffle || self.v.journey.shuffled.is_some() {
            self.player.set_shuffle(false);
            self.v.journey.shuffled = Some((label, false))
        }
    }
    /// Gives shuffle back to the lists after a path. Runs in every frame.
    pub fn journey_tick(&mut self) {
        let Some((path, heard)) = &mut self.v.journey.shuffled else { return };
        if self.local.context_uri.is_empty() && self.local.context_label == *path {
            if !self.local.shuffle {
                *heard = true
            } else if *heard {
                // Somebody wants the path itself in another order.
                self.v.journey.shuffled = None
            }
        } else if *heard {
            self.v.journey.shuffled = None;
            self.player.set_shuffle(true)
        }
    }
    fn journey_name(&self) -> String {
        let songs = &self.v.journey.songs;
        let title = |t: Option<&Track>| t.map_or(String::new(), |t| t.title.clone());
        tf("{from} to {to}", &[("from", &title(songs.first())), ("to", &title(songs.last()))])
    }
    /// Whether it is the path that plays, and not another one between the same songs.
    fn in_journey(&self) -> bool {
        let j = &self.v.journey;
        let same = || j.playing.iter().map(|t| &t.uri).eq(j.songs.iter().map(|t| &t.uri));
        self.audio.context_uri.is_empty() && self.audio.context_label == self.journey_name() && same()
    }

    pub fn journey_page(&mut self, ui: &mut Ui) {
        ui.spacing = 0.;
        page_title(ui, tr("Path between two songs"));
        ui.space(2.);
        para(ui, tr("From one song to another in small steps that go together in tempo, key and mood."));
        ui.space(18.);
        self.journey_ends(ui);
        self.journey_search(ui);
        ui.space(16.);
        self.journey_result(ui)
    }
    /// The two songs next to each other, with a button between them that turns the path around.
    fn journey_ends(&mut self, ui: &mut Ui) {
        const MID: f32 = 52.;
        let w = ui.available_width();
        let a = row(ui, 76.);
        let each = (w - MID) * 0.5;
        for end in 0..2 {
            let b = sub(a, end as f32 * (each + MID), 0., each, 76.);
            let t = self.v.journey.ends[end].clone();
            let what = if end == 0 { tr("First song") } else { tr("Last song") };
            let label = t.as_ref().map_or_else(|| format!("{what}: {}", tr("Choose a song")), |t| format!("{what}: {}, {}", t.title, t.artist_names));
            let (r, h) = hit(ui, ("journey-end", end), b, &label);
            let asked = self.v.journey.asks == Some(end);
            let on = ui.ctx.animate_bool(r.id.with("asked"), asked, Tuning::SNAP).clamp(0., 1.);
            surface(ui, b, corner(), h);
            ui.painter().stroke(b, corner(), 1.5, accent_color().fade(on));
            let art = sub(b, 12., 12., 52., 52.);
            match &t {
                Some(t) => self.cover(ui, art, &t.art, false, Icon::Music),
                None => {
                    ui.painter().fill(art, cover_radius(52.), Color::white(0.08 + 0.05 * h));
                    ui.painter().icon(art.center(), 20., Icon::Plus, muted_color().lerp(text_color(), h))
                }
            }
            let room = (each - 64. - 26.).max(20.);
            text(ui, sub(b, 78., 11., room, 16.), what, 11.5, Weight::Semibold, muted_color());
            let (title, by) = t.as_ref().map_or((tr("Choose a song"), ""), |t| (item_title(&t.uri, &t.title), i18n::label(&t.artist_names)));
            text(ui, sub(b, 78., 28., room, 20.), title, 14.5, Weight::Semibold, if t.is_some() { WHITE } else { muted_color() });
            text(ui, sub(b, 78., 48., room, 17.), by, 12.5, Weight::Regular, muted_color());
            if let Some(t) = t.as_ref().filter(|_| r.secondary_clicked) {
                self.popup(ui.ctx, Menu::track(t.clone(), None))
            } else if r.clicked() {
                let j = &mut self.v.journey;
                j.asks = (!asked).then_some(end);
                (j.focus, j.at) = (!asked, 0);
                j.query.clear()
            }
        }
        let b = Rect::from_center_size(a.center(), Vec2::splat(38.));
        let any = self.v.journey.ends.iter().any(Option::is_some);
        let opacity = ui.opacity;
        ui.opacity *= if any { 1. } else { 0.35 };
        if icon(ui, "journey-turn", b, Icon::Swap, tr("Turn the path around"), false) && any {
            let j = &mut self.v.journey;
            j.ends.swap(0, 1);
            j.asks = j.asks.map(|n| 1 - n);
            j.clear();
            self.find_journey()
        }
        ui.opacity = opacity
    }
    /// The field and what it found, which opens below the song that is looked for.
    fn journey_search(&mut self, ui: &mut Ui) {
        const FIELD: f32 = 42.;
        const LINE: f32 = 52.;
        let time = ui.ctx.time;
        let end = self.v.journey.asks;
        // Without a word there is what plays and what comes next.
        let query = self.v.journey.query.trim().to_owned();
        let list: Vec<Track> = if query.is_empty() {
            let other = end.and_then(|n| self.v.journey.ends[1 - n].as_ref()).map(|t| t.uri.clone());
            let mut seen = HashSet::new();
            let all = self.audio.now_playing.iter().chain(self.audio.upcoming.iter().map(|u| &u.track));
            all.filter(|t| t.uri.starts_with("spotify:track:") && other.as_ref() != Some(&t.uri) && seen.insert(t.uri.clone())).take(FOUND).cloned().collect()
        } else {
            self.v.journey.found.as_ref().map_or(Vec::new(), |f| f.1.iter().filter(|t| t.uri.starts_with("spotify:track:")).take(FOUND).cloned().collect())
        };
        let waits = !query.is_empty() && self.v.journey.found.as_ref().is_none_or(|f| f.0 != query);
        let tall = FIELD + 8. + if query.is_empty() { list.len() } else { list.len().max(1) } as f32 * LINE;
        let id = ui.make_id("journey-search");
        let open = ui.ctx.animate_bool(id, end.is_some(), motion()).clamp(0., 1.);
        let h = ui.ctx.animate(id.with("tall"), tall, motion()).max(0.);
        if open < 0.004 {
            return;
        }
        let a = row(ui, (h + 10.) * open);
        let opacity = ui.opacity;
        ui.opacity *= smoothstep(0.3, 1., open);
        let a = sub(a, 0., 10. - 14. * (1. - open), a.width(), h);
        let j = &mut self.v.journey;
        let mut taken = |key| j.typing && ui.ctx.input.take_key(key);
        let (down, up, enter, away) = (taken(Key::Down), taken(Key::Up), taken(Key::Enter), taken(Key::Escape));
        let field = sub(a, 0., 0., a.width(), FIELD);
        let r = ui.in_rect("journey-field", field, |ui| ui.add(TextEdit::new(&mut j.query).search().hint(tr("Search for a song")).width(field.width()).corner(14.)));
        if std::mem::take(&mut j.focus) {
            ui.ctx.set_focus(Some(r.id))
        }
        j.typing = r.focused;
        if r.changed {
            (j.typed, j.at) = (time, 0)
        }
        if away {
            j.asks = None;
            ui.ctx.set_focus(None)
        }
        if !query.is_empty() && query != j.asked {
            if time - j.typed >= TYPED {
                j.asked = query.clone();
                self.jobs.find_songs(query.clone())
            } else {
                ui.ctx.request_repaint_after(Duration::from_secs_f64(TYPED))
            }
        }
        if waits {
            sized_spinner(ui, vec2(field.right() - 22., field.center().y), 0.7, 8.)
        }
        let j = &mut self.v.journey;
        j.at = (j.at + down as usize).saturating_sub(up as usize).min(list.len().saturating_sub(1));
        let (at, typing) = (j.at, j.typing);
        let mut take = enter.then_some(at);
        if list.is_empty() && !query.is_empty() && !waits {
            center(ui, sub(a, 0., FIELD + 8., a.width(), LINE), tr("No results"), 14., Weight::Medium, muted_color())
        }
        for (n, t) in list.iter().enumerate() {
            let b = sub(a, 0., FIELD + 8. + n as f32 * LINE, a.width(), LINE);
            if b.bottom() > a.bottom() + 4. {
                break;
            }
            let (r, hover) = hit(ui, ("journey-found", n), b, &format!("{}, {}", t.title, t.artist_names));
            let marked = (typing && n == at) as u8 as f32;
            ui.painter().fill(b.shrink2(vec2(0., 1.)), corner().min(12.), Color::white(0.08 * hover.max(marked)));
            self.cover(ui, sub(b, 8., 6., 40., 40.), &t.art, false, Icon::Music);
            text(ui, sub(b, 60., 7., b.width() - 72., 20.), item_title(&t.uri, &t.title), 14., Weight::Semibold, WHITE);
            text(ui, sub(b, 60., 27., b.width() - 72., 17.), i18n::label(&t.artist_names), 12.5, Weight::Regular, muted_color());
            if r.clicked() {
                take = Some(n)
            }
        }
        ui.opacity = opacity;
        if let (Some(end), Some(t)) = (end, take.and_then(|n| list.get(n))) {
            ui.ctx.set_focus(None);
            self.pick_journey(end, t.clone())
        }
    }
    fn journey_result(&mut self, ui: &mut Ui) {
        let time = ui.ctx.time;
        if let Some(why) = self.v.journey.missed {
            if state(ui, Icon::Journey, why, tr("Try again, or with another song."), Some((tr("Try again"), Icon::Repeat))) {
                self.find_journey()
            }
            return;
        }
        if let Some(since) = self.v.journey.busy {
            let since = if since == 0. { time } else { since };
            self.v.journey.busy = Some(since);
            let a = row(ui, PICTURE);
            return self.journey_waits(ui, a, (time - since) as f32);
        }
        let Some(land) = self.v.journey.land.clone().filter(|_| !self.v.journey.songs.is_empty()) else { return };
        self.journey_tools(ui);
        ui.space(14.);
        let a = row(ui, PICTURE);
        let lit = self.v.journey.lit.take();
        self.journey_picture(ui, a, &land, lit);
        ui.space(12.);
        self.journey_songs(ui, &land, lit);
        ui.space(20.)
    }
    /// How long it is to be, and what can be done with it.
    fn journey_tools(&mut self, ui: &mut Ui) {
        let w = ui.available_width();
        let save = tr("Save as a playlist");
        let other = tr("Another path");
        let (play_w, save_w, other_w) = (button_width(ui, tr("Play"), 14., 51., 96.), button_width(ui, save, 14., 51., 96.), button_width(ui, other, 14., 51., 96.));
        let buttons = play_w + save_w + other_w + 16. + 44.;
        let beside = w >= buttons + 200.;
        let words = LENGTHS.map(|n| i18n::tn("{count} song", "{count} songs", n as u64));
        let bare = LENGTHS.map(|n| n.to_string());
        let long = if beside { (w - buttons - 24.).min(330.) } else { w.min(330.) };
        let widest = words.iter().map(|s| ui.ctx.measure(s, 13., Weight::Semibold).x).fold(0., f32::max);
        let labels = if long >= 3. * (widest + 20.) { words.each_ref().map(String::as_str) } else { bare.each_ref().map(String::as_str) };
        let a = row(ui, if beside { 36. } else { 82. });
        let b = sub(a, 0., 0., long, 36.);
        let mut n = self.v.journey.length.unwrap_or(USUAL);
        if ui.in_rect("journey-length", b, |ui| ui.add(Segmented::new(&mut n, &labels).width(long))).changed() {
            self.v.journey.length = Some(n);
            self.walk_again(HashSet::new())
        }
        let mut x = if beside { w - play_w - save_w - other_w - 16. } else { 0. };
        let y = if beside { 0. } else { 46. };
        if !self.v.journey.before.is_empty() {
            let at = if beside { x - 44. } else { (play_w + save_w + other_w + 22.).min(w - 36.) };
            if icon(ui, "journey-back", sub(a, at, y, 36., 36.), Icon::Undo, tr("Undo"), false) {
                let old = self.v.journey.before.pop().unwrap_or_default();
                self.v.journey.set(old)
            }
        }
        let tight = |w: f32, b: f32| if beside { w } else { w.min(b) };
        let room = (w - 44. - 16.) / 3.;
        let (play_w, save_w, other_w) = (tight(play_w, room), tight(save_w, room * 1.3), tight(other_w, room));
        let on = self.in_journey() && self.audio.is_on();
        if pill(ui, "journey-play", sub(a, x, y, play_w, 36.), if on { tr("Pause") } else { tr("Play") }, Some(if on { Icon::Pause } else { Icon::Play }), true) {
            if self.in_journey() { self.toggle() } else { self.play_journey(0) }
        }
        x += play_w + 8.;
        let b = sub(a, x, y, save_w, 36.);
        if pill(ui, "journey-save", b, save, Some(Icon::Plus), false) {
            let name = self.journey_name();
            self.v.create_add_track = Some(self.v.journey.songs.to_vec().into());
            ui.ctx.set_focus(None);
            self.popup_from(ui.ctx, Menu::Edit { uri: String::new(), name, desc: String::new(), folder: false }, Some(b))
        }
        x += save_w + 8.;
        if pill(ui, "journey-other", sub(a, x, y, other_w, 36.), other, Some(Icon::Repeat), false) {
            let j = &mut self.v.journey;
            j.refused.extend(&j.way);
            // Once hardly any are left it begins anew with all of them.
            if j.land.as_ref().is_some_and(|l| l.between.len() < j.refused.len() + j.length()) {
                j.refused = j.way.iter().copied().step_by(2).collect()
            }
            let not = j.refused.clone();
            self.walk_again(not)
        }
        let (has, wanted) = (self.v.journey.way.len(), self.v.journey.length());
        if has < wanted {
            ui.space(10.);
            para(ui, &i18n::tn("Only {count} song fits between them.", "Only {count} songs fit between them.", has as u64))
        }
    }
    /// The two ends reach for each other while the songs between them are looked for.
    fn journey_waits(&mut self, ui: &mut Ui, a: Rect, t: f32) {
        let mid = a.center().y - 16.;
        let ends = self.v.journey.ends.clone();
        let (left, right) = (a.left() + 30., a.right() - 30.);
        let still = ui.ctx.theme.reduce_motion;
        let seen = if still { 1. } else { smoothstep(0., 0.35, t) };
        const DOTS: usize = 21;
        let mut p = ui.painter();
        for n in 1..DOTS {
            let x = n as f32 / DOTS as f32;
            let far = x.min(1. - x) * 2.;
            // Waves that go from both ends to the middle.
            let wave = if still { 0.5 } else { 0.5 + 0.5 * ((far * 2.2 - t * 0.9) * std::f32::consts::TAU).cos() };
            let flat = css::spotify();
            let y = if flat || still { 0. } else { (x * 7. + t * 1.4).sin() * 7. * far };
            let r = if flat { 2.5 } else { 2. + 2.2 * wave };
            let c = vec2(lerp(left + 30., right - 30., x), mid + y);
            p.fill(Rect::from_center_size(c, Vec2::splat(r * 2.)), Corner::Capsule, accent_color().fade(seen * (0.18 + 0.72 * wave)))
        }
        drop(p);
        for (t, x) in ends.iter().zip([left, right]) {
            if let Some(t) = t {
                self.cover(ui, Rect::from_center_size(vec2(x, mid), Vec2::splat(56.)), &t.art, false, Icon::Music)
            }
        }
        let told = self.v.journey.told;
        let shown = ui.ctx.animate(ui.make_id("journey-told"), told as f32, Tuning::new(0.5, 1.)).round().max(0.) as u64;
        let line = if told == 0 { tr("Looking for songs that lie between them…").to_owned() } else { i18n::tn("{count} song found so far", "{count} songs found so far", shown) };
        center(ui, sub(a, 0., mid - a.top() + 52., a.width(), 20.), &line, 13.5, Weight::Medium, muted_color());
        ui.ctx.request_repaint_after(Duration::from_millis(if still { 200 } else { 16 }))
    }
    /// Every song at the height of its tempo, with a line from the first to the last. What was heard of it is lit.
    fn journey_picture(&mut self, ui: &mut Ui, a: Rect, land: &Land, lit: Option<usize>) {
        let (songs, time) = (self.v.journey.songs.clone(), ui.ctx.time);
        let len = songs.len();
        surface(ui, a, corner(), 0.);
        let known: Vec<Option<f32>> = (0..len).map(|n| self.v.journey.stop(land, n).tempo.as_ref().map(|t| t.bpm)).collect();
        let speeds = tempos(&known);
        let (low, high) = speeds.iter().flatten().fold((f32::MAX, f32::MIN), |(l, h), b| (l.min(*b), h.max(*b)));
        let each = (a.width() - 76.) / (len - 1).max(1) as f32;
        let side = (each * 0.84).min(46.);
        let covers = side >= 22.;
        let (top, bottom) = (a.top() + 46., a.bottom() - 46.);
        let id = ui.make_id("journey-stop");
        // Where the stops are. They glide there from where they were in the path before.
        let mut xs = Vec::with_capacity(len);
        let mut ys = Vec::with_capacity(len);
        for n in 0..len {
            let part = speeds.as_ref().map_or(0.5, |s| if high - low < 4. { 0.5 } else { (s[n] - low) / (high - low) });
            let x = a.left() + 38. + each * n as f32;
            xs.push(a.left() + ui.ctx.animate(id.with((n, 0)), x - a.left(), motion()));
            ys.push(a.top() + ui.ctx.animate(id.with((n, 1)), lerp(bottom, top, part) - a.top(), motion()))
        }
        let born = self.v.journey.born;
        let long = match css::skin() {
            Skin::Glass => 1.3,
            Skin::Spotify => 0.5,
            Skin::Apple => 1.1,
        };
        let t = if ui.ctx.theme.reduce_motion { 1. } else { ((time - born) as f32 / long).clamp(0., 1.) };
        if t < 1. {
            ui.ctx.request_repaint()
        }
        // The line runs ahead of the songs that come up on it.
        let grown = smoothstep(0., 1., t) * (len as f32 + 1.);
        let here = self.in_journey().then(|| songs.iter().position(|t| self.current(&t.uri))).flatten();
        let heard = here.map(|n| n as f32 + (self.audio.position_ms as f32 / self.audio.duration_ms.max(1) as f32).clamp(0., 1.));
        if here.is_some() && self.audio.is_playing() {
            ui.ctx.request_repaint_after(Duration::from_millis(500))
        }
        let ends = [songs.first(), songs.last()].map(|t| t.and_then(|t| self.art.palette(&t.art)).map_or(accent_color(), |p| visual::lit(p)[0]));
        let white = always_white(ui.ctx);
        let ends = ends.map(|c| c.lerp(white, 0.12));
        const PARTS: usize = 7;
        let last = ((len - 1) * PARTS).max(1);
        let point = |n: usize| {
            let at = n as f32 / PARTS as f32;
            let i = (at as usize).min(len.saturating_sub(2));
            vec2(lerp(xs[i], xs[i + 1], at - i as f32), through(&ys, at))
        };
        let mut p = ui.painter();
        for n in 0..last {
            let at = (n + 1) as f32 / PARTS as f32;
            let whole = (grown - at).clamp(0., 1.);
            if whole <= 0. {
                break;
            }
            let lit = heard.is_none_or(|h| at <= h);
            let c = ends[0].lerp(ends[1], n as f32 / last as f32);
            p.line(point(n), point(n + 1), if lit { 3. } else { 2. }, c.fade(if lit { 1. } else { 0.38 } * whole))
        }
        if let Some(h) = heard {
            let n = ((h * PARTS as f32) as usize).min(last - 1);
            let c = point(n).lerp(point(n + 1), h * PARTS as f32 - n as f32);
            p.fill(Rect::from_center_size(c, Vec2::splat(11.)), Corner::Capsule, white)
        }
        drop(p);
        if speeds.is_some() {
            let faint = muted_color().fade(0.8 * t);
            text(ui, sub(a, 14., 8., 90., 16.), &format!("{high:.0} BPM"), 11., Weight::Medium, faint);
            if high - low >= 4. {
                text(ui, sub(a, 14., a.height() - 24., 90., 16.), &format!("{low:.0} BPM"), 11., Weight::Medium, faint)
            }
        }
        let opacity = ui.opacity;
        for n in 0..len {
            let track = &songs[n];
            let area = rect(xs[n] - each * 0.5, a.top() + 1., each, a.height() - 2.);
            let (r, h) = hit(ui, ("journey-stop", n), area, &format!("{}. {}, {}", n + 1, track.title, track.artist_names));
            self.v.right_targets.push((area, Menu::track(track.clone(), None)));
            if r.hovered || r.focused {
                self.v.journey.lit = Some(n);
                let tempo = self.v.journey.stop(land, n).tempo.as_ref().map_or(String::new(), |t| format!("\n{:.0} BPM{}{}", t.bpm, if t.key.is_empty() { "" } else { " · " }, t.key));
                tooltip(ui.ctx, r.id, Rect::from_center_size(vec2(xs[n], ys[n]), Vec2::splat(side.max(16.) * 1.3)), &format!("{}\n{}{tempo}", track.title, track.artist_names))
            }
            let up = ui.ctx.animate_bool(r.id.with("lit"), lit == Some(n) || here == Some(n), Tuning::SNAP).max(h);
            let come = (grown - n as f32).clamp(0., 1.);
            let scale = match css::skin() {
                // A little too large at first, like a drop that lands.
                Skin::Glass => come * (1. + 1.4 * (1. - come) * come),
                Skin::Spotify => 1.,
                Skin::Apple => 0.7 + 0.3 * smoothstep(0., 1., come),
            };
            ui.opacity = opacity * smoothstep(0., 0.6, come);
            if ui.opacity > 0.004 {
                let end = n == 0 || n + 1 == len;
                let side = if covers { side } else if end { 22. } else { 9. };
                let b = Rect::from_center_size(vec2(xs[n], ys[n]), Vec2::splat(side * scale * (1. + up * if covers { 0.16 } else { 0.6 })));
                if covers || end {
                    ui.painter().shadow(b, cover_radius(side), 10., Color::black(0.35));
                    self.cover(ui, b, &track.art, false, Icon::Music)
                } else {
                    let c = ends[0].lerp(ends[1], n as f32 / (len - 1) as f32);
                    ui.painter().fill(b, Corner::Capsule, c.lerp(white, 0.35 + 0.65 * up))
                }
            }
            ui.opacity = opacity;
            if r.secondary_clicked {
                self.popup(ui.ctx, Menu::track(track.clone(), None))
            } else if r.clicked() {
                self.play_journey(n)
            }
        }
    }
    fn journey_songs(&mut self, ui: &mut Ui, land: &Land, lit: Option<usize>) {
        let (songs, time) = (self.v.journey.songs.clone(), ui.ctx.time);
        let len = songs.len();
        let name = self.journey_name();
        let list = library::Rows { name: &name, uri: "", tracks: &songs, order: None, own: None, added_by: None, limit: len, art: true };
        let mut other = None;
        for n in 0..len {
            let t = &songs[n];
            let b = row(ui, ROW);
            if b.bottom() < ui.ctx.screen.top() - 200. || b.top() > ui.ctx.screen.bottom() + 200. {
                continue;
            }
            let stop = self.v.journey.stop(land, n);
            let inner = n.checked_sub(1).and_then(|i| self.v.journey.way.get(i)).copied();
            let came = inner.and_then(|i| self.v.journey.fresh.get(&i)).map_or(1., |at| ((time - at) as f32 / 0.35).clamp(0., 1.));
            if came < 1. {
                ui.ctx.request_repaint()
            }
            let opacity = ui.opacity;
            ui.opacity *= if ui.ctx.theme.reduce_motion { 1. } else { smoothstep(0., 1., came) };
            self.v.right_targets.push((b, Menu::track(t.clone(), None)));
            let (r, _) = hit(ui, ("journey-song", n), b, &format!("{}, {}", t.title, t.artist_names));
            let carried = self.carry_song(ui, &r, &list, n, 42.);
            let inside = ui.ctx.dragged_id().is_none() && (r.hovered || self.over(ui, b));
            if inside || r.focused {
                self.v.journey.lit = Some(n)
            }
            let h = ui.ctx.animate_bool(r.id.with("inside"), inside || lit == Some(n), Tuning::SNAP).clamp(0., 1.);
            ui.painter().fill(b.shrink2(vec2(0., 1.)), corner().min(14.), Color::white(0.075 * h));
            let on = self.current(&t.uri);
            let index = sub(b, 0., 0., 42., ROW);
            center(ui, index, &(n + 1).to_string(), 13.5, Weight::Semibold, muted_color().fade(1. - h));
            if h > 0.01 {
                ui.painter().icon(index.center(), 15., if on && self.audio.is_on() { Icon::Pause } else { Icon::Play }, WHITE.fade(h))
            }
            self.cover(ui, sub(b, 44., 8., 40., 40.), &t.art, false, Icon::Music);
            // From the right: another song in its place, key, tempo, and what it has in common with the one before.
            let mut end = b.width() - 12.;
            if let Some(i) = inner {
                end -= 34.;
                let whole = ui.opacity;
                let c = sub(b, end, 11., 34., 34.);
                let seen = h.max(ui.ctx.shows_focus(ui.make_id(("journey-swap", n))) as u8 as f32);
                ui.opacity *= 0.35 + 0.65 * seen;
                if icon(ui, ("journey-swap", n), c, Icon::Repeat, tr("Another song here"), false) {
                    other = Some((n - 1, i))
                }
                ui.opacity = whole
            } else {
                end -= 34.
            }
            if let Some(tempo) = &stop.tempo {
                if !tempo.key.is_empty() {
                    mixer::key_chip(ui, sub(b, end - 40., 0., 34., ROW), tempo)
                }
                right(ui, sub(b, end - 116., 0., 68., ROW), &format!("{:.0} BPM", tempo.bpm), 12.5, Weight::Medium, muted_color());
                end -= 120.
            }
            if b.width() >= 620. {
                let bond = n.checked_sub(1).and_then(|p| land.bond(self.v.journey.stop(land, p), stop));
                if let Some(tag) = bond {
                    let w = (b.width() * 0.2).min(150.);
                    right(ui, sub(b, end - w - 8., 0., w, ROW), tag, 12.5, Weight::Regular, faint_color().lerp(muted_color(), 0.6));
                    end -= w + 16.
                }
            }
            let room = end - 96. - 10.;
            text(ui, sub(b, 96., 8., room, 21.), item_title(&t.uri, &t.title), 14.5, Weight::Semibold, if on { accent_color() } else { WHITE });
            let on_artist = self.artist_line(ui, r.id.with("by"), sub(b, 96., 29., room, 18.), t, 12.5);
            if r.secondary_clicked && !on_artist {
                self.popup(ui.ctx, Menu::track(t.clone(), None))
            } else if r.clicked() && !carried {
                self.play_journey(n)
            }
            ui.opacity = opacity
        }
        if let Some((at, old)) = other {
            let j = &mut self.v.journey;
            j.refused.insert(old);
            let mut new = land.instead(&j.way, at, &j.refused);
            if new.is_none() {
                // All of them were there once, so they come again.
                j.refused = HashSet::from([old]);
                new = land.instead(&j.way, at, &j.refused)
            }
            if let Some(new) = new {
                j.before.push(j.way.clone());
                j.fresh.insert(new, time);
                let mut way = j.way.clone();
                way[at] = new;
                j.set(way);
                ui.ctx.request_repaint()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_goes_through_the_songs_and_not_beyond() {
        let ys = [10., 40., 38., 90., 90., 20.];
        for (n, y) in ys.iter().enumerate() {
            assert!((through(&ys, n as f32) - y).abs() < 1e-3)
        }
        for n in 0..500 {
            let x = n as f32 / 100.;
            let i = (x as usize).min(4);
            let (low, high) = (ys[i].min(ys[i + 1]), ys[i].max(ys[i + 1]));
            let y = through(&ys, x);
            assert!(y >= low - 0.01 && y <= high + 0.01, "{y} at {x} is not between {low} and {high}")
        }
        assert_eq!(through(&[5., 5.], 0.5), 5.);
    }
    #[test]
    fn an_unknown_tempo_lies_between_its_neighbors() {
        assert_eq!(tempos(&[None, Some(100.), None, None, Some(130.), None]).unwrap(), [100., 100., 110., 120., 130., 130.]);
        assert_eq!(tempos(&[None, None]), None);
    }
}
