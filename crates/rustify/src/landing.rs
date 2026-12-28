//! What was dragged does not vanish when it is let go. Its plate goes into what takes it, which gives a little,
//! or down on the row where it was put, or back to where it was taken from.
use super::*;
use library::{Held, PLATE};
use rust_glass::animation::{Spring, SpringRect};
use rust_glass::geometry::{lerp, smoothstep};

/// The plate with what is dragged, as it was drawn last.
#[derive(Clone)]
pub struct Plate {
    pub at: Rect,
    /// How wide it is with its words, how much of it is only the cover, and how much of its sign is there.
    pub whole: f32,
    pub tile: f32,
    pub signed: f32,
    pub held: Held,
    pub art: ImageSet,
    pub round: bool,
    pub icon: Icon,
    pub name: String,
    pub status: String,
    pub sign: Icon,
    /// The library has it already.
    pub known: bool,
    /// How fast it goes, in points per second.
    pub speed: Vec2,
}
/// Where it goes when it is let go.
#[derive(Clone)]
pub struct Goal {
    to: Rect,
    /// It ends as a cover, not as the whole plate.
    cover: bool,
    /// What gives when it is there, see [`Desk::gulped`].
    gulp: Option<String>,
}
pub struct Landing {
    pub plate: Plate,
    goal: Goal,
    at: SpringRect,
    /// How far it has come, from 0 to 1.
    way: Spring,
}
/// How the plate goes there, how it changes its size, and how what takes it gives: the motion, and how fast that
/// begins.
fn pace() -> (Tuning, Tuning, Tuning, f32) {
    match css::skin() {
        Skin::Glass => (Tuning::new(0.4, 0.76), Tuning::new(0.36, 0.95), Tuning::new(0.44, 0.4), 4.2),
        Skin::Spotify => (Tuning::new(0.26, 1.), Tuning::new(0.26, 1.), Tuning::new(0.26, 1.), 4.),
        Skin::Apple => (Tuning::new(0.46, 1.), Tuning::new(0.46, 1.), Tuning::new(0.44, 0.75), 3.),
    }
}
/// The plate as it lies on a row whose left end is `x` and whose middle is `y`.
pub fn on_row(x: f32, y: f32) -> Rect {
    rect(x, y - PLATE.y * 0.5, PLATE.x, PLATE.y)
}

