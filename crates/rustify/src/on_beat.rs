//! A song that is asked for comes in at the next bar of the one that plays. The player sees to that once it knows the
//! beats of both, and a ring around Next shows how long it still takes. The covers go over into each other.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rustify_core::mix::Grid;
use std::f32::consts::{FRAC_PI_2, TAU};

/// Nobody asks for the beats of a song that is skipped sooner.
const SETTLED: u64 = 2_000;
/// The player tells within this time whether a song waits for its bar.
pub const ANSWERS: Duration = Duration::from_millis(150);

#[derive(Default)]
pub struct OnBeat {
    /// The beats that the player has.
    sent: Vec<(String, Arc<Grid>)>,
    turn: Option<Turn>,
    /// The change of songs that went this way, as in `View::bar_since`.
    came: Option<f64>,
}
/// The song that waits, or that came in or was called off a moment ago.
#[derive(Clone)]
struct Turn {
    track: Arc<Track>,
    share: f32,
    over: Option<f64>,
    came: bool,
}
impl OnBeat {
    pub fn keeps(&self, uri: &str) -> bool {
        self.sent.iter().any(|s| s.0 == uri)
    }
}
/// How long it takes a cover to come in, and a ring to go.
fn times() -> (f64, f64) {
    match css::skin() {
        Skin::Glass => (0.62, 0.4),
        Skin::Spotify => (0.2, 0.12),
        Skin::Apple => (0.3, 0.3),
    }
}

/// It is full when the song comes in.
#[derive(Clone, Copy)]
pub struct Ring {
    share: f32,
    seen: f32,
    wider: f32,
}
impl Ring {
    /// Around a button that is `size` wide.
    pub fn draw(self, ui: &mut Ui, mid: Vec2, size: f32) {
        if self.seen <= 0.001 {
            return;
        }
        let color = if css::apple() { text_color() } else { accent_color() }.fade(self.seen);
        let (r, width) = (size * 0.5 * (1. + self.wider), if css::skin() == Skin::Glass { 2.4 } else { 2. });
        let track = text_color().fade(0.14 * self.seen);
        let mut p = ui.painter();
        p.arc(mid, r, width, 0., TAU, track, track);
        p.arc(mid, r, width * (1. - 0.4 * self.wider), -FRAC_PI_2, TAU * self.share.max(0.002), color, color)
    }
}

