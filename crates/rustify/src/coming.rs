//! Records that are not out yet: their page with a countdown, the card that leads there from the page of the
//! artist, and a word on the day they come out.
use super::*;
use crate::changes::Change;
use crate::i18n::tn;
use crate::menus::Menu;
use crate::motion::Move;
use rustify_core::prerelease::{self, Announced};
use rustify_player::now_secs;
use rust_glass::geometry::lerp;
use serde::{Deserialize, Serialize};

/// Marks the button of the message that a record is out.
pub const OPEN: u64 = u64::MAX - 3;
/// Seconds between two questions whether the days still hold, and until the next try when nobody answers.
const EVERY: u64 = 12 * 3_600;
const LATER: u64 = 600;
/// A window narrower than this has a sign in place of the words on the button of the card.
const WORDS: f32 = 460.;

/// A record that was saved before it came out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub uri: String,
    /// The address it has once it is out, where that is known.
    pub album: String,
    pub title: String,
    pub by: String,
    pub art: String,
    /// When it comes out, in seconds since 1970. 0 while only that it comes is known.
    pub at: u64,
}
impl Waiting {
    fn of(a: &Announced) -> Self {
        let art = a.art.pick(300).unwrap_or_default();
        Self { uri: a.uri.clone(), album: a.album.clone(), title: a.title.clone(), by: a.by(), art, at: a.at.unwrap_or(0) }
    }
    /// Takes over what changed since.
    fn renew(&mut self, a: &Announced) {
        let new = Self::of(a);
        let text = |old: &mut String, new: String| {
            if !new.is_empty() {
                *old = new
            }
        };
        text(&mut self.album, new.album);
        text(&mut self.title, new.title);
        text(&mut self.by, new.by);
        text(&mut self.art, new.art);
        if new.at > 0 {
            self.at = new.at
        }
    }
}
#[derive(Default)]
pub struct Coming {
    /// When the next question is, in seconds, and whether there was an answer since the start.
    next: u64,
    known: bool,
    /// Where the button of the last message leads.
    told: Option<Route>,
}

/// The first of those that are out, taken from the list.
fn take_out(all: &mut Vec<Waiting>, now: u64) -> Option<Waiting> {
    let n = all.iter().position(|w| w.at > 0 && w.at <= now)?;
    Some(all.remove(n))
}
/// Days, hours, minutes and seconds.
fn parts(left: u64) -> [u64; 4] {
    [left / 86_400, left / 3_600 % 24, left / 60 % 60, left % 60]
}
/// How far away the day is, as people say it.
fn away(at: u64, now: u64) -> String {
    match stats::day_of(at) - stats::day_of(now) {
        ..=0 => tr("Today").into(),
        1 => tr("Tomorrow").into(),
        n => tn("In {count} day", "In {count} days", n as u64),
    }
}
/// What stands below the title of a card. One that is not out yet says so.
pub fn card_words(uri: &str, words: &str) -> String {
    let words = strip_html(words);
    let soon = tr("Coming soon");
    match prerelease::is_uri(uri) {
        // An entry of the library says it itself.
        true if words.starts_with(soon) => words,
        true if words.is_empty() => soon.into(),
        true => format!("{soon} · {words}"),
        false => i18n::subtitle(&words),
    }
}

