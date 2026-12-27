//! Concerts: the dates of an artist, the page of one concert, and what is on near a town that the listener chose.
//! Nobody is asked where the listener is, and the town stays on this computer.
use super::*;
use collab::{asked, Trouble};
use rust_glass::context::HostCommand;
use rust_glass::geometry::{lerp, smoothstep};
use rustify_core::catalog::BrowseCard;
use rustify_core::concerts::{Concert, ConcertPage, Events, Tour, Town};
use sheet::comes;
use std::hash::Hash;

pub const URI: &str = "spotify:concerts";
const ROW: f32 = 68.;
/// Two next to each other need this much room.
const TWO: f32 = 640.;
const GAP: Vec2 = Vec2 { x: 16., y: 4. };
/// So many of them stand on the page of an artist.
const FEW: usize = 6;
/// Towns that are shown for what was typed.
const FOUND: usize = 6;
/// A search begins this long after the last letter, in seconds.
const TYPED: f64 = 0.35;
/// An answer is as good as new for so many seconds.
const FRESH: f64 = 3600.;

/// How far into the future the listener looks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Span {
    #[default]
    Any,
    Week,
    Month,
}
const SPANS: [(Span, &str); 3] = [(Span::Any, "Any date"), (Span::Week, "Next 7 days"), (Span::Month, "Next 30 days")];
impl Span {
    /// The first day and the last one.
    fn days(self, today: i64) -> Option<(String, String)> {
        let long = match self {
            Self::Any => return None,
            Self::Week => 6,
            Self::Month => 29,
        };
        Some((stats::iso(today), stats::iso(today + long)))
    }
}
pub enum News {
    Towns(String, Option<Vec<Town>>),
    /// The answer to the question with this number, and whether it goes on where the last one ended.
    Events(u64, bool, Result<Events, Trouble>),
}
#[derive(Default)]
pub struct Concerts {
    query: String,
    typed: f64,
    /// What Spotify was asked for, and the towns with the name they were found for.
    asked: String,
    found: Option<(String, Option<Vec<Town>>)>,
    at: usize,
    typing: bool,
    focus: bool,
    /// The listener looks for another town than the one that is set.
    looks: bool,
    span: Span,
    /// The number of the question whose answer is waited for, and what it was about.
    request: u64,
    busy: bool,
    about: Option<(Town, Span)>,
    trouble: Option<Trouble>,
    feed: Option<Events>,
    came: f64,
}
#[cfg(feature = "lab")]
impl Concerts {
    /// Whether Spotify was not asked for anything yet.
    pub fn is_quiet(&self) -> bool {
        self.request == 0 && self.asked.is_empty()
    }
    /// How many concerts are in the list.
    pub fn many(&self) -> usize {
        self.feed.as_ref().map_or(0, |f| f.all.len())
    }
}

