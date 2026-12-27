//! The window about the listener's playlists: how they were before, and what can be put right in them. What it is
//! about draws what is in it, and here is what all of that shares.
use super::*;
use artist_modal::SHEET_CORNER;
use rust_glass::geometry::lerp;

pub struct Sheet {
    pub what: What,
    /// Whether it is one step further in than where it began.
    pub deep: bool,
    opened: f64,
    closing: Option<f64>,
}
pub enum What {
    Versions(versions::Versions),
    Clean(clean::Clean),
    /// What was listened to, as files.
    Diary,
    Goals(goals::Open),
    Origins(Box<origins::Map>),
    Stars(stars::Open),
    Focus(focus::Open),
    Smart(Box<smart::Open>),
    Arrange(arrange::Arrange),
    Together(Box<collab::Open>),
}
impl What {
    /// The width that it has where the window is wide enough.
    fn wide(&self) -> f32 {
        if matches!(self, What::Origins(_)) { origins::WIDE } else { 560. }
    }
    /// What stands above it: a title, what it is about, and how tall the window is.
    fn head(&self, deep: bool) -> (String, String, f32) {
        match self {
            What::Versions(v) => v.head(deep),
            What::Clean(c) => c.head(),
            What::Diary => diary::head(),
            What::Goals(o) => o.head(),
            What::Origins(m) => m.head(),
            What::Stars(o) => o.head(),
            What::Focus(o) => o.head(deep),
            What::Smart(o) => o.head(deep),
            What::Arrange(a) => a.head(),
            What::Together(o) => o.head(),
        }
    }
}
#[cfg(test)]
impl Sheet {
    pub fn about(&self) -> String {
        self.what.head(self.deep).1
    }
}
/// How a step further in comes and goes.
fn turn() -> Tuning {
    match css::skin() {
        Skin::Glass => Tuning::new(0.42, 0.86),
        Skin::Spotify => Tuning::new(0.22, 1.),
        Skin::Apple => Tuning::new(0.36, 1.),
    }
}
/// Height of a line with two lines of words.
pub const LINE: f32 = 54.;
/// A line that can be pressed, or only looked at. Returns whether it was pressed, and how much it is lit.
pub fn line(ui: &mut Ui, key: impl std::hash::Hash, a: Rect, label: &str) -> (bool, f32) {
    let (r, h) = hit_line(ui, key, a, label);
    let down = press(ui, &r);
    ui.painter().fill(a.shrink(down * 1.5), if css::spotify() { 4. } else { 12. }, Color::white(0.075 * h));
    (r.clicked(), h)
}
/// The two lines of words of a song or of something else, between `x` from the left and `keeps` from the right of `a`.
pub fn words(ui: &mut Ui, a: Rect, x: f32, keeps: f32, title: &str, detail: &str, c: Color) {
    let (w, y) = (a.width() - x - keeps, a.center().y);
    let one = detail.is_empty();
    text(ui, rect(a.left() + x, if one { y - 11. } else { y - 20. }, w, 22.), title, 14.5, Weight::Semibold, c);
    text(ui, rect(a.left() + x, y + 1., w, 18.), detail, 12.5, Weight::Regular, MUTED)
}

/// How far line `i` of a list has come in, `age` seconds after the list was there. In glass it swings a little.
pub fn comes(ui: &mut Ui, age: f64, i: usize) -> f32 {
    let t = (age - 0.03 * i.min(12) as f64) as f32;
    if ui.ctx.theme.reduce_motion || t > 0.7 {
        return 1.;
    }
    ui.ctx.request_repaint();
    if t <= 0. {
        return 0.;
    }
    match css::skin() {
        Skin::Glass => 1. - (-9. * t).exp() * ((9. * t).cos() + (9. * t).sin()),
        Skin::Spotify => 1. - (1. - (t / 0.18).min(1.)).powi(2),
        Skin::Apple => 1. - (1. - (t / 0.36).min(1.)).powi(3),
    }
}

