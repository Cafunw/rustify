//! The map of a song: who made it, and which songs it comes from and has led to. The people are those of its credits.
//! The songs come from MusicBrainz, which is only asked when the listener wants that.
use super::*;
use menus::Menu;
use rust_glass::geometry::{lerp, smoothstep};
use rustify_core::catalog::{load_search_page, SearchGroup};
use rustify_core::musicbrainz::{self, Relative, Tie};
use sheet::comes;

pub const WIDE: f32 = 1040.;
/// Lines of a card before it is opened in full.
const FEW: usize = 5;
const HEAD: f32 = 42.;
const FOOT: f32 = 36.;
const GAP: f32 = 14.;
/// The room for the song in the middle, and its cover.
const MIDDLE: f32 = 260.;
const COVER: f32 = 148.;

/// What was found for a song before, and where a person can read on.
pub type Known = (Vec<Relative>, Option<String>);
pub enum News {
    /// Everything that is known so far of the relatives of this song.
    Songs(String, Vec<Relative>),
    /// That was all, and the address of the page about it. No answer is an error.
    Done(String, Result<Option<String>, ()>),
    /// One of them on Spotify, by its title and its artist.
    Found(String, (String, String), Option<Track>),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// Nobody has asked for it.
    Not,
    Runs,
    Done,
    Failed,
}
struct Kin {
    song: Relative,
    /// What it is on Spotify. Nothing until that was looked for.
    found: Option<Option<Track>>,
}
pub struct Map {
    track: Track,
    came: f64,
    credits: Option<TrackCredits>,
    state: State,
    songs: Vec<Kin>,
    page: Option<String>,
    /// When the first song of each kind came, and the cards that are open in full.
    since: HashMap<Tie, f64>,
    open: HashSet<u64>,
    asked: HashSet<(String, String)>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}
impl Drop for Map {
    fn drop(&mut self) {
        self.tasks.iter().for_each(|t| t.abort())
    }
}
/// Who made a song in one way.
struct People<'a> {
    name: &'a str,
    all: Vec<(&'a str, String, Option<&'a str>)>,
}
enum What<'a> {
    People(People<'a>),
    /// What MusicBrainz is for, or what it is doing.
    Ask,
    Songs(Tie, Vec<&'a Kin>),
}
fn title(tie: Tie) -> &'static str {
    match tie {
        Tie::Samples => tr("Samples|songs"),
        Tie::Original => tr("Original"),
        Tie::BasedOn => tr("Based on"),
        Tie::SampledBy => tr("Sampled by"),
        Tie::Covers => tr("Covers|songs"),
        Tie::Remixes => tr("Remixes"),
        Tie::Later => tr("Made from it"),
    }
}
fn letters(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}
/// Whether that is the song with this title. The line with the artists may name guests who are somewhere else on Spotify.
fn fits(t: &Track, title: &str, artist: &str) -> bool {
    let by = letters(artist);
    let near = |a: &ArtistRef| Some(letters(&a.name)).is_some_and(|a| !a.is_empty() && by.contains(&a));
    t.is_playable() && clean::plain(&t.title) == clean::plain(title) && t.artists.iter().any(near)
}