/// The tiles of the page for browsing, with one that leads to the concerts if Spotify has none.
pub fn with_events(mut tiles: Vec<BrowseCard>) -> Vec<BrowseCard> {
    if !tiles.is_empty() && !tiles.iter().any(|t| Route::link(&t.uri) == Some(Route::Concerts)) {
        tiles.insert(0, BrowseCard { uri: URI.into(), title: tr("Live events").into(), color: 0x7a3bb5, art: Default::default() })
    }
    tiles
}
fn today() -> i64 {
    stats::day_of(session::now_ms() / 1000)
}
/// Those that are not over yet.
fn ahead(all: &[Concert]) -> Vec<&Concert> {
    let today = stats::iso(today());
    all.iter().filter(|c| c.day() >= today.as_str()).collect()
}
/// The year, the month and the day in "2027-02-14T19:30".
fn parts(at: &str) -> (i64, usize, i64) {
    let mut all = at[..10].split('-').map(|n| n.parse::<i64>().unwrap_or(1));
    let mut next = || all.next().unwrap_or(1);
    (next(), next().clamp(1, 12) as usize, next())
}
fn month(at: &str) -> &'static str {
    const MONTHS: [&str; 12] = ["Jan|month", "Feb|month", "Mar|month", "Apr|month", "May|month", "Jun|month", "Jul|month", "Aug|month", "Sep|month", "Oct|month", "Nov|month", "Dec|month"];
    tr(MONTHS[parts(at).1 - 1])
}
fn weekday(at: &str) -> &'static str {
    const DAYS: [&str; 7] = ["Mon|day", "Tue|day", "Wed|day", "Thu|day", "Fri|day", "Sat|day", "Sun|day"];
    let (y, m, d) = parts(at);
    // The first of January 1970 was a Thursday.
    tr(DAYS[(model::days_from_civil(y, m as i64, d) + 3).rem_euclid(7) as usize])
}
/// "Sun 19:30"
fn hour(c: &Concert) -> String {
    [weekday(&c.at), c.time()].join(" ").trim().to_owned()
}
fn joined(all: &[&str], between: &str) -> String {
    all.iter().copied().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(between)
}
fn round() -> f32 {
    match css::skin() {
        Skin::Glass => 13.,
        Skin::Spotify => 4.,
        Skin::Apple => 8.,
    }
}
/// The day of a concert as a leaf of a calendar.
fn leaf(ui: &mut Ui, a: Rect, at: &str, lit: f32) {
    let k = a.height() / 50.;
    ui.painter().fill(a, round() * k.sqrt(), text_color().fade(0.08 + 0.05 * lit));
    center_snug(ui, sub(a, 2., 6. * k, a.width() - 4., 15. * k), &month(at).to_uppercase(), 10.5 * k, Weight::Bold, accent_color());
    center_snug(ui, sub(a, 2., 20. * k, a.width() - 4., 25. * k), &parts(at).2.to_string(), 19. * k, Weight::Bold, text_color())
}
/// The address of the page of a concert on the web.
fn link(uri: &str) -> String {
    format!("https://open.spotify.com/concert/{}", uri.rsplit(':').next().unwrap_or_default())
}

impl Jobs {
    fn towns(&self, name: String) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                let found = lab::fixture::towns(&name);
                return j.send(Event::Concerts(News::Towns(name, found)));
            }
            let pf = Pathfinder::new(j.api.clone());
            let found = asked(rustify_core::concerts::find_towns(&pf, &name)).await.ok();
            j.send(Event::Concerts(News::Towns(name, found)))
        });
    }
    fn events(&self, request: u64, town: Town, days: Option<(String, String)>, next: Option<String>) {
        let j = self.clone();
        tokio::spawn(async move {
            let more = next.is_some();
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                let found = lab::fixture::events(&town.name, days, next.as_deref());
                return j.send(Event::Concerts(News::Events(request, more, found.ok_or(Trouble::Refused))));
            }
            let pf = Pathfinder::new(j.api.clone());
            let found = asked(rustify_core::concerts::load_events(&pf, &town, days, next.as_deref())).await;
            j.send(Event::Concerts(News::Events(request, more, found)))
        });
    }
}

