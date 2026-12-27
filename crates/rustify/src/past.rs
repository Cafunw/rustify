//! Going back to what played before. A queue that another one took the place of comes back as it was, from the line
//! that says so, with the key that takes back edits, or out of the list of the last ones above the queue.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::widgets::popup::{popup, popup_shown};
use rust_glass::animation::Spring;
use rustify_player::Past;
use std::time::Instant;

/// The key takes back only what was just done. Whoever wants more has the list.
const RECENT: Duration = Duration::from_secs(15 * 60);
/// For so long after an edit it takes that back, also when somebody has jumped in the song since then.
const EDITED: Duration = Duration::from_secs(2 * 60);
/// A message that nobody could read in time is not shown any more.
const NEWS: Duration = Duration::from_secs(5);
/// Width of the list, and the height of its lines and of their covers.
const WIDTH: f32 = 330.;
const ROW: f32 = 54.;
const COVER: f32 = 38.;
/// How many covers fly back.
const FLY: usize = 5;

/// What is known of it, and what is on its way.
#[derive(Default)]
pub struct Earlier {
    /// How often a queue had been replaced when it was looked at last.
    serial: u64,
    /// The queues that can be taken back, and a jump in the song that plays, by the numbers that edits have too.
    queues: Vec<(u64, u64)>,
    jump: Option<(u64, rustify_player::Jump, Instant)>,
    /// The greatest number that an edit has had, and since when.
    edited: Option<(u64, Instant)>,
    button: Rect,
    opened: f64,
    /// One was asked for: from where, when, and which queue was there.
    asked: Option<(Vec2, f64, u64)>,
    comes: Option<Comes>,
}
/// A queue that is on its way back into its place.
struct Comes {
    at: f64,
    from: Vec2,
    covers: Vec<ImageSet>,
    landed: bool,
}
impl Comes {
    /// How long one row or cover takes, how much later the next one begins, and when all of it is over.
    fn pace() -> (f32, f32, f64) {
        match css::skin() {
            Skin::Glass => (0.56, 0.055, 1.1),
            Skin::Spotify => (0.17, 0.028, 0.6),
            Skin::Apple => (0.62, 0., 0.62),
        }
    }
    /// How far the row `n` has come.
    fn t(&self, now: f64, n: usize) -> f32 {
        let (time, later, _) = Self::pace();
        (((now - self.at) as f32 - later * n.min(9) as f32) / time).clamp(0., 1.)
    }
}
/// Goes a little past its end and swings back.
pub fn swing(t: f32) -> f32 {
    1. - (1. - t).powi(3) * (std::f32::consts::PI * 1.25 * t).cos()
}

