//! When the listener hears music and how it sounds, as cards on the page with the listening stats. And on the page of a
//! song what the listener has had with it so far.
use super::*;
use rust_glass::animation::Spring;
use rust_glass::geometry::lerp;
use stats::{arrives, card, iso, played, Shown};
use std::sync::mpsc;
use tally::{Bond, Fan, Sum, TOP};

/// How many of the sounds are listed.
const SOUNDS: usize = 8;
const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// What the listener had with the song of the page.
#[derive(Default)]
pub struct Own {
    /// The song, and how much was counted when that was looked up.
    of: Option<(String, u64)>,
    bond: Option<Bond>,
    coming: Option<mpsc::Receiver<Option<Bond>>>,
    at: f64,
}

/// Bars next to each other. The tallest one is the brightest, unless one of them is pointed at.
struct Bars<'a> {
    key: &'static str,
    values: &'a [u64],
    /// The words below the bars that have some.
    label: &'a dyn Fn(usize) -> Option<String>,
    says: &'a dyn Fn(usize) -> String,
    /// How much of its place a bar takes.
    wide: f32,
}
impl Desk {
    /// Whether the pointer is over this chart, and over nothing above it.
    pub fn points(&self, ui: &Ui, a: Rect) -> bool {
        ui.ctx.dragged_id().is_none() && self.v.sheet.is_none() && self.v.credits.is_none() && self.over(ui, a)
    }
    fn few_bars(&mut self, ui: &mut Ui, a: Rect, b: &Bars, at: f64) {
        let most = b.values.iter().copied().max().unwrap_or(0).max(1);
        let plot = sub(a, 0., 0., a.width(), a.height() - 24.);
        let slot = plot.width() / b.values.len() as f32;
        let wide = (slot * b.wide).clamp(2., 34.).round();
        let pointed = ui.ctx.input.pointer.filter(|_| self.points(ui, plot));
        let on = pointed.map(|p| (((p.x - plot.left()) / slot) as usize).min(b.values.len() - 1));
        let accent = accent_color();
        for (n, v) in b.values.iter().enumerate() {
            let id = Id::new(("few-bars", b.key, n));
            let grown = arrives(ui.ctx, id, at, n as f32 / b.values.len() as f32);
            let share = ui.ctx.animate(id.with("share"), *v as f32 / most as f32, Tuning::SMOOTH);
            let lit = ui.ctx.animate_bool(id.with("lit"), on.map_or(*v == most, |on| on == n), Tuning::SNAP).clamp(0., 1.);
            let x = plot.left() + slot * (n as f32 + 0.5);
            // Something is always there, so that an hour without music is one of the hours too.
            let high = ((plot.height() - 4.) * share * grown).max(3.);
            let c = if *v > 0 { accent.fade(lerp(0.4, 1., lit)) } else { Color::white(0.1) };
            let bar = rect((x - wide * 0.5).round(), plot.bottom() - high, wide, high);
            ui.painter().fill(bar, (wide * 0.3).min(5.).min(high * 0.5), c);
            if let Some(s) = (b.label)(n) {
                center(ui, rect(x - 32., plot.bottom() + 6., 64., 18.), &s, 11.5, Weight::Medium, muted_color().lerp(WHITE, lit))
            }
            if on == Some(n) {
                self.v.stats.says = Some((vec2(x, bar.top()), (b.says)(n)))
            }
        }
    }
    /// The card with the name `s`. Returns the room below that.
    fn habit(&mut self, ui: &mut Ui, a: Rect, s: &str) -> Rect {
        card(ui, a);
        mark_heading(ui, sub(a, 20., 16., a.width() - 40., 18.), s);
        text(ui, sub(a, 20., 16., a.width() - 40., 18.), s, 13., Weight::Medium, MUTED);
        Rect { min: a.min + vec2(20., 46.), max: a.max - vec2(20., 14.) }
    }
    /// The cards below the lists.
    pub fn habits(&mut self, ui: &mut Ui, shown: &Shown, at: f64) {
        let (s, w) = (shown.sum, ui.available_width());
        if s.ms == 0 {
            return;
        }
        ui.space(26.);
        let beside = w >= 700.;
        let clock = if beside { ((w - 12.) * 0.62).round() } else { w };
        let a = row(ui, if beside { 200. } else { 412. });
        let hours = self.habit(ui, sub(a, 0., 0., clock, 200.), tr("By hour"));
        let says = |of: String, ms: u64| format!("{of} · {}", i18n::format_duration_long(ms));
        let label = |n: usize| (n % 3 == 0).then(|| format!("{n:02}"));
        self.few_bars(ui, hours, &Bars { key: "hours", values: &s.hours, label: &label, says: &|n| says(format!("{n:02}–{:02}", n + 1), s.hours[n]), wide: 0.66 }, at);
        let days = if beside { sub(a, clock + 12., 0., w - clock - 12., 200.) } else { sub(a, 0., 212., w, 200.) };
        let days = self.habit(ui, days, tr("By weekday"));
        self.few_bars(ui, days, &Bars { key: "days", values: &s.week, label: &|n| Some(tr(DAYS[n]).into()), says: &|n| says(tr(DAYS[n]).into(), s.week[n]), wide: 0.6 }, at);
        if !shown.heat.is_empty() {
            self.heat(ui, s, shown.heat, shown.today, at)
        }
        self.sounds(ui, s, at)
    }
    /// A square for each day. The more was heard on it, the more color it has.
    fn heat(&mut self, ui: &mut Ui, s: &Sum, heat: &[(i64, u64)], today: i64, at: f64) {
        const SIDE: f32 = 40.;
        let w = ui.available_width();
        let lead = tally::weekday(heat[0].0);
        let weeks = (lead + heat.len()).div_ceil(7);
        let slot = (w - 40. - SIDE) / weeks as f32;
        let (slot, tall) = (slot.min(40.), slot.min(22.));
        ui.space(12.);
        let a = row(ui, 46. + 20. + 7. * tall + 72.);
        let b = self.habit(ui, a, tr("Day by day"));
        let field = rect(b.left() + SIDE, b.top() + 20., slot * weeks as f32, 7. * tall);
        for n in [0, 2, 4, 6].into_iter().filter(|n| tall >= 14. || n % 4 == 0) {
            text(ui, rect(b.left(), field.top() + n as f32 * tall + tall * 0.5 - 8., SIDE - 6., 16.), tr(DAYS[n]), 11., Weight::Medium, MUTED)
        }
        let most = heat.iter().map(|h| h.1).max().unwrap_or(0).max(1) as f32;
        let pointed = ui.ctx.input.pointer.filter(|_| self.points(ui, field));
        let on = pointed.map(|p| (((p.x - field.left()) / slot) as usize) * 7 + ((p.y - field.top()) / tall) as usize).and_then(|n| n.checked_sub(lead)).filter(|n| *n < heat.len());
        let gap = (tall * 0.16).clamp(1., 3.);
        let accent = accent_color();
        let come: Vec<f32> = (0..weeks).map(|n| arrives(ui.ctx, Id::new(("heat", n)), at, n as f32 / weeks as f32)).collect();
        let mut free = 0.;
        for (n, (day, ms)) in heat.iter().enumerate() {
            let (x, y) = ((lead + n) / 7, (lead + n) % 7);
            let place = rect(field.left() + x as f32 * slot, field.top() + y as f32 * tall, slot, tall);
            let (_, m, d) = civil_from_days(*day);
            // The name of a month is above the week in which it begins.
            if d == 1 && place.left() >= free && place.left() + 26. < b.right() {
                let name = tr(recap::MONTHS[m as usize - 1]);
                text(ui, rect(place.left() + gap * 0.5, b.top(), 60., 16.), name, 11., Weight::Medium, MUTED);
                free = place.left() + ui.ctx.measure(name, 11., Weight::Medium).x + 8.
            }
            let t = come[x];
            let c = if *day > today {
                Color::white(0.03)
            } else if *ms == 0 {
                Color::white(0.08)
            } else {
                accent.fade(lerp(0.28, 1., (*ms as f32 / most).sqrt()))
            };
            let grows = if css::skin() == Skin::Glass { lerp(0.5, 1., t) } else { 1. };
            let square = place.shrink(gap * 0.5).scale_from_center(grows, grows);
            ui.painter().fill(square, (tall * 0.24).min(4.), c.fade(t.clamp(0., 1.)));
            if on == Some(n) && *day <= today {
                ui.painter().stroke(square.expand(1.), (tall * 0.24).min(4.) + 1., 1.5, WHITE);
                self.v.stats.says = Some((vec2(square.center().x, square.top()), format!("{} · {}", pages::day(&iso(*day), false), i18n::format_duration_long(*ms))))
            }
        }
        let best = s.best.map(|(day, ms)| format!("{}, {}", pages::day(&iso(day), false), i18n::format_duration_long(ms))).unwrap_or_default();
        let days = |n: usize| i18n::tn("{count} day", "{count} days", n as u64);
        let facts = [(tr("Days with music"), days(s.days)), (tr("Longest streak"), days(s.row)), (tr("Best day"), best)];
        let (top, part) = (field.bottom() + 16., b.width() / 3.);
        for (n, (what, value)) in facts.into_iter().enumerate() {
            let c = rect(b.left() + part * n as f32, top, part - 12., 40.);
            text_snug(ui, sub(c, 0., 0., c.width(), 16.), what, 12., Weight::Medium, MUTED);
            text_snug(ui, sub(c, 0., 17., c.width(), 22.), &value, 15., Weight::Semibold, WHITE)
        }
    }
    /// What Spotify calls the sound of the songs that were played most: moods and genres.
    fn sounds(&mut self, ui: &mut Ui, s: &Sum, at: f64) {
        self.want_sounds(ui.ctx, s);
        let tags = &self.v.moods.tags;
        let mut all: HashMap<&str, u64> = HashMap::new();
        for t in &s.top {
            for tag in tags.get(&t.uri).into_iter().flatten() {
                *all.entry(tag).or_default() += t.playcount.unwrap_or(1)
            }
        }
        let mut all: Vec<(String, u64)> = all.into_iter().map(|(tag, n)| (tag.to_owned(), n)).collect();
        if all.len() < 3 {
            return;
        }
        all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        all.truncate(SOUNDS);
        let w = ui.available_width();
        let cols = if w >= 560. { 2 } else { 1 };
        let lines = all.len().div_ceil(cols);
        ui.space(12.);
        let a = row(ui, 46. + lines as f32 * 38. + 10.);
        let b = self.habit(ui, a, tr("How your top songs sound"));
        let part = (b.width() - 28. * (cols - 1) as f32) / cols as f32;
        let most = all[0].1.max(1) as f32;
        for (n, (tag, plays)) in all.iter().enumerate() {
            let c = sub(b, (n / lines) as f32 * (part + 28.), (n % lines) as f32 * 38., part, 38.);
            let mut name = tag.chars();
            let name: String = name.next().into_iter().flat_map(char::to_uppercase).chain(name).collect();
            let count = played(*plays);
            let size = ui.ctx.measure(&count, 12.5, Weight::Medium).x + 8.;
            text(ui, sub(c, 0., 0., part - size, 20.), &name, 14., Weight::Semibold, WHITE);
            right(ui, sub(c, 0., 0., part, 20.), &count, 12.5, Weight::Medium, MUTED);
            let share = arrives(ui.ctx, Id::new(("sound", n)), at, n as f32 / SOUNDS as f32).max(0.) * *plays as f32 / most;
            let line = sub(c, 0., 24., part, 5.);
            ui.painter().fill(line, Corner::Capsule, Color::white(0.08));
            ui.painter().fill(sub(line, 0., 0., (part * share).clamp(5., part), 5.), Corner::Capsule, accent_color())
        }
    }
    /// Asks for the sound of these songs, once for each list.
    fn want_sounds(&mut self, ctx: &mut Context, s: &Sum) {
        let known = |t: &Track| !t.uri.starts_with("spotify:track:") || self.v.moods.tags.contains_key(&t.uri);
        let new: Vec<String> = s.top.iter().filter(|t| !known(t)).map(|t| t.uri.clone()).collect();
        let id = Id::new("sounds-asked");
        let sum = new.iter().flat_map(|u| u.bytes()).fold(7u64, |n, b| n.wrapping_mul(31).wrapping_add(b.into()));
        if !new.is_empty() && ctx.get::<u64>(id) != sum {
            ctx.set(id, sum);
            self.jobs.moods(false, new)
        }
    }
    /// The picture of an artist from the library, or the cover of the song that was played most.
    pub fn fan_art(&self, f: &Fan) -> ImageSet {
        let own = self.library().iter().find(|i| i.uri == f.who.uri && !f.who.uri.is_empty());
        own.map(|i| &i.art).filter(|a| !a.sources.is_empty()).unwrap_or(&f.art).clone()
    }
    pub fn top_albums(&mut self, ui: &mut Ui, s: &Sum) {
        let card = |f: &Fan| Card {
            uri: f.who.uri.clone(),
            kind: EntityKind::Album,
            title: f.who.name.clone(),
            subtitle: f.by.iter().map(|a| a.name.clone()).chain([played(f.plays)]).collect::<Vec<_>>().join(" · "),
            art: f.art.clone(),
            color: None,
            round: false,
            track: None,
        };
        // Of some only the name is known, and they cannot be opened.
        let cards: Vec<Card> = s.records.iter().filter(|f| !f.who.uri.is_empty()).take(TOP * 2).map(card).collect();
        if cards.len() > 1 {
            let size = self.look.card * 0.9;
            self.shelf_strip_sized(ui, tr("Top albums"), None, &cards, size);
        }
    }