impl Desk {
    /// Tells the player the beats of what plays and of what may come next.
    pub fn follow_beats(&mut self) {
        let a = self.local.clone();
        let mut known = Vec::new();
        if !self.extra.skips_at_once && a.is_playing() {
            let next = a.upcoming.first().map(|i| &i.track);
            let waits = a.joining.as_ref().map(|j| &*j.track);
            for (n, t) in [a.now_playing.as_ref(), waits, next].into_iter().flatten().enumerate() {
                if t.narration.is_some() || known.iter().any(|(uri, _)| *uri == t.uri) {
                    continue;
                }
                // The first one is the one that plays. Without its beats those of the others are of no use.
                match (n, self.mixer.grids.get(&t.uri)) {
                    (0, None) if a.position_ms < SETTLED => break,
                    _ => match self.grid(&t.uri) {
                        Some(grid) => known.push((t.uri.clone(), grid)),
                        None if n == 0 => break,
                        None => (),
                    },
                }
            }
        } else if a.now_playing.is_some() && !self.extra.skips_at_once {
            // In a pause everything stays as it is.
            return;
        }
        let sent = &mut self.v.on_beat.sent;
        if sent.len() != known.len() || sent.iter().zip(&known).any(|(a, b)| a.0 != b.0 || !Arc::ptr_eq(&a.1, &b.1)) {
            *sent = known.clone();
            self.player.send(PlayerCommand::SetGrids(known))
        }
    }
    /// Whether the player may let what plays go on for a moment before the next song.
    pub fn may_wait(&self) -> bool {
        let now = self.local.now_playing.as_ref().filter(|_| self.local.is_playing() && self.remote_target().is_none());
        now.is_some_and(|t| self.v.on_beat.keeps(&t.uri))
    }
    /// Follows the song that waits, for this frame.
    pub fn follow_joining(&mut self, ctx: &mut Context) {
        let (now, since) = (Instant::now(), self.v.bar_since);
        let o = &mut self.v.on_beat;
        if let Some(j) = &self.audio.joining {
            let share = now.duration_since(j.since).as_secs_f32() / j.until.duration_since(j.since).as_secs_f32().max(0.01);
            // It may have to wait for another beat. The ring does not go back for that.
            let before = o.turn.as_ref().filter(|t| t.over.is_none() && t.track.uri == j.track.uri).map_or(0., |t| t.share);
            o.turn = Some(Turn { track: j.track.clone(), share: share.clamp(before, 1.), over: None, came: false });
            return ctx.request_repaint();
        }
        let Some(turn) = &mut o.turn else { return };
        let over = *turn.over.get_or_insert_with(|| {
            turn.came = self.audio.now_playing.as_ref().is_some_and(|t| t.uri == turn.track.uri);
            if turn.came {
                o.came = Some(since)
            }
            ctx.time
        });
        let (covers, ring) = times();
        if ctx.time - over > covers.max(ring) {
            o.turn = None
        }
        ctx.request_repaint()
    }
    /// The ring around a button for the next song, while there is one.
    pub fn next_ring(&self, ctx: &Context) -> Option<Ring> {
        let t = self.v.on_beat.turn.as_ref()?;
        let gone = t.over.map_or(0., |at| ((ctx.time - at) / times().1).clamp(0., 1.) as f32);
        Some(Ring {
            // Called off, it runs back.
            share: if t.came { 1. } else { t.share * (1. - gone) },
            seen: if t.over.is_none() { smoothstep(0., 0.12, t.share) } else { 1. - gone },
            wider: if t.came && css::skin() == Skin::Glass && !ctx.theme.reduce_motion { 0.34 * past::swing(gone) } else { 0. },
        })
    }
    /// The song that comes, and how much of it is there already where one picture turns into the other.
    pub fn dissolves(&self, ctx: &Context) -> Option<(Arc<Track>, f32)> {
        let t = self.v.on_beat.turn.as_ref().filter(|t| css::apple() && !t.came && !ctx.theme.reduce_motion)?;
        let gone = t.over.map_or(0., |at| ((ctx.time - at) / times().0).clamp(0., 1.) as f32);
        Some((t.track.clone(), smoothstep(0., 1., t.share) * (1. - smoothstep(0., 1., gone))))
    }
    /// The cover `a` while a song waits for its bar, and while it comes in on it. `false` when there is nothing of
    /// that to see.
    pub fn joining_cover(&mut self, ui: &mut Ui, a: Rect, now: &Track) -> bool {
        if ui.ctx.theme.reduce_motion {
            return false;
        }
        let time = ui.ctx.time;
        let came = self.v.on_beat.came == Some(self.v.bar_since) && self.v.bar_old.is_some();
        let x = ((time - self.v.bar_since) / times().0).clamp(0., 1.) as f32;
        if came && x < 1. {
            ui.ctx.request_repaint();
            let old = self.v.bar_old.clone().unwrap();
            let share = self.v.on_beat.turn.as_ref().map_or(1., |t| t.share);
            match css::skin() {
                Skin::Glass => {
                    // What is left of the old one runs together under the new one.
                    let sinks = smoothstep(0., 0.45, x);
                    let under = Rect::from_center_size(a.center(), a.size() * (1. - 0.16 * sinks));
                    self.drop_cover(ui, under, &old.art, sinks * 0.7, 1. - smoothstep(0.3, 0.6, x));
                    let from = drop_at(a, share);
                    let e = past::swing(x);
                    let at = Rect::from_center_size(from.center().lerp(a.center(), e), Vec2::splat(lerp(from.width(), a.width(), e)));
                    self.drop_cover(ui, at, &now.art, 1. - smoothstep(0., 0.6, x), 1.)
                }
                Skin::Spotify => {
                    let e = 1. - (1. - x) * (1. - x);
                    let clip = ui.clip;
                    ui.clip = clip.intersect(a);
                    let side = self.v.bar_sign * a.width();
                    self.cover(ui, a.translate(vec2(-side * e, 0.)), &old.art, false, Icon::Music);
                    self.cover(ui, a.translate(vec2(side * (1. - e), 0.)), &now.art, false, Icon::Music);
                    ui.clip = clip
                }
                Skin::Apple => {
                    let there = smoothstep(0., 1., share);
                    self.cover(ui, a, &old.art, false, Icon::Music);
                    self.cover_thin(ui, a, &now.art, lerp(there, 1., smoothstep(0., 1., x)))
                }
            }
            return true;
        }
        let Some(t) = self.v.on_beat.turn.clone().filter(|t| !t.came) else {
            // It has come in, and does not do so once more.
            if came {
                self.cover(ui, a, &now.art, false, Icon::Music)
            }
            return came;
        };
        match css::skin() {
            // The ring says it all.
            Skin::Spotify => return false,
            Skin::Glass => {
                self.cover(ui, a, &now.art, false, Icon::Music);
                let gone = t.over.map_or(0., |at| smoothstep(0., 0.25, (time - at) as f32));
                let b = drop_at(a, t.share);
                let b = Rect::from_center_size(b.center(), b.size() * (1. - gone));
                self.drop_cover(ui, b, &t.track.art, 1., smoothstep(0., 0.1, t.share))
            }
            Skin::Apple => {
                self.cover(ui, a, &now.art, false, Icon::Music);
                if let Some((next, there)) = self.dissolves(ui.ctx) {
                    self.cover_thin(ui, a, &next.art, there)
                }
            }
        }
        true
    }
    /// A cover over another one in `a` that shines through. Nothing as long as it loads.
    fn cover_thin(&mut self, ui: &mut Ui, a: Rect, art: &ImageSet, alpha: f32) {
        if let Some((id, _, aspect, _)) = self.art.picture(ui.ctx, &self.jobs, art, a.width(), self.extra.artwork) {
            ui.painter().image(a, Corner::Radius(cover_radius(a.width())), id, fill_uv(aspect, a), WHITE.fade(alpha))
        }
    }
    /// A cover in `a` that is as round as a drop when `round` is 1.
    fn drop_cover(&mut self, ui: &mut Ui, a: Rect, art: &ImageSet, round: f32, alpha: f32) {
        if a.width() < 1. || alpha <= 0.001 {
            return;
        }
        let corner = Corner::Radius(lerp(cover_radius(a.width()), a.width() * 0.5, round));
        let Some((id, _, aspect, _)) = self.art.picture(ui.ctx, &self.jobs, art, a.width(), self.extra.artwork) else {
            return self.cover_squashed(ui, a, art, round > 0.5, Icon::Music, alpha, 0.);
        };
        let mut p = ui.painter();
        p.shadow(a, corner, 8., Color::black(0.3 * alpha));
        p.image(a, corner, id, fill_uv(aspect, a), WHITE.fade(alpha));
        p.stroke(a, corner, 1., Color::white(lerp(0.12, 0.34, round) * alpha))
    }
    pub fn on_beat_setting(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Change songs on the beat"), !self.extra.skips_at_once) {
            self.extra.skips_at_once ^= true;
            self.save()
        }
        if self.v.settings_query.trim().is_empty() {
            ui.styled_text(tr("Next waits up to a second for the bar. Press it again to skip at once."), TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    }
}
/// The drop on the edge of the cover `a` that the next one grows from.
fn drop_at(a: Rect, share: f32) -> Rect {
    let most = (a.width() * 0.46).min(112.);
    let size = most * lerp(0.3, 1., smoothstep(0., 1., share));
    // It hangs over the lower corner a little.
    let mid = a.max - Vec2::splat(most * 0.34);
    Rect::from_center_size(mid, Vec2::splat(size))
}
