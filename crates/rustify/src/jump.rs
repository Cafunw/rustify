//! The way to the song that plays: opens the list it plays from, brings its row into the middle of the page and
//! lights it up for a moment.
use super::*;
use library::Rows;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::widgets::scroll::{restore_scroll_offset, scroll_on, scroll_position};

/// How long a page has to come with its songs, in seconds. After that nobody waits for it any more.
const PATIENCE: f64 = 15.;
/// How long the row is lit.
const LIT: f64 = 1.7;

#[derive(Default)]
pub struct Jump {
    to: Option<To>,
    /// Which row it is, and where its middle is on the screen.
    at: Option<(usize, f32)>,
    /// The row that is lit with its song, and since when.
    lit: Option<(usize, String, f64)>,
}
struct To {
    page: Route,
    song: String,
    /// Which one of the list it is, for a song that is in it twice.
    near: usize,
    asked: f64,
    /// What filtered the page was taken away for it.
    opened: bool,
}

/// How much of its light a row has after `age` seconds.
fn light(age: f32) -> f32 {
    smoothstep(0., 0.22, age) * (1. - smoothstep(0.8, LIT as f32, age))
}
/// Where the page has to be scrolled to for a row whose middle is at `mid` now, with the page at `at` and seen
/// in `view`. Nothing where it is in plain sight already.
fn aim(at: f32, mid: f32, view: (f32, f32)) -> Option<f32> {
    let (tall, middle) = (view.1 - view.0, (view.0 + view.1) * 0.5);
    ((mid - middle).abs() > tall * 0.32).then(|| (at + mid - middle).max(0.))
}

impl Desk {
    /// Opens the list that plays and goes to the song in it. What comes out of the queue or goes on after the end
    /// of a list is not in it, so its album opens.
    pub fn show_playing(&mut self, ctx: &mut Context) {
        let Some(t) = self.audio.now_playing.clone() else {
            return ctx.toast(Some(Icon::Info), tr("Nothing playing"));
        };
        ctx.close_popups();
        self.v.fullscreen = false;
        let own = self.audio.context_song == t.uri || local_files::is_local_uri(&t.uri);
        if own && !rustify_core::dj::is_uri(&self.audio.context_uri) {
            self.open_source(ctx, &t)
        } else {
            self.open_own(ctx, &t)
        }
        self.jump_to(ctx, t.uri, self.audio.context_index)
    }
    /// Goes to a song on the page that is open, or that opens now. `near` is where it is, as far as that is known.
    pub fn jump_to(&mut self, ctx: &mut Context, song: String, near: usize) {
        let to = To { page: self.route.clone(), song, near, asked: ctx.time, opened: false };
        self.v.jump = Jump { to: Some(to), ..Default::default() };
        ctx.request_repaint()
    }
    /// Looks for the song among the `n` rows of a list that is drawn. `middle` is where the middle of a row is.
    pub fn jump_into(&mut self, ui: &mut Ui, list: &Rows, n: usize, middle: impl Fn(usize) -> f32) {
        if self.v.rendering_old {
            return;
        }
        let Some(to) = self.v.jump.to.as_mut() else { return };
        if to.page != self.route || ui.ctx.time - to.asked > PATIENCE {
            self.v.jump.to = None;
            return;
        }
        let song = |i: &usize| list.tracks.get(list.order.map_or(*i, |o| o.get(*i).copied().unwrap_or(*i))).is_some_and(|t| t.uri == to.song);
        if let Some(i) = (0..n).filter(song).min_by_key(|i| i.abs_diff(to.near)) {
            self.v.jump.at = Some((i, middle(i)))
        } else if !to.opened && list.tracks.iter().any(|t| t.uri == to.song) {
            // A word that is looked for or a mood hides it.
            to.opened = true;
            self.forget_find();
            self.forget_focus();
            (self.v.apple.loved, self.v.moods.on) = (false, None)
        } else {
            self.v.jump.to = None;
            return;
        }
        ui.ctx.request_repaint()
    }
    /// Scrolls the page to the row that was found. `view` is the part of the page that nothing lies over.
    pub fn follow_jump(&mut self, ui: &mut Ui, view: (f32, f32)) {
        let Some((i, mid)) = self.v.jump.at.take().filter(|_| !self.v.rendering_old) else { return };
        let Some(to) = self.v.jump.to.take() else { return };
        self.v.jump.lit = Some((i, to.song, ui.ctx.time));
        ui.ctx.request_repaint();
        let at = scroll_position(ui, "page").y;
        let Some(y) = aim(at, mid, view) else { return };
        // A long way only flickers by. The page is close at once, and still comes from the right side.
        let run = (view.1 - view.0) * 0.7;
        if (y - at).abs() > run * 1.5 && !ui.ctx.theme.reduce_motion {
            restore_scroll_offset(ui, "page", vec2(0., (y - run.copysign(y - at)).max(0.)))
        }
        scroll_on(ui, "page", vec2(0., y))
    }
    /// The light behind row `i` at `b`, which the page has just gone to.
    pub fn jump_light(&mut self, ui: &mut Ui, i: usize, t: &Track, b: Rect, round: f32) {
        let Some((n, song, since)) = self.v.jump.lit.as_ref() else { return };
        let age = ui.ctx.time - since;
        if age > LIT {
            self.v.jump.lit = None;
            return;
        }
        if *n != i || *song != t.uri || self.v.rendering_old {
            return;
        }
        ui.ctx.request_repaint();
        let (age, k) = (age as f32, light(age as f32));
        if css::spotify() {
            return ui.painter().fill(b, round, Color::white(0.2 * k));
        }
        let color = accent_color();
        if css::apple() {
            return ui.painter().fill(b, round, color.fade(0.34 * k));
        }
        // A drop that settles on the row.
        let wide = if ui.ctx.theme.reduce_motion { 0. } else { lerp(9., 0., smoothstep(0., 0.42, age)) };
        let a = b.expand2(vec2(wide, wide * 0.5));
        let mut p = ui.painter();
        p.fill(a, round + wide * 0.5, color.fade(0.26 * k));
        p.stroke(a, round + wide * 0.5, 1., color.lerp(WHITE, 0.4).fade(0.5 * k))
    }
}

#[test]
fn the_page_only_moves_for_a_row_that_is_not_in_sight() {
    let view = (100., 700.);
    assert_eq!(aim(50., 400., view), None);
    assert_eq!(aim(50., 560., view), None);
    assert_eq!(aim(50., 1400., view), Some(1050.));
    assert_eq!(aim(300., -500., view), Some(0.), "not over the beginning");
    assert_eq!(aim(2000., -500., view), Some(1100.));
    assert!(light(0.) == 0. && light(0.5) == 1. && light(LIT as f32) == 0.);
}
