//! A year or a month as a row of pictures that fill the window and go by on their own. Each of them can be kept as
//! a file, which another host without a window draws in the background.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::headless::Headless;
use rust_glass::FrameInfo;
use tally::{Fan, Moved, Recap};

/// How long each one stays.
const STAYS: f32 = 6.5;
/// The size they are made for, which is that of the file, and the pixels for each of its points.
const SIZE: Vec2 = vec2(540., 675.);
const SHARP: f32 = 2.;
/// How long ago one came that is there in full.
const LONG_AGO: f32 = 1000.;
/// Room for the lines above and the button below. In a low window the button is next to the lines.
const ABOVE: f32 = 64.;
const BELOW: f32 = 84.;
const LOW: f32 = 680.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Scene {
    Opens,
    Time,
    Song,
    Songs,
    Artists,
    Find,
    Hours,
    Albums,
    /// The most important of all, on one card.
    All,
}
/// One line of a list.
struct Line {
    title: String,
    detail: String,
    art: ImageSet,
    moved: Option<Moved>,
}
/// Everything that is needed to draw them, also far from the window.
pub struct Show {
    recap: Arc<Recap>,
    scenes: Vec<(Scene, [Color; 3])>,
    artists: Vec<Line>,
    find: Option<Line>,
    skin: Skin,
}
/// Three colors for the picture of a song, from a color of its cover.
fn shades(cover: Option<u32>, n: usize, accent: Color) -> [Color; 3] {
    let own = accent.to_hsv();
    let (h, s, _) = cover.map_or(own, |c| Color::hex(c).to_hsv());
    // A gray cover says nothing, so the accent color goes on a little around the wheel instead.
    let (h, s) = if s < 0.14 { (own.0 + 0.07 * n as f32, own.1.max(0.5)) } else { (h, s) };
    let s = s.clamp(0.55, 0.86);
    [Color::from_hsv(h, s, 0.86), Color::from_hsv(h + 0.10, s, 0.74), Color::from_hsv(h - 0.12, s, 0.80)]
}
fn artist_line(f: &Fan, art: ImageSet, moved: Option<Moved>) -> Line {
    Line { title: f.who.name.clone(), detail: i18n::format_duration_long(f.ms), art, moved }
}
impl Show {
    fn songs(&self) -> Vec<Line> {
        let moved = &self.recap.moved[0];
        let line = |(n, t): (usize, &Track)| Line {
            title: item_title(&t.uri, &t.title).to_owned(),
            detail: label(&t.artist_names).to_owned(),
            art: t.art.clone(),
            moved: moved.get(n).copied().flatten(),
        };
        self.recap.now.top.iter().take(5).enumerate().map(line).collect()
    }
    fn albums(&self) -> Vec<Line> {
        let moved = &self.recap.moved[2];
        let line = |(n, f): (usize, &Fan)| Line {
            title: f.who.name.clone(),
            detail: f.by.as_ref().map_or(String::new(), |b| b.name.clone()),
            art: f.art.clone(),
            moved: moved.get(n).copied().flatten(),
        };
        self.recap.now.records.iter().take(5).enumerate().map(line).collect()
    }
    /// What a screen reader says of one, which is also the name of its line above.
    fn says(&self, scene: Scene) -> String {
        let r = &self.recap;
        // The words are a line of their own on the picture. With a colon they go before a value in every language.
        let with = |s: &str, value: &str| format!("{s}: {value}");
        let first = |s: &str, all: Vec<Line>| all.first().map_or(s.to_owned(), |l| with(s, &l.title));
        match scene {
            Scene::Opens => with(tr("Your recap"), &recap::called(r.span)),
            Scene::Time => with(tr("You listened for"), &i18n::format_duration_long(r.now.ms)),
            Scene::Song => first(tr("Your top song"), self.songs()),
            Scene::Songs => tr("Your top songs").into(),
            Scene::Artists => tr("Your top artists").into(),
            Scene::Find => tr("New to you").into(),
            Scene::Hours => with(tr("Your hour"), &hour(r)),
            Scene::Albums => first(tr("Your top albums"), self.albums()),
            Scene::All => tr("Everything at a glance").into(),
        }
    }
}
/// The hour in which most was heard.
fn hour(r: &Recap) -> String {
    let n = (0..24).max_by_key(|h| (r.now.hours[*h], 24 - h)).unwrap_or(0);
    format!("{n:02}–{:02}", n + 1)
}
/// How much more or less was heard than in the span before.
fn compared(r: &Recap) -> Option<(bool, String)> {
    let was = r.before.as_ref()?.ms / 60_000;
    let part = ((r.now.ms / 60_000) as f64 / (was > 0).then_some(was)? as f64 - 1.) * 100.;
    let (part, time) = (part.round() as i64, recap::called(r.span.before()));
    let count = i18n::format_count(part.unsigned_abs());
    match part {
        0 => None,
        1.. => Some((true, tf("{part}% more than in {time}", &[("part", &count), ("time", &time)]))),
        _ => Some((false, tf("{part}% less than in {time}", &[("part", &count), ("time", &time)]))),
    }
}