impl Jobs {
    /// Asks MusicBrainz for the relatives of a song. It only gets the number of the recording, which Spotify knows.
    fn relatives(&self, uri: String) -> tokio::task::JoinHandle<()> {
        let j = self.clone();
        tokio::spawn(async move {
            let tell = |all| {
                j.send(Event::Origins(News::Songs(uri.clone(), all)));
                tray::wake()
            };
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                let Some(all) = lab::fixture::relatives(&uri) else {
                    tokio::time::sleep(lab::fixture::LATENCY).await;
                    return j.send(Event::Origins(News::Done(uri.clone(), Err(()))));
                };
                for n in [all.len() / 2, all.len()] {
                    tokio::time::sleep(lab::fixture::LATENCY * 3).await;
                    tell(all[..n].to_vec())
                }
                return j.send(Event::Origins(News::Done(uri.clone(), Ok((!all.is_empty()).then(|| "https://musicbrainz.org".into())))));
            }
            let sp = SpClient::new(j.api.clone());
            let song = tokio::time::timeout(Duration::from_secs(20), sp.songs(std::slice::from_ref(&uri))).await;
            let done = match song.ok().and_then(Result::ok).and_then(|mut all| all.remove(&uri)) {
                Some(song) => musicbrainz::origins(&j.api, &song.isrc, tell).await.map_err(|_| ()),
                None => Err(()),
            };
            j.send(Event::Origins(News::Done(uri.clone(), done)));
            tray::wake()
        })
    }
    /// Looks for these songs on Spotify, one after the other.
    fn kin(&self, uri: String, songs: Vec<(String, String)>) -> tokio::task::JoinHandle<()> {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            for (title, artist) in songs {
                // Without a name there is no telling which of the songs with this title it is.
                if artist.is_empty() {
                    j.send(Event::Origins(News::Found(uri.clone(), (title, artist), None)));
                    continue;
                }
                #[cfg(feature = "lab")]
                let there = lab::fixture::active().then(lab::fixture::all_tracks);
                #[cfg(not(feature = "lab"))]
                let there: Option<Vec<Track>> = None;
                let there = match there {
                    Some(there) => Some(there),
                    None => {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        let words = format!("{title} {artist}");
                        tokio::time::timeout(Duration::from_secs(15), load_search_page(&pf, words.trim(), SearchGroup::Tracks, 0)).await.ok().and_then(Result::ok).map(|d| d.tracks)
                    }
                };
                let one = there.unwrap_or_default().into_iter().find(|t| fits(t, &title, &artist));
                j.send(Event::Origins(News::Found(uri.clone(), (title, artist), one)));
                tray::wake()
            }
        })
    }
}
impl Map {
    pub fn head(&self) -> (String, String, f32) {
        (tr("Song map").into(), tr("Who made it, and the songs around it").into(), 720.)
    }
    /// Takes what is known now. Songs that were found on Spotify stay that.
    fn take(&mut self, all: Vec<Relative>, now: f64) {
        let mut old: HashMap<(Tie, String, String), Option<Option<Track>>> = self.songs.drain(..).map(|k| ((k.song.tie, k.song.title, k.song.artist), k.found)).collect();
        for song in all {
            self.since.entry(song.tie).or_insert(now);
            let found = old.remove(&(song.tie, song.title.clone(), song.artist.clone())).flatten();
            self.songs.push(Kin { song, found })
        }
    }
    /// The songs that are seen and that nobody has looked for yet.
    fn wanted(&mut self) -> Vec<(String, String)> {
        let mut seen: HashMap<Tie, usize> = HashMap::new();
        let mut out = Vec::new();
        for k in &self.songs {
            let n = seen.entry(k.song.tie).or_default();
            *n += 1;
            if *n <= FEW || self.open.contains(&number(k.song.tie)) {
                let key = (k.song.title.clone(), k.song.artist.clone());
                if k.found.is_none() && self.asked.insert(key.clone()) {
                    out.push(key)
                }
            }
        }
        out
    }
}
/// What the card of a kind of songs is known by. Those of the people have the numbers from 100 on.
fn number(tie: Tie) -> u64 {
    tie as u64
}