impl Desk {
    pub fn concert_news(&mut self, ctx: &mut Context, news: News) {
        let c = &mut self.v.concerts;
        match news {
            News::Towns(name, found) => {
                if name == c.asked {
                    c.found = Some((name, found));
                    c.at = 0
                }
            }
            News::Events(n, ..) if n != c.request => (),
            News::Events(_, more, found) => {
                c.busy = false;
                match (found, c.feed.as_mut().filter(|_| more)) {
                    (Ok(new), Some(old)) => {
                        let known: HashSet<String> = old.all.iter().map(|c| c.uri.clone()).collect();
                        let before = old.all.len();
                        old.all.extend(new.all.into_iter().filter(|c| !known.contains(&c.uri)));
                        // One that brings nothing new would be asked for without an end.
                        old.next = new.next.filter(|_| old.all.len() > before)
                    }
                    // Those that are there stay, and the list ends with them.
                    (Err(_), Some(old)) => old.next = None,
                    (Ok(new), None) => (c.feed, c.came) = (Some(new), ctx.time),
                    (Err(e), None) => c.trouble = Some(e),
                }
            }
        }
        ctx.request_repaint()
    }
    /// The place of the town that the listener chose, as it is asked for.
    fn town_place(&self) -> String {
        self.extra.town.as_ref().map_or(String::new(), |t| t.place.clone())
    }
    /// Asks for the events of the town unless they are there or on their way.
    fn want_events(&mut self, now: f64) {
        let Some(town) = self.extra.town.clone() else { return };
        let c = &mut self.v.concerts;
        let about = Some((town.clone(), c.span));
        let old = c.feed.is_some() && now - c.came > FRESH;
        if c.about == about && (c.busy || c.trouble.is_some() || c.feed.is_some() && !old) {
            return;
        }
        c.request += 1;
        (c.busy, c.trouble, c.feed, c.about) = (true, None, None, about);
        self.jobs.events(c.request, town, c.span.days(today()), None)
    }
    fn want_more_events(&mut self) {
        let c = &mut self.v.concerts;
        let (Some((town, span)), Some(next), false) = (c.about.clone(), c.feed.as_ref().and_then(|f| f.next.clone()), c.busy) else { return };
        c.busy = true;
        self.jobs.events(c.request, town, span.days(today()), Some(next))
    }

    /// A line with a concert. It says what it is where `named`, and on the page of an artist only where. A press on it
    /// opens its page.
    fn concert_row(&mut self, ui: &mut Ui, key: impl Hash, b: Rect, c: &Concert, named: bool) {
        let place = if c.city.is_empty() { &c.venue } else { &c.city };
        let title = if named || place.is_empty() { &c.title } else { place };
        let when = hour(c);
        let below = if named { joined(&[&when, &joined(&[&c.venue, &c.city], ", ")], " · ") } else { joined(&[&when, if c.city.is_empty() { "" } else { &c.venue }], " · ") };
        let label = joined(&[title, &pages::day(&c.at, true), &below], ", ");
        // The leaf is in line with the title, and the ground below the pointer reaches out of the column.
        let b = b.translate(vec2(-9., 0.));
        let (r, h) = hit(ui, key, b, &label);
        let d = press(ui, &r);
        ui.painter().fill(b, round() + 4., text_color().fade(0.07 * h + 0.03 * d));
        let old = ui.opacity;
        ui.opacity *= if c.canceled { 0.55 } else { 1. };
        leaf(ui, sub(b, 9., 9., 48., 50.), &c.at, h);
        let art = named && b.width() > 330. && !c.art.sources.is_empty();
        if art {
            self.cover(ui, sub(b, 69., 11., 46., 46.), &c.art, true, Icon::User)
        }
        let x = if art { 128. } else { 71. };
        let w = b.width() - x - 34.;
        text_snug(ui, sub(b, x, 14., w, 21.), title, 14.5, Weight::Semibold, text_color());
        let said = if c.canceled { tr("Canceled") } else { &below };
        text_snug(ui, sub(b, x, 36., w, 18.), said, 12.5, Weight::Regular, muted_color());
        ui.opacity = old * h;
        ui.painter().icon(vec2(b.right() - 18. + 2. * h, b.center().y), 14., Icon::ChevronRight, muted_color());
        ui.opacity = old;
        if r.clicked() {
            self.go(Route::Concert(c.uri.clone()))
        }
    }
    /// Concerts in one column, or in two where there is room. `since` is when they came.
    fn concert_rows(&mut self, ui: &mut Ui, key: &str, all: &[&Concert], named: bool, since: f64) {
        let cols = if ui.available_width() >= TWO { 2 } else { 1 };
        let age = ui.ctx.time - since;
        for (n, (i, b)) in cells(ui, all.len(), cols, GAP, ROW).into_iter().enumerate() {
            let t = comes(ui, age, n);
            let old = ui.opacity;
            ui.opacity *= t.clamp(0., 1.);
            self.concert_row(ui, (key, i), b.translate(vec2(0., 12. * (1. - t))), all[i], named);
            ui.opacity = old
        }
    }