/// The picture for a cover of a size in points, with its aspect.
type Covers<'a> = &'a mut dyn FnMut(&mut Context, &ImageSet, f32) -> Option<(ImageId, f32)>;
/// Where one of them is drawn. Its parts are placed in points of [`SIZE`].
struct Stage<'a> {
    ctx: &'a mut Context,
    layer: usize,
    whole: Rect,
    /// The column with the words, and how much larger than [`SIZE`] it is.
    a: Rect,
    k: f32,
    /// Seconds since it came, and since the first one, which moves what is behind it.
    age: f32,
    clock: f32,
    /// How much there is of it, and how much of the words and covers on it.
    alpha: f32,
    inner: f32,
    still: bool,
    skin: Skin,
    colors: [Color; 3],
    covers: Covers<'a>,
}
impl Stage<'_> {
    /// How far something is that begins to come after `at` seconds.
    fn come(&self, at: f32) -> f32 {
        let t = self.age - if self.still { 0. } else { at };
        if self.still || t > 1.4 {
            return if t >= 0. { 1. } else { 0. };
        }
        if t <= 0. {
            return 0.;
        }
        match self.skin {
            Skin::Glass => 1. - (-7. * t).exp() * ((8. * t).cos() + 0.875 * (8. * t).sin()),
            Skin::Spotify => 1. - (1. - (t / 0.26).min(1.)).powi(3),
            Skin::Apple => 1. - (1. - (t / 0.8).min(1.)).powi(4),
        }
    }
    fn at(&self, x: f32, y: f32) -> Vec2 {
        self.a.min + vec2(x, y) * self.k
    }
    fn place(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.at(x, y), vec2(w, h) * self.k)
    }
    fn painter(&mut self) -> rust_glass::paint::Painter<'_> {
        let mut p = self.ctx.painter(self.layer, self.whole);
        p.opacity = self.inner;
        p
    }
    /// A light one of its colors, for what stands out.
    fn bright(&self) -> Color {
        let (h, s, _) = self.colors[0].to_hsv();
        Color::from_hsv(h, s * 0.46, 1.)
    }
    /// The words as large as they fit into `room`, down to a bit more than half of `size`. What is still too long ends in dots.
    fn fit(&mut self, s: &str, size: f32, weight: Weight, room: f32) -> std::rc::Rc<rust_glass::text::TextLayout> {
        let (size, room) = (size * self.k, room * self.k);
        let wide = self.ctx.measure(s, size, weight).x;
        let size = if wide > room { (size * room / wide * 0.995).max(size * if size > 50. * self.k { 0.4 } else { 0.72 }) } else { size };
        let style = TextStyle::new(size).weight(weight);
        let mut l = self.ctx.layout_text(s, &style);
        let mut cut: Vec<char> = s.chars().collect();
        while l.size.x > room && cut.len() > 1 {
            // Close to the end at once, and then letter by letter.
            let keeps = (cut.len() as f32 * room / l.size.x) as usize;
            cut.truncate(keeps.clamp(1, cut.len() - 1));
            let short: String = cut.iter().collect::<String>().trim_end().to_owned() + "…";
            l = self.ctx.layout_text(&short, &style)
        }
        l
    }
    /// Words around `y`, with `side` of their width to the left of `x`. They come in from below. Returns their width.
    #[allow(clippy::too_many_arguments)]
    fn words(&mut self, (x, y): (f32, f32), side: f32, room: f32, s: &str, size: f32, weight: Weight, c: Color, at: f32) -> f32 {
        let t = self.come(at);
        let l = self.fit(s, size, weight, room);
        if t <= 0. || s.is_empty() {
            return l.size.x / self.k;
        }
        let rise = match self.skin {
            Skin::Glass => 34.,
            Skin::Spotify => 16.,
            Skin::Apple => 24.,
        };
        let p = self.at(x, y + rise * (1. - t)) - vec2(l.size.x * side, l.size.y * 0.5);
        self.painter().text(p, &l, c.fade(t.clamp(0., 1.)));
        l.size.x / self.k
    }
    fn title(&mut self, s: &str) {
        self.words((270., 62.), 0.5, 480., s, 30., Weight::Bold, WHITE, 0.05);
    }
    fn cover(&mut self, a: Rect, art: &ImageSet, round: bool, at: f32, turn: f32) {
        let t = self.come(at);
        let picture = (self.covers)(self.ctx, art, a.width());
        if t <= 0. {
            return;
        }
        let small = lerp(if self.skin == Skin::Spotify { 0.94 } else { 0.7 }, 1., t);
        let a = a.scale_from_center(small, small);
        let corner = if round { Corner::Capsule } else { Corner::Radius(a.width() * if self.skin == Skin::Spotify { 0.03 } else { 0.07 }) };
        let seen = t.clamp(0., 1.);
        let flat = self.skin == Skin::Spotify;
        let k = self.k;
        let mut p = self.painter();
        p.turned(turn * t, |p| {
            if !flat && a.width() > 90. * k {
                p.shadow(a.translate(vec2(0., 10. * k)), corner, 24. * k, Color::black(0.42 * seen))
            }
            match picture {
                Some((id, aspect)) => {
                    let part = if aspect > 1. { rect((1. - 1. / aspect) * 0.5, 0., 1. / aspect, 1.) } else { rect(0., (1. - aspect) * 0.5, 1., aspect) };
                    p.image(a, corner, id, part, Color::white(seen))
                }
                None => {
                    p.fill(a, corner, Color::white(0.12 * seen));
                    p.icon(a.center(), a.width() * 0.34, if round { Icon::User } else { Icon::Music }, Color::white(0.6 * seen))
                }
            }
        })
    }
    /// What is behind the words, in the manner of each version.
    fn ground(&mut self, n: usize) {
        let (a, colors, t) = (self.whole, self.colors, self.clock);
        let (h, s, _) = colors[0].to_hsv();
        let age = self.come(0.);
        let round = a.width().max(a.height());
        let mid = a.center();
        let skin = self.skin;
        let opacity = self.alpha;
        let mut p = self.painter();
        p.opacity = opacity;
        match skin {
            // Lights of these colors go slowly around each other.
            Skin::Glass => {
                p.fill(a, 0., Color::from_hsv(h, s * 0.8, 0.09));
                for (i, c) in colors.into_iter().enumerate() {
                    let turn = t * [0.21, -0.17, 0.13][i] + i as f32 * 2.1 + n as f32 * 1.3;
                    let far = vec2(a.width() * 0.34 * turn.cos(), a.height() * 0.36 * (turn * 1.17).sin());
                    let size = round * [0.50, 0.42, 0.46][i];
                    p.shadow(Rect::from_center_size(mid + far, Vec2::splat(size)), Corner::Capsule, size * 0.42, c.fade(0.50))
                }
                p.fill(a, 0., Color::black(0.22))
            }
            // Flat and still, with large rings around a corner.
            Skin::Spotify => {
                p.fill(a, 0., Color::from_hsv(h, s, 0.24));
                let corner = [vec2(a.left(), a.bottom()), a.max, a.min, vec2(a.right(), a.top())][n % 4];
                for i in (0..4).rev() {
                    let size = round * (0.34 + 0.26 * i as f32) * (0.6 + 0.4 * age);
                    let c = Color::from_hsv(h + 0.035 * i as f32, s, 0.46 - 0.05 * i as f32);
                    p.fill(Rect::from_center_size(corner, Vec2::splat(size)), Corner::Capsule, c)
                }
            }
            // One color that turns into the dark, with a light that wanders along the edge.
            Skin::Apple => {
                p.gradient(a.expand(1.), 0., Color::from_hsv(h, s, 0.50), Color::from_hsv(h - 0.08, s, 0.07), vec2(0.35, 1.));
                let x = 0.5 + 0.42 * (t * 0.16 + n as f32).sin();
                let size = round * 0.62;
                p.shadow(Rect::from_center_size(vec2(a.left() + a.width() * x, a.top()), Vec2::splat(size)), Corner::Capsule, size * 0.44, colors[2].fade(0.42))
            }
        }
    }
    /// Bars next to each other, of which the largest stands out.
    fn bars(&mut self, x: f32, y: f32, w: f32, h: f32, all: &[u64], name: &dyn Fn(usize) -> Option<String>, at: f32) {
        let most = all.iter().copied().max().unwrap_or(0).max(1);
        let best = all.iter().position(|v| *v == most);
        let slot = w / all.len() as f32;
        let wide = (slot * 0.62).min(30.);
        let bright = self.bright();
        for (n, v) in all.iter().enumerate() {
            let t = self.come(at + 0.4 * n as f32 / all.len() as f32).max(0.);
            let high = (h * *v as f32 / most as f32 * t).max(4.);
            let mid = x + slot * (n as f32 + 0.5);
            let b = self.place(mid - wide * 0.5, y + h - high, wide, high);
            let c = if best == Some(n) { bright } else { Color::white(if *v == 0 { 0.16 } else { 0.38 }) };
            let corner = (wide * 0.3).min(6.).min(high * 0.5) * self.k;
            self.painter().fill(b, corner, c.fade(t.min(1.)));
            if let Some(s) = name(n) {
                let c = if best == Some(n) { WHITE } else { Color::white(0.7) };
                self.words((mid, y + h + 18.), 0.5, 60., &s, 13., Weight::Medium, c, at);
            }
        }
    }
    /// Up to five lines with a picture each.
    fn list(&mut self, all: &[Line], round: bool, from: f32) {
        const TALL: f32 = 100.;
        let y0 = from + (5 - all.len().min(5)) as f32 * TALL * 0.5;
        for (n, l) in all.iter().take(5).enumerate() {
            let (y, at) = (y0 + n as f32 * TALL, 0.25 + 0.11 * n as f32);
            let mid = y + 40.;
            self.words((52., mid), 0.5, 40., &(n + 1).to_string(), 26., Weight::Black, if n == 0 { self.bright() } else { WHITE }, at);
            let a = self.place(88., y, 80., 80.);
            self.cover(a, &l.art, round, at, 0.);
            let shown = l.moved.filter(|m| *m != Moved::Same);
            let room = if shown.is_some() { 250. } else { 316. };
            self.words((188., mid - 14.), 0., room, &l.title, 22., Weight::Bold, WHITE, at + 0.04);
            self.words((188., mid + 15.), 0., room, &l.detail, 16., Weight::Medium, Color::white(0.74), at + 0.07);
            let Some(m) = shown else { continue };
            let t = self.come(at + 0.3).clamp(0., 1.);
            let (icon, s) = match m {
                Moved::Up(n) => (Some(Icon::ArrowUp), n.to_string()),
                Moved::Down(n) => (Some(Icon::ArrowDown), n.to_string()),
                _ => (None, tr("New|in the list").to_owned()),
            };
            let c = if matches!(m, Moved::Down(_)) { Color::white(0.62) } else { self.bright() };
            let w = self.words((504., mid), 1., 60., &s, 16., Weight::Bold, c, at + 0.3);
            if let Some(i) = icon {
                let (p, size) = (self.at(504. - w - 11., mid), 15. * self.k);
                self.painter().icon(p, size, i, c.fade(t))
            }
        }
    }
    /// One picture in the middle with a name below it.
    fn portrait(&mut self, l: &Line, round: bool, plays: u64) {
        let a = self.place(120., 116., 300., 300.);
        self.cover(a, &l.art, round, 0.2, 0.);
        self.words((270., 468.), 0.5, 470., &l.title, 40., Weight::Black, WHITE, 0.45);
        self.words((270., 512.), 0.5, 450., &l.detail, 21., Weight::Medium, Color::white(0.8), 0.55);
        self.words((270., 562.), 0.5, 450., &stats::played(plays), 25., Weight::Bold, self.bright(), 0.75);
    }
    fn draw(&mut self, show: &Show, n: usize) {
        self.ground(n);
        let r = &show.recap;
        match show.scenes[n].0 {
            Scene::Opens => {
                // The covers of the top songs lie behind each other like cards in a hand.
                let songs = show.songs();
                for (i, turn) in [(3, -2f32), (4, 2.), (1, -1.), (2, 1.), (0, 0.)].into_iter().filter(|c| c.0 < songs.len()) {
                    let size = 190. - 22. * turn.abs();
                    let t = self.come(0.1 + 0.08 * turn.abs());
                    let mid = vec2(270. + 92. * turn * t, 190. + 16. * turn * turn);
                    let a = self.place(mid.x - size * 0.5, mid.y - size * 0.5, size, size);
                    self.cover(a, &songs[i].art, false, 0.1 + 0.08 * turn.abs(), 0.11 * turn)
                }
                self.words((270., 392.), 0.5, 480., tr("Your recap"), 34., Weight::Bold, Color::white(0.86), 0.45);
                match r.span.month {
                    None => _ = self.words((270., 490.), 0.5, 500., &r.span.year.to_string(), 172., Weight::Black, WHITE, 0.6),
                    Some(m) => {
                        self.words((270., 480.), 0.5, 500., tr(recap::MONTHS[m as usize - 1]), 130., Weight::Black, WHITE, 0.6);
                        self.words((270., 572.), 0.5, 400., &r.span.year.to_string(), 42., Weight::Bold, self.bright(), 0.7);
                    }
                }
            }
            Scene::Time => {
                self.title(tr("You listened for"));
                // The time runs up to what it was.
                let runs = if self.still { 1. } else { 1. - (1. - ((self.age - 0.2) / 1.3).clamp(0., 1.)).powi(4) };
                let time = i18n::format_duration_long((r.now.ms as f64 / 60_000. * runs as f64) as u64 * 60_000);
                self.words((270., 152.), 0.5, 500., &time, 78., Weight::Black, WHITE, 0.15);
                let days = r.now.ms / 86_400_000;
                if days > 0 {
                    let s = i18n::tn("That is {count} day without a break", "That is {count} days without a break", days);
                    self.words((270., 222.), 0.5, 480., &s, 20., Weight::Medium, Color::white(0.84), 1.1);
                }
                if let Some((more, s)) = compared(r) {
                    let c = if more { self.bright() } else { Color::white(0.84) };
                    let t = self.come(1.3).clamp(0., 1.);
                    let w = self.words((281., 258.), 0.5, 440., &s, 20., Weight::Bold, c, 1.3);
                    let (p, size) = (self.at(281. - w * 0.5 - 14., 258.), 18. * self.k);
                    self.painter().icon(p, size, if more { Icon::ArrowUp } else { Icon::ArrowDown }, c.fade(t))
                }
                let all: Vec<u64> = r.now.bars.iter().map(|b| b.1).collect();
                let months = r.span.month.is_none();
                let name = |n: usize| match months {
                    true => Some(tr(recap::MONTHS[n % 12]).to_owned()),
                    false => (n % 5 == 0).then(|| (n + 1).to_string()),
                };
                self.bars(24., 316., 492., 280., &all, &name, 0.4)
            }
            Scene::Song => {
                self.title(tr("Your top song"));
                if let Some(l) = show.songs().first() {
                    self.portrait(l, false, r.now.top[0].playcount.unwrap_or(0))
                }
            }
            Scene::Songs => {
                self.title(tr("Your top songs"));
                self.list(&show.songs(), false, 126.)
            }
            Scene::Artists => {
                self.title(tr("Your top artists"));
                self.list(&show.artists, true, 126.)
            }
            Scene::Albums => {
                self.title(tr("Your top albums"));
                self.list(&show.albums(), false, 126.)
            }
            Scene::Find => {
                self.title(tr("New to you"));
                if let (Some(l), Some(f)) = (&show.find, &r.find) {
                    self.portrait(l, true, f.plays)
                }
                if r.new > 1 {
                    let s = i18n::tn("{count} artist for the first time", "{count} artists for the first time", r.new as u64);
                    self.words((270., 612.), 0.5, 480., &s, 18., Weight::Medium, Color::white(0.74), 1.);
                }
            }
            Scene::Hours => {
                self.title(tr("Your hour"));
                self.words((270., 164.), 0.5, 500., &hour(r), 104., Weight::Black, WHITE, 0.15);
                self.bars(24., 252., 492., 220., &r.now.hours, &|n| (n % 3 == 0).then(|| format!("{n:02}")), 0.35);
                let best = r.now.best.map(|(day, ms)| (tr("Best day"), pages::day(&stats::iso(day), false), i18n::format_duration_long(ms)));
                let days = |n: usize| i18n::tn("{count} day", "{count} days", n as u64);
                let facts = [best, Some((tr("Longest streak"), days(r.now.row), String::new())), Some((tr("Days with music"), days(r.now.days), String::new()))];
                for (i, (what, value, more)) in facts.into_iter().flatten().enumerate() {
                    let (y, at) = (536. + 38. * i as f32, 0.9 + 0.12 * i as f32);
                    self.words((40., y), 0., 200., what, 18., Weight::Medium, Color::white(0.74), at);
                    let value = if more.is_empty() { value } else { format!("{value}, {more}") };
                    self.words((500., y), 1., 262., &value, 18., Weight::Bold, WHITE, at);
                }
            }
            Scene::All => {
                let songs = show.songs();
                let c = self.bright();
                self.words((36., 82.), 0., 300., &recap::called(r.span), 78., Weight::Black, WHITE, 0.05);
                self.words((36., 146.), 0., 300., &i18n::format_duration_long(r.now.ms), 30., Weight::Bold, c, 0.15);
                self.words((36., 180.), 0., 300., &stats::played(r.now.plays), 18., Weight::Medium, Color::white(0.78), 0.2);
                if let Some(l) = songs.first() {
                    let a = self.place(358., 36., 146., 146.);
                    self.cover(a, &l.art, false, 0.1, 0.)
                }
                for (x, name, all) in [(36., tr("Top songs"), &songs), (284., tr("Top artists"), &show.artists)] {
                    let at = if x > 100. { 0.4 } else { 0.3 };
                    self.words((x, 240.), 0., 220., name, 16., Weight::Bold, c, at);
                    for (n, l) in all.iter().take(5).enumerate() {
                        let (y, at) = (276. + 56. * n as f32, at + 0.07 * (n + 1) as f32);
                        self.words((x, y + 9.), 0., 22., &(n + 1).to_string(), 18., Weight::Black, WHITE, at);
                        self.words((x + 28., y), 0., 192., &l.title, 18., Weight::Bold, WHITE, at);
                        self.words((x + 28., y + 21.), 0., 192., &l.detail, 13.5, Weight::Medium, Color::white(0.72), at);
                    }
                }
                let numbers = [(tr("Songs"), r.now.songs), (tr("Artists"), r.now.artists), (tr("Albums"), r.now.albums), (tr("Days with music"), r.now.days)];
                for (n, (what, count)) in numbers.into_iter().enumerate() {
                    let (x, at) = (36. + 121. * n as f32, 0.9 + 0.07 * n as f32);
                    self.words((x, 583.), 0., 108., &i18n::format_count(count as u64), 26., Weight::Black, WHITE, at);
                    self.words((x, 608.), 0., 108., what, 13., Weight::Medium, Color::white(0.72), at);
                }
            }
        }
    }
}