/// A digit, the one before it, and when they changed places.
#[derive(Clone, Copy)]
struct Turn {
    now: char,
    before: char,
    at: f64,
}
/// Digits around `mid`, each of which rolls over into the next.
fn digits(ui: &mut Ui, id: Id, mid: Vec2, s: &str, size: f32) {
    // As wide as the widest, so that nothing moves when a narrow one comes.
    let cell = ui.ctx.measure("0", size, Weight::Bold).x.max(ui.ctx.measure("4", size, Weight::Bold).x) + 0.5;
    let n = s.chars().count();
    let took = motion::secs(Move::Panel, if css::spotify() { 0.16 } else if css::apple() { 0.38 } else { 0.30 });
    let still = ui.ctx.theme.reduce_motion;
    let (tall, before, clip) = (size * 1.24, ui.opacity, ui.clip);
    ui.clip = clip.intersect(Rect::from_center_size(mid, vec2(cell * n as f32 + 4., tall)));
    for (i, c) in s.chars().enumerate() {
        let key = id.with(n - i);
        let time = ui.ctx.time;
        let mut t = ui.ctx.try_get(key).unwrap_or(Turn { now: c, before: c, at: f64::MIN });
        if t.now != c {
            t = Turn { now: c, before: t.now, at: time }
        }
        ui.ctx.set(key, t);
        let x = if still { 1. } else { ((time - t.at) / took).clamp(0., 1.) as f32 };
        let b = Rect::from_center_size(vec2(mid.x + cell * (i as f32 + 0.5 - n as f32 * 0.5), mid.y), vec2(cell + 2., tall));
        let mut draw = |c: char, y: f32, shown: f32| {
            ui.opacity = before * shown;
            center(ui, b.translate(vec2(0., y)), c.encode_utf8(&mut [0; 4]), size, Weight::Bold, WHITE)
        };
        if x >= 1. {
            draw(c, 0., 1.);
            continue;
        }
        let e = 1. - (1. - x).powi(3);
        // Glass goes a little too far and comes back.
        let over = if css::spotify() || css::apple() { 0. } else { (x * std::f32::consts::PI).sin() * 0.10 * (1. - x) };
        let way = tall * if css::spotify() { 0.35 } else { 0.8 };
        draw(t.before, -way * e, 1. - e);
        draw(c, way * (1. - e - over), e);
        ui.ctx.request_repaint()
    }
    (ui.opacity, ui.clip) = (before, clip)
}
/// The time that is left, in tiles that come in one after the other.
fn tiles(ui: &mut Ui, id: Id, a: Rect, left: u64) {
    let gap = if a.width() < pages::TIGHT { 8. } else { 12. };
    let w = tile_width(a.width());
    let took = motion::secs(Move::Page, if css::spotify() { 0.22 } else { 0.42 });
    let time = ui.ctx.time;
    let since: f64 = ui.ctx.try_get(id).unwrap_or(time);
    ui.ctx.set(id, since);
    let old = ui.opacity;
    let numbers = parts(left);
    for (n, name) in [tr("Days"), tr("Hours"), tr("Minutes"), tr("Seconds")].into_iter().enumerate() {
        let x = if ui.ctx.theme.reduce_motion { 1. } else { ((time - since - n as f64 * 0.05) / took).clamp(0., 1.) as f32 };
        if x < 1. {
            ui.ctx.request_repaint()
        }
        let e = 1. - (1. - x).powi(3);
        let b = sub(a, n as f32 * (w + gap), 0., w, a.height()).translate(vec2(0., if css::spotify() { 0. } else { 16. * (1. - e) }));
        ui.opacity = old * e;
        card(ui, id.with(("tile", n)), b, if css::spotify() { 8. } else { 16. }, 0.);
        let s = if n == 0 { numbers[0].to_string() } else { format!("{:02}", numbers[n]) };
        let size: f32 = if w < 96. { 27. } else { 40. };
        // Many days are as large as fits.
        let size = size.min((w - 16.) / (s.len() as f32 * 0.62));
        digits(ui, id.with(("digits", n)), vec2(b.center().x, b.top() + a.height() * 0.42), &s, size);
        let low = Rect { min: vec2(b.left() + 4., b.bottom() - if w < 96. { 25. } else { 31. }), max: vec2(b.right() - 4., b.bottom() - 9.) };
        let small = if ui.ctx.measure(name, 12.5, Weight::Medium).x > low.width() { 10.5 } else { 12.5 };
        center(ui, low, name, small, Weight::Medium, MUTED)
    }
    ui.opacity = old
}
fn tile_width(whole: f32) -> f32 {
    let gap = if whole < pages::TIGHT { 8. } else { 12. };
    ((whole - 3. * gap) / 4.).min(136.).floor()
}