    /// The next dates on the page of an artist. Nothing where there are none, or where nobody says.
    pub fn tour_shelf(&mut self, ui: &mut Ui, a: &ArtistPage) {
        let all = ahead(&a.concerts);
        if all.is_empty() {
            return;
        }
        ui.space(24.);
        let head = row(ui, 32.);
        mark_heading(ui, head, tr("On tour"));
        if self.section_link(ui, "tour", head, tr("On tour"), true) {
            self.go(Route::Tour(a.uri.clone(), self.town_place()))
        }
        ui.space(4.);
        let few = &all[..all.len().min(FEW)];
        self.concert_rows(ui, "tour-row", few, false, f64::NEG_INFINITY)
    }
    /// All dates of an artist, and first those near the town of the listener.
    pub fn tour_page(&mut self, ui: &mut Ui, t: &Tour) {
        ui.spacing = 0.;
        page_title(ui, tr("On tour"));
        if !t.artist.name.is_empty() {
            let a = row(ui, 26.);
            let w = ui.ctx.measure(&t.artist.name, 15., Weight::Semibold).x + 2.;
            if link_text_ex(ui, "tour-artist", sub(a, 0., 0., w.min(a.width()), 22.), &t.artist.name, 15., Weight::Semibold, muted_color()).0 {
                self.go(Route::item(&t.artist.uri))
            }
        }
        let all = ahead(&t.all);
        if all.is_empty() {
            state(ui, Icon::Calendar, tr("No concerts are planned"), tr("Spotify lists none for this artist right now."), None);
            return;
        }
        let since = self.v.transition_at.max(0.);
        ui.space(14.);
        match self.extra.town.clone() {
            Some(town) => {
                let near = ahead(&t.near);
                section_title(ui, &tf("Near {town}", &[("town", &town.name)]));
                ui.space(4.);
                if near.is_empty() {
                    para(ui, tr("Nothing near this town."));
                    ui.space(8.)
                } else {
                    self.concert_rows(ui, "near", &near, false, since)
                }
                ui.space(8.);
                self.to_events(ui, tr("All live events there"));
                ui.space(20.);
                section_title(ui, tr("All dates"));
                ui.space(4.)
            }
            None => {
                self.to_events(ui, tr("Choose a town to see what is near you"));
                ui.space(14.)
            }
        }
        self.concert_rows(ui, "date", &all, false, since);
        ui.space(24.)
    }
    fn to_events(&mut self, ui: &mut Ui, label: &str) {
        let a = row(ui, 24.);
        let w = ui.ctx.measure(label, 14., Weight::Semibold).x + 2.;
        if link_text_ex(ui, "to-events", sub(a, 0., 0., w.min(a.width()), 22.), label, 14., Weight::Semibold, accent_color()).0 {
            self.go(Route::Concerts)
        }
    }