/// A picture that is drawn for a file.
struct Card<'a> {
    show: &'a Show,
    n: usize,
    images: HashMap<String, (ImageId, f32)>,
    /// The covers it would have liked.
    wants: Vec<String>,
}
impl rust_glass::app::App for Card<'_> {
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        let whole = ctx.screen;
        let layer = ctx.layer(Id::new("card"), Order::Modal);
        let (images, wants) = (&self.images, &mut self.wants);
        let mut covers = |_: &mut Context, art: &ImageSet, side: f32| {
            let url = art.pick((side * SHARP).ceil() as u32)?;
            let there = images.get(&url).copied();
            if there.is_none() && !wants.contains(&url) {
                wants.push(url)
            }
            there
        };
        let (skin, colors) = (self.show.skin, self.show.scenes[self.n].1);
        let mut s = Stage { ctx, layer, whole, a: whole, k: 1., age: LONG_AGO, clock: self.n as f32 * STAYS, alpha: 1., inner: 1., still: false, skin, colors, covers: &mut covers };
        s.draw(self.show, self.n);
        // It says where it comes from, as it will be far from here.
        s.words((270., 652.), 0.5, 200., "Rustify", 13., Weight::Bold, Color::white(0.55), 0.);
    }
}
/// Draws one as a file at `at`. `get` brings the file of a cover.
fn write(show: &Show, n: usize, at: &std::path::Path, get: impl Fn(&str) -> Option<Vec<u8>>) -> Option<()> {
    css::set_skin(show.skin);
    let [w, h] = [SIZE.x, SIZE.y].map(|n| (n * SHARP) as u32);
    let mut host = Headless::new(w, h, SHARP).ok()?;
    load_fonts(&mut host.ctx);
    fonts(&mut host.ctx, show.skin);
    let mut card = Card { show, n, images: HashMap::new(), wants: Vec::new() };
    host.step(&mut card, 1. / 60., &[]);
    for url in std::mem::take(&mut card.wants) {
        // Without one there is a sign in its place.
        let Some(img) = get(&url).and_then(|file| image::load_from_memory(&file).ok()) else { continue };
        let img = if img.width().max(img.height()) > COVER_PX * 2 { img.resize(COVER_PX * 2, COVER_PX * 2, image::imageops::FilterType::Lanczos3) } else { img };
        let (w, h) = (img.width(), img.height());
        let id = host.ctx.add_image(w, h, img.into_rgba8().into_raw());
        card.images.insert(url, (id, w as f32 / h.max(1) as f32));
    }
    for _ in 0..3 {
        host.step(&mut card, 1. / 60., &[])
    }
    let mut px = host.pixels();
    px.chunks_exact_mut(4).for_each(|c| c[3] = 255);
    image::RgbaImage::from_raw(w, h, px)?.save_with_format(at, image::ImageFormat::Png).ok()
}

