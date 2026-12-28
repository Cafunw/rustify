//! Songs that fit a playlist of the listener, below its own ones. Each can be added with one press, and a refresh brings
//! others: what was shown once does not come again before the program is started anew.
use super::*;
use changes::Change;
use library::{Rows, PLATE_ART};
use menus::Menu;
use rust_glass::animation::Spring;
use sheet::comes;

/// How many are shown, and how many are asked for at once.
const SHOWN: usize = 10;
const ASKED: usize = 40;
/// How close to the window they have to be before anybody asks for them.
const NEAR: f32 = 500.;
/// How many seconds it takes until somebody who had nothing is asked again.
const AGAIN: f64 = 180.;
/// How long a row takes to go, in seconds.
const GOES: f64 = 0.2;

#[derive(Default)]
pub struct Suggest {
    list: String,
    /// Songs that were not shown yet, and before them those that are.
    pool: Vec<Track>,
    /// Which of them are not in the playlist, and what that was found out for.
    fit: Vec<usize>,
    of: (usize, usize, u64, usize),
    rows: Vec<Line>,
    asks: bool,
    /// The last answer had nothing new, and when that was asked for. It is asked again after a while.
    over: bool,
    since: f64,
    tall: f32,
    /// Where they begin in the window, and in which frame that was.
    top: (u64, f32),
    /// What was shown before a refresh, by the playlist.
    seen: HashMap<String, Vec<String>>,
    /// Songs that go into a playlist as soon as the edit before them is saved.
    adds: Vec<(String, Track)>,
}
struct Line {
    track: Track,
    /// Its place, in rows from the top, and since when it is there.
    y: Spring,
    came: f64,
    nth: usize,
    goes: Option<f64>,
}
/// Asks for songs that fit `list`. `skip` ends with those that matter most.
fn ask(jobs: &Jobs, list: String, last: Option<String>, skip: Vec<String>) {
    let jobs = jobs.clone();
    tokio::spawn(async move {
        #[cfg(feature = "lab")]
        if lab::fixture::active() {
            tokio::time::sleep(lab::fixture::LATENCY).await;
            return jobs.send(Event::Care(care::News::Suggested(list, lab::fixture::suggested(&skip))));
        }
        let sp = SpClient::new(jobs.api.clone());
        let work = rustify_core::suggest::songs_for(&sp, &jobs.api, &list, last.as_deref(), &skip, ASKED);
        let songs = tokio::time::timeout(Duration::from_secs(30), work).await.unwrap_or_default();
        jobs.send(Event::Care(care::News::Suggested(list, songs)))
    });
}
impl Suggest {
    /// Brings the rows to what shall be shown now.
    fn arrange(&mut self, now: f64) {
        let want: Vec<&Track> = self.fit.iter().take(SHOWN).map(|i| &self.pool[*i]).collect();
        for l in self.rows.iter_mut().filter(|l| l.goes.is_none() && !want.iter().any(|t| t.uri == l.track.uri)) {
            l.goes = Some(now)
        }
        let first = self.rows.iter().all(|l| l.goes.is_some());
        for (i, t) in want.iter().enumerate() {
            if !self.rows.iter().any(|l| l.goes.is_none() && l.track.uri == t.uri) {
                self.rows.push(Line { track: (*t).clone(), y: Spring::new(i as f32), came: now + if self.rows.is_empty() { 0. } else { 0.1 }, nth: if first { i } else { 0 }, goes: None })
            }
        }
        self.rows.retain(|l| l.goes.is_none_or(|at| now - at < GOES))
    }
    /// The titles of those that are shown.
    #[cfg(test)]
    pub fn shown(&self) -> Vec<String> {
        self.fit.iter().take(SHOWN).map(|i| self.pool[*i].title.clone()).collect()
    }
    /// Where the songs of the playlist ended in the last frame, if others were below them.
    pub fn begins(&self, ctx: &Context) -> Option<f32> {
        (self.top.0 + 1 >= ctx.frame).then_some(self.top.1)
    }
    /// Those that are seen will not come again.
    fn turn(&mut self) {
        let shown: Vec<String> = self.fit.iter().take(SHOWN).map(|i| self.pool[*i].uri.clone()).collect();
        self.pool.retain(|t| !shown.contains(&t.uri));
        self.fit.clear();
        self.seen.entry(self.list.clone()).or_default().extend(shown);
        self.over = false
    }
}
/// How the rows below one that was added go up.
fn pace() -> Tuning {
    match css::skin() {
        Skin::Glass => Tuning::new(0.44, 0.7),
        Skin::Spotify => Tuning::new(0.22, 1.),
        Skin::Apple => Tuning::new(0.5, 1.),
    }
}
/// The button that adds a song. Its name for a screen reader has the song.
fn add_button(ui: &mut Ui, a: Rect, t: &Track) -> bool {
    let label = tr("Add");
    let (r, h) = hit(ui, ("suggest-add", &t.uri), a, &tf("Add {title}", &[("title", &t.title)]));
    let gel = PressEffect::update(ui.ctx, &r, ui.enabled as u8 as f32);
    let (b, round) = (gel.rect, Corner::Capsule);
    let mut color = text_color();
    match css::skin() {
        Skin::Spotify => ui.painter().stroke(b.expand(0.8 * h), round, 1., Color::white(0.45 + 0.55 * h)),
        Skin::Glass => ui.painter().fill(b, round, Color::white(0.1 + 0.08 * h)),
        Skin::Apple => {
            ui.painter().fill(b, round, Color::white(0.1 + 0.05 * h));
            color = accent_color()
        }
    }
    center(ui, b, label, 13., Weight::Semibold, color);
    r.clicked()
}
impl Desk {
    pub fn suggested(&mut self, list: &str, songs: Vec<Track>) {
        let s = &mut self.v.suggest;
        if s.list != list {
            return;
        }
        s.asks = false;
        let seen = s.seen.get(list);
        let new: Vec<Track> = songs.into_iter().filter(|t| !s.pool.iter().any(|p| p.uri == t.uri) && !seen.is_some_and(|all| all.contains(&t.uri))).collect();
        s.over = new.is_empty();
        s.pool.extend(new)
    }
    /// Sends the songs that were added while another edit was being saved.
    pub fn suggest_tick(&mut self, ctx: &mut Context) {
        if self.pending.is_some() || self.v.suggest.adds.is_empty() {
            return;
        }
        let list = self.v.suggest.adds[0].0.clone();
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.v.suggest.adds).into_iter().partition(|a| a.0 == list);
        self.v.suggest.adds = later;
        self.change(ctx, Change::Add(list, now.into_iter().map(|a| a.1).collect()))
    }
    /// The songs below the playlist `l`, which is one of the listener's.
    pub fn suggestions(&mut self, ui: &mut Ui, l: &PlaylistPage) {
        // One that fills itself would lose what is added by hand.
        if self.extra.no_suggestions || !l.uri.starts_with("spotify:playlist:") || self.smart_of(&l.uri).is_some() {
            return;
        }
        let mut s = std::mem::take(&mut self.v.suggest);
        if s.list != l.uri {
            s = Suggest { list: l.uri.clone(), seen: s.seen, adds: s.adds, ..Default::default() }
        }
        self.draw_suggestions(ui, l, &mut s);
        self.v.suggest = s
    }
    fn draw_suggestions(&mut self, ui: &mut Ui, l: &PlaylistPage, s: &mut Suggest) {
        let now = ui.ctx.time;
        let of = (l.tracks.as_ptr() as usize, l.tracks.len(), self.v.revision, s.pool.len() + 1000 * s.adds.len());
        if s.of != of || s.fit.iter().any(|i| *i >= s.pool.len()) {
            let own: HashSet<&str> = l.tracks.iter().map(|t| t.uri.as_str()).chain(s.adds.iter().filter(|a| a.0 == l.uri).map(|a| a.1.uri.as_str())).collect();
            s.fit = (0..s.pool.len()).filter(|i| !own.contains(s.pool[*i].uri.as_str()) && !self.track_blocked(&s.pool[*i]) && !self.is_ai_song(&s.pool[*i])).collect();
            s.of = of
        }
        s.arrange(now);
        let at = ui.next_pos();
        s.top = (ui.ctx.frame, at.y);
        let near = ui.clip.expand2(vec2(0., NEAR)).contains(vec2(ui.clip.center().x, at.y));
        if near && !s.asks && (!s.over || now - s.since > AGAIN) && s.fit.len() < SHOWN {
            (s.asks, s.since) = (true, now);
            let last = l.tracks.iter().rev().map(|t| &t.uri).find(|u| u.starts_with("spotify:track:")).cloned();
            let skip = l.tracks.iter().map(|t| &t.uri).chain(s.seen.get(&l.uri).into_iter().flatten()).chain(s.pool.iter().map(|t| &t.uri)).cloned().collect();
            ask(&self.jobs, l.uri.clone(), last, skip)
        }
        let turned = s.seen.contains_key(&l.uri);
        // Before the first answer there is only a sign that it is on its way, and without one there is nothing.
        let there = !s.fit.is_empty() || turned && (s.asks || s.over) || !s.rows.is_empty();
        let shown = ui.ctx.animate_bool(ui.make_id(("suggest", &l.uri)), there, Tuning::SMOOTH).clamp(0., 1.);
        if !there && shown < 0.01 {
            if s.asks {
                let a = row(ui, 96.);
                sized_spinner(ui, a.center(), 0.8, 8.)
            }
            return;
        }
        let old = ui.opacity;
        ui.opacity *= shown;
        ui.space(34.);
        let head = row(ui, 36.);
        let title = tr("Recommended songs");
        let refresh = tr("Refresh");
        let w = button_width(ui, refresh, 13.5, 48., 90.);
        let b = sub(head, 0., 2., head.width() - w - 54., 32.);
        mark_heading(ui, b, title);
        text(ui, b, title, section_size(), Weight::Bold, WHITE);
        let enabled = ui.enabled;
        ui.enabled &= !s.asks;
        if pill(ui, "suggest-refresh", sub(head, head.width() - w - 40., 1., w, 34.), refresh, Some(Icon::Repeat), false) {
            s.turn();
            s.of = Default::default();
            ui.ctx.request_repaint()
        }
        ui.enabled = enabled;
        if icon(ui, "suggest-hide", sub(head, head.width() - 34., 1., 34., 34.), Icon::EyeOff, tr("Hide recommended songs"), false) {
            self.extra.no_suggestions = true;
            self.save();
            ui.ctx.toast(Some(Icon::EyeOff), tr("Recommended songs are hidden now. You can turn them on again in the settings."))
        }
        ui.space(8.);
        let h = if css::apple() { 50. } else { self.look.row };
        let count = s.fit.len().min(SHOWN);
        // It does not get shorter while others are on their way.
        if count > 0 || s.asks || s.over {
            s.tall = if s.asks { s.tall.max(count.max(3) as f32) } else { count.max(1) as f32 }
        }
        let tall = ui.ctx.animate(ui.make_id("suggest-tall"), s.tall, Tuning::new(0.3, 1.));
        let area = row(ui, tall.max(0.) * h);
        if count == 0 {
            if s.asks {
                sized_spinner(ui, vec2(area.center().x, area.top() + h), 0.9, 8.)
            } else if s.over {
                text(ui, sub(area, 0., 0., area.width(), h), tr("There are no more songs for now."), 14., Weight::Regular, MUTED)
            }
        }
        let songs: Vec<Track> = s.rows.iter().map(|l| l.track.clone()).collect();
        let list = Rows { name: title, uri: "", tracks: &songs, order: None, own: None, added_by: None, limit: usize::MAX, art: true };
        let mut add = None;
        for (n, line) in s.rows.iter_mut().enumerate() {
            if let Some(place) = s.fit.iter().take(SHOWN).position(|i| s.pool[*i].uri == line.track.uri) {
                let tuning = ui.ctx.tuning(pace());
                if line.y.step_within(place as f32, tuning, ui.ctx.dt, 0.002) {
                    ui.ctx.request_repaint()
                }
            }
            let (opacity, off) = match line.goes {
                Some(at) => {
                    ui.ctx.request_repaint();
                    let t = ((now - at) / GOES).clamp(0., 1.) as f32;
                    (1. - t, if css::spotify() || ui.ctx.theme.reduce_motion { 0. } else { -16. * t })
                }
                None => {
                    let t = comes(ui, now - line.came, line.nth);
                    (t.clamp(0., 1.), 14. * (1. - t))
                }
            };
            let b = sub(area, 0., line.y.value * h + off, area.width(), h - if css::spotify() { 0. } else { 2. });
            if !b.intersects(&ui.clip) || opacity < 0.01 {
                continue;
            }
            let (whole, enabled) = (ui.opacity, ui.enabled);
            ui.opacity *= opacity;
            ui.enabled &= line.goes.is_none();
            if self.suggested_row(ui, b, &list, n) {
                add = Some(line.track.clone())
            }
            (ui.opacity, ui.enabled) = (whole, enabled)
        }
        ui.opacity = old;
        if let Some(t) = add {
            s.adds.push((l.uri.clone(), t));
            ui.ctx.request_repaint()
        }
    }
    /// Draws song `n` of `list`. Returns whether it shall be added.
    fn suggested_row(&mut self, ui: &mut Ui, b: Rect, list: &Rows, n: usize) -> bool {
        let t = &list.tracks[n];
        let id = ui.make_id(("suggest-row", &t.uri));
        let menu = Menu::track(t.clone(), None);
        self.v.right_targets.push((b, menu.clone()));
        let name = item_title(&t.uri, &t.title);
        let (r, _) = hit(ui, id, b, name);
        let lead = 6.;
        let carried = self.carry_song(ui, &r, list, n, lead - PLATE_ART);
        let inside = ui.ctx.dragged_id().is_none() && (r.hovered || self.over(ui, b));
        let hover = ui.ctx.animate_bool(id.with("inside"), inside, Tuning::new(if inside { 0.16 } else { 0.4 }, 1.));
        ui.painter().fill(b, if css::spotify() { 4. } else { b.height() * 0.24 }, Color::white(0.075 * hover));
        let old = ui.opacity;
        ui.opacity *= self.row_there(ui, r.id, carried);
        let side = b.height() - 12.;
        let art = sub(b, lead, 6., side, side);
        self.cover(ui, art, &t.art, false, Icon::Music);
        if hover > 0.01 {
            ui.painter().fill(art, if css::spotify() { 4. } else { 7. }, Color::black(0.5 * hover));
            ui.painter().icon(art.center(), 16., Icon::Play, Color::WHITE.fade(hover))
        }
        let w = button_width(ui, tr("Add"), 13., 30., 60.);
        let x = lead + side + 12.;
        let room = b.width() - x - w - 24.;
        let wide = room > 460.;
        let words = if wide { room * 0.56 } else { room };
        let y = b.height() * 0.5;
        let color = if self.current(&t.uri) { accent_color() } else { WHITE };
        text(ui, sub(b, x, y - 20., words, 22.), name, 14.5, if css::spotify() { Weight::Regular } else { Weight::Semibold }, color);
        let mut from = x;
        if t.explicit {
            from += explicit_badge(ui, sub(b, x, y, 17., 18.))
        }
        self.artist_line(ui, id.with("by"), sub(b, from, y, words - (from - x), 18.), t, 12.2);
        if let Some(album) = t.album.as_ref().filter(|_| wide) {
            text(ui, sub(b, x + words + 16., y - 10., room - words - 24., 20.), &album.name, 13., Weight::Regular, MUTED)
        }
        let adds = add_button(ui, sub(b, b.width() - w - 10., y - 15., w, 30.), t);
        ui.opacity = old;
        if r.secondary_clicked {
            self.popup(ui.ctx, menu)
        } else if r.clicked() && !carried && !adds {
            self.single(t)
        }
        adds
    }
}
