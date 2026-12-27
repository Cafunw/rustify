//! Music that plays in the next room: a button beside the volume opens a small view into the rooms, and there the
//! cover is moved away or fetched back. The sound goes along with it.
use super::*;
use rust_glass::widgets::popup::{popup, popup_shown, PopupFrom};

const WIDTH: f32 = 328.;
const TALL: f32 = 164.;
/// How large the cover is when it is here.
const COVER: f32 = 96.;
/// How much smaller things get on the way down the hall, as a power of e.
const DEPTH: f32 = 1.05;
/// Where it comes to rest.
const STOPS: [f32; 3] = [0., 0.5, 1.];

/// The music always starts here, so this is not kept.
#[derive(Default)]
pub struct Away {
    to: f32,
    from: Option<PopupFrom>,
    /// It came out of a menu, so the button does not say where it is.
    elsewhere: bool,
    /// The pointer has the cover, this far beside its middle.
    held: Option<f32>,
    /// The bar has room for the button.
    pub shown: bool,
}

/// The stop that is closest.
fn nearest(d: f32) -> usize {
    (d * 2.).round().clamp(0., 2.) as usize
}
pub fn name(d: f32) -> &'static str {
    [tr("Here"), tr("Next room"), tr("Down the hall")][nearest(d)]
}
/// The point all of it goes towards.
fn vanishing(a: Rect) -> Vec2 {
    vec2(a.right() + 26., a.top() + a.height() * 0.42)
}
fn start(a: Rect) -> Vec2 {
    vec2(a.left() + 66., a.top() + a.height() * 0.53)
}
/// Where the cover is in the view `a` at this distance, and how large.
fn stand(a: Rect, d: f32) -> (Vec2, f32) {
    let k = (-DEPTH * d).exp();
    let to = vanishing(a);
    (to + (start(a) - to) * k, COVER * k)
}
/// The distance at which the middle of the cover is at `x`.
fn reached(a: Rect, x: f32) -> f32 {
    let (to, from) = (vanishing(a).x, start(a).x);
    (-((to - x) / (to - from)).max(0.05).ln() / DEPTH).clamp(0., 1.)
}