impl Desk {
    pub fn open_origins(&mut self, ctx: &mut Context, from: &credits::Modal) {
        let track = from.track.clone();
        if from.data.is_none() {
            self.jobs.credits(track.uri.clone())
        }
        let mut m = Map {
            came: ctx.time,
            credits: from.data.clone(),
            state: State::Not,
            songs: Vec::new(),
            page: None,
            since: HashMap::new(),
            open: HashSet::new(),
            asked: HashSet::new(),
            tasks: Vec::new(),
            track,
        };
        if let Some((songs, page)) = self.v.origins.get(&m.track.uri).cloned() {
            m.take(songs, ctx.time);
            (m.state, m.page) = (State::Done, page);
            self.look_for_kin(&mut m)
        }
        self.open_sheet(ctx, sheet::What::Origins(Box::new(m)))
    }
    fn look_for_kin(&mut self, m: &mut Map) {
        let songs = m.wanted();
        if !songs.is_empty() {
            m.tasks.push(self.jobs.kin(m.track.uri.clone(), songs))
        }
    }
    pub fn origins_news(&mut self, ctx: &mut Context, news: News) {
        let uri = match &news {
            News::Songs(uri, _) | News::Done(uri, _) | News::Found(uri, ..) => uri.clone(),
        };
        let Some(mut s) = self.v.sheet.take() else { return };
        if let sheet::What::Origins(m) = &mut s.what {
            if m.track.uri == uri {
                match news {
                    News::Songs(_, all) => {
                        m.take(all, ctx.time);
                        self.look_for_kin(m)
                    }
                    News::Done(_, Ok(page)) => {
                        (m.state, m.page) = (State::Done, page.clone());
                        if self.v.origins.len() > 32 {
                            self.v.origins.clear()
                        }
                        let songs = m.songs.iter().map(|k| k.song.clone()).collect();
                        self.v.origins.insert(uri, (songs, page));
                    }
                    News::Done(_, Err(())) => m.state = State::Failed,
                    News::Found(_, key, one) => {
                        for k in m.songs.iter_mut().filter(|k| k.song.title == key.0 && k.song.artist == key.1) {
                            k.found = Some(one.clone())
                        }
                    }
                }
                ctx.request_repaint()
            }
        }
        self.v.sheet = Some(s)
    }
    /// Gives the credits to the map that was opened before they were there.
    pub fn origins_credits(&mut self, uri: &str, data: &TrackCredits) {
        if let Some(sheet::What::Origins(m)) = self.v.sheet.as_mut().map(|s| &mut s.what) {
            if m.track.uri == uri {
                m.credits.get_or_insert_with(|| data.clone());
            }
        }
    }
    /// The song in the middle with its people on one side and its relatives on the other, or all of it below each
    /// other where that has no room. Returns whether it is left.
    pub fn origins(&mut self, ui: &mut Ui, m: &mut Map) -> bool {
        let mut leaves = false;
        let tall = ui.available_height();
        ScrollArea::new().id("origins").height(tall).fade(8., 18.).show(ui, |ui| {
            ui.spacing = 0.;
            let w = ui.available_width();
            let wide = w >= 760.;
            let credits = m.credits.take();
            let people: Vec<What> = credits.iter().flat_map(|c| &c.groups).filter(|g| !g.people.is_empty()).map(|g| What::People(People { name: &g.name, all: credits::by_name(&g.people) })).collect();
            let mut songs: Vec<What> = Vec::new();
            let kin = std::mem::take(&mut m.songs);
            for k in &kin {
                match songs.last_mut() {
                    Some(What::Songs(tie, all)) if *tie == k.song.tie => all.push(k),
                    _ => songs.push(What::Songs(k.song.tie, vec![k])),
                }
            }
            if m.state != State::Done || songs.is_empty() {
                songs.push(What::Ask)
            }
            let column = if wide { ((w - MIDDLE) * 0.5).floor() } else { w };
            let [left, right] = [&people, &songs].map(|all| all.iter().enumerate().map(|(n, c)| self.card_tall(ui, m, c, n, column)).collect::<Vec<f32>>());
            let sum = |all: &[f32]| all.iter().map(|h| h + GAP).sum::<f32>() - if all.is_empty() { 0. } else { GAP };
            let still = ui.ctx.theme.reduce_motion;
            if wide {
                let whole = sum(&left).max(sum(&right)).max(tall - 26.);
                let a = row(ui, whole + 12.);
                // The song stays in the middle of what is seen.
                let seen = a.intersect(ui.clip);
                let half = COVER * 0.5 + 40.;
                let y = seen.center().y.clamp(a.top() + half, (a.bottom() - half).max(a.top() + half));
                let cover = Rect::from_center_size(vec2(a.center().x, y - 22.), Vec2::splat(COVER));
                let mut places = Vec::new();
                for (side, all, tops) in [(false, &people, &left), (true, &songs, &right)] {
                    let mut top = a.top() + ((whole.min(tall - 26.) - sum(tops)) * 0.5).max(0.);
                    if let [one] = tops[..] {
                        // One alone hangs on a straight line, as a small step in it looks like a mistake.
                        top = (cover.center().y - HEAD * 0.5).clamp(a.top(), (a.top() + whole - one).max(a.top()))
                    }
                    for (n, (c, h)) in all.iter().zip(tops).enumerate() {
                        let t = self.card_comes(ui, m, c, n);
                        let x = if side { a.right() - column } else { a.left() };
                        let away = if still { 0. } else { (1. - t) * if side { -46. } else { 46. } };
                        places.push((side, n, rect(x + away, top, column, *h), t));
                        top += h + GAP
                    }
                }
                for side in [false, true] {
                    let from = vec2(if side { cover.right() + 6. } else { cover.left() - 6. }, cover.center().y);
                    let to = places.iter().filter(|p| p.0 == side).map(|(_, _, b, t)| (vec2(if side { b.left() } else { b.right() }, b.top() + HEAD * 0.5), t.clamp(0., 1.)));
                    ties(ui, from, to.collect())
                }
                self.map_middle(ui, m, cover, true);
                for (side, n, b, t) in places {
                    let c = if side { &songs[n] } else { &people[n] };
                    leaves |= self.map_card(ui, m, c, n, b, t)
                }
            } else {
                let a = row(ui, 92.);
                self.map_middle(ui, m, sub(a, 0., 4., 76., 76.), false);
                for (all, tops) in [(&people, &left), (&songs, &right)] {
                    for (n, (c, h)) in all.iter().zip(tops).enumerate() {
                        let t = self.card_comes(ui, m, c, n);
                        let a = row(ui, h + GAP);
                        let up = if still { 0. } else { (1. - t) * 24. };
                        leaves |= self.map_card(ui, m, c, n, rect(a.left(), a.top() + up, w, *h), t)
                    }
                }
            }
            if m.state == State::Done && !kin.is_empty() {
                let label = tr("More on MusicBrainz");
                let a = row(ui, 44.);
                let size = ui.ctx.measure(label, 13., Weight::Semibold).x + 28.;
                if let Some(page) = m.page.as_ref().filter(|_| chip(ui, "musicbrainz", sub(a, w - size, 8., size, 30.), label, 13., false)) {
                    ui.ctx.host_commands.push(HostCommand::OpenUrl(page.clone()))
                }
            }
            drop((people, songs));
            (m.songs, m.credits) = (kin, credits);
            self.look_for_kin(m)
        });
        leaves
    }
    fn card_key(c: &What, n: usize) -> u64 {
        match c {
            What::People(_) => 100 + n as u64,
            What::Ask => 99,
            What::Songs(tie, _) => number(*tie),
        }
    }
    fn card_comes(&self, ui: &mut Ui, m: &Map, c: &What, n: usize) -> f32 {
        let since = match c {
            What::Songs(tie, _) => m.since.get(tie).copied().unwrap_or(m.came),
            _ => m.came + 0.12,
        };
        let now = ui.ctx.time;
        comes(ui, now - since, if matches!(c, What::Songs(..)) { 0 } else { n * 2 })
    }
    /// How tall a card is now. One that is opened grows.
    fn card_tall(&self, ui: &mut Ui, m: &Map, c: &What, n: usize, w: f32) -> f32 {
        let key = Self::card_key(c, n);
        let lines = |all: usize, each: f32| {
            let shown = if m.open.contains(&key) { all } else { all.min(FEW) };
            HEAD + shown as f32 * each + if all > FEW { FOOT } else { 8. }
        };
        let to = match c {
            What::People(p) => lines(p.all.len(), 44.),
            What::Songs(_, all) => lines(all.len(), sheet::LINE),
            What::Ask => {
                let l = ui.layout_text(asks(m.state), &TextStyle::new(13.5).wrap(w - 36.));
                HEAD + l.size.y + if m.state == State::Done { 16. } else { 62. }
            }
        };
        let id = ui.make_id(("card-tall", &m.track.uri, key));
        ui.ctx.animate(id, to, stats::motion().0).max(0.)
    }
    fn map_middle(&mut self, ui: &mut Ui, m: &Map, a: Rect, below: bool) {
        let now = ui.ctx.time;
        let t = comes(ui, now - m.came, 0);
        let opacity = ui.opacity;
        ui.opacity *= t.clamp(0., 1.);
        let size = lerp(0.8, 1., t);
        let t = &m.track;
        self.cover(ui, a.scale_from_center(size, size), &t.art, false, Icon::Music);
        let (title, by) = (item_title(&t.uri, &t.title), label(&t.artist_names));
        if below {
            let l = clamp(ui, title, 16., Weight::Bold, MIDDLE - 40., 2);
            let y = a.bottom() + 12.;
            for (n, line) in [(l, WHITE)] {
                ui.painter().text(vec2(a.center().x - n.size.x * 0.5, y), &n, line);
                center(ui, rect(a.center().x - MIDDLE * 0.5 + 20., y + n.size.y + 2., MIDDLE - 40., 18.), by, 13., Weight::Regular, MUTED)
            }
        } else {
            let w = ui.available_width() - 92.;
            text(ui, rect(a.right() + 16., a.center().y - 23., w, 24.), title, 18., Weight::Bold, WHITE);
            text(ui, rect(a.right() + 16., a.center().y + 3., w, 20.), by, 14., Weight::Regular, MUTED)
        }
        ui.opacity = opacity
    }
    /// One card with its lines. Returns whether something in it led away from here.
    fn map_card(&mut self, ui: &mut Ui, m: &mut Map, c: &What, n: usize, a: Rect, t: f32) -> bool {
        let (clip, opacity, key) = (ui.clip, ui.opacity, Self::card_key(c, n));
        ui.opacity *= t.clamp(0., 1.);
        let mut leaves = false;
        stats::card(ui, a);
        ui.clip = clip.intersect(a);
        let name = match c {
            What::People(p) => p.name,
            What::Ask => tr("Related songs"),
            What::Songs(tie, _) => title(*tie),
        };
        let head = sub(a, 18., 12., a.width() - 36., 22.);
        mark_heading(ui, head, name);
        text_snug(ui, head, name, 14.5, Weight::Bold, accent_color());
        let all = match c {
            What::People(p) => p.all.len(),
            What::Songs(_, all) => all.len(),
            What::Ask => 0,
        };
        let open = m.open.contains(&key);
        // Lines that go stay until the card has closed over them.
        let each = if matches!(c, What::People(_)) { 44. } else { sheet::LINE };
        let room = ((a.height() - HEAD - if all > FEW { FOOT } else { 8. }) / each).ceil().max(0.) as usize;
        if all > FEW {
            ui.clip = ui.clip.intersect(sub(a, 0., 0., a.width(), a.height() - FOOT))
        }
        match c {
            What::People(p) => {
                for (i, (name, roles, uri)) in p.all.iter().enumerate().take(room.max(FEW)) {
                    let b = sub(a, 8., HEAD + i as f32 * each, a.width() - 16., each);
                    if !b.intersect(ui.clip).is_positive() {
                        continue;
                    }
                    if sheet::line(ui, ("person", key, i), b, name).0 {
                        leaves = true;
                        self.meet(ui.ctx, &m.track, name, *uri)
                    }
                    sheet::words(ui, b, 10., 10., name, roles, WHITE)
                }
            }
            What::Songs(_, all) => {
                for (i, k) in all.iter().enumerate().take(room.max(FEW)) {
                    let b = sub(a, 8., HEAD + i as f32 * each, a.width() - 16., each);
                    if b.intersect(ui.clip).is_positive() {
                        leaves |= self.kin_line(ui, k, all, (key, i), b)
                    }
                }
            }
            What::Ask => {
                let l = ui.layout_text(asks(m.state), &TextStyle::new(13.5).wrap(a.width() - 36.));
                ui.painter().text(a.min + vec2(18., HEAD), &l, MUTED);
                let y = HEAD + l.size.y + 12.;
                match m.state {
                    State::Runs => sized_spinner(ui, a.min + vec2(30., y + 17.), 0.9, 9.),
                    State::Not | State::Failed => {
                        let label = if m.state == State::Not { tr("Look for related songs") } else { tr("Retry") };
                        let w = button_width(ui, label, 14., 51., 96.).min(a.width() - 36.);
                        if pill(ui, "kin-ask", sub(a, 18., y, w, 36.), label, Some(Icon::Search), true) {
                            m.state = State::Runs;
                            m.tasks.push(self.jobs.relatives(m.track.uri.clone()));
                            ui.ctx.request_repaint()
                        }
                    }
                    State::Done => {}
                }
            }
        }
        if all > FEW {
            ui.clip = clip.intersect(a);
            let label = if open { tr("Show less").to_owned() } else { tf("Show all {count}", &[("count", &all.to_string())]) };
            let b = sub(a, 8., a.height() - FOOT, a.width() - 16., FOOT - 6.);
            let (r, h) = hit_line(ui, ("more", key), b, &format!("{name}: {label}"));
            text(ui, sub(b, 10., 0., b.width() - 20., b.height()), &label, 13., Weight::Semibold, MUTED.lerp(WHITE, h));
            if r.clicked() {
                if !m.open.remove(&key) {
                    m.open.insert(key);
                }
                ui.ctx.request_repaint()
            }
        }
        (ui.clip, ui.opacity) = (clip, opacity);
        leaves
    }
    /// Somebody who made a song: their page, or what a search for their name brings.
    fn meet(&mut self, ctx: &mut Context, t: &Track, name: &str, uri: Option<&str>) {
        self.v.expanded = false;
        match uri.filter(|u| credits::performs(t, u)) {
            Some(uri) => self.open(ctx, uri),
            None => self.go(Route::Search(name.to_owned())),
        }
    }
    /// A related song. Its cover plays it, and the rest of the line opens it.
    fn kin_line(&mut self, ui: &mut Ui, k: &Kin, around: &[&Kin], key: (u64, usize), b: Rect) -> bool {
        let s = &k.song;
        let found = k.found.as_ref().and_then(Option::as_ref);
        let detail: Vec<String> = [s.artist.clone(), s.year.map_or(String::new(), |y| y.to_string())].into_iter().filter(|x| !x.is_empty()).collect();
        let (r, h) = hit_line(ui, ("kin", key), b, &format!("{}, {}", s.title, detail.join(", ")));
        let down = press(ui, &r);
        ui.painter().fill(b.shrink(down * 1.5), if css::spotify() { 4. } else { 12. }, Color::white(0.075 * h));
        let art = sub(b, 8., (b.height() - 40.) * 0.5, 40., 40.);
        let id = ui.make_id(("kin-there", key, &s.title, &s.artist));
        // One that is not on Spotify steps back a little.
        let seen = ui.ctx.animate_bool(id, !matches!(k.found, Some(None)), Tuning::SMOOTH).clamp(0., 1.);
        let opacity = ui.opacity;
        ui.opacity *= lerp(0.55, 1., seen);
        self.cover(ui, art, found.map(|t| &t.art).unwrap_or(&ImageSet::default()), false, Icon::Music);
        sheet::words(ui, b, 60., 10., &s.title, &detail.join(" · "), found.filter(|t| self.current(&t.uri)).map_or(WHITE, |_| accent_color()));
        ui.opacity = opacity;
        if let Some(t) = found {
            let on = self.current(&t.uri) && self.audio.is_on();
            let (p, over) = hit(ui, ("kin-play", key), art, &tf("Play {name}", &[("name", &s.title)]));
            let lit = h.max(over);
            if lit > 0.01 {
                ui.painter().fill(art, if css::spotify() { 4. } else { 6. }, Color::black(0.5 * lit));
                ui.painter().icon(art.center(), 16. + 2. * over, if on { Icon::Pause } else { Icon::Play }, WHITE.fade(lit))
            }
            if p.clicked() {
                if self.current(&t.uri) {
                    self.toggle()
                } else {
                    // The other songs of the card come after it.
                    let there: Vec<Track> = around.iter().filter_map(|k| k.found.clone().flatten()).collect();
                    if let Some(n) = there.iter().position(|x| x.uri == t.uri) {
                        self.play_index(title(s.tie), "", &there, n, ui.ctx.time)
                    }
                }
                return false;
            }
        }
        if r.secondary_clicked {
            if let Some(t) = found {
                self.popup(ui.ctx, Menu::track(t.clone(), None))
            }
            return false;
        }
        if r.clicked() {
            self.v.expanded = false;
            self.go(found.map_or_else(|| Route::Search(format!("{} {}", s.title, s.artist).trim().to_owned()), |t| Route::item(&t.uri)));
            return true;
        }
        false
    }
}
fn asks(state: State) -> &'static str {
    match state {
        State::Not => tr("MusicBrainz, a free encyclopedia of music, knows samples, covers and remixes. It only gets the number of this recording."),
        State::Runs => tr("Asking MusicBrainz. This takes a few seconds."),
        State::Failed => tr("The related songs did not load."),
        State::Done => tr("MusicBrainz knows no songs that are related to this one."),
    }
}
/// The lines from the song to the cards on one side of it, like a tree: what two of them share is drawn once, as they let
/// the ground through. A line grows as its card comes.
fn ties(ui: &mut Ui, from: Vec2, mut to: Vec<(Vec2, f32)>) {
    use std::f32::consts::FRAC_PI_2;
    to.retain(|(_, t)| *t > 0.01);
    let Some(shown) = to.iter().map(|x| x.1).reduce(f32::max) else { return };
    let color = |t: f32| Color::white(0.26 * t);
    let way = (to[0].0.x - from.x).signum();
    let mid = (from.x + to[0].0.x) * 0.5;
    // The angle at which a quarter of a circle starts that lies on this side of its middle.
    let quarter = |x: f32, y: f32| match (x > 0., y > 0.) {
        (true, true) => 0.,
        (false, true) => FRAC_PI_2,
        (false, false) => 2. * FRAC_PI_2,
        (true, false) => 3. * FRAC_PI_2,
    };
    to.sort_by(|a, b| (a.0.y - from.y).abs().total_cmp(&(b.0.y - from.y).abs()));
    let mut p = ui.painter();
    let mut stem = 0f32;
    for down in [-1f32, 1.] {
        let mut start = None;
        for (at, t) in to.iter().filter(|x| (x.0.y >= from.y) == (down > 0.)) {
            let high = (at.y - from.y).abs();
            let first = *start.get_or_insert_with(|| {
                let r = (high * 0.5).min(18.);
                if r >= 1. {
                    p.arc(vec2(mid - r * way, from.y + r * down), r, 2., quarter(way, -down), FRAC_PI_2, color(shown), color(shown))
                }
                stem = stem.max(18. - r);
                r
            });
            let r = (high - first).min(18.);
            let end = vec2(mid + (at.x - mid) * smoothstep(0., 0.8, *t), at.y);
            if r < 1. {
                p.line(vec2(mid, at.y), end, 2., color(*t))
            } else {
                p.line(vec2(mid, from.y + first * down), vec2(mid, at.y - r * down), 2., color(*t));
                p.arc(vec2(mid + r * way, at.y - r * down), r, 2., quarter(-way, down), FRAC_PI_2, color(*t), color(*t));
                p.line(vec2(mid + r * way, at.y), vec2(if way > 0. { end.x.max(mid + r) } else { end.x.min(mid - r) }, at.y), 2., color(*t));
                // The next one goes on from here.
                start = Some(high - r)
            }
            p.fill(Rect::from_center_size(vec2(at.x, at.y), Vec2::splat(7. * t)), Corner::Capsule, accent_color().fade(*t))
        }
    }
    p.line(from, vec2(mid - (18. - stem) * way, from.y), 2., color(shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_related_song_is_found_under_the_name_it_has_on_spotify() {
        let song = |title: &str, by: &[&str]| Track {
            uri: "spotify:track:a".into(),
            title: title.into(),
            artists: by.iter().map(|n| ArtistRef { name: (*n).into(), uri: String::new() }).collect(),
            playable: true,
            ..Default::default()
        };
        assert!(fits(&song("Undertow - 2009 Remaster", &["Vera Lund"]), "Undertow", "Vera Lund"));
        assert!(fits(&song("Undertow (feat. Juno Vale)", &["VERA LUND", "Somebody"]), "Undertow", "Vera Lund feat. Juno Vale"));
        assert!(!fits(&song("Undertow - Live", &["Vera Lund"]), "Undertow", "Vera Lund"), "another recording");
        assert!(!fits(&song("Undertow", &["Teo Marsh"]), "Undertow", "Vera Lund"));
        assert!(!fits(&song("Undertow", &["Teo Marsh"]), "Undertow", ""), "nobody said who plays it");
        assert!(!fits(&Track { playable: false, ..song("Undertow", &["Vera Lund"]) }, "Undertow", "Vera Lund"));
    }
}