    /// Looks up what the listener had with this song.
    fn know_bond(&mut self, ctx: &mut Context, uri: &str) {
        let lines = self.v.meter.lines();
        let o = &mut self.v.own;
        if let Some(coming) = &o.coming {
            match coming.try_recv() {
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(30)),
                new => {
                    if o.bond.is_none() {
                        o.at = ctx.time
                    }
                    o.bond = new.ok().flatten();
                    o.coming = None
                }
            }
        }
        if o.of.as_ref().is_some_and(|of| of.0 == uri && of.1 == lines) {
            return;
        }
        if o.of.as_ref().is_none_or(|of| of.0 != uri) {
            o.bond = None
        }
        o.of = Some((uri.to_owned(), lines));
        let (tx, rx) = mpsc::channel();
        let (file, uri, today) = (self.v.meter.file.clone(), uri.to_owned(), stats::day_of(session::now_ms() / 1000));
        std::thread::spawn(move || tx.send(tally::bond(stats::all(file), &uri, today)));
        o.coming = Some(rx);
        ctx.request_repaint_after(Duration::from_millis(15))
    }
    /// How often the song of the page was played in each month.
    pub fn song_past(&mut self, ui: &mut Ui, t: &Track) {
        if self.v.rendering_old {
            return;
        }
        self.know_bond(ui.ctx, &t.uri);
        let Some(b) = self.v.own.bond.clone().filter(|b| b.plays > 1) else { return };
        let at = self.v.own.at;
        let id = Id::new("song-past");
        let come = arrives(ui.ctx, id, at, 0.);
        ui.space(26.);
        section_title(ui, tr("You and this song"));
        let a = row(ui, 214.);
        let a = a.translate(vec2(0., (1. - come) * if css::spotify() { 0. } else { 14. }));
        let old = ui.opacity;
        ui.opacity *= come.clamp(0., 1.);
        card(ui, a);
        let day = |d: i64| pages::day(&iso(d), true);
        let facts = [(tr("Plays"), i18n::format_count(b.plays)), (tr("Time listened"), i18n::format_duration_long(b.ms)), (tr("First played"), day(b.first)), (tr("Last played"), day(b.last))];
        let part = (a.width() - 40.) / 4.;
        for (n, (what, value)) in facts.into_iter().enumerate() {
            let c = sub(a, 20. + part * n as f32, 16., part - 12., 42.);
            text_snug(ui, sub(c, 0., 0., c.width(), 16.), what, 12., Weight::Medium, MUTED);
            text_snug(ui, sub(c, 0., 18., c.width(), 22.), &value, 15.5, Weight::Semibold, WHITE)
        }
        let values: Vec<u64> = b.months.iter().map(|m| m.1).collect();
        let name = |n: usize| {
            let (y, m, _) = civil_from_days(b.months[n].0);
            (y, m)
        };
        // A year is named where it begins, and the first bar has a name too.
        let every = (values.len() as f32 * 44. / (a.width() - 40.)).ceil().max(1.) as usize;
        let label = |n: usize| {
            let (y, m) = name(n);
            (n % every == 0).then(|| if n == 0 || m <= every as i64 && n > 0 && name(n - 1).0 <= y && m <= every as i64 { y.to_string() } else { tr(recap::MONTHS[m as usize - 1]).into() })
        };
        let says = |n: usize| {
            let (y, m) = name(n);
            format!("{y}-{m:02} · {}", played(values[n]))
        };
        self.v.stats.says = None;
        self.few_bars(ui, Rect { min: a.min + vec2(20., 78.), max: a.max - vec2(20., 12.) }, &Bars { key: "bond", values: &values, label: &label, says: &says, wide: 0.6 }, at);
        ui.opacity = old;
        let says = self.v.stats.says.take();
        self.stats_bubble(ui.ctx, says)
    }
}
/// A number that begins at `from` whenever `key` is another one, and runs to `to`.
pub fn runs(ctx: &mut Context, id: Id, key: u64, from: f32, to: f32, tuning: Tuning) -> f32 {
    if ctx.get::<u64>(id.with("key")) != key {
        ctx.set(id.with("key"), key);
        ctx.set(id, Spring::new(from))
    }
    ctx.animate(id, to, tuning)
}