/// What is on the screen.
pub struct Reel {
    show: Arc<Show>,
    pub at: usize,
    /// The one that goes, and how old it was then.
    before: Option<(usize, f32)>,
    /// Seconds that this one and all of them have run.
    age: f32,
    clock: f32,
    paused: bool,
    opened: f64,
    closing: Option<f64>,
}
impl Reel {
    fn turn(&mut self, to: usize) {
        if to < self.show.scenes.len() && to != self.at {
            self.before = Some((self.at, self.age));
            (self.at, self.age) = (to, 0.)
        }
    }
    fn step(&mut self, by: isize) {
        // Shortly after one has come the way back leads to the one before it, later to its own beginning.
        match self.at.checked_add_signed(by) {
            Some(to) if by > 0 || self.age < 1.5 || self.paused => self.turn(to),
            _ if by < 0 => self.age = 0.,
            _ => {}
        }
    }
    fn last(&self) -> bool {
        self.at + 1 == self.show.scenes.len()
    }
}

impl Desk {
    fn show_of(&self, recap: Arc<Recap>) -> Arc<Show> {
        let accent = accent_color();
        let color = |art: Option<&ImageSet>| art.and_then(|a| self.art.color(a));
        let s = &recap.now;
        let artist = |(n, f): (usize, &Fan)| artist_line(f, self.fan_art(f), recap.moved[1].get(n).copied().flatten());
        let artists: Vec<Line> = s.fans.iter().take(5).enumerate().map(artist).collect();
        let find = recap.find.as_ref().map(|f| artist_line(f, self.fan_art(f), None));
        let song = |n: usize| s.top.get(n).map(|t| &t.art);
        let all = [
            (Scene::Opens, true, color(song(0))),
            (Scene::Time, true, None),
            (Scene::Song, true, color(song(0))),
            (Scene::Songs, s.top.len() > 2, color(song(1))),
            (Scene::Artists, s.fans.len() > 2, color(artists.first().map(|l| &l.art))),
            (Scene::Find, find.is_some(), color(find.as_ref().map(|l| &l.art))),
            (Scene::Hours, true, None),
            (Scene::Albums, s.records.len() > 2, color(s.records.first().map(|f| &f.art))),
            (Scene::All, true, color(song(0))),
        ];
        let scenes = all.into_iter().filter(|s| s.1).enumerate().map(|(n, s)| (s.0, shades(s.2, n, accent))).collect();
        Arc::new(Show { scenes, artists, find, skin: css::skin(), recap: recap.clone() })
    }
    pub fn open_reel(&mut self, ctx: &mut Context, recap: Arc<Recap>) {
        let show = self.show_of(recap);
        self.v.reel = Some(Reel { show, at: 0, before: None, age: 0., clock: 0., paused: false, opened: ctx.time, closing: None });
        ctx.set_focus(None);
        ctx.request_repaint()
    }
    /// Lets it go. Returns whether it was there.
    pub fn close_reel(&mut self, now: f64) -> bool {
        self.v.reel.as_mut().is_some_and(|r| r.closing.is_none() && r.closing.replace(now).is_none())
    }
    /// Its keys. Those of the page behind it would do something that nobody sees.
    pub fn reel_keys(&mut self, ctx: &mut Context) {
        use shortcuts::Action::*;
        let Some(r) = &mut self.v.reel else { return };
        let on_button = ctx.key_focus().is_some();
        for (key, by) in [(Key::Left, -1), (Key::Right, 1)] {
            while ctx.input.take_key(key) {
                r.step(by);
                ctx.request_repaint()
            }
        }
        if !on_button && ctx.input.take_key(Key::Space) {
            r.paused ^= true;
            ctx.request_repaint()
        }
        self.pressed_among(ctx, |a| matches!(a, Louder | Quieter | Mute | FullScreen))
    }
    /// Asks for a folder and puts one of them there as a picture.
    fn ask_card(&mut self, ctx: &mut Context, show: Arc<Show>, n: usize) {
        if self.can_pick(ctx) {
            let j = self.jobs.clone();
            tokio::task::spawn_blocking(move || {
                if let Some(folder) = native::pick_folder() {
                    save_card(j, show, n, PathBuf::from(folder))
                }
            });
        }
    }
    /// Keeps the card with the most important things as a picture.
    pub fn keep_recap(&mut self, ctx: &mut Context, recap: Arc<Recap>) {
        let show = self.show_of(recap);
        let n = show.scenes.len() - 1;
        self.ask_card(ctx, show, n)
    }
    /// Saves the one that is shown into this folder, as if it had been picked.
    #[cfg(feature = "lab")]
    pub fn save_shown(&mut self, folder: PathBuf) {
        if let Some(r) = &self.v.reel {
            save_card(self.jobs.clone(), r.show.clone(), r.at, folder)
        }
    }
    pub fn reel(&mut self, ctx: &mut Context) {
        let Some(mut r) = self.v.reel.take() else { return };
        let still = ctx.theme.reduce_motion;
        let (comes, turns) = match css::skin() {
            Skin::Glass => (0.36, 0.5),
            Skin::Spotify => (0.18, 0.22),
            Skin::Apple => (0.42, 0.7),
        };
        let t = match r.closing {
            Some(at) => 1. - stage::phase(ctx.time, at, if still { 0.12 } else { comes * 0.7 }),
            None => stage::phase(ctx.time, r.opened, if still { 0.12 } else { comes }),
        }
        .clamp(0., 1.);
        if r.closing.is_some() && t <= 0.001 {
            return ctx.request_repaint();
        }
        // On the last one everything comes to rest.
        let speed = if !r.last() { 1. } else { smoothstep(STAYS, STAYS - 2., r.age) };
        if !r.paused && r.closing.is_none() {
            let dt = ctx.dt.min(0.1);
            r.age = (r.age + dt).min(STAYS);
            r.clock += dt * speed;
            if r.age >= STAYS && !r.last() {
                r.step(1)
            }
        }
        if r.paused {
            // What has just come still arrives.
            r.age = if r.age < 2.4 { r.age + ctx.dt.min(0.1) } else { r.age }
        }
        let runs = if r.paused { r.age < 2.4 } else { r.age < STAYS };
        if t < 1. || runs && !still {
            ctx.request_repaint()
        } else if runs {
            ctx.request_repaint_after(Duration::from_millis(200))
        }

        let light = ctx.set_negative(false);
        let s = ctx.screen;
        let id = Id::new("reel");
        let layer = ctx.layer(id, Order::Modal);
        let behind = ctx.interact(id.with("behind"), s, Rect::EVERYTHING, layer, Sense::Click);
        ctx.clear_focus_list();
        let below = if s.height() < LOW { 14. } else { BELOW };
        let k = ((s.width() - 112.) / SIZE.x).min((s.height() - ABOVE - below) / SIZE.y).max(0.3);
        let mid = vec2(s.center().x, s.top() + ABOVE + (s.height() - ABOVE - below) * 0.5);
        let small = if still { 1. } else { lerp(if css::spotify() { 1. } else { 0.94 }, 1., t) };
        let a = Rect::from_center_size(mid, SIZE * k * small);
        // One goes while the next one comes over it.
        let turned = if still { 1. } else { smoothstep(0., turns, r.age) };
        if turned >= 1. {
            r.before = None
        }
        let show = r.show.clone();
        let (art, jobs, quality) = (&mut self.art, &self.jobs, self.extra.artwork);
        let mut covers = |ctx: &mut Context, set: &ImageSet, side: f32| art.picture(ctx, jobs, set, side, quality).map(|p| (p.0, p.2));
        // The words of the old one are gone before those of the new one are there.
        let old = r.before.map(|(n, age)| (n, age, 1., (1. - 2.4 * turned).max(0.)));
        let new = if old.is_some() { (r.at, r.age - turns * 0.3, turned, 1.) } else { (r.at, r.age - if still { 0. } else { turns * 0.3 }, 1., 1.) };
        for (n, age, alpha, inner) in old.into_iter().chain([new]) {
            let mut stage = Stage { ctx, layer, whole: s, a, k: k * small, age, clock: r.clock, alpha: alpha * t, inner: inner * t, still, skin: show.skin, colors: show.scenes[n].1, covers: &mut covers };
            stage.draw(&show, n)
        }
        if let Some(n) = ctx.access_node(id.with(("shown", r.at)), rust_glass::accessibility::Role::Image, a, layer) {
            n.label(show.says(show.scenes[r.at].0));
        }
        let mut keep = false;
        Ui::new(ctx, layer, id, s).in_rect("all", s, |ui| {
            ui.opacity = t;
            ui.enabled = r.closing.is_none();
            keep = self.reel_controls(ui, s, &mut r)
        });
        ctx.set_negative(light);
        if behind.clicked() && r.closing.is_none() {
            let left = ctx.input.pointer.is_some_and(|p| p.x < s.left() + s.width() * 0.33);
            r.step(if left { -1 } else { 1 });
            ctx.request_repaint()
        }
        if keep {
            r.paused = true;
            self.ask_card(ctx, r.show.clone(), r.at)
        }
        self.v.reel = Some(r)
    }
    /// The lines that say how far it is, and the buttons. Returns whether the picture shall be kept.
    fn reel_controls(&mut self, ui: &mut Ui, s: Rect, r: &mut Reel) -> bool {
        let top = s.top() + if self.v.whole_screen { 14. } else { chrome::top_inset(40.) };
        let low = Rect { min: s.min, max: vec2(s.right(), s.top() + ABOVE + 30.) };
        ui.painter().gradient(low, 0., Color::black(0.34), Color::black(0.), vec2(0., 1.));
        let all = r.show.scenes.len();
        let is_low = s.height() < LOW;
        let a = rect(s.left() + 24., top, s.width() - 48. - if is_low { 128. } else { 88. }, 32.);
        let gap = 6.;
        let wide = (a.width() - gap * (all - 1) as f32) / all as f32;
        let mut to = None;
        for n in 0..all {
            let b = sub(a, n as f32 * (wide + gap), 0., wide, 32.);
            let (x, h) = hit(ui, ("line", n), b, &r.show.says(r.show.scenes[n].0));
            if x.clicked() {
                to = Some(n)
            }
            let tall = 3. + 2. * h;
            let line = rect(b.left(), b.center().y - tall * 0.5, wide, tall);
            let done = match n.cmp(&r.at) {
                std::cmp::Ordering::Less => 1.,
                std::cmp::Ordering::Equal => (r.age / STAYS).clamp(0., 1.),
                std::cmp::Ordering::Greater => 0.,
            };
            ui.painter().fill(line, Corner::Capsule, Color::white(lerp(0.28, 0.42, h)));
            if done > 0. {
                ui.painter().fill(rect(line.left(), line.top(), (wide * done).max(tall), tall), Corner::Capsule, WHITE)
            }
        }
        if let Some(n) = to {
            r.turn(n)
        }
        if icon(ui, "reel-rests", rect(a.right() + 12., top, 32., 32.), if r.paused { Icon::Play } else { Icon::Pause }, if r.paused { tr("Continue") } else { tr("Pause") }, false) {
            r.paused ^= true;
            ui.ctx.request_repaint()
        }
        if icon(ui, "reel-close", rect(s.right() - 56., top, 32., 32.), Icon::Close, tr("Close"), false) {
            r.closing = Some(ui.ctx.time);
            ui.ctx.request_repaint()
        }
        let y = s.center().y;
        for (key, x, i, name, by, there) in [
            ("reel-back", s.left() + 8., Icon::ChevronLeft, tr("Back"), -1, r.at > 0),
            ("reel-on", s.right() - 48., Icon::ChevronRight, tr("Next"), 1, !r.last()),
        ] {
            let seen = ui.ctx.animate_bool(Id::new(key), there, Tuning::SNAP).clamp(0., 1.);
            let (enabled, opacity) = (ui.enabled, ui.opacity);
            (ui.enabled, ui.opacity) = (enabled && there, opacity * seen);
            if seen > 0.01 && icon(ui, key, rect(x, y - 20., 40., 40.), i, name, false) {
                r.age = if by < 0 { 0. } else { r.age };
                r.step(by)
            }
            (ui.enabled, ui.opacity) = (enabled, opacity)
        }
        let label = tr("Save as picture");
        let w = button_width(ui, label, 14., 56., 120.);
        let b = if is_low { rect(a.right() + 52., top, 32., 32.) } else { rect(s.center().x - w * 0.5, s.bottom() - 58., w, 38.) };
        if self.v.diary.busy {
            sized_spinner(ui, b.center(), 0.9, 8.);
            return false;
        }
        if is_low {
            return icon(ui, "reel-keep", b, Icon::Download, label, false);
        }
        pill(ui, "reel-keep", b, label, Some(Icon::Download), false)
    }
}
/// Draws one of them into this folder, in the background.
fn save_card(j: Jobs, show: Arc<Show>, n: usize, folder: PathBuf) {
    j.send(Event::Past(history::News::Reads));
    let runs = tokio::runtime::Handle::current();
    // A thread of its own has the look of the version for itself.
    std::thread::spawn(move || {
        let at = tables::free(&folder, &format!("Rustify {}", recap::called(show.recap.span)), ".png");
        let done = write(&show, n, &at, |url| runs.block_on(j.picture(url)).0);
        j.send(Event::Past(history::News::Saved(done.map(|()| at))));
        tray::wake()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_colors_of_a_gray_cover_are_those_of_the_version() {
        let accent = Color::hex(0x1ed760);
        let own = shades(Some(0xc03020), 3, accent)[0].to_hsv().0;
        assert!(own < 0.06 || own > 0.94, "red stays red: {own}");
        let hue = accent.to_hsv().0;
        assert!((shades(Some(0x808080), 0, accent)[0].to_hsv().0 - hue).abs() < 0.01);
        assert!((shades(None, 2, accent)[0].to_hsv().0 - hue).abs() < 0.2);
    }
    #[test]
    fn the_time_is_compared_with_the_time_before() {
        let sum = |min: u64| tally::Sum { ms: min * 60_000, ..Default::default() };
        let of = |now, before: Option<u64>| compared(&Recap { span: tally::Span { year: 2026, month: None }, now: sum(now), before: before.map(sum), ..Default::default() });
        assert_eq!(of(120, Some(100)), Some((true, "20% more than in 2025".into())));
        assert_eq!(of(50, Some(100)), Some((false, "50% less than in 2025".into())));
        assert_eq!((of(50, None), of(50, Some(0)), of(50, Some(50))), (None, None, None));
    }
}
