//! The speakers in the network, below the outputs of this computer.
use super::*;

const ROW: f32 = 58.;
const HEAD: f32 = 34.;
/// A list that was looked for this long ago is looked for once more when it is opened.
const OLD: Duration = Duration::from_secs(60);

/// How a speaker that was found comes in and one that is gone leaves.
fn moves() -> Tuning {
    match css::skin() {
        Skin::Glass => Tuning::new(0.38, 0.86),
        Skin::Spotify => Tuning::new(0.2, 1.),
        Skin::Apple => Tuning::new(0.42, 1.),
    }
}
fn row_id(found: &Found) -> Id {
    Id::new(("cast-row", &found.id))
}
fn icon_for(found: &Found) -> Icon {
    let is_tv = |s: &str| s.split(|c: char| !c.is_alphanumeric()).any(|w| w.eq_ignore_ascii_case("tv"));
    if is_tv(&found.name) || is_tv(&found.about) { Icon::Cast } else { Icon::Volume }
}
fn words(phase: Phase) -> &'static str {
    match phase {
        Phase::Connecting => tr("Connecting…"),
        Phase::Ready => tr("Ready to play"),
        Phase::Loading => tr("Loading…"),
        Phase::Playing => tr("Playing"),
        Phase::Paused => tr("Paused"),
    }
}

