//! What a held switch or point of the equalizer lets hear: the song without any change, just as loud, or only the
//! part of the music around that point, which can be moved to look for what disturbs.
use super::*;
use equalizer::{frequency, shape, switch_with};
use rust_glass::geometry::lerp;
use rustify_player::{Listen, PRO_FREQ};

/// Seconds until a press is meant to last.
const SWITCH: f64 = 0.25;
const POINT: f64 = 0.3;
/// A hand that moves further than this wants something else.
const STILL: f32 = 4.;
/// Words are enough here. Nobody has to know that voices end at 2000 Hz, and they do not.
const RANGES: [(f32, &str); 6] = [
    (45., "Deep rumble"),
    (160., "Kick drum and bass"),
    (450., "Warmth and body"),
    (2000., "Voices"),
    (5500., "Attack and clarity"),
    (f32::MAX, "Cymbals and air"),
];
fn range(hz: f32) -> &'static str {
    tr(RANGES.iter().find(|r| hz < r.0).unwrap_or(&RANGES[5]).1)
}

#[derive(Clone, Copy)]
struct Part {
    band: usize,
    /// In the chart, from its left edge.
    x: f32,
    hz: f32,
    /// How far beside the middle of the point it is held. Without it the keyboard holds it.
    grab: Option<f32>,
}
#[derive(Clone, Copy)]
struct Keys {
    last: f64,
    /// Between two repeats of the key, which every keyboard does at a pace of its own.
    gap: f64,
}
#[derive(Default)]
pub struct Held {
    since: Option<(f64, Vec2)>,
    plain: bool,
    keys: Option<Keys>,
    /// The switch itself, for the keyboard.
    toggle: Option<Id>,
    part: Option<Part>,
    /// Stays while it fades.
    last: f32,
    said: &'static str,
}

/// How the chart looks meanwhile.
#[derive(Clone, Copy, Default)]
pub struct Look {
    plain: f32,
    part: f32,
    /// The middle of the part, and half of its width.
    x: f32,
    half: f32,
}
impl Look {
    /// What is left of every gain. A string that is let go swings through.
    pub fn gain(&self) -> f32 {
        if css::apple() { 1. } else { 1. - self.plain }
    }
    fn off(&self) -> f32 {
        self.plain.max(self.part).clamp(0., 1.)
    }
    /// For numbers in the place of which there are words now.
    pub fn numbers(&self) -> f32 {
        1. - self.off()
    }
    pub fn part_shown(&self) -> f32 {
        self.part.clamp(0., 1.)
    }
    /// How much there still is at `x`: all of it next to what is heard, and less elsewhere.
    pub fn kept(&self, x: f32) -> f32 {
        let beside = (((x - self.x).abs() - self.half) / 14.).clamp(0., 1.);
        1. - 0.78 * beside * self.part.clamp(0., 1.)
    }
}
#[cfg(test)]
impl View {
    pub fn held_plain(&self) -> bool {
        self.held.plain
    }
    pub fn held_part(&self) -> Option<f32> {
        self.held.part.map(|p| p.hz)
    }
    pub fn held_switch(&self) -> Option<Id> {
        self.held.toggle
    }
}

