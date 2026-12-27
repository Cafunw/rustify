//! What rules about songs are set with: choices that can be turned round, five stars, and a range on a chart.
use super::*;
use rust_glass::{accessibility::Role, animation::Spring, geometry::lerp};

/// How much of something is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Side {
    #[default]
    Off,
    /// Only for some of the songs.
    Some,
    On,
    /// Everything but this.
    Not,
}
impl From<Option<bool>> for Side {
    fn from(not: Option<bool>) -> Self {
        match not {
            None => Self::Off,
            Some(false) => Self::On,
            Some(true) => Self::Not,
        }
    }
}
/// How they change.
pub fn motion() -> Tuning {
    match css::skin() {
        Skin::Glass => Tuning::new(0.36, 0.7),
        Skin::Spotify => Tuning::new(0.16, 1.),
        Skin::Apple => Tuning::new(0.3, 1.),
    }
}
/// Follows `to`. What is there from the start does not move there first.
pub fn follow(ctx: &mut Context, id: Id, to: f32, how: Tuning) -> f32 {
    if ctx.try_get::<Spring>(id).is_none() {
        ctx.set(id, Spring::new(to))
    }
    ctx.animate(id, to, how)
}
/// A small choice like [`chip`], which is crossed out when it is turned round. Returns whether it was pressed.
pub fn choice(ui: &mut Ui, key: impl std::hash::Hash, a: Rect, s: &str, side: Side) -> bool {
    let not = side == Side::Not;
    let said = if not { tf("Not {what}", &[("what", s)]) } else { s.to_owned() };
    let (r, h) = hit(ui, key, a, &said);
    if let Some(node) = ui.ctx.access_edit(r.id) {
        node.selected(matches!(side, Side::On | Side::Not));
    }
    let gel = rust_glass::widgets::press::PressEffect::update(ui.ctx, &r, ui.enabled as u8 as f32);
    let mut part = |what: Side| follow(ui.ctx, r.id.with(what as u8), (side == what) as u8 as f32, motion()).clamp(0., 1.);
    let (on, out, some) = (part(Side::On), part(Side::Not), part(Side::Some));
    let corner = button_corner(gel.rect.height());
    let ink = pink().lerp(text_color(), 0.35);
    let color = text_color().lerp(ink_color(), on).lerp(ink, out);
    let words = ui.ctx.measure(s, SIZE, Weight::Semibold).x.min(a.width() - 14.);
    let mut p = ui.painter();
    p.fill(gel.rect, corner, Color::white(0.1 + 0.07 * h).lerp(text_color(), on).lerp(pink().fade(0.2 + 0.08 * h), out));
    p.stroke(gel.rect, corner, 1.4, accent_color().fade(0.85 * some));
    touch_light(&mut p, &gel, corner, 0.2 * (1. - on));
    button_words(ui, a.expand2(vec2(4., 0.)), &gel, s, None, SIZE, Weight::Semibold, color);
    if out > 0.01 {
        // The line runs through the word.
        let from = gel.rect.center() - vec2(words * 0.5 + 3., -0.5);
        ui.painter().line(from, from + vec2((words + 6.) * out, 0.), 1.5, ink.fade(out.min(1.)))
    }
    r.clicked()
}
/// The size of its words, its height, and how wide it is for `s`.
const SIZE: f32 = 12.8;
pub const CHIP: f32 = 30.;
pub fn choice_width(ui: &mut Ui, s: &str, most: f32) -> f32 {
    button_width(ui, s, SIZE, 26., 40.).min(most).ceil()
}
/// Puts choices in lines, one below the other. Returns the one that was pressed.
pub fn choices<'a>(ui: &mut Ui, key: &str, all: impl Iterator<Item = (&'a str, Side)>) -> Option<usize> {
    let all: Vec<_> = all.collect();
    let w = ui.available_width();
    let widths: Vec<f32> = all.iter().map(|c| choice_width(ui, c.0, w)).collect();
    let places = flow(&widths, 8., w);
    let a = row(ui, places.last().map_or(0., |p| (p.1 + 1) as f32 * (CHIP + 8.) - 8.));
    let mut picked = None;
    for (n, ((x, line), w)) in places.into_iter().zip(widths).enumerate() {
        let b = sub(a, x, line as f32 * (CHIP + 8.), w, CHIP);
        if b.intersects(&ui.clip) && choice(ui, (key, all[n].0), b, all[n].0, all[n].1) {
            picked = Some(n)
        }
    }
    picked
}