impl Desk {
    /// Every page that knows of one of them.
    fn announced(&self, uri: &str) -> Option<&Announced> {
        self.pages.values().find_map(|p| match p.as_ref() {
            Page::Coming(a) if a.uri == uri => Some(a),
            Page::Artist(a) | Page::Records(a) => a.coming.as_deref().filter(|c| c.uri == uri),
            _ => None,
        })
    }
    /// What saving it changes.
    pub fn pre_save(&self, uri: &str, name: &str) -> LibraryItem {
        let known = self.announced(uri);
        LibraryItem {
            uri: uri.into(),
            kind: LibraryKind::Album,
            name: name.into(),
            subtitle: known.map(Announced::by).unwrap_or_default(),
            art: known.map(|a| a.art.clone()).unwrap_or_default(),
            color: known.and_then(|a| a.color),
            ..Default::default()
        }
    }
    /// A page came that may say whether one of them is saved, and when it comes out.
    pub fn met_coming(&mut self, p: &Page) {
        match p {
            Page::Coming(a) => {
                let Some(saved) = a.saved else { return };
                self.v.membership.insert(a.uri.clone(), saved);
                self.wait_for(&a.uri, saved, Some(Waiting::of(a)))
            }
            Page::Artist(a) => {
                if let Some(next) = &a.coming {
                    self.check_saved(&next.uri)
                }
            }
            _ => (),
        }
    }
    /// One was saved, or that was taken back.
    pub fn keep_coming(&mut self, c: &Change) {
        let Change::Save(i, on) = c else { return };
        if !prerelease::is_uri(&i.uri) {
            return;
        }
        let known = self.announced(&i.uri).map(Waiting::of);
        let known = known.unwrap_or_else(|| Waiting { uri: i.uri.clone(), title: i.name.clone(), by: i.subtitle.clone(), ..Default::default() });
        self.wait_for(&i.uri, *on, Some(known));
        // The day may not be known yet.
        self.v.coming.next = 0
    }
    fn wait_for(&mut self, uri: &str, on: bool, known: Option<Waiting>) {
        let before = self.extra.pre_saved.clone();
        self.extra.pre_saved.retain(|w| w.uri != uri);
        self.extra.pre_saved.extend(known.filter(|_| on));
        if self.extra.pre_saved != before {
            self.save()
        }
    }
    /// Says that a record is out once its time has come. Called again and again, also while the window is away.
    pub fn tell_coming(&mut self, ctx: Option<&mut Context>) {
        if self.extra.pre_saved.is_empty() {
            return;
        }
        let now = now_secs();
        if now >= self.v.coming.next {
            self.v.coming.next = now + LATER;
            self.jobs.announced(self.extra.pre_saved.iter().map(|w| w.uri.clone()).collect())
        }
        // The day may have moved while the program was closed.
        if !self.v.coming.known && self.extra.pre_saved.iter().all(|w| w.at + 2 * LATER > now) {
            return;
        }
        let Some(w) = take_out(&mut self.extra.pre_saved, now) else { return };
        self.save();
        let uri = if w.album.is_empty() { w.uri } else { w.album };
        self.v.coming.told = Some(Route::item(&uri));
        // The library has the record itself from now on.
        self.reload(Route::library());
        match ctx.filter(|_| !self.v.behind) {
            Some(ctx) => {
                let text = if w.by.is_empty() { tf("{album} is out now", &[("album", &w.title)]) } else { tf("{album} by {artist} is out now", &[("album", &w.title), ("artist", &w.by)]) };
                ctx.toast_action(Some(Icon::Sparkles), text, tr("Open"), OPEN)
            }
            None => {
                let art = ImageSet { sources: vec![ImageSource { url: w.art, width: Some(300), height: Some(300) }] };
                let text = if w.by.is_empty() { tr("Out now").into() } else { format!("{} · {}", tr("Out now"), w.by) };
                self.note(Some(&Track { uri, title: w.title, art, ..Default::default() }), &text)
            }
        }
    }
    pub fn took_announced(&mut self, found: Vec<Announced>) {
        self.v.coming.known = true;
        self.v.coming.next = now_secs() + EVERY;
        let before = self.extra.pre_saved.clone();
        let all = &mut self.extra.pre_saved;
        for a in &found {
            match a.saved {
                Some(false) => all.retain(|w| w.uri != a.uri),
                _ => all.iter_mut().filter(|w| w.uri == a.uri).for_each(|w| w.renew(a)),
            }
        }
        if self.extra.pre_saved != before {
            self.save()
        }
    }
    pub fn open_told(&mut self) {
        if let Some(r) = self.v.coming.told.take() {
            self.go(r)
        }
    }