impl Desk {
    fn earlier_id() -> Id {
        Id::new("earlier-queues")
    }
    /// The number of what was done last and can be taken back, but for what only changes what is heard: an edit, a
    /// cleared queue, stars, a note, a request that was taken off its playlist, a filter that was forgotten or a
    /// playlist that no longer fills itself.
    fn last_edit(&self) -> Option<u64> {
        let kept = [self.v.note_gone.as_ref().map(|g| g.number), self.v.prompts.gone(), self.v.stars.given(), self.filter_deed(), self.smart_deed()];
        self.v.undos.last().map(|u| u.0).into_iter().chain(kept.into_iter().chain([self.v.queue_cleared.map(|c| c.0)]).flatten()).max()
    }
    /// The same with all others: a queue that was replaced, a jump, another length, and a guest that was sent away.
    pub fn last_deed(&self) -> Option<u64> {
        let (e, a) = (&self.v.earlier, &self.local);
        let edit = self.last_edit();
        let edited = e.edited.is_some_and(|(n, at)| edit == Some(n) && at.elapsed() < EDITED);
        let here = self.remote_target().is_none();
        let queue = e.queues.last().filter(|(_, id)| here && a.past.iter().any(|p| p.id == *id && p.at.elapsed() < RECENT));
        let jump = e.jump.as_ref().filter(|j| here && !edited && j.1.generation == a.playback_generation && j.2.elapsed() < RECENT);
        [edit, queue.map(|q| q.0), jump.map(|j| j.0), self.length_deed(), self.guest_deed()].into_iter().flatten().max()
    }
    /// Brings back the queue or the place in the song that `number` stands for, or, without one, if that was the last
    /// thing done.
    pub fn undo_play(&mut self, ctx: &mut Context, number: Option<u64>) -> bool {
        let last = if self.pending.is_none() { self.last_deed() } else { None };
        let Some(n) = number.or(last) else { return false };
        if self.undo_length(ctx, n) {
            return true;
        }
        if let Some(at) = self.v.earlier.queues.iter().position(|q| q.0 == n) {
            let (_, id) = self.v.earlier.queues.remove(at);
            ctx.close_toast(n);
            // It flies out of the message, which is up there also when its key was pressed.
            let from = vec2(ctx.screen.center().x, 47.);
            self.go_back(ctx, id, true, from);
            return true;
        }
        if let Some((_, jump, _)) = self.v.earlier.jump.take_if(|j| j.0 == n) {
            self.player.seek_ms(jump.from_ms);
            return true;
        }
        false
    }
    fn go_back(&mut self, ctx: &mut Context, id: u64, undo: bool, from: Vec2) {
        let Some(p) = self.local.past.iter().find(|p| p.id == id).cloned() else { return };
        self.dj.cancel();
        self.v.radio_seq = self.v.radio_seq.wrapping_add(1);
        self.v.remote_ab.clear();
        (self.v.started, self.v.pending_play, self.v.restore, self.v.starts) = (true, None, None, None);
        if p.heard || !undo {
            self.expect_start(&p.label, &p.uri, &p.song, p.position_ms)
        }
        self.player.send(PlayerCommand::BringBack { id, undo });
        // The cover comes from where the one before the song would.
        self.v.stage.requested = -1;
        self.v.earlier.asked = Some((from, ctx.time, self.local.context_revision));
        ctx.request_repaint()
    }
    /// Says that something else plays, and follows a queue that comes back.
    pub fn follow_past(&mut self, ctx: &mut Context) {
        let a = self.local.clone();
        let here = self.remote_target().is_none();
        let edit = self.last_edit();
        let e = &mut self.v.earlier;
        if edit > e.edited.map(|d| d.0) {
            e.edited = edit.map(|n| (n, Instant::now()))
        }
        if a.past_serial != e.serial {
            let before = std::mem::replace(&mut e.serial, a.past_serial);
            e.queues.retain(|(n, id)| {
                let there = a.past.iter().any(|p| p.id == *id);
                if !there {
                    ctx.close_toast(*n)
                }
                there
            });
            // Another song of the same list is no surprise, and nothing that a key would have to take back.
            if let Some(p) = a.past.first().filter(|p| !p.undone && p.id > before && p.heard && (p.other || p.own)) {
                let n = self.v.undo_number;
                self.v.undo_number += 1;
                e.queues.push((n, p.id));
                if here && p.at.elapsed() < NEWS {
                    for (old, _) in &e.queues {
                        ctx.close_toast(*old)
                    }
                    ctx.toast_action(Some(Icon::Queue), tr("Playing something else now"), tr("Back"), n)
                }
            }
        }
        match a.jumped {
            Some(j) if e.jump.as_ref().is_none_or(|old| old.1.id != j.id) => {
                let n = self.v.undo_number;
                self.v.undo_number += 1;
                e.jump = Some((n, j, Instant::now()))
            }
            None => e.jump = None,
            _ => (),
        }
        if let Some((from, at, revision)) = e.asked {
            if a.context_revision != revision {
                e.asked = None;
                // The rows come in a way of their own.
                self.v.queue_seats = Default::default();
                if !ctx.theme.reduce_motion {
                    let covers = a.upcoming.iter().take(FLY).map(|u| u.track.art.clone()).collect();
                    e.comes = Some(Comes { at: ctx.time, from, covers, landed: false })
                }
            } else if ctx.time - at > 3. {
                e.asked = None
            }
            ctx.request_repaint()
        }
        if let Some(c) = &e.comes {
            if ctx.time - c.at > Comes::pace().2 { e.comes = None } else { ctx.request_repaint() }
        }
    }
    /// How far the row `n` of the queue is from its place while the queue comes back, and how much of it is there.
    pub fn past_row(&self, ctx: &Context, n: usize) -> (Vec2, f32) {
        let Some(c) = &self.v.earlier.comes else { return (Vec2::ZERO, 1.) };
        let t = c.t(ctx.time, n);
        match css::skin() {
            // Its cover is in the air until then.
            Skin::Glass if n < FLY => (Vec2::ZERO, smoothstep(0.62, 1., t)),
            Skin::Glass => (vec2(0., 8. * (1. - t)), t),
            Skin::Spotify => (vec2(-34. * (1. - t), 0.), t),
            Skin::Apple => (vec2(-26. * (1. - smoothstep(0., 1., t)), 0.), 1.),
        }
    }
    /// How far the page is turned that the queue comes back on, from its left edge.
    pub fn past_page(&self, ctx: &Context) -> Option<f32> {
        self.v.earlier.comes.as_ref().filter(|_| css::apple()).map(|c| smoothstep(0., 1., c.t(ctx.time, 0)))
    }
    /// The covers that fly out of the message into the queue, or into its button while it is closed.
    pub fn past_flight(&mut self, ctx: &mut Context) {
        if css::skin() != Skin::Glass {
            return;
        }
        let Some(mut c) = self.v.earlier.comes.take() else { return };
        let open = self.v.pane == Pane::Queue && !self.v.queue_rows.is_empty();
        let button = self.v.queue_button;
        let layer = ctx.layer(Id::new("past-flight"), rust_glass::context::Order::Popover);
        let mut ui = Ui::new(ctx, layer, Id::new("past-flight"), Rect::EVERYTHING);
        for (n, art) in c.covers.iter().enumerate().rev() {
            let to = if open { self.v.queue_rows.iter().find(|r| r.0 == n).map(|r| playback::queue_cover(r.1)) } else { Some(button) };
            let Some(to) = to.filter(|r| r.is_positive()) else { continue };
            let t = c.t(ui.ctx.time, n);
            if t <= 0. || t >= 1. {
                continue;
            }
            let e = swing(t);
            // They leave the message one after another and to alternating sides.
            let side = if n % 2 == 0 { 1. } else { -1. };
            let bend = vec2(side * 34., 12.) * (std::f32::consts::PI * t).sin();
            let at = c.from.lerp(to.center(), e) + bend;
            let size = lerp(18., if open { to.width() } else { 16. }, e.min(1.));
            let away = if open { 1. - smoothstep(0.86, 1., t) * 0.6 } else { 1. - smoothstep(0.8, 1., t) };
            ui.opacity = smoothstep(0., 0.18, t) * away;
            self.cover(&mut ui, Rect::from_center_size(at, Vec2::splat(size)), art, false, Icon::Music)
        }
        if !open && !c.landed && c.t(ctx.time, 0) > 0.86 {
            c.landed = true;
            let mut s = Spring::new(0.);
            s.velocity = 4.;
            self.v.gulp = Some(("queue".into(), s))
        }
        self.v.earlier.comes = Some(c)
    }
    /// The button that opens the list of earlier queues, at `a`.
    pub fn earlier_button(&mut self, ui: &mut Ui, a: Rect) {
        self.v.earlier.button = a;
        let on = ui.ctx.popup_open(Self::earlier_id());
        if icon(ui, "earlier", a, Icon::Undo, tr("Earlier queues"), on) {
            ui.ctx.toggle_popup(Self::earlier_id());
            self.v.earlier.opened = ui.ctx.time
        }
    }
    pub fn has_earlier(&self) -> bool {
        self.remote_target().is_none() && !self.local.past.is_empty()
    }
    /// The list of them, the last one first. Each is a small stack of covers.
    pub fn earlier_list(&mut self, ctx: &mut Context) {
        let id = Self::earlier_id();
        let from = std::mem::take(&mut self.v.earlier.button);
        if !popup_shown(ctx, id) {
            return;
        }
        if !from.is_positive() && ctx.popup_open(id) {
            return ctx.set_popup(id, false);
        }
        let past = self.local.past.clone();
        let since = (ctx.time - self.v.earlier.opened) as f32;
        let still = ctx.theme.reduce_motion;
        let (gap, time, way) = match css::skin() {
            Skin::Glass => (0.03, 0.34, 9.),
            Skin::Spotify => (0.014, 0.12, 4.),
            Skin::Apple => (0.03, 0.4, 0.),
        };
        let mut picked = None;
        popup(ctx, id, from, WIDTH.min(ctx.screen.width() - 24.), |ui| {
            let a = row(ui, 30.);
            text(ui, sub(a, 12., 2., a.width() - 24., 26.), tr("Earlier queues"), 12.5, Weight::Semibold, MUTED);
            let opacity = ui.opacity;
            for (n, p) in past.iter().enumerate() {
                let t = if still { 1. } else { ((since - 0.06 - gap * n as f32) / time).clamp(0., 1.) };
                if t < 1. {
                    ui.ctx.request_repaint()
                }
                let a = row(ui, ROW);
                let (r, h) = hit(ui, ("earlier", p.id), a, &format!("{}, {}", past_name(p), past_line(p)));
                ui.painter().fill(a, if css::spotify() { 4. } else { 10. }, Color::white(0.09 * h));
                ui.opacity = opacity * t;
                let off = way * (1. - if css::skin() == Skin::Glass { swing(t) } else { smoothstep(0., 1., t) });
                self.earlier_row(ui, a.translate(vec2(0., off)), p, h);
                ui.opacity = opacity;
                if r.clicked() {
                    picked = Some((p.id, a.center()))
                }
            }
        });
        if let Some((id, at)) = picked {
            ctx.set_popup(Self::earlier_id(), false);
            self.go_back(ctx, id, false, at)
        }
    }
    fn earlier_row(&mut self, ui: &mut Ui, a: Rect, p: &Past, h: f32) {
        // Under the pointer the stack opens a little.
        let spread = if ui.ctx.theme.reduce_motion { 5. } else { lerp(5., 8., h) };
        let covers = p.covers.len().max(1);
        let round = if css::spotify() { 4. } else { 7. };
        for n in (0..covers).rev() {
            let size = COVER - 6. * n as f32;
            let at = sub(a, 8. + spread * n as f32 + (COVER - size), (ROW - size) * 0.5, size, size);
            let art = p.covers.get(n).cloned().unwrap_or_default();
            self.cover(ui, at, &art, false, Icon::Music);
            ui.painter().fill(at, round, Color::black(0.26 * n as f32))
        }
        let x = 8. + COVER + 8. * 2. + 10.;
        let w = a.width() - x - 10.;
        text(ui, sub(a, x, 7., w, 21.), &past_name(p), 14.5, Weight::Semibold, WHITE);
        text(ui, sub(a, x, 28., w, 18.), &past_line(p), 13., Weight::Regular, MUTED)
    }
}
/// What a queue is called: its list, or its song where there was none.
fn past_name(p: &Past) -> String {
    if p.uri.is_empty() || p.label.is_empty() { item_title(&p.song.uri, &p.song.title).to_owned() } else { p.label.clone() }
}
/// Where it was left.
fn past_line(p: &Past) -> String {
    let at = format_ms(p.position_ms);
    let what = if p.uri.is_empty() || p.label.is_empty() { &p.song.artist_names } else { &p.song.title };
    if what.is_empty() { at } else { format!("{what} · {at}") }
}