/// What is around the words of [`worn`]: some room on the left, and on the right its cross.
const WORN: (f32, f32) = (13., 28.);
pub fn worn_width(ui: &mut Ui, s: &str, most: f32) -> f32 {
    (ui.ctx.measure(s, SIZE, Weight::Semibold).x + WORN.0 + WORN.1).min(most).ceil()
}
pub fn worn_shape(ui: &mut Ui, a: Rect, s: &str, not: bool, h: f32) {
    let ink = pink().lerp(text_color(), 0.35);
    let mut p = ui.painter();
    p.fill(a, button_corner(a.height()), if not { pink().fade(0.2 + 0.08 * h) } else { text_color().fade(1. - 0.08 * h) });
    let color = if not { ink } else { ink_color() };
    text_snug(ui, sub(a, WORN.0, 0., a.width() - WORN.0 - WORN.1 + 2., a.height()), s, SIZE, Weight::Semibold, color);
    ui.painter().icon(vec2(a.right() - WORN.1 * 0.5 - 1., a.center().y), 11., Icon::Close, color.fade(0.8))
}
/// Something that is chosen, with a cross at its end. Returns whether it was turned round, or, if not, let go of.
pub fn worn(ui: &mut Ui, key: impl std::hash::Hash, a: Rect, s: &str, not: bool) -> Option<bool> {
    let (r, h) = hit(ui, &key, a, s);
    let gel = rust_glass::widgets::press::PressEffect::update(ui.ctx, &r, ui.enabled as u8 as f32);
    worn_shape(ui, gel.rect, s, not, h);
    let end = sub(a, a.width() - WORN.1, 0., WORN.1, a.height());
    let (x, xh) = hit(ui, (&key, "off"), end, &tf("Remove {name}", &[("name", s)]));
    if xh > 0.01 {
        let c = Rect::from_center_size(vec2(end.center().x - 1., end.center().y), Vec2::splat(20.));
        ui.painter().fill(c, Corner::Capsule, if not { WHITE } else { ink_color() }.fade(0.16 * xh))
    }
    if r.hovered && !x.hovered {
        tooltip(ui.ctx, r.id, a, if not { tr("Only this") } else { tr("Everything but this") })
    }
    if x.clicked() { Some(false) } else { r.clicked().then_some(true) }
}

/// As many stars as there are.
pub const STARS: u8 = 5;
/// Five stars from the left of `a`, each `step` wide. `value` is how many are given, if that is the same for all it
/// is about, and `quiet` is how much of the others there is. Returns how many were given now: a press on the last
/// one takes all of them away.
pub fn stars(ui: &mut Ui, key: impl std::hash::Hash, a: Rect, step: f32, value: Option<u8>, quiet: f32, label: &str) -> Option<u8> {
    let id = ui.make_id(key);
    let all = rect(a.left(), a.top(), step * STARS as f32, a.height());
    let r = ui.interact(id, all, Sense::Drag);
    ui.focusable(id);
    if let Some(n) = ui.access(id, Role::Slider, all) {
        n.label(label).numeric(value.unwrap_or(0) as f64, 0., STARS as f64, Some(1.));
    }
    ui.focus_ring(id, all, 10.);
    if r.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer
    }
    let now = value.unwrap_or(0);
    let under = r.pointer.map(|p| (((p.x - all.left()) / step).floor() + 1.).clamp(0., STARS as f32) as u8);
    // Pulled out to the left there are none.
    let over = under.filter(|_| r.held || r.hovered && ui.enabled).map(|n| if r.held { n } else { n.max(1) });
    for n in 0..STARS {
        let there = n < now;
        let to = match over {
            Some(o) if n < o => 1.,
            Some(_) if there => 0.35,
            Some(_) => 0.,
            None => there as u8 as f32,
        };
        // One after the other.
        let t = follow(ui.ctx, id.with(n), to, motion().paced(1. + 0.12 * n as f32));
        let mid = vec2(all.left() + (n as f32 + 0.5) * step, all.center().y);
        let size = step * 0.74;
        let mut p = ui.painter();
        let rest = (1. - t.clamp(0., 1.)) * quiet;
        if rest > 0.01 {
            p.icon(mid, size, Icon::StarOutline, muted_color().fade(0.62 * rest))
        }
        if t > 0.01 {
            p.icon(mid, size * lerp(0.6, 1., t), Icon::Star, accent_color().fade(t.clamp(0., 1.)))
        }
    }
    if r.released && !ui.ctx.input.canceled {
        let given = under.unwrap_or(0);
        let moved = (ui.ctx.input.press_origin.x - r.pointer.map_or(0., |p| p.x)).abs() > step * 0.5;
        return Some(if value == Some(given) && !moved { 0 } else { given });
    }
    if ui.ctx.has_focus(id) {
        for (key, to) in [(Key::Left, now.saturating_sub(1)), (Key::Right, (now + 1).min(STARS))] {
            if ui.ctx.input.take_key(key) {
                return Some(to)
            }
        }
    }
    None
}