    /// The page of one concert.
    pub fn concert_page(&mut self, ui: &mut Ui, p: &ConcertPage) {
        ui.spacing = 0.;
        let c = &p.concert;
        let whole = ui.available_width();
        let z = if whole < 520. { 128. } else { 200. };
        let a = row(ui, z);
        let art = sub(a, 0., 0., z, z);
        if c.art.sources.is_empty() {
            leaf(ui, art, &c.at, 0.)
        } else {
            self.cover(ui, art, &c.art, false, Icon::Calendar);
            // The day lies on the picture, on a ground of its own.
            let day = sub(art, 10., 10., 50., 52.);
            let ground = if text_color().luma() < 0.5 { Color::WHITE } else { Color::hex(0x161618) };
            ui.painter().fill(day, round(), ground.fade(0.86));
            leaf(ui, day, &c.at, 0.)
        }
        let gap = if z < 200. { 16. } else { 26. };
        let b = sub(a, z + gap, 0., whole - z - gap, z);
        let size = if z < 200. { 20. } else { 30. };
        let l = clamp(ui, &c.title, size, Weight::Bold, b.width(), 2);
        mark_heading(ui, sub(b, 0., 0., b.width(), l.size.y), &c.title);
        ui.painter().text(vec2(b.left(), b.top()), &l, text_color());
        let mut y = l.size.y + 8.;
        let when = joined(&[&joined(&[weekday(&c.at), &pages::day(&c.at, true)], ", "), c.time()], " · ");
        let doors = if p.doors.is_empty() { String::new() } else { tf("Doors open at {time}", &[("time", &p.doors)]) };
        let place = joined(&[&c.venue, &c.city, if p.region == c.city { "" } else { &p.region }], ", ");
        let small = joined(&[&doors, &p.age], " · ");
        for (said, color, weight) in [(&when, text_color(), Weight::Semibold), (&place, muted_color(), Weight::Medium), (&small, muted_color(), Weight::Regular)] {
            if !said.is_empty() && y + 20. <= z {
                text(ui, sub(b, 0., y, b.width(), 20.), said, 14., weight, color);
                y += 22.
            }
        }
        let first = p.offers.first().filter(|o| !o.gone && !c.canceled);
        // Below the head where there is no room next to the picture.
        let line = if z < 200. {
            ui.space(14.);
            row(ui, 38.)
        } else {
            sub(b, 0., z - 38., b.width(), 38.)
        };
        let mut x = 0.;
        if c.canceled {
            let label = tr("Canceled");
            let w = ui.ctx.measure(label, 14., Weight::Bold).x + 26.;
            let red = Color::hex(0xff5252);
            ui.painter().fill(sub(line, 0., 4., w, 30.), Corner::Capsule, red.fade(0.16));
            center(ui, sub(line, 0., 4., w, 30.), label, 14., Weight::Bold, red);
            x = w + 8.
        }
        if let Some(o) = first {
            let label = tr("Get tickets");
            let w = button_width(ui, label, 14., 51., 112.);
            if pill(ui, "tickets", sub(line, 0., 0., w, 38.), label, Some(Icon::Share), true) {
                ui.ctx.host_commands.push(HostCommand::OpenUrl(o.link.clone()))
            }
            x = w + 8.
        }
        if icon(ui, "concert-link", sub(line, x, 0., 38., 38.), Icon::Link, tr("Copy link"), false) {
            ui.ctx.copy_text(&link(&c.uri));
            ui.ctx.toast(Some(Icon::Copy), tr("Link copied"))
        }
        if !p.offers.is_empty() {
            ui.space(26.);
            section_title(ui, tr("Tickets"));
            ui.space(4.);
            for (n, o) in p.offers.iter().enumerate() {
                self.offer(ui, n, o)
            }
            ui.space(6.);
            para(ui, tr("Others sell them. Their pages open in your browser."))
        }
        let lineup: Vec<Card> = p
            .artists
            .iter()
            .filter(|(a, _)| !a.uri.is_empty())
            .map(|(a, art)| Card { uri: a.uri.clone(), kind: EntityKind::Artist, title: a.name.clone(), subtitle: "Artist".into(), art: art.clone(), color: None, round: true, track: None })
            .collect();
        ui.space(8.);
        self.shelf_strip(ui, "Lineup", &lineup);
        let related = ahead(&p.related);
        if !related.is_empty() {
            ui.space(24.);
            section_title(ui, tr("More concerts"));
            ui.space(4.);
            self.concert_rows(ui, "related", &related, true, self.v.transition_at.max(0.))
        }
        ui.space(24.)
    }
    fn offer(&mut self, ui: &mut Ui, n: usize, o: &rustify_core::concerts::Offer) {
        let b = row(ui, 52.);
        let b = sub(b, 0., 0., b.width().min(560.), 48.);
        let said = if o.gone { tr("Sold out").to_owned() } else if o.price.is_empty() { String::new() } else { tf("From {price}", &[("price", &o.price)]) };
        let (r, h) = hit(ui, ("offer", n), b, &joined(&[&o.seller, &said], ", "));
        let d = press(ui, &r);
        ui.painter().fill(b, round() + 2., text_color().fade(0.055 + 0.05 * h + 0.03 * d));
        let w = ui.ctx.measure(&said, 13.5, Weight::Medium).x;
        text(ui, sub(b, 16., 0., (b.width() - w - 72.).max(20.), 48.), &o.seller, 14.5, Weight::Semibold, if o.gone { muted_color() } else { text_color() });
        right(ui, sub(b, b.width() - w - 44., 0., w + 2., 48.), &said, 13.5, Weight::Medium, muted_color());
        ui.painter().icon(vec2(b.right() - 20., b.center().y), 15., Icon::Share, muted_color().lerp(text_color(), h));
        if r.clicked() {
            ui.ctx.host_commands.push(HostCommand::OpenUrl(o.link.clone()))
        }
    }