impl Desk {
    fn away_id() -> Id {
        Id::new("away")
    }
    pub fn away_popup() -> Id {
        Id::new("away-room")
    }
    /// What the music sounds like elsewhere is not up to this program.
    pub fn can_go_away(&self) -> bool {
        self.remote_target().is_none()
    }
    /// The name of the place, once it is not here.
    pub fn away_place(&self) -> Option<&'static str> {
        (nearest(self.v.away.to) > 0).then(|| name(self.v.away.to))
    }
    /// Its button stays where it is while the view is open.
    pub fn away_from_button(&self, ctx: &Context) -> bool {
        !self.v.away.elsewhere && ctx.popup_open(Self::away_popup())
    }
    fn move_away(&mut self, d: f32) {
        self.v.away.to = d;
        self.player.equalizer().set_distance(d)
    }
    fn toggle_away(&mut self, ctx: &mut Context, from: Option<PopupFrom>) {
        self.v.away.elsewhere = from.is_none();
        self.v.away.from = Some(from.unwrap_or(self.v.more.into()));
        ctx.toggle_popup(Self::away_popup())
    }
    /// Opens it from the button with the three dots.
    pub fn open_away(&mut self, ctx: &mut Context) {
        self.toggle_away(ctx, None)
    }
    pub fn away_label(&self) -> String {
        match self.away_place() {
            Some(place) => format!("{}: {place}", tr("Distance")),
            None => tr("Music from the next room").to_owned(),
        }
    }
    /// The button beside the volume.
    pub fn away_button(&mut self, ui: &mut Ui, a: Rect) {
        if !self.can_go_away() {
            return;
        }
        let on = self.away_place().is_some() || ui.ctx.popup_open(Self::away_popup());
        let clicked = icon(ui, Self::away_id(), a, Icon::Doorway, &self.away_label(), on);
        self.away_pressed(ui, a, clicked)
    }
    /// What each of the buttons does, whatever it looks like.
    pub fn away_pressed(&mut self, ui: &mut Ui, a: Rect, clicked: bool) {
        self.v.away.shown = true;
        let from = PopupFrom::Fill { rect: a, corner: Corner::Capsule };
        if clicked {
            self.toggle_away(ui.ctx, Some(from))
        } else if !self.v.away.elsewhere {
            self.v.away.from = Some(from)
        }
    }
    /// The place in words, below the volume in the bar.
    pub fn away_words(&mut self, ui: &mut Ui, a: Rect) {
        let place = self.away_place();
        let id = ui.make_id("away-words");
        let t = ui.ctx.animate_bool(id, place.is_some(), Tuning::SNAP).clamp(0., 1.);
        if let Some(place) = place {
            ui.ctx.set(id.with("last"), place)
        }
        let last: &'static str = ui.ctx.get(id.with("last"));
        if t > 0.01 && !last.is_empty() {
            let words = clamp(ui, last, 10.5, Weight::Medium, a.width(), 1);
            let at = vec2(a.center().x - words.size.x * 0.5, a.top() + 3. * (1. - t));
            ui.painter().text(vec2(at.x.round(), at.y.round()), &words, accent_color().fade(t))
        }
    }

    pub fn away_room(&mut self, ctx: &mut Context) {
        let id = Self::away_popup();
        let Some(from) = self.v.away.from.filter(|_| popup_shown(ctx, id)) else { return };
        if !self.can_go_away() {
            ctx.set_popup(id, false);
            return;
        }
        popup(ctx, id, from, WIDTH, |ui| {
            let a = row(ui, 30.).shrink2(vec2(8., 0.));
            text(ui, a, tr("Where the music plays"), 15., Weight::Bold, WHITE);
            let a = row(ui, TALL + 8.);
            self.away_view(ui, sub(a, 0., 2., a.width(), TALL));
            let a = row(ui, 38.);
            let mut n = nearest(self.v.away.to);
            let was = n;
            let names = STOPS.map(name);
            ui.in_rect("away-stops", sub(a, 0., 2., a.width(), 34.), |ui| {
                let widest = names.iter().map(|l| ui.ctx.measure(l, 12.8, Weight::Semibold).x).fold(0., f32::max) + 24.;
                ui.add(Segmented::new(&mut n, &names).width(a.width()).scale((a.width() / 3. / widest).clamp(0.6, 0.94)))
            });
            if n != was {
                self.move_away(STOPS[n])
            }
        })
    }
    /// The rooms, and the cover in one of them.
    fn away_view(&mut self, ui: &mut Ui, a: Rect) {
        let id = ui.make_id("away-cover");
        let r = ui.interact(id, a, Sense::Drag);
        ui.focusable(id);
        let shown_id = id.with("shown");
        // Released it swings to its place, or glides, or is there with one short move.
        let tuning = match css::skin() {
            Skin::Glass => Tuning::new(0.5, 0.68),
            Skin::Spotify => Tuning::SNAP,
            Skin::Apple => Tuning::new(0.95, 1.),
        };
        let drag = Tuning::new(0.09, 1.);
        let mut now = ui.ctx.animate(shown_id, self.v.away.to, if self.v.away.held.is_some() { drag } else { tuning });
        if let (true, Some(p)) = (r.pressed, r.pointer) {
            // Taken by the cover it stays under the pointer as it is, from elsewhere it comes.
            let (at, z) = stand(a, now);
            let on = Rect::from_center_size(at, Vec2::splat(z + 8.)).contains(p);
            self.v.away.held = Some(if on { p.x - at.x } else { 0. });
        }
        if let (Some(off), Some(p)) = (self.v.away.held, r.pointer) {
            if r.held && (r.delta != Vec2::ZERO || off == 0.) {
                self.move_away(reached(a, p.x - off))
            }
        }
        if self.v.away.held.is_some() && !r.held {
            self.v.away.held = None;
            self.move_away(STOPS[nearest(self.v.away.to)])
        }
        // There is nothing else here that the arrows could mean.
        let n = nearest(self.v.away.to);
        for (key, to) in [(Key::Left, n.saturating_sub(1)), (Key::Right, (n + 1).min(2)), (Key::Home, 0), (Key::End, 2)] {
            if ui.ctx.input.take_key(key) {
                self.move_away(STOPS[to])
            }
        }
        if let Some(to) = ui.ctx.take_access_number(id) {
            self.move_away(STOPS[nearest(to as f32 / 2.)])
        }
        if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Slider, a) {
            n.label(format!("{}: {}", tr("Distance"), name(self.v.away.to))).numeric(nearest(self.v.away.to) as f64, 0., 2., Some(1.));
        }
        if r.hovered || r.held {
            ui.ctx.cursor = rust_glass::context::Cursor::Grab
        }
        if self.extra.reduce {
            now = self.v.away.to
        }
        let lift = ui.ctx.animate_bool(id.with("lift"), r.held, Tuning::SNAP).clamp(0., 1.);
        let hot = ui.ctx.animate_bool(id.with("hot"), r.hovered || r.held, Tuning::SNAP).clamp(0., 1.);
        let clip = ui.clip;
        ui.clip = clip.intersect(a);
        on_color(ui, |ui| match css::skin() {
            Skin::Glass => self.away_glass(ui, a, now, lift, hot),
            Skin::Spotify => self.away_flat(ui, a, now, lift),
            Skin::Apple => self.away_soft(ui, a, now, lift),
        });
        ui.clip = clip;
        ui.focus_ring(id, a, 14.)
    }
    fn away_art(&mut self, ui: &mut Ui, at: Vec2, size: f32, shade: f32) {
        let b = Rect::from_center_size(at, Vec2::splat(size));
        ui.painter().shadow(b, Corner::Radius(cover_radius(size)), size * 0.16, Color::black(0.42));
        let art = self.audio.now_playing.as_ref().map(|t| t.art.clone()).unwrap_or_default();
        self.cover(ui, b, &art, false, Icon::Music);
        if shade > 0.004 {
            ui.painter().fill(b, Corner::Radius(cover_radius(size)), Color::black(shade))
        }
    }
    /// Two panes stand on the way. The further it is, the more they are frosted.
    fn away_glass(&mut self, ui: &mut Ui, a: Rect, d: f32, lift: f32, hot: f32) {
        ui.painter().gradient(a, 14., Color::black(0.10), Color::black(0.30), vec2(1., 0.35));
        // The floor leads there.
        for y in [0.90, 0.985] {
            let from = vec2(a.left() - 20., a.top() + a.height() * (0.94 + (y - 0.9) * 3.6));
            ui.painter().line(from, vanishing(a), 1., Color::white(0.07))
        }
        let (at, z) = stand(a, d);
        self.away_art(ui, at, z * (1. + 0.045 * lift), 0.);
        let far = d.clamp(0., 1.);
        for (n, (x, inset)) in [(0.425, 9.), (0.685, 24.)].into_iter().enumerate() {
            let pane = Rect { min: vec2(a.left() + a.width() * x, a.top() + inset), max: vec2(a.right() - 8. - 9. * n as f32, a.bottom() - inset) };
            // The first one touched is the one it stands behind.
            let near = 1. - ((d - STOPS[n + 1]).abs() * 2.).min(1.);
            let blur = if n == 0 { 1.6 + 1.8 * far } else { 1. + 1.6 * far };
            let material = Material { blur, shadow: 0.10, dark_range: (0.05, 0.84), refraction: 12., depth: 9., rim: 0.55 + 0.35 * near, ..Material::CLEAR };
            let g = Glass::new(pane, Corner::Radius(14. - 3. * n as f32), material).glow(at, 0.10 * near + 0.05 * hot);
            ui.painter().glass(&g)
        }
    }
    /// Three plates, and on each of them the cover has a size of its own.
    fn away_flat(&mut self, ui: &mut Ui, a: Rect, d: f32, lift: f32) {
        let n = nearest(self.v.away.to);
        ui.painter().fill(a, 6., Color::white(0.04));
        for (k, stop) in STOPS.into_iter().enumerate().rev() {
            let (at, z) = stand(a, stop);
            let on = ui.ctx.animate_bool(ui.make_id(("plate", k)), n == k, Tuning::SNAP).clamp(0., 1.);
            let plate = Rect::from_center_size(at, Vec2::splat(z + 14.));
            ui.painter().fill(plate, 6., Color::white(0.05 + 0.05 * on));
            let line = rect(plate.center().x - z * 0.22, plate.bottom() + 5., z * 0.44, 2.5);
            ui.painter().fill(line, Corner::Capsule, Color::white(0.14).lerp(accent_color(), on))
        }
        let step = ui.ctx.animate(ui.make_id("step"), STOPS[n], Tuning::SNAP);
        let (_, z) = stand(a, step);
        self.away_art(ui, stand(a, d).0, z * (1. + 0.04 * lift), 0.34 * step.clamp(0., 1.))
    }
    /// The cover sinks into a blurred picture of itself.
    fn away_soft(&mut self, ui: &mut Ui, a: Rect, d: f32, lift: f32) {
        let far = d.clamp(0., 1.);
        let art = self.audio.now_playing.as_ref().map(|t| t.art.clone()).unwrap_or_default();
        let corner = Corner::Radius(cover_radius(a.width()));
        self.cover(ui, a, &art, false, Icon::Music);
        ui.painter().blur(a, corner, 26.);
        ui.painter().fill(a, corner, Color::black(0.36 + 0.10 * far));
        let (at, z) = stand(a, d);
        self.away_art(ui, at, z * (1. + 0.03 * lift), 0.16 * far);
        ui.painter().blur(Rect::from_center_size(at, Vec2::splat(z + 26.)), 12., 3.6 * far);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cover_is_where_the_pointer_takes_it() {
        let a = rect(40., 20., WIDTH - 16., TALL);
        let mut last = COVER + 1.;
        for n in 0..=20 {
            let d = n as f32 / 20.;
            let (at, z) = stand(a, d);
            assert!((reached(a, at.x) - d).abs() < 1e-3, "{d}");
            assert!(z < last && a.contains(at - Vec2::splat(z * 0.5)) && a.contains(at + Vec2::splat(z * 0.5)), "{d}: {at:?} {z}");
            last = z
        }
        assert_eq!((reached(a, -500.), reached(a, 5000.)), (0., 1.));
        // The places are apart, so that each can be hit.
        let [near, mid, far] = STOPS.map(|d| stand(a, d));
        assert!(near.0.x + near.1 * 0.5 < mid.0.x - mid.1 * 0.5 && mid.0.x + mid.1 * 0.5 < far.0.x - far.1 * 0.5 + 1.);
    }
    #[test]
    fn it_rests_at_the_place_that_is_closest() {
        assert_eq!([0., 0.2, 0.3, 0.6, 0.8, 1.].map(nearest), [0, 0, 1, 1, 2, 2]);
        assert_eq!([f32::NAN, -3., 9.].map(nearest), [0, 0, 2]);
    }
}