/// Height of the chart of a range, and of the line below it that has its ends.
const CHART: f32 = 46.;
pub const RANGE: f32 = CHART + 34.;
/// A range `now` within `all`, pulled at both ends. `bars` say how many songs there are along the way.
pub fn range(ui: &mut Ui, key: impl std::hash::Hash, a: Rect, bars: &[usize], all: (u16, u16), now: (u16, u16), label: &str) -> Option<(u16, u16)> {
    let id = ui.make_id(key);
    let (chart, line) = (sub(a, 8., 0., a.width() - 16., CHART), a.top() + CHART + 8.);
    let r = ui.interact(id, rect(a.left(), a.top(), a.width(), CHART + 18.), Sense::Drag);
    let span = (all.1 - all.0).max(1) as f32;
    let at = |v: u16| chart.left() + chart.width() * v.saturating_sub(all.0) as f32 / span;
    let value = |x: f32| all.0 + ((x - chart.left()) / chart.width() * span).round().clamp(0., span) as u16;
    let mut new = now;
    if r.hovered || r.held {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer
    }
    // The end that is closer to the finger goes with it, until it is let go.
    let held: Option<bool> = ui.ctx.get(id.with("end"));
    if let Some(p) = r.pointer.filter(|_| r.held || r.released) {
        let v = value(p.x);
        let upper = match held.filter(|_| !r.pressed) {
            Some(upper) => upper,
            None if now.0 == now.1 => v > now.0,
            None => (p.x - at(now.1)).abs() < (p.x - at(now.0)).abs(),
        };
        // Past the other one it takes the place of that.
        let other = if upper { now.0 } else { now.1 };
        new = (v.min(other), v.max(other));
        let upper = if v == other { upper } else { v > other };
        ui.ctx.set(id.with("end"), Some(upper).filter(|_| r.held))
    } else if held.is_some() {
        ui.ctx.set(id.with("end"), None::<bool>)
    }
    let most = bars.iter().copied().max().unwrap_or(0).max(1) as f32;
    let w = chart.width() / bars.len().max(1) as f32;
    for (n, count) in bars.iter().enumerate() {
        let v = (all.0 as f32 + (n as f32 + 0.5) / bars.len() as f32 * (span + 1.)).floor() as u16;
        let inside = (now.0..=now.1).contains(&v);
        let on = follow(ui.ctx, id.with(("bar", n)), inside as u8 as f32, Tuning::SNAP).clamp(0., 1.);
        let tall = follow(ui.ctx, id.with(("tall", n)), (*count as f32 / most).sqrt(), motion()).max(0.);
        let h = if *count == 0 { 1.5 } else { (CHART - 6.) * tall + 2. };
        let b = rect(chart.left() + n as f32 * w + 0.5, chart.bottom() - h, (w - 1.).max(1.), h);
        ui.painter().fill(b, 1.5, Color::white(0.16).lerp(accent_color(), on))
    }
    let ends = [now.0, now.1].map(at);
    let mut p = ui.painter();
    p.fill(rect(chart.left() - 4., line - 2., chart.width() + 8., 4.), Corner::Capsule, Color::white(0.14));
    p.fill(rect(ends[0], line - 2., (ends[1] - ends[0]).max(0.), 4.), Corner::Capsule, accent_color());
    for (n, x) in ends.into_iter().enumerate() {
        let id = id.with(("end", n));
        let mine = held == Some(n == 1) || r.hovered && !r.held && r.pointer.is_some_and(|p| (p.x - x).abs() <= (p.x - ends[1 - n]).abs());
        let grown = ui.ctx.animate_bool(id, mine, Tuning::SNAP);
        let side = if css::spotify() { 12. } else { 16. } + 3. * grown;
        let knob = Rect::from_center_size(vec2(x, line), Vec2::splat(side));
        let mut p = ui.painter();
        p.shadow(knob, Corner::Capsule, 6., Color::black(0.3));
        p.fill(knob, Corner::Capsule, Color::WHITE);
        ui.focusable(id);
        ui.focus_ring(id, knob, Corner::Capsule);
        let v = [now.0, now.1][n];
        if let Some(node) = ui.access(id, Role::Slider, knob) {
            node.label(label).numeric(v as f64, all.0 as f64, all.1 as f64, Some(1.));
        }
        if ui.ctx.has_focus(id) {
            let step = ui.ctx.input.take_key(Key::Right) as i32 - ui.ctx.input.take_key(Key::Left) as i32;
            if step != 0 {
                let v = (v as i32 + step).clamp(all.0 as i32, all.1 as i32) as u16;
                new = if n == 0 { (v.min(now.1), now.1) } else { (now.0, v.max(now.0)) }
            }
        }
    }
    let y = line + 9.;
    for (n, v) in [new.0, new.1].into_iter().enumerate() {
        let c = rect(chart.left() - 8., y, chart.width() + 16., 17.);
        if n == 0 { text(ui, c, &v.to_string(), 12.5, Weight::Semibold, text_color()) } else { right(ui, c, &v.to_string(), 12.5, Weight::Semibold, text_color()) }
    }
    (new != now).then_some(new)
}