    /// What is on near a town.
    pub fn concerts_page(&mut self, ui: &mut Ui) {
        ui.spacing = 0.;
        page_title(ui, tr("Live events"));
        self.town_line(ui);
        let looks = self.extra.town.is_none() || self.v.concerts.looks;
        self.town_search(ui, looks);
        let Some(town) = self.extra.town.clone() else { return };
        ui.space(14.);
        self.span_chips(ui);
        ui.space(18.);
        self.want_events(ui.ctx.time);
        let c = &self.v.concerts;
        if c.trouble.is_some() {
            let detail = if c.trouble == Some(Trouble::Away) { tr("Spotify could not be reached.") } else { tr("Spotify did not say what is on there.") };
            if state(ui, Icon::Calendar, tr("No answer"), detail, Some((tr("Try again"), Icon::Repeat))) {
                self.v.concerts.about = None
            }
            return;
        }
        let since = c.came;
        // It is given back below, so that nothing has to be copied for each picture.
        let Some(feed) = self.v.concerts.feed.take() else { return skeleton(ui, 0., ROW + GAP.y) };
        self.event_lists(ui, &town, &feed, since);
        let next = feed.next.is_some();
        self.v.concerts.feed = Some(feed);
        if next {
            let a = row(ui, 56.);
            if a.top() < ui.clip.bottom() + 500. {
                self.want_more_events();
                sized_spinner(ui, a.center(), 0.8, 9.)
            }
        }
        ui.space(24.)
    }
    fn event_lists(&mut self, ui: &mut Ui, town: &Town, feed: &Events, since: f64) {
        let (picked, all) = (ahead(&feed.picked), ahead(&feed.all));
        if picked.is_empty() && all.is_empty() {
            state(ui, Icon::Calendar, &tf("Nothing is listed near {town}", &[("town", &town.name)]), tr("Try another town or more days."), None);
            return;
        }
        if !picked.is_empty() {
            section_title(ui, tr("Picked for you"));
            ui.space(4.);
            self.concert_rows(ui, "picked", &picked[..picked.len().min(FEW)], true, since);
            ui.space(22.)
        }
        if !all.is_empty() {
            section_title(ui, tr("All events"));
            ui.space(4.);
            self.concert_rows(ui, "event", &all, true, since)
        }
    }
    /// The town that is set, with the button for another one. Without a town why one is needed.
    fn town_line(&mut self, ui: &mut Ui) {
        let Some(town) = self.extra.town.clone() else {
            ui.space(2.);
            para(ui, tr("Choose a town to see what is on near it. Rustify never looks up where you are. It keeps the town on this computer, and sends it to Spotify only to ask for concerts."));
            return ui.space(6.);
        };
        let a = row(ui, 40.);
        ui.painter().icon(vec2(a.left() + 9., a.center().y), 18., Icon::Locate, accent_color());
        let looks = self.v.concerts.looks;
        let (change, forget) = (if looks { tr("Cancel") } else { tr("Change town") }, tr("Forget town"));
        let w = [button_width(ui, change, 13.5, 28., 60.), button_width(ui, forget, 13.5, 28., 60.)];
        let name = ui.ctx.measure(&town.whole, 16., Weight::Semibold).x.min((a.width() - 30. - w[0] - w[1] - 28.).max(60.));
        text(ui, sub(a, 28., 0., name + 1., 40.), &town.whole, 16., Weight::Semibold, text_color());
        let x = 28. + name + 16.;
        if chip(ui, "town-change", sub(a, x, 5., w[0], 30.), change, 13.5, false) {
            let c = &mut self.v.concerts;
            (c.looks, c.focus) = (!looks, !looks);
            c.query.clear()
        }
        if chip(ui, "town-forget", sub(a, x + w[0] + 8., 5., w[1], 30.), forget, 13.5, false) {
            self.set_town(ui.ctx, None)
        }
    }
    fn set_town(&mut self, ctx: &mut Context, town: Option<Town>) {
        let c = &mut self.v.concerts;
        (c.looks, c.about, c.feed, c.trouble, c.busy) = (false, None, None, None, false);
        c.request += 1;
        c.query.clear();
        ctx.set_focus(None);
        self.extra.town = town;
        self.save();
        ctx.request_repaint()
    }
    fn span_chips(&mut self, ui: &mut Ui) {
        let widths = SPANS.map(|(_, s)| ui.ctx.measure(tr(s), 13.5, Weight::Semibold).x + 28.);
        let at = flow(&widths, 8., ui.available_width());
        let a = row(ui, 32. + 40. * at.last().map_or(0, |p| p.1) as f32);
        let items: Vec<(Rect, &str)> = SPANS.iter().zip(&at).zip(widths).map(|(((_, s), p), w)| (sub(a, p.0, p.1 as f32 * 40., w, 32.), tr(s))).collect();
        let on = SPANS.iter().position(|(s, _)| *s == self.v.concerts.span);
        if let Some(n) = choose(ui, Choices::Chips, &items, 13.5, on) {
            self.v.concerts.span = SPANS[n].0
        }
    }
    /// The field for a town and what it found.
    fn town_search(&mut self, ui: &mut Ui, looks: bool) {
        const FIELD: f32 = 42.;
        const LINE: f32 = 46.;
        let time = ui.ctx.time;
        let query = self.v.concerts.query.trim().to_owned();
        let known = self.v.concerts.found.as_ref().filter(|f| !query.is_empty() && (f.0 == query || self.v.concerts.asked != f.0));
        let failed = known.is_some_and(|f| f.1.is_none());
        let list: Vec<Town> = known.and_then(|f| f.1.as_ref()).map_or(Vec::new(), |t| t.iter().take(FOUND).cloned().collect());
        let waits = !query.is_empty() && self.v.concerts.found.as_ref().is_none_or(|f| f.0 != query);
        let lines = if query.is_empty() || waits && list.is_empty() { 0 } else { list.len().max(1) };
        let tuning = match css::skin() {
            Skin::Glass => Tuning::new(0.5, 0.78),
            Skin::Spotify => Tuning::new(0.2, 1.),
            Skin::Apple => Tuning::new(0.46, 1.),
        };
        let id = ui.make_id("town-search");
        let open = ui.ctx.animate_bool(id, looks, tuning).clamp(0., 1.);
        let h = ui.ctx.animate(id.with("tall"), FIELD + if lines > 0 { 8. + lines as f32 * LINE } else { 0. }, tuning).max(0.);
        if open < 0.004 {
            return;
        }
        let a = row(ui, (h + 12.) * open);
        let old = ui.opacity;
        ui.opacity *= smoothstep(0.3, 1., open);
        let a = sub(a, 0., lerp(-4., 12., open), a.width().min(460.), h);
        let c = &mut self.v.concerts;
        let mut taken = |key| c.typing && ui.ctx.input.take_key(key);
        let (down, up, enter, away) = (taken(Key::Down), taken(Key::Up), taken(Key::Enter), taken(Key::Escape));
        let field = sub(a, 0., 0., a.width(), FIELD);
        let r = ui.in_rect("town-field", field, |ui| ui.add(TextEdit::new(&mut c.query).search().hint(tr("Search for a town")).width(field.width()).corner(14.)));
        if std::mem::take(&mut c.focus) {
            ui.ctx.set_focus(Some(r.id))
        }
        c.typing = r.focused;
        if r.changed {
            (c.typed, c.at) = (time, 0)
        }
        if away {
            c.looks = false;
            c.query.clear();
            ui.ctx.set_focus(None)
        }
        if query.len() > 1 && query != c.asked {
            if time - c.typed >= TYPED {
                c.asked = query.clone();
                self.jobs.towns(query.clone())
            } else {
                ui.ctx.request_repaint_after(Duration::from_secs_f64(TYPED))
            }
        }
        if waits && query.len() > 1 {
            sized_spinner(ui, vec2(field.right() - 22., field.center().y), 0.7, 8.)
        }
        c.at = (c.at + down as usize).saturating_sub(up as usize).min(list.len().saturating_sub(1));
        let (at, typing) = (c.at, c.typing);
        let mut take = enter.then_some(at);
        if list.is_empty() && lines > 0 {
            let said = if failed { tr("Spotify could not be reached.") } else { tr("No town with this name") };
            text(ui, sub(a, 14., FIELD + 8., a.width() - 28., LINE), said, 14., Weight::Medium, muted_color())
        }
        for (n, t) in list.iter().enumerate() {
            let b = sub(a, 0., FIELD + 8. + n as f32 * LINE, a.width(), LINE);
            if b.bottom() > a.bottom() + 4. {
                break;
            }
            let (r, hover) = hit(ui, ("town", n), b, &t.whole);
            let marked = (typing && n == at) as u8 as f32;
            ui.painter().fill(b.shrink2(vec2(0., 1.)), round(), text_color().fade(0.08 * hover.max(marked)));
            ui.painter().icon(vec2(b.left() + 22., b.center().y), 16., Icon::Locate, muted_color());
            text(ui, sub(b, 44., 0., b.width() - 56., LINE), &t.whole, 14.5, Weight::Medium, text_color());
            if r.clicked() {
                take = Some(n)
            }
        }
        ui.opacity = old;
        if let Some(t) = take.and_then(|n| list.get(n)).filter(|_| looks) {
            self.set_town(ui.ctx, Some(t.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_concert_says_its_day_and_its_hour() {
        let c = Concert { at: "2027-02-14T19:30".into(), ..Default::default() };
        assert_eq!((month(&c.at), parts(&c.at).2, hour(&c).as_str()), ("Feb", 14, "Sun 19:30"));
        assert_eq!(hour(&Concert { at: "2026-12-28".into(), ..Default::default() }), "Mon");
        assert_eq!(weekday("1970-01-01"), "Thu");
    }
    #[test]
    fn the_next_days_begin_with_today() {
        let day = model::days_from_civil(2026, 12, 27);
        assert_eq!(Span::Any.days(day), None);
        assert_eq!(Span::Week.days(day), Some(("2026-12-27".into(), "2027-01-02".into())));
        assert_eq!(Span::Month.days(day), Some(("2026-12-27".into(), "2027-01-25".into())));
    }
    #[test]
    fn the_tile_for_concerts_is_there_once() {
        let tile = |uri: &str| BrowseCard { uri: uri.into(), title: "x".into(), color: 0, art: Default::default() };
        let uris = |t: Vec<BrowseCard>| t.into_iter().map(|t| t.uri).collect::<Vec<_>>();
        assert_eq!(uris(with_events(vec![tile("spotify:genre:a")])), [URI, "spotify:genre:a"]);
        assert_eq!(uris(with_events(vec![tile("spotify:genre:a"), tile(URI)])), ["spotify:genre:a", URI]);
        // Without an answer there is nothing to browse either.
        assert!(with_events(Vec::new()).is_empty());
        assert_eq!(link("spotify:concert:4abc"), "https://open.spotify.com/concert/4abc");
        for l in [URI, "spotify:app:concerts", "https://open.spotify.com/concerts"] {
            assert_eq!(Route::link(l), Some(Route::Concerts), "{l}");
        }
        for l in ["spotify:concert:4abc", "https://open.spotify.com/intl-de/concert/4abc?si=1"] {
            assert_eq!(Route::link(l), Some(Route::Concert("spotify:concert:4abc".into())), "{l}");
        }
    }
}
