//! Toasts: short messages at the top of the window.

use crate::animation::{POINTS, Spring, Tuning};
use crate::color::Color;
use crate::context::{Context, Cursor, Id, Order, Sense};
use crate::geometry::{Rect, Vec2, lerp, smoothstep, vec2};
use crate::icon::Icon;
use crate::material::{Corner, Glass, GlassShape};
use crate::text::{TextStyle, Weight};
use crate::ui::Ui;
use crate::widgets::press::PressEffect;

/// How long a message stays, in seconds.
const STAYS: f64 = 2.6;
/// The same with a button, which has to be reached first.
const STAYS_WITH_BUTTON: f64 = 6.0;
/// Height of the button, and the room between it and the edge of the message.
const BUTTON: f32 = 30.0;
const EDGE: f32 = 8.0;

#[derive(Clone, Debug)]
pub(crate) struct ToastState {
    icon: Option<Icon>,
    pub(crate) text: String,
    born: Option<f64>,
    t: Spring,
    y: Spring,
    key: u64,
    /// The label of the button and what it stands for.
    button: Option<(String, u64)>,
    /// Where that button can be pressed.
    pub(crate) place: Option<Rect>,
    /// Leaves, however long it has been there.
    closed: bool,
}

impl ToastState {
    pub(crate) fn new(icon: Option<Icon>, text: String, button: Option<(String, u64)>) -> Self {
        Self { icon, text, born: None, t: Spring::new(0.0), y: Spring::default(), key: 0, button, place: None, closed: false }
    }
    pub(crate) fn action(&self) -> Option<u64> {
        self.button.as_ref().map(|b| b.1)
    }
    pub(crate) fn close(&mut self) {
        self.closed = true;
        self.place = None;
    }
    fn stays(&self) -> f64 {
        if self.button.is_some() { STAYS_WITH_BUTTON } else { STAYS }
    }
    fn left(&self, now: f64) -> f64 {
        if self.closed { 0.0 } else { self.stays() - (now - self.born.unwrap_or(now)) }
    }
}

struct Face {
    rect: Rect,
    text: std::rc::Rc<crate::text::TextLayout>,
    icon: Option<Icon>,
    shown: f32,
    /// Room for the icon.
    lead: f32,
    button: Option<(std::rc::Rc<crate::text::TextLayout>, u64)>,
    /// Room for the button.
    tail: f32,
}

pub(crate) fn show_toasts(ctx: &mut Context) {
    let mut list = ctx.take_toasts();
    if list.is_empty() {
        return;
    }
    let layer = ctx.layer(Id::new("toasts"), Order::Toast);
    let now = ctx.time;
    let mut y = 24.0;
    let n = list.len();
    let mut shapes = Vec::new();
    let mut faces = Vec::new();
    let mut moving = false;
    let mut next_hide = f64::MAX;
    for (i, t) in list.iter_mut().enumerate() {
        if t.born.is_none() {
            t.born = Some(now);
            t.key = (now * 1000.0) as u64 + i as u64;
        }
        let show = t.left(now) > 0.0 && i + 4 > n;
        let tune = ctx.tuning(if show { Tuning::APPEAR } else { Tuning::LEAVE });
        moving |= t.t.step(show as u32 as f32, tune, ctx.dt);
        moving |= t.y.step_within(y, ctx.tuning(Tuning::SMOOTH), ctx.dt, POINTS);
        if show {
            next_hide = next_hide.min(t.left(now));
        } else {
            t.place = None;
        }
        let l = ctx.text.layout(&t.text, &TextStyle::new(14.0).weight(Weight::Semibold));
        let button = t.button.as_ref().map(|(label, action)| {
            (ctx.text.layout(label, &TextStyle::new(13.0).weight(Weight::Semibold)), *action)
        });
        let tail = button.as_ref().map_or(0.0, |(b, _)| b.size.x + 26.0 + 14.0 - (20.0 - EDGE));
        // A small window has no room for the icon next to a button.
        let icon = t.icon.filter(|_| button.is_none() || l.size.x + tail + 68.0 < ctx.screen.width() - 16.0);
        let iw = if icon.is_some() { 28.0 } else { 0.0 };
        let full = vec2(l.size.x + iw + tail + 40.0, 46.0);
        // Starts as a small drop at the top edge.
        let size = vec2(lerp(46.0, full.x, t.t.value), lerp(34.0, full.y, t.t.value.min(1.1)));
        let cy = lerp(-30.0, t.y.value + 23.0, t.t.value);
        let r = Rect::from_center_size(vec2(ctx.screen.center().x, cy), size.max(Vec2::splat(8.0)));
        shapes.push(GlassShape::new(r, Corner::Capsule));
        faces.push(Face { rect: r, text: l, icon, shown: t.t.value, lead: iw, button, tail });
        if show {
            y += 54.0;
        }
    }
    let mut g = Glass::group(shapes, ctx.theme.thick).fuse(5.0);
    g.material.shadow_radius = 22.0;
    g.material.blur = 6.0;
    let a = ctx.prepare_glass(Id::new("toasts"), &mut g, false);
    let c = a.surface().text_color();
    ctx.painter(layer, Rect::EVERYTHING).glass(&g);
    for (f, t) in faces.into_iter().zip(list.iter_mut()) {
        let (r, l, iw) = (f.rect, f.text, f.lead);
        let k = smoothstep(0.45, 0.95, f.shown);
        let x = r.center().x - (l.size.x + iw + f.tail) * 0.5;
        let mut p = ctx.painter(layer, Rect::EVERYTHING);
        if let Some(i) = f.icon {
            p.icon(vec2(x + 9.0, r.center().y), 19.0, i, c.fade(k));
        }
        p.text(vec2(x + iw, r.center().y - l.size.y * 0.5), &l, c.fade(k));
        let Some((label, action)) = f.button else { continue };
        let size = vec2(label.size.x + 26.0, BUTTON);
        let at = Rect::from_min_size(vec2(r.right() - EDGE - size.x, r.center().y - size.y * 0.5), size);
        let there = t.left(now) > 0.0 && k > 0.9;
        if there {
            t.place = Some(at);
        }
        let held = toast_button(ctx, layer, at, &t.text, t.button.as_ref().map_or("", |b| &b.0), &label, action, k, there);
        if held {
            // The message waits for a pointer that has come to its button.
            t.born = t.born.map(|b| b + ctx.dt as f64);
            next_hide = next_hide.min(0.0);
        }
        if ctx.toast_pressed == Some(action) {
            t.close();
            moving = true;
        }
    }
    list.retain(|t| t.left(now) > 0.0 || t.t.value > 0.01);
    // A toast that rests needs no frames until it leaves.
    if moving || next_hide == f64::MAX || next_hide <= 0.0 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(next_hide.max(0.001)));
    }
    ctx.put_toasts(list);
}