impl Desk {
    /// It goes into the cover at `a`, or what is there in place of one. `gulp` is what gives there.
    pub fn lands_in(&mut self, a: Rect, gulp: &str) {
        let z = a.width().min(a.height()).clamp(12., 60.);
        self.v.goal = Some(Goal { to: Rect::from_center_size(a.center(), Vec2::splat(z * 0.6)), cover: true, gulp: Some(gulp.into()) })
    }
    /// It is put down here, where a row comes to be.
    pub fn lands_on(&mut self, a: Rect) {
        self.v.goal = Some(Goal { to: a, cover: false, gulp: None })
    }
    /// Sends a plate from the row or the bar at `from` into the button of the queue, as if it had been dragged
    /// there. To be called when everything is laid out.
    pub fn fly_to_queue(&mut self, ctx: &Context, from: Rect, art: &ImageSet, name: String) {
        let button = self.v.queue_button;
        if ctx.theme.reduce_motion || !button.is_positive() || ctx.dragged_id().is_some() {
            return;
        }
        let whole = PLATE.x.min(from.width());
        let x = ctx.input.pointer.filter(|p| from.contains(*p)).map_or(from.left(), |p| (p.x - 28.).min(from.right() - whole).max(from.left()));
        let at = rect(x, from.center().y - PLATE.y * 0.5, whole, PLATE.y);
        self.v.plate = Some(Plate {
            at,
            whole,
            tile: 0.,
            signed: 1.,
            held: Held::Joins,
            art: art.clone(),
            round: false,
            icon: Icon::Music,
            name,
            status: tr("Add to queue").into(),
            sign: Icon::Queue,
            known: false,
            speed: Vec2::ZERO,
        });
        self.lands_in(button, "queue")
    }
    /// What it was taken from, in the frame that is drawn. `a` is where the plate would lie on it.
    pub fn drag_home(&mut self, ctx: &Context, a: Rect) {
        self.v.drag_home = Some((ctx.frame, a))
    }
    /// Lets go of the plate, if there is one, and draws it on its way.
    pub fn land(&mut self, ctx: &mut Context) {
        let goal = self.v.goal.take();
        let home = self.v.drag_home.take_if(|h| h.0 + 1 >= ctx.frame);
        if let Some(plate) = self.v.plate.take() {
            let goal = goal.or_else(|| Some(Goal { to: home?.1, cover: false, gulp: None }));
            // With nowhere to go it is gone where it is.
            let goal = goal.unwrap_or_else(|| Goal { to: Rect::from_center_size(plate.at.center(), plate.at.size() * 0.72), cover: plate.tile > 0.5, gulp: None });
            let mut at = SpringRect::new(plate.at);
            let v = plate.speed * (1600. / plate.speed.length().max(1600.));
            (at.center.x.velocity, at.center.y.velocity) = (v.x, v.y);
            self.v.landing = Some(Landing { plate, goal, at, way: Spring::new(0.) });
        }
        if let Some((_, s)) = &mut self.v.gulp {
            let (_, _, tuning, _) = pace();
            if s.step(0., ctx.tuning(tuning), ctx.dt) { ctx.request_repaint() } else { self.v.gulp = None }
        }
        let Some(mut l) = self.v.landing.take() else { return };
        let (go, size, _, push) = pace();
        let (go, size) = (ctx.tuning(go), ctx.tuning(size));
        l.at.step(l.goal.to, go, size, ctx.dt);
        l.way.step(1., Tuning::new(size.response, 1.), ctx.dt);
        ctx.request_repaint();
        let way = l.way.value.clamp(0., 1.);
        if way > 0.86 {
            if let Some(what) = l.goal.gulp.take().filter(|_| !ctx.theme.reduce_motion) {
                let mut s = Spring::new(0.);
                s.velocity = push;
                self.v.gulp = Some((what, s))
            }
        }
        if way > 0.99 {
            return;
        }
        let cover = l.goal.cover as u8 as f32;
        let words = smoothstep(0., 0.45, way);
        let mut p = Plate { at: l.at.rect(), tile: lerp(l.plate.tile, cover, words), ..l.plate.clone() };
        if l.goal.gulp.is_none() && !l.goal.cover {
            p.signed *= 1. - words
        }
        self.draw_plate(ctx, &p, if l.goal.cover { smoothstep(0.1, 0.8, way) } else { 0. }, 1. - smoothstep(0.74, 0.985, way));
        self.v.landing = Some(l)
    }
    /// `a`, larger for a moment after `what` has taken something that was dragged.
    pub fn gulped(&self, what: &str, a: Rect) -> Rect {
        match &self.v.gulp {
            Some((key, s)) if key == what => a.expand(a.width() * 0.5 * s.value),
            _ => a,
        }
    }
    /// What has this id is taken now. It does not go pale all at once.
    pub fn row_taken(&self, ctx: &mut Context, id: Id) {
        ctx.animate_bool(id.with("carried"), false, motion::SWIFT);
    }
    /// How much of a row is there that is `carried` or was. It is itself again when its plate is back.
    pub fn row_there(&self, ui: &mut Ui, id: Id, carried: bool) -> f32 {
        if !carried && self.v.landing.is_none() {
            return 1.;
        }
        1. - 0.5 * ui.ctx.animate_bool(id.with("carried"), carried, motion::SWIFT).clamp(0., 1.)
    }
    /// Keeps the plate as it is drawn, for when it is let go.
    pub fn keep_plate(&mut self, ctx: &Context, mut p: Plate) {
        if let Some(old) = self.v.plate.as_ref().filter(|_| ctx.dt > 0.) {
            p.speed = old.speed.lerp((p.at.min - old.at.min) / ctx.dt, 0.35)
        }
        // What was let go before is forgotten: there is only one hand.
        self.v.landing = None;
        self.v.plate = Some(p)
    }
}