impl Desk {
    fn can_compare(&self) -> bool {
        self.remote_target().is_none()
    }
    fn asked_for(&self) -> Listen {
        match self.v.held.part {
            _ if self.v.held.plain => Listen::Plain,
            Some(p) => Listen::Part(p.hz),
            None => Listen::All,
        }
    }
    /// Says what is to be heard. While the card is seen the loudness is measured as well.
    pub fn hear(&mut self, ctx: &mut Context) {
        let heard = self.asked_for();
        self.player.equalizer().listen(heard);
        if heard != Listen::All {
            // It comes back by itself when nobody says so any more.
            ctx.request_repaint_after(Duration::from_millis(200))
        }
    }
    /// The switch of the equalizer. A short press switches it, and a long one only lets go of it for a while.
    pub fn compare_switch(&mut self, ui: &mut Ui, a: Rect) {
        let (now, can) = (ui.ctx.time, self.can_compare());
        let focused = self.v.held.toggle.is_some_and(|id| ui.ctx.has_focus(id));
        let repeats = focused && ui.ctx.input.repeat && [Key::Space, Key::Enter].map(|k| ui.ctx.input.take_key(k)).contains(&true);
        match &mut self.v.held.keys {
            Some(k) if repeats => (k.gap, k.last) = (now - k.last, now),
            Some(k) if !focused || now - k.last > (k.gap * 2.5).clamp(0.12, 0.7) => self.v.held.keys = None,
            Some(_) => ui.ctx.request_repaint_after(Duration::from_millis(50)),
            None if repeats && can => {
                self.v.held.keys = Some(Keys { last: now, gap: 0.2 });
                // The press itself has switched it already.
                self.take_back_switch()
            }
            None => {}
        }
        let mut on = self.extra.eq_enabled;
        let (changed, line, knob) = switch_with(ui, "eq-switch", a, &mut on, tr("Equalizer"));
        self.v.held.toggle = Some(knob.id);
        let at = ui.ctx.input.pointer.unwrap_or_default();
        if line.pressed || knob.pressed {
            self.v.held.since = Some((now, at))
        }
        let was = self.v.held.plain;
        let pressed = line.held || knob.held;
        let mut plain = was && pressed;
        if let (true, true, Some((since, from))) = (can, pressed && !was, self.v.held.since) {
            if (at - from).length() > STILL {
                self.v.held.since = None
            } else if now - since >= SWITCH {
                plain = true
            } else {
                ui.ctx.request_repaint_after(Duration::from_secs_f64(SWITCH - (now - since)))
            }
        }
        self.v.held.plain = plain || self.v.held.keys.is_some();
        // To let go of it after that is not a click.
        if changed && !was {
            self.extra.eq_enabled = on
        }
        if can && !pressed && (line.hovered || knob.hovered) {
            tooltip(ui.ctx, line.id, a, tr("Hold to hear the song without changes"))
        }
    }
    /// Whether `band` is held to hear it. `at` is where its point is, and the press on it is `r`.
    pub fn hear_band(&mut self, ui: &mut Ui, band: usize, at: Vec2, r: &Response, graph: Rect, indices: &[usize]) -> bool {
        if !self.can_compare() {
            self.v.held.part = None;
            return false;
        }
        let now = ui.ctx.time;
        let dx = graph.width() / indices.len() as f32;
        let hz = |x: f32| frequency(indices, x / dx - 0.5);
        let p = r.pointer.unwrap_or_default();
        let taken = |ui: &mut Ui| [Key::Space, Key::Enter].map(|k| ui.ctx.input.take_key(k)).contains(&true);
        let part = self.v.held.part.filter(|p| p.band == band);
        if let Some(mut part) = part {
            match part.grab {
                Some(grab) if r.held => part.x = (p.x - grab - graph.left()).clamp(0., graph.width()),
                Some(_) => {
                    (self.v.held.part, self.v.held.since) = (None, None);
                    return true;
                }
                None => {
                    if !r.focused || ui.ctx.input.take_key(Key::Escape) || taken(ui) {
                        self.v.held.part = None;
                        return true;
                    }
                    for (key, step) in [(Key::Left, -dx / 6.), (Key::Right, dx / 6.)] {
                        if ui.ctx.input.take_key(key) {
                            part.x = (part.x + step).clamp(0., graph.width())
                        }
                    }
                }
            }
            part.hz = hz(part.x);
            self.v.held.part = Some(part);
            return true;
        }
        let (x, own) = (at.x - graph.left(), PRO_FREQ[band]);
        if r.focused && !ui.ctx.input.repeat && taken(ui) {
            self.v.held.part = Some(Part { band, x, hz: own, grab: None });
            return true;
        }
        if r.pressed {
            // Only by its point, for elsewhere the point comes to the hand.
            let by_point = (p - at).length() <= 22. && !r.double_clicked;
            self.v.held.since = by_point.then_some((now, p))
        }
        if let (true, Some((since, from))) = (r.held, self.v.held.since) {
            if (p - from).length() > STILL {
                self.v.held.since = None
            } else if now - since >= POINT {
                self.v.held.part = Some(Part { band, x, hz: own, grab: Some(p.x - at.x) });
                return true;
            } else {
                ui.ctx.request_repaint_after(Duration::from_secs_f64(POINT - (now - since)))
            }
        }
        false
    }
    /// How the chart looks in this frame.
    pub fn compare_look(&mut self, ui: &mut Ui, graph: Rect, bands: usize) -> Look {
        // Glass swings like a string, Spotify makes one quick move, and Music fades.
        let (string, comes) = match css::skin() {
            Skin::Glass => (Tuning::new(0.40, 0.42), Tuning::new(0.32, 0.8)),
            Skin::Spotify => (Tuning::new(0.13, 1.), Tuning::new(0.13, 1.)),
            Skin::Apple => (Tuning::new(0.55, 1.), Tuning::new(0.55, 1.)),
        };
        let held = &mut self.v.held;
        if let Some(p) = held.part {
            (held.last, held.said) = (p.x, range(p.hz))
        }
        let (plain, part, x) = (held.plain, held.part.is_some(), held.last);
        Look {
            plain: ui.ctx.animate_bool(ui.make_id("eq-plain"), plain, string),
            part: ui.ctx.animate_bool(ui.make_id("eq-part"), part && !plain, comes),
            x: graph.left() + x,
            half: (graph.width() / bands as f32 * if bands > 6 { 0.95 } else { 0.6 }).clamp(20., 80.),
        }
    }
    /// The words above the chart, and the light on what is heard.
    pub fn compare_over(&self, ui: &mut Ui, g: Rect, look: &Look) {
        let (plain, part) = (look.plain.clamp(0., 1.), look.part.clamp(0., 1.));
        if plain > 0.01 {
            let a = rect(g.left(), g.top() - 24., g.width(), 20.);
            center(ui, a, tr("The song without changes, just as loud"), 12.5, Weight::Semibold, WHITE.fade(plain))
        }
        if part < 0.01 {
            return;
        }
        let band = rect(look.x - look.half, g.top(), look.half * 2., g.height());
        match css::skin() {
            Skin::Glass => {
                // A lens that is held over it.
                let r = band.expand2(vec2(2. - 14. * (1. - look.part), 5.));
                let mut glass = Glass::new(r, Corner::Radius(18.), Material { shadow: 0.2, dispersion: 0.1, dark_edge: 0.3, ..Material::LENS }).presence(part);
                ui.ctx.prepare_glass(ui.make_id("eq-lens"), &mut glass, false);
                ui.painter().glass(&glass)
            }
            Skin::Spotify => {
                let r = band.intersect(g);
                ui.painter().fill(r, 4., accent_color().fade(0.12 * part));
                ui.painter().fill(rect(r.left(), r.bottom() - 2., r.width(), 2.), 0., accent_color().fade(part))
            }
            Skin::Apple => {}
        }
        let words = clamp(ui, self.v.held.said, 13., Weight::Semibold, g.width(), 1);
        let half = words.size.x * 0.5;
        let x = look.x.clamp(g.left() + half, (g.right() - half).max(g.left() + half));
        ui.painter().text(vec2(x - half, g.top() - 23.), &words, WHITE.fade(part))
    }
}
/// The curve, or what is left of it.
pub fn curve(ui: &mut Ui, g: Rect, line: &[Vec2], dim: f32, look: &Look) {
    let off = look.off();
    if off < 0.001 {
        return shape(ui, g, line, dim);
    }
    let band = rect(look.x - look.half, g.top() - 4., look.half * 2., g.height() + 8.);
    match css::skin() {
        Skin::Glass => shape(ui, g, line, lerp(dim, 0.62_f32.min(dim), look.part.clamp(0., 1.))),
        Skin::Spotify => {
            shape(ui, g, line, lerp(dim, 0.48, off));
            if look.part > 0.01 {
                let clip = ui.clip;
                ui.clip = clip.intersect(band);
                shape(ui, g, line, dim);
                ui.clip = clip
            }
        }
        Skin::Apple => {
            let part = look.part.clamp(0., 1.);
            if part > 0.01 {
                // Soft, and without an edge.
                let light = Rect::from_center_size(vec2(look.x, g.center().y), vec2(look.half * 0.9, g.height() * 0.62));
                let clip = ui.clip;
                ui.clip = clip.intersect(g);
                ui.painter().shadow(light, Corner::Capsule, 46., accent_color().fade(0.62 * part));
                ui.painter().shadow(light.shrink2(vec2(light.width() * 0.3, light.height() * 0.2)), Corner::Capsule, 30., Color::white(0.20 * part));
                ui.clip = clip
            }
            let opacity = ui.opacity;
            ui.opacity = opacity * (1. - off);
            if ui.opacity > 0.01 {
                shape(ui, g, line, dim)
            }
            ui.opacity = opacity;
            let thin = |ui: &mut Ui, line: &[Vec2], t: f32| {
                for l in line.windows(2) {
                    ui.painter().line(l[0], l[1], 1.1, Color::white(0.55 * t))
                }
            };
            thin(ui, line, part);
            let y = g.center().y;
            thin(ui, &[vec2(g.left(), y), vec2(g.right(), y)], look.plain.clamp(0., 1.))
        }
    }
}

#[test]
fn every_part_of_the_music_has_a_name() {
    let names: Vec<_> = PRO_FREQ.iter().map(|hz| RANGES.iter().find(|r| *hz < r.0).unwrap().1).collect();
    assert_eq!((names[0], names[2], names[11]), ("Deep rumble", "Kick drum and bass", "Cymbals and air"));
    assert!(names.contains(&"Voices") && RANGES.windows(2).all(|r| r[0].0 < r[1].0));
    let look = Look { plain: 0., part: 1., x: 100., half: 30. };
    assert!(look.kept(90.) == 1. && look.kept(131.) < 1. && (look.kept(200.) - 0.22).abs() < 1e-5);
    assert_eq!(Look::default().kept(500.), 1.);
}