impl Desk {
    /// The rows are on the screen, and nobody looked for a while.
    fn cast_opened(&mut self) {
        let cast = &mut self.v.cast;
        // The first time somebody asks for it: a firewall may want to know about it then.
        if !std::mem::replace(&mut cast.open, true) && self.extra.cast_used && cast.searched.is_none_or(|at| at.elapsed() > OLD) {
            self.cast_search()
        }
    }
    pub fn cast_rows(&mut self, ui: &mut Ui) {
        self.cast_opened();
        let tuning = moves();
        let old = std::mem::replace(&mut ui.spacing, 0.);
        ui.space(14.);
        let searching = self.v.cast.searching;
        let begun = self.v.cast.searched.is_some() || self.v.cast.link.is_some();
        // The button of the first time turns into the line above the list.
        let id = Id::new("cast-head");
        let t = ui.ctx.animate_bool(id, begun, tuning).clamp(0., 1.);
        let a = row(ui, HEAD);
        text_snug(ui, sub(a, 4., 0., a.width() - 52., HEAD), tr("On your network"), if css::apple() { 12. } else { 13. }, Weight::Semibold, muted_color());
        if t > 0.001 {
            let opacity = ui.opacity;
            let busy = ui.ctx.animate_bool(id.with("busy"), searching, tuning).clamp(0., 1.);
            let b = sub(a, a.width() - 40., 0., HEAD, HEAD);
            if busy > 0.01 {
                ui.opacity = opacity * t;
                spinner(ui, b.center(), 0.8 * busy)
            }
            ui.opacity = opacity * t * (1. - busy);
            if !searching && busy < 0.5 && icon(ui, "cast-again", b, Icon::Repeat, tr("Search again"), false) {
                self.cast_search()
            }
            ui.opacity = opacity
        }
        if t < 0.999 {
            // What is there until somebody looks for speakers.
            let words = tr("Speakers and TVs on your network can play the files of this computer.");
            if self.cast_offer(ui, Icon::Search, tr("Find speakers and TVs"), words, 1. - t) {
                self.cast_search()
            }
        }
        let rows = self.v.cast.rows.clone();
        let picked = self.v.cast.link.as_ref().map(|l| (l.found.id.clone(), l.phase));
        let gap = if css::apple() { 8. } else { 0. };
        // How much there is of every one of them, and all of them together.
        let there: Vec<f32> = rows.iter().map(|(f, gone)| ui.ctx.animate_bool(row_id(f), !gone, tuning).clamp(0., 1.)).collect();
        let all = row(ui, there.iter().map(|k| (ROW + gap) * k).sum::<f32>());
        if css::skin() == Skin::Glass && all.height() > 1. {
            card(ui, "cast-card", all, 22f32.min(all.height() * 0.5), 0.)
        }
        let (mut chosen, mut y) = (None, all.top());
        for ((found, gone), k) in rows.iter().zip(there) {
            let phase = picked.as_ref().filter(|p| p.0 == found.id).map(|p| p.1);
            // It slides in from the side, and those below make room for it.
            let dx = if ui.ctx.theme.reduce_motion { 0. } else { (1. - k) * 18. };
            let b = rect(all.left() + dx, y - ROW * (1. - k) * 0.5, all.width(), ROW);
            if css::skin() == Skin::Glass && y > all.top() + 1. {
                ui.painter().line(vec2(all.left() + 66., y), vec2(all.right() - 16., y), 1., Color::white(0.07 * k))
            }
            y += (ROW + gap) * k;
            let opacity = ui.opacity;
            ui.opacity *= k;
            if k > 0.01 && self.cast_row(ui, b, found, phase) && !gone {
                chosen = Some((found.clone(), phase.is_some()))
            }
            ui.opacity = opacity
        }
        self.v.cast.rows.retain(|(f, gone)| !gone || ui.ctx.get::<Spring>(row_id(f)).value >= 0.01);
        let none = begun && !searching && rows.is_empty();
        if begun {
            ui.space(10.);
            let say = if none {
                tr("No speakers found. They have to be on and on the same network as this computer.")
            } else {
                tr("They get the files of this computer, without the equalizer and the effects.")
            };
            let l = ui.layout_text(say, &TextStyle::new(12.5).wrap(ui.available_width() - 8.));
            let a = row(ui, l.size.y);
            let k = ui.ctx.animate_bool(Id::new("cast-say").with(none), !(searching && rows.is_empty()), tuning).clamp(0., 1.);
            ui.painter().text(vec2(a.left() + 4., a.top()), &l, muted_color().fade(k))
        }
        if self.v.cast.of_system() {
            ui.space(12.);
            let words = tr("macOS sends all of its sound to these speakers, songs of Spotify too. Choose one in the sound settings of macOS.");
            if self.cast_offer(ui, Icon::Cast, tr("AirPlay speakers"), words, 1.) {
                airplay::open_settings()
            }
        }
        ui.space(8.);
        ui.spacing = old;
        match chosen {
            Some((_, true)) => self.cast_home(),
            Some((found, false)) => self.cast_to(&found),
            None => {}
        }
    }
    /// Something to press, with a few words about it. `k` is how much of it is there.
    fn cast_offer(&mut self, ui: &mut Ui, i: Icon, label: &str, words: &str, k: f32) -> bool {
        let l = ui.layout_text(words, &TextStyle::new(12.5).wrap(ui.available_width() - 82.));
        let tall = (l.size.y + 41.).max(ROW);
        let b = row(ui, tall * k);
        let b = rect(b.left(), b.top(), b.width(), tall);
        let opacity = ui.opacity;
        ui.opacity *= (k * 2. - 1.).max(0.);
        let (r, h) = hit(ui, ("cast-offer", i as u32), b, label);
        let down = press(ui, &r);
        if css::skin() == Skin::Glass {
            card(ui, ("cast-offer-card", i as u32), b, 22., 0.)
        }
        self.cast_plate(ui, b, h, down, 0.);
        ui.painter().icon(vec2(b.left() + 33., b.center().y), 24., i, muted_color().lerp(text_color(), h));
        text_snug(ui, sub(b, 66., 9., b.width() - 82., 22.), label, 15., Weight::Semibold, text_color());
        ui.painter().text(vec2(b.left() + 66., b.top() + 32.), &l, muted_color());
        ui.opacity = opacity;
        r.clicked() && k > 0.9
    }
    fn cast_plate(&self, ui: &mut Ui, b: Rect, hover: f32, down: f32, on: f32) {
        if css::apple() {
            return apple_devices::plate(ui, b, hover.max(on));
        }
        ui.painter().fill(b.shrink(5. + down * 2.), 17., Color::white(0.08 * hover).lerp(accent_color().fade(0.19), on))
    }
    /// One of them. `phase` is that of the one that is played on.
    fn cast_row(&mut self, ui: &mut Ui, b: Rect, found: &Found, phase: Option<Phase>) -> bool {
        let id = row_id(found);
        let on = ui.ctx.animate_bool(id.with("on"), phase.is_some(), moves()).clamp(0., 1.);
        let busy = matches!(phase, Some(Phase::Connecting | Phase::Loading));
        let wait = ui.ctx.animate_bool(id.with("wait"), busy, moves()).clamp(0., 1.);
        let line = phase.map_or(found.about.as_str(), |p| words(p));
        let label = match phase {
            Some(_) => format!("{}, {line}", found.name),
            None => found.name.clone(),
        };
        let (r, h) = hit(ui, id.with("press"), b, &label);
        let down = press(ui, &r);
        self.cast_plate(ui, b, h, down, on);
        let c = muted_color().lerp(text_color(), h);
        ui.painter().icon(vec2(b.left() + 33., b.center().y), 25., icon_for(found), c.lerp(accent_color(), on));
        let w = b.width() - 66. - 48.;
        // One without a second line has its name in the middle.
        let y = if line.is_empty() { 18. } else { 8. };
        text(ui, sub(b, 66., y, w, 22.), &found.name, 15., Weight::Semibold, text_color().lerp(accent_color(), on));
        text(ui, sub(b, 66., 30., w, 19.), line, 12.5, Weight::Regular, muted_color().lerp(accent_color(), on * 0.6));
        let end = vec2(b.right() - 28., b.center().y);
        if wait > 0.01 {
            spinner(ui, end, 0.9 * wait)
        }
        // The check says that it plays there, and the cross under the pointer that it ends with a press.
        let there = on * (1. - wait);
        ui.painter().icon(end, 20., Icon::Check, accent_color().fade(there * (1. - h)));
        ui.painter().icon(end, 18., Icon::Close, text_color().fade(on * h * (1. - wait)));
        if r.hovered {
            tooltip(ui.ctx, r.id, b, &if phase.is_some() { tr("Play on this computer again").to_owned() } else { found.name.clone() })
        }
        r.clicked()
    }
}
/// A speaker that was just found comes in.
pub fn comes(ctx: &mut Context, found: &Found) {
    ctx.set(row_id(found), Spring::new(0.))
}