    /// The button that saves it for the day it comes out. Returns how wide it is.
    fn pre_save_button(&mut self, ui: &mut Ui, at: Rect, a: &Announced) -> f32 {
        let saved = self.saved(&a.uri);
        let (label, i) = if saved { (tr("Pre-saved"), Icon::Check) } else { (tr("Pre-save"), Icon::Plus) };
        let wide = button_width(ui, label, 14., 51., 112.);
        // The words change, and the button goes along.
        let w = ui.ctx.animate(Id::new(("pre-save", &a.uri)), wide, motion::tune(Move::Menus, if css::spotify() { motion::SWIFT } else { Tuning::SMOOTH })).round();
        let b = sub(at, 0., 0., w, at.height());
        let pressed = if css::apple() { apple::capsule(ui, "pre-save", b, label, i) } else { pill(ui, "pre-save", b, label, Some(i), !saved) };
        if pressed {
            self.change(ui.ctx, Change::Save(self.pre_save(&a.uri, &a.title), !saved))
        }
        w
    }
    /// What can be done with it: saved before it is out, and opened after that.
    fn coming_buttons(&mut self, ui: &mut Ui, c: Rect, a: &Announced, out: bool) {
        let c = sub(c, 0., 0., c.width(), 36.);
        let w = if out && !a.album.is_empty() {
            let label = tr("Go to album");
            let b = sub(c, 0., 0., button_width(ui, label, 14., 51., 112.), 36.);
            let pressed = if css::apple() { apple::capsule(ui, "album", b, label, Icon::ChevronRight) } else { pill(ui, "album", b, label, Some(Icon::ChevronRight), true) };
            if pressed {
                self.go(Route::item(&a.album))
            }
            b.width()
        } else {
            self.pre_save_button(ui, c, a)
        };
        // The bar above the page has the menu there.
        if !css::apple() && icon(ui, "more", sub(c, w + 8., -2., 40., 40.), Icon::Ellipsis, tr("More options"), false) {
            self.popup(ui.ctx, Menu::Details(a.uri.clone(), a.title.clone(), false))
        }
    }
    /// The page of a record that is not out yet.
    pub fn coming(&mut self, ui: &mut Ui, a: &Announced) {
        ui.spacing = 0.;
        let now = session::now_ms();
        let left = a.at.map(|at| (at * 1000).saturating_sub(now));
        let out = left == Some(0);
        let day = a.at.map(|at| pages::day(&stats::iso(stats::day_of(at)), true)).unwrap_or_default();
        let kind = tr(&a.kind);
        let when = if day.is_empty() { tr("Coming soon").into() } else if out { day } else { tf("Comes out {date}", &[("date", &day)]) };
        let songs = (!a.tracks.is_empty()).then(|| tn("{count} song", "{count} songs", a.tracks.len() as u64));
        let facts = [(!css::spotify()).then(|| kind.to_owned()), Some(when), songs].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let names = Track { artists: a.artists.clone(), artist_names: a.by(), ..Default::default() };
        let id = Id::new(("coming", &a.uri));
        if css::apple() {
            let z = self.page_cover(ui.available_width());
            let r = row(ui, z);
            self.hero_cover(ui, sub(r, 7., 0., z, z), &a.art, false, Icon::Music);
            let b = Rect { min: vec2(r.left() + z + 39., r.top()), max: vec2(r.right() - 12., r.bottom()) };
            let w = b.width();
            let large = ((z - 170.) / 50.).clamp(0., 1.);
            let (size, line) = (lerp(19., 26., large), lerp(24., 31., large));
            let l = clamp(ui, &a.title, size, Weight::Bold, w, 2);
            let y = (z * 0.15 - (l.size.y - line) * 0.5).max(0.);
            mark_heading(ui, sub(b, 0., y, w, l.size.y), &a.title);
            ui.painter().text(vec2(b.left(), (b.top() + y).round()), &l, text_color());
            let y = y + l.size.y;
            self.artist_line_in(ui, id.with("by"), sub(b, 0., y, w, line), &names, size * 0.85, Weight::Regular, accent_color());
            text(ui, sub(b, 0., y + line + 3., w, 18.), &facts, 11.5, Weight::Semibold, MUTED);
            self.coming_buttons(ui, sub(b, 0., z - 36., w, 36.), a, out)
        } else {
            let (b, z, line) = self.small_head(ui, (&a.art, false, Icon::Music), kind, &a.title, (26., 20.));
            let w = b.width();
            let quiet = if css::spotify() { WHITE } else { MUTED };
            self.artist_line_in(ui, id.with("by"), sub(b, 0., line, w, 20.), &names, 14., Weight::Regular, quiet);
            text(ui, sub(b, 0., line + 20., w, 20.), &facts, 14., Weight::Regular, quiet);
            self.coming_buttons(ui, sub(b, 0., z - 40., w, 40.), a, out)
        }
        ui.space(if css::apple() { 28. } else { 24. });
        if let Some(left) = left {
            self.countdown(ui, id, left)
        }
        let words = match (out, self.saved(&a.uri)) {
            (true, _) => "",
            (_, true) => tr("Spotify adds it to your library when it comes out, and Rustify tells you."),
            _ => tr("Pre-save it, and Spotify adds it to your library when it comes out."),
        };
        para(ui, words);
        self.coming_songs(ui, a);
        ui.space(16.);
        para(ui, &a.copyright)
    }
    /// The time that is left, or that there is none.
    fn countdown(&mut self, ui: &mut Ui, id: Id, left: u64) {
        let out = left == 0;
        let tuning = if css::spotify() { motion::SWIFT } else { Tuning::SMOOTH };
        let k = ui.ctx.animate_bool(id.with("out"), out, motion::tune(Move::Panel, tuning)).clamp(0., 1.);
        let whole = ui.available_width();
        let tall = if tile_width(whole) < 96. { 76. } else { 104. };
        let a = row(ui, lerp(tall, 40., k));
        let old = ui.opacity;
        if k < 0.99 {
            // A little late rather than a second too early.
            let secs = left.div_ceil(1000);
            // One goes before the other comes.
            ui.opacity = old * (1. - 1.9 * k).max(0.);
            tiles(ui, id.with("left"), sub(a, 0., 0., whole, tall), secs);
            if !out {
                ui.ctx.request_repaint_after(Duration::from_millis(left - (secs - 1) * 1000 + 4))
            }
        }
        if k > 0.01 {
            ui.opacity = old * ((k - 0.5) / 0.5).max(0.);
            let b = a.translate(vec2(0., if ui.ctx.theme.reduce_motion { 0. } else { 14. * (1. - k) }));
            text(ui, sub(b, 0., 0., whole, 40.), tr("Out now"), 28., Weight::Bold, WHITE)
        }
        ui.opacity = old;
        ui.space(16.)
    }
    /// Its songs, as far as they are known. Some may be out already, and only those play.
    fn coming_songs(&mut self, ui: &mut Ui, a: &Announced) {
        if a.tracks.is_empty() {
            return;
        }
        ui.space(28.);
        section_title(ui, tr("Songs"));
        ui.space(4.);
        let by = a.by();
        for (n, t) in a.tracks.iter().enumerate() {
            // Only names that say more than the one at the top have a line of their own.
            let others = !t.artist_names.is_empty() && t.artist_names != by;
            let b = row(ui, if others { 56. } else { 44. });
            let round = if css::spotify() { 4. } else { 10. };
            let (w, mid) = (b.width(), b.center().y);
            let mut hover = 0.;
            if t.playable {
                let (r, h) = hit(ui, ("song", n), b, &t.title);
                hover = h;
                ui.painter().fill(b, round, text_color().fade(0.08 * h));
                if r.clicked() {
                    if self.current(&t.uri) { self.toggle() } else { self.single(t) }
                }
            }
            let here = Rect::from_center_size(vec2(b.left() + 22., mid), vec2(36., 20.));
            if hover > 0. {
                let i = if self.playing(&t.uri) { Icon::Pause } else { Icon::Play };
                ui.painter().icon(here.center(), 15., i, text_color().fade(hover))
            }
            let old = ui.opacity;
            ui.opacity = old * (1. - hover);
            center(ui, here, &(n + 1).to_string(), 14., Weight::Regular, MUTED);
            // What cannot be heard yet steps back.
            ui.opacity = old * if t.playable { 1. } else { 0.72 };
            let time = if t.duration_ms > 0 { format_ms(t.duration_ms) } else { String::new() };
            right(ui, sub(b, w - 72., 0., 60., b.height()), &time, 13.5, Weight::Regular, MUTED);
            let (x, room) = (52., w - 52. - 84.);
            let line = if others { sub(b, x, 8., room, 20.) } else { sub(b, x, 12., room, 20.) };
            let mark = if t.explicit { 20. } else { 0. };
            let title = ui.ctx.measure(&t.title, 14.5, Weight::Medium).x.min(room - mark);
            let color = if self.current(&t.uri) && t.playable { accent_color() } else { WHITE };
            text(ui, Rect { max: vec2(line.left() + room - mark, line.bottom()), ..line }, &t.title, 14.5, Weight::Medium, color);
            if t.explicit {
                apple::explicit(ui, line.left() + title + 7., line.center().y);
            }
            if others {
                text(ui, sub(b, x, 28., room, 18.), &t.artist_names, 13., Weight::Regular, MUTED)
            }
            ui.opacity = old
        }
    }
    /// The next record on the page of its artist.
    pub fn coming_card(&mut self, ui: &mut Ui, a: &ArtistPage) {
        let now = now_secs();
        let Some(next) = a.coming.as_deref().filter(|c| c.at.is_none_or(|at| at > now)) else { return };
        ui.space(if css::apple() { 6. } else { 16. });
        let whole = ui.available_width();
        let line = row(ui, 88.);
        let b = sub(line, 0., 0., whole.min(560.), 88.);
        let (r, h) = hit(ui, ("coming", &next.uri), b, &next.title);
        let down = press(ui, &r);
        let lift = if css::spotify() || css::apple() || ui.ctx.theme.reduce_motion { 0. } else { 2. * down - 3. * h };
        let b = b.translate(vec2(0., lift));
        let round = if css::spotify() { 8. } else if css::apple() { 12. } else { 20. };
        card(ui, ("coming-card", &next.uri), b, round, 0.);
        if h > 0. {
            ui.painter().fill(b, round, text_color().fade(0.05 * h))
        }
        self.cover(ui, sub(b, 12., 12., 64., 64.), &next.art, false, Icon::Music);
        // The sign alone in a narrow window.
        let wide = whole >= WORDS;
        let saved = self.saved(&next.uri);
        let side = if wide {
            let label = if saved { tr("Pre-saved") } else { tr("Pre-save") };
            let w = button_width(ui, label, 14., 51., 112.);
            self.pre_save_button(ui, sub(b, b.width() - w - 14., 26., w, 36.), next);
            w + 28.
        } else {
            let (label, i) = if saved { (tr("Pre-saved"), Icon::Check) } else { (tr("Pre-save"), Icon::Plus) };
            if icon(ui, "pre-save", sub(b, b.width() - 52., 24., 40., 40.), i, label, saved) {
                self.change(ui.ctx, Change::Save(self.pre_save(&next.uri, &next.title), !saved))
            }
            60.
        };
        let w = b.width() - 90. - side;
        let when = next.at.map_or_else(|| tr("Coming soon").into(), |at| away(at, now));
        text(ui, sub(b, 90., 13., w, 18.), &when, 12.5, Weight::Semibold, accent_color());
        text(ui, sub(b, 90., 32., w, 22.), &next.title, 16., Weight::Semibold, WHITE);
        let day = next.at.map(|at| pages::day(&stats::iso(stats::day_of(at)), true));
        let facts = [Some(tr(&next.kind).to_owned()), day].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        text(ui, sub(b, 90., 55., w, 18.), &facts, 13., Weight::Regular, MUTED);
        if r.secondary_clicked {
            self.popup(ui.ctx, Menu::Details(next.uri.clone(), next.title.clone(), false))
        }
        if r.clicked() {
            self.go(Route::item(&next.uri))
        }
        ui.space(8.)
    }
}
impl Jobs {
    /// Asks what is known by now of the records that are waited for.
    pub fn announced(&self, uris: Vec<String>) {
        #[cfg(feature = "lab")]
        if lab::fixture::active() {
            return self.send(Event::Announced(Vec::new()));
        }
        let j = self.clone();
        tokio::spawn(async move {
            if let Some(found) = worker::in_time(prerelease::refresh(&j.api, &uris)).await {
                j.send(Event::Announced(found))
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_is_taken_apart() {
        assert_eq!(parts(0), [0; 4]);
        assert_eq!(parts(59), [0, 0, 0, 59]);
        assert_eq!(parts(86_399), [0, 23, 59, 59]);
        assert_eq!(parts(101 * 86_400 + 3_600 + 61), [101, 1, 1, 1]);
    }
    #[test]
    fn only_what_is_out_is_taken() {
        let one = |uri: &str, at: u64| Waiting { uri: uri.into(), at, ..Default::default() };
        let mut all = vec![one("undated", 0), one("later", 300), one("out", 100), one("too", 200)];
        assert_eq!(take_out(&mut all, 200).unwrap().uri, "out");
        assert_eq!(take_out(&mut all, 200).unwrap().uri, "too");
        assert!(take_out(&mut all, 200).is_none());
        assert_eq!(all.iter().map(|w| w.uri.as_str()).collect::<Vec<_>>(), ["undated", "later"]);
    }
    #[test]
    fn a_moved_day_is_taken_over() {
        let mut w = Waiting { uri: "spotify:prerelease:a".into(), album: "spotify:album:a".into(), title: "Tides".into(), at: 100, ..Default::default() };
        w.renew(&Announced { uri: w.uri.clone(), title: "Tides II".into(), at: Some(500), ..Default::default() });
        assert_eq!((w.at, w.title.as_str(), w.album.as_str()), (500, "Tides II", "spotify:album:a"));
        // An answer without a day changes nothing about it.
        w.renew(&Announced { uri: w.uri.clone(), title: "Tides II".into(), ..Default::default() });
        assert_eq!(w.at, 500);
        // Older files have fewer fields.
        assert_eq!(serde_json::from_str::<Waiting>(r#"{"uri":"spotify:prerelease:a","at":500}"#).unwrap().at, 500);
    }
}