/// The button of a message, in the accent color of the theme. Returns whether the pointer or the keyboard is
/// on it.
#[allow(clippy::too_many_arguments)]
fn toast_button(
    ctx: &mut Context,
    layer: usize,
    at: Rect,
    text: &str,
    name: &str,
    label: &std::rc::Rc<crate::text::TextLayout>,
    action: u64,
    shown: f32,
    there: bool,
) -> bool {
    let id = Id::new("toast-button").with(action);
    let screen = ctx.screen;
    let mut ui = Ui::new(ctx, layer, id, screen);
    let r = ui.interact(id, if there { at } else { Rect::default() }, Sense::Click);
    if there {
        if let Some(n) = ui.access(id, crate::accessibility::Role::Button, at) {
            n.label(format!("{name}: {text}"));
        }
        ui.focusable(id);
    }
    if r.hovered {
        ui.ctx.cursor = Cursor::Pointer;
    }
    let gel = PressEffect::update(ui.ctx, &r, 1.0);
    let accent = ui.ctx.theme.accent;
    let ink = if accent.luma() > 0.55 { Color::hex(0x101012) } else { Color::WHITE };
    let place = Rect::from_center_size(at.center(), at.size() * gel.scale);
    let mut p = ui.painter();
    p.fill(place, Corner::Capsule, accent.fade(shown));
    p.fill(place, Corner::Capsule, Color::WHITE.fade((0.1 * gel.hover + 0.08 * gel.amount.max(0.0)) * shown));
    p.text_centered(Rect::from_center_size(place.center(), label.size), label, ink.fade(shown), gel.scale);
    ui.focus_ring(id, place, Corner::Capsule);
    if r.clicked() {
        ui.ctx.toast_pressed = Some(action);
    }
    r.hovered || r.held || r.focused
}

#[cfg(test)]
mod tests {
    use crate::context::Context;
    use crate::geometry::{vec2, Vec2};
    use crate::input::Event;

    struct Shown(Context, u32);
    impl Shown {
        /// Runs a frame and returns the button that was pressed in the one before.
        fn frame(&mut self, events: &[Event]) -> Option<u64> {
            self.0.begin_frame(vec2(800.0, 600.0), 1.0, self.1 as f64 / 60.0, events);
            self.1 += 1;
            let pressed = self.0.take_toast_action();
            self.0.end_frame();
            pressed
        }
        fn frames(&mut self, n: usize) {
            for _ in 0..n {
                assert_eq!(self.frame(&[]), None);
            }
        }
        fn button(&self) -> Option<Vec2> {
            self.0.toast_buttons().next().map(|r| r.center())
        }
    }
    fn shown() -> Shown {
        let mut s = Shown(Context::new(), 0);
        s.frames(2);
        s.0.toast_action(None, "Removed", "Undo", 7);
        s.frames(40);
        s
    }

    #[test]
    fn a_button_is_pressed_once_and_takes_its_toast_away() {
        let mut s = shown();
        let at = s.button().expect("a button");
        assert_eq!(s.frame(&[Event::PointerMoved(at), Event::PointerDown]), None);
        assert_eq!(s.frame(&[Event::PointerUp]), None, "it is drawn after that");
        assert_eq!(s.frame(&[]), Some(7));
        s.frames(60);
        assert!(s.button().is_none());
    }

    #[test]
    fn a_toast_with_a_button_waits_for_the_pointer() {
        let mut s = shown();
        let at = s.button().unwrap();
        s.frames(60 * 4);
        assert!(s.button().is_some(), "longer than one without");
        s.frame(&[Event::PointerMoved(at)]);
        s.frames(60 * 10);
        assert!(s.button().is_some(), "the pointer is on it");
        s.frame(&[Event::PointerMoved(vec2(5.0, 500.0))]);
        s.frames(60 * 7);
        assert!(s.button().is_none(), "and then it goes");
    }

    #[test]
    fn a_toast_goes_when_its_button_is_of_no_use() {
        let mut s = shown();
        s.0.close_toast(8);
        s.frames(60);
        assert!(s.button().is_some(), "that is another one");
        s.0.close_toast(7);
        s.frames(60);
        assert!(s.button().is_none());
        s.0.toast(None, "Saved");
        s.frames(20);
        assert!(s.button().is_none(), "a usual one has none");
    }
}