impl Desk {
    pub fn open_sheet(&mut self, ctx: &mut Context, what: What) {
        self.v.sheet = Some(Sheet { what, deep: false, opened: ctx.time, closing: None });
        ctx.request_repaint()
    }
    /// Goes one step back in it, or closes it.
    pub fn leave_sheet(&mut self, now: f64) {
        if let Some(s) = self.v.sheet.as_mut() {
            if s.deep {
                s.deep = false
            } else {
                s.closing.get_or_insert(now);
            }
        }
    }
    pub fn sheet(&mut self, ctx: &mut Context) {
        let Some(mut s) = self.v.sheet.take() else { return };
        let still = ctx.theme.reduce_motion;
        let t = match s.closing {
            Some(at) => 1. - stage::phase(ctx.time, at, if still { 0.001 } else { 0.2 }),
            None if still => 1.,
            None => stage::phase(ctx.time, s.opened, 0.26),
        }
        .clamp(0., 1.);
        if s.closing.is_some() && t <= 0.001 {
            if let What::Stars(o) = s.what {
                self.stars_left(ctx, o)
            }
            return;
        }
        if t < 1. {
            ctx.request_repaint()
        }
        let screen = ctx.screen;
        let (title, about, tall) = s.what.head(s.deep);
        let id = Id::new(("sheet", s.opened.to_bits()));
        let tall = ctx.animate(id.with("tall"), tall.min(screen.height() - 40.), turn());
        let area = Rect::from_center_size(screen.center(), vec2((screen.width() - 40.).min(s.what.wide()), tall));
        let block = ctx.layer(Id::new("sheet-scrim"), Order::Modal);
        ctx.interact(Id::new("sheet-block"), screen, screen, block, Sense::Click);
        let mut p = ctx.painter(block, screen);
        if !still && t > 0.01 {
            p.blur(screen, 0., 16. * t)
        }
        p.fill(screen, 0., Color::black(0.44 * t));
        // The button of a message is over it.
        let told = ctx.input.pointer.is_some_and(|p| ctx.toast_buttons().any(|b| b.contains(p)));
        let mut leaves = s.closing.is_none() && ctx.pressed_outside(area) && !told && self.v.menu.is_none();
        let small = 1. - 0.05 * (1. - t);
        ctx.clear_focus_list();
        let corner = if css::apple() { SHEET_CORNER } else if css::spotify() { 12. } else { 30. };
        Panel::new(id, area.scale_from_center(small, small)).presence(t).order(Order::Popup).padding(22.).corner(corner).show(ctx, |ui| {
            ui.opacity = t;
            ui.spacing = 0.;
            ui.enabled = s.closing.is_none();
            let head = row(ui, 36.);
            // The way back comes in from the side, and the title makes room for it.
            let back = ui.ctx.animate_bool(id.with("back"), s.deep, turn()).clamp(0., 1.);
            if back > 0.01 {
                let old = ui.opacity;
                ui.opacity *= back;
                if icon(ui, "sheet-back", sub(head, lerp(-14., -6., back), 0., 36., 36.), Icon::ChevronLeft, tr("Back"), false) {
                    s.deep = false
                }
                ui.opacity = old
            }
            let name = sub(head, 38. * back, 0., head.width() - 46. - 38. * back, 36.);
            mark_heading(ui, name, &title);
            text_snug(ui, name, &title, 21., Weight::Bold, text_color());
            leaves |= icon(ui, "sheet-close", sub(head, head.width() - 36., 0., 36., 36.), Icon::Close, tr("Close"), false);
            let a = row(ui, 24.);
            text(ui, a, &about, 13.5, Weight::Regular, MUTED);
            ui.space(8.);
            let (mut body, deep) = (ui.available(), s.deep);
            body.max.y = area.bottom() - 22.;
            // Both steps are there while one takes the place of the other.
            let far = if still { 0. } else { 34. };
            for (there, inner) in [(1. - back, false), (back, true)] {
                if there < 0.01 {
                    continue;
                }
                let x = if inner { far * (1. - there) } else { -far * (1. - there) };
                let (clip, opacity, on) = (ui.clip, ui.opacity, ui.enabled);
                (ui.clip, ui.opacity, ui.enabled) = (clip.intersect(body.expand2(vec2(10., 0.))), opacity * there, on && inner == deep);
                ui.in_rect(("sheet-step", inner), body.translate(vec2(x, 0.)), |ui| {
                    ui.spacing = 0.;
                    leaves |= self.sheet_body(ui, &mut s, inner)
                });
                (ui.clip, ui.opacity, ui.enabled) = (clip, opacity, on)
            }
        });
        if leaves {
            s.closing.get_or_insert(ctx.time);
        }
        // Something that was done in it may have opened another one.
        self.v.sheet.get_or_insert(s);
    }
    /// Draws one step of it. Returns whether that is all.
    fn sheet_body(&mut self, ui: &mut Ui, s: &mut Sheet, inner: bool) -> bool {
        match &mut s.what {
            What::Versions(v) => self.versions(ui, v, &mut s.deep, inner),
            What::Clean(c) => self.clean(ui, c),
            What::Diary => {
                self.diary(ui);
                false
            }
            What::Origins(m) => self.origins(ui, m),
            What::Goals(o) => {
                self.goals_sheet(ui, o);
                false
            }
            What::Stars(o) => {
                self.stars_sheet(ui, o);
                false
            }
            What::Focus(o) => self.focus_sheet(ui, o, &mut s.deep, inner),
            What::Smart(o) => self.smart_sheet(ui, o, &mut s.deep, inner),
            What::Arrange(a) => self.arrange(ui, a),
            What::Together(o) => self.together_sheet(ui, o),
        }
    }
}
