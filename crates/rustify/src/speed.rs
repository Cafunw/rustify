//! Music that goes slower or faster: slowed, sped up, or anything between. It holds for every song until the listener
//! changes it back, and a mark beside the time says so meanwhile.
use super::*;
use rust_glass::geometry::lerp;
use rust_glass::widgets::popup::{popup, popup_shown, PopupFrom};
use rustify_player::{Speed, FASTEST, SLOWEST};

const WIDTH: f32 = 300.;
/// While the slider moves, the decoder starts over no more often than this.
const PAUSE: Duration = Duration::from_millis(140);
/// What the words stand for.
const SLOWED: f32 = 0.8;
const SPED_UP: f32 = 1.25;
const STEP: f32 = 0.05;
/// The room of the mark beside the time.
pub const MARK: f32 = 44.;

/// What a small window of the player grows out of.
#[derive(Default)]
pub struct Opener {
    pub from: Option<PopupFrom>,
    /// It came out of a menu, so no button on the bar says where it is.
    pub elsewhere: bool,
}
impl Opener {
    /// Out of the button `a`, or out of the one with the three dots at `more`.
    pub fn toggle(&mut self, ctx: &mut Context, id: Id, a: Option<Rect>, more: Rect) {
        self.elsewhere = a.is_none();
        self.from = Some(a.map_or(more.into(), |rect| PopupFrom::Fill { rect, corner: Corner::Capsule }));
        ctx.toggle_popup(id)
    }
    /// The button is here now.
    pub fn follow(&mut self, a: Rect) {
        if !self.elsewhere {
            self.from = Some(PopupFrom::Fill { rect: a, corner: Corner::Capsule })
        }
    }
}

pub struct Pace {
    to: f32,
    /// What the player was told last, and when.
    sent: Speed,
    at: Option<Instant>,
    /// How far the record in the menu has turned.
    turned: f32,
}
impl Default for Pace {
    fn default() -> Self {
        Self { to: 1., sent: Speed::default(), at: None, turned: 0. }
    }
}
impl Pace {
    /// What the player is to be told now, if there is something new.
    fn due(&mut self, keep: bool, held: bool, now: Instant) -> Option<Speed> {
        let to = Speed::new(self.to, keep);
        let early = held && self.at.is_some_and(|at| now.duration_since(at) < PAUSE);
        // At their own speed songs keep their key either way.
        let same = to.speed == self.sent.speed && (to.keep == self.sent.keep || to.speed == 1.);
        if same || early {
            return None;
        }
        (self.sent, self.at) = (to, Some(now));
        Some(to)
    }
}
/// In steps of a hundredth, and with a small stop at the speed of the song.
fn near(speed: f32) -> f32 {
    let speed = (speed.clamp(SLOWEST, FASTEST) * 100.).round() / 100.;
    if (speed - 1.).abs() < 0.021 { 1. } else { speed }
}
pub fn stepped(speed: f32, by: i32) -> f32 {
    let to = ((speed / STEP).round() + by as f32) * STEP;
    ((to * 100.).round() / 100.).clamp(SLOWEST, FASTEST)
}
/// Where the switch of a line stands in such a window.
pub fn switch_place(a: Rect) -> Rect {
    let w = if css::spotify() { 42. } else { 60. } * 0.86;
    rect(a.right() - w, a.center().y - 14., w, 28.)
}
/// The last words in such a window.
pub fn hint(ui: &mut Ui, s: &str) {
    let l = clamp(ui, s, 12.5, Weight::Regular, ui.available_width() - 16., 2);
    let a = row(ui, l.size.y + 8.);
    ui.painter().text(vec2(a.left() + 8., a.top()), &l, muted_color())
}
pub fn label(speed: f32) -> String {
    local(format!("{}×", (speed * 100.).round() / 100.))
}
/// A number with the mark for its fraction that the language has.
pub fn local(number: String) -> String {
    number.replace('.', &i18n::current().decimal().to_string())
}

impl Desk {
    pub fn speed_id() -> Id {
        Id::new("song-speed")
    }
    /// A song plays on this computer. Podcasts have a speed of their own, and another device has its own as well.
    pub fn has_speed(&self) -> bool {
        !self.plays_elsewhere() && self.audio.now_playing.as_ref().is_some_and(|t| t.narration.is_none() && !rustify_player::is_speech(t))
    }
    /// How fast songs go, if that is not as they were recorded.
    pub fn other_speed(&self) -> Option<f32> {
        Some(self.v.pace.to).filter(|to| *to != 1. && self.has_speed())
    }
    pub fn song_speed(&self) -> f32 {
        self.v.pace.to
    }
    pub fn set_song_speed(&mut self, to: f32) {
        self.v.pace.to = near(to);
        self.send_speed(false);
    }
    /// Whether there is still something to tell.
    fn send_speed(&mut self, held: bool) -> bool {
        if let Some(speed) = self.v.pace.due(!self.extra.speed_moves_key, held, Instant::now()) {
            self.player.send(PlayerCommand::SetSpeed(speed))
        }
        self.v.pace.to != self.v.pace.sent.speed
    }
    /// One step slower or faster, for whatever plays.
    pub fn step_speed(&mut self, by: i32) {
        if self.has_speed() {
            self.v.pace.to = stepped(self.v.pace.to, by);
            self.send_speed(false);
        } else if !self.plays_elsewhere() && self.audio.now_playing.as_ref().is_some_and(rustify_player::is_speech) {
            let pace = ((self.audio.pace * 10.).round() + by as f32).clamp(5., 30.) / 10.;
            self.extra.pace = (pace != 1.).then_some(pace);
            self.save();
            self.player.send(PlayerCommand::SetPace(pace))
        }
    }
    /// Opens the menu from the button with the three dots.
    pub fn open_speed(&mut self, ctx: &mut Context) {
        self.v.speed_from.toggle(ctx, Self::speed_id(), None, self.v.more)
    }

    /// How much of the mark there is beside the time. It comes with the first change and goes with the last one.
    pub fn speed_mark_there(&self, ui: &mut Ui) -> f32 {
        let open = !self.v.speed_from.elsewhere && ui.ctx.popup_open(Self::speed_id());
        let id = ui.make_id("speed-mark-there");
        let tuning = match css::skin() {
            Skin::Glass => Tuning::new(0.45, 0.72),
            Skin::Spotify => Tuning::SNAP,
            Skin::Apple => Tuning::SMOOTH,
        };
        ui.ctx.animate_bool(id, self.other_speed().is_some() || open && self.has_speed(), tuning).clamp(0., 1.1)
    }
    /// The speed in `a`, for as much as it is `there`. A press opens the menu.
    pub fn speed_mark(&mut self, ui: &mut Ui, a: Rect, there: f32) {
        if there < 0.02 {
            return;
        }
        let (opacity, enabled) = (ui.opacity, ui.enabled);
        ui.opacity *= there.min(1.);
        ui.enabled &= there > 0.6;
        let words = label(self.v.pace.to);
        let w = (ui.ctx.measure("0.88×", 11., Weight::Semibold).x + 13.).min(a.width());
        let b = Rect::from_center_size(a.center(), vec2(w, 19.) * lerp(0.7, 1., there));
        let (r, h) = hit(ui, "speed-mark", b.expand2(vec2(2., 5.)), &format!("{}: {words}", tr("Playback speed")));
        let d = press(ui, &r);
        let b = b.shrink(d);
        let color = accent_color();
        match css::skin() {
            Skin::Glass => {
                ui.painter().fill(b, Corner::Capsule, color.fade(0.16 + 0.1 * h));
                ui.painter().stroke(b.shrink(0.5), Corner::Capsule, 1., color.fade(0.34 + 0.3 * h))
            }
            Skin::Spotify => ui.painter().fill(b, 4., Color::white(0.1 + 0.08 * h)),
            Skin::Apple => ui.painter().fill(b, Corner::Capsule, Color::white(0.12 + 0.08 * h)),
        }
        // The cover may color what is behind it there.
        let color = if css::apple() { Color::white(0.82 + 0.18 * h) } else { color.lerp(text_color(), 0.35 * h) };
        center(ui, b, &words, 11., Weight::Semibold, color);
        if r.hovered {
            tooltip(ui.ctx, r.id, b, tr("Playback speed"))
        }
        self.v.speed_from.follow(b);
        if r.clicked() {
            self.v.speed_from.toggle(ui.ctx, Self::speed_id(), Some(b), b)
        }
        (ui.opacity, ui.enabled) = (opacity, enabled)
    }

    pub fn speed_menu(&mut self, ctx: &mut Context) {
        let id = Self::speed_id();
        let Some(from) = self.v.speed_from.from.filter(|_| popup_shown(ctx, id)) else { return };
        if !self.has_speed() {
            ctx.set_popup(id, false);
            return;
        }
        popup(ctx, id, from, WIDTH, |ui| {
            let line = |ui: &mut Ui, h: f32| row(ui, h).shrink2(vec2(8., 0.));
            let now = self.v.pace.to;
            let a = line(ui, 58.);
            self.record(ui, Rect::from_center_size(vec2(a.left() + 23., a.center().y), Vec2::splat(46.)));
            let keep = !self.extra.speed_moves_key;
            let words = sub(a, 58., 0., a.width() - 58., 58.);
            text_snug(ui, sub(words, 0., 9., words.width(), 22.), tr("Playback speed"), 15.5, Weight::Bold, WHITE);
            let about = match () {
                _ if now == 1. => tr("As recorded").to_owned(),
                _ if keep => tr("The key stays").to_owned(),
                _ => tf("{n} semitones", &[("n", &tenths(Speed::new(now, false).shift()))]),
            };
            text_snug(ui, sub(words, 0., 31., words.width(), 18.), &about, 12.5, Weight::Regular, MUTED);

            let a = line(ui, 42.);
            let names = [(tr("Slowed"), SLOWED), (tr("Normal"), 1.), (tr("Sped up"), SPED_UP)];
            let w = (a.width() - 12.) / 3.;
            let widest = names.iter().map(|n| ui.ctx.measure(n.0, 13., Weight::Semibold).x).fold(0., f32::max);
            for (n, (name, speed)) in names.into_iter().enumerate() {
                if chip(ui, ("speed", n), sub(a, n as f32 * (w + 6.), 4., w, 32.), name, 13. * ((w - 14.) / widest).min(1.), now == speed) {
                    self.v.pace.to = speed
                }
            }

            let a = line(ui, 42.);
            let end = ui.ctx.measure("0.88×", 13., Weight::Semibold).x.ceil() + 4.;
            for (key, x, i, name, by) in [("slower", -6., Icon::Minus, tr("Slower"), -1), ("faster", a.width() - end - 34., Icon::Plus, tr("Faster"), 1)] {
                let enabled = ui.enabled;
                ui.enabled &= stepped(now, by) != now;
                if icon(ui, key, sub(a, x, 5., 32., 32.), i, name, false) {
                    self.v.pace.to = stepped(now, by)
                }
                ui.enabled = enabled
            }
            let b = sub(a, 30., 5., a.width() - 30. - end - 38., 32.);
            // Where the song has its own speed.
            let inset = Slider::inset(ui.ctx, 0.56);
            let own = lerp(b.left() + inset, b.right() - inset, (1. - SLOWEST) / (FASTEST - SLOWEST));
            ui.painter().fill(Rect::from_center_size(vec2(own, b.center().y + 11.), vec2(2., 5.)), Corner::Capsule, Color::white(0.3));
            let mut to = now;
            let r = ui.in_rect("speed", b, |ui| {
                ui.add(Slider::new(&mut to, SLOWEST..=FASTEST).fill_from(1.).width(b.width()).scale(0.56).tint(accent_color()).track_color(Color::white(0.18)))
            });
            ui.ctx.access_label(r.id, tr("Playback speed"));
            if (to - now).abs() > 1e-4 && self.v.pace.to == now {
                self.v.pace.to = near(to)
            }
            let on = self.v.pace.to != 1.;
            right(ui, sub(a, a.width() - end, 0., end, 42.), &label(self.v.pace.to), 13., Weight::Semibold, if on { accent_color() } else { muted_color() });

            let a = line(ui, 40.);
            text_snug(ui, sub(a, 0., 0., a.width() - 60., 40.), tr("Keep pitch"), 14., Weight::Medium, WHITE);
            let mut keeps = keep;
            let t = ui.in_rect("keep-pitch", switch_place(a), |ui| ui.add(Toggle::new(&mut keeps).scale(0.86).tint(accent_color())));
            ui.ctx.access_label(t.id, tr("Keep pitch"));
            if keeps != keep {
                self.extra.speed_moves_key = !keeps;
                self.save()
            }
            let words = if on { tr("Songs are not mixed while they play at another speed.") } else { tr("Holds for every song until you change it back.") };
            hint(ui, words);
            if self.send_speed(r.held) {
                // Also when the pointer rests, the last place is heard.
                ui.ctx.request_repaint_after(PAUSE)
            }
        })
    }
    /// A record that turns as fast as the songs go.
    fn record(&mut self, ui: &mut Ui, a: Rect) {
        let speed = ui.ctx.animate(ui.make_id("turns"), if self.audio.is_playing() { self.v.pace.to } else { 0. }, Tuning::new(0.7, 1.));
        if !self.extra.reduce && speed > 0.01 {
            // 33 times in a minute.
            self.v.pace.turned = (self.v.pace.turned + ui.ctx.dt.min(0.1) * speed * 0.55).fract();
            ui.ctx.request_repaint()
        }
        let (mid, r, flat) = (a.center(), a.width() * 0.5, css::spotify());
        let angle = self.v.pace.turned * std::f32::consts::TAU;
        let accent = accent_color();
        on_color(ui, |ui| {
            let mut p = ui.painter();
            if !flat {
                p.shadow(a, Corner::Capsule, 7., Color::black(0.35))
            }
            p.fill(a, Corner::Capsule, Color::hex(if flat { 0x0c0c0c } else { 0x141318 }));
            for groove in [0.9, 0.76, 0.62] {
                p.stroke(Rect::from_center_size(mid, Vec2::splat(2. * r * groove)), Corner::Capsule, 1., Color::white(0.07))
            }
            // The light on it stays where it is, only what is written on it goes around.
            if !flat {
                for side in [0.4, 0.4 + std::f32::consts::PI] {
                    let edge = Color::white(0.);
                    p.arc(mid, r * 0.76, r * 0.42, side - 0.34, 0.34, edge, Color::white(0.16));
                    p.arc(mid, r * 0.76, r * 0.42, side, 0.34, Color::white(0.16), edge)
                }
            }
            p.fill(Rect::from_center_size(mid, Vec2::splat(r * 0.84)), Corner::Capsule, accent);
            let at = |turn: f32, far: f32| mid + vec2((angle + turn).cos(), (angle + turn).sin()) * r * far;
            p.line(at(0.5, 0.27), at(-0.5, 0.27), 2., Color::black(0.5));
            p.fill(Rect::from_center_size(at(std::f32::consts::PI, 0.26), Vec2::splat(3.6)), Corner::Capsule, Color::black(0.5));
            p.fill(Rect::from_center_size(mid, Vec2::splat(4.)), Corner::Capsule, Color::hex(0x141318))
        })
    }
}
fn tenths(n: f32) -> String {
    let n = (n * 10.).round() / 10.;
    local(if n < 0. { format!("−{}", -n) } else { format!("+{n}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speed_is_told_once_and_not_too_often() {
        let (start, ms) = (Instant::now(), Duration::from_millis);
        let mut p = Pace::default();
        assert!(p.due(true, false, start).is_none() && p.due(false, false, start).is_none(), "nothing is to be heard of it");
        let mut told = Vec::new();
        for n in 1..=60 {
            p.to = near(1. - n as f32 / 200.);
            told.extend(p.due(true, true, start + ms(n * 10)))
        }
        assert!(told.len() <= 5, "{told:?}");
        assert_eq!(p.due(true, false, start + ms(601)), Some(Speed { speed: 0.7, keep: true }));
        assert_eq!(p.due(true, false, start + ms(900)), None);
        assert_eq!(p.due(false, false, start + ms(900)), Some(Speed { speed: 0.7, keep: false }));
    }
    #[test]
    fn the_slider_stops_at_the_speed_of_the_song() {
        assert_eq!([0.98, 1.02, 1.03, 0.2, 9., 0.8049].map(near), [1., 1., 1.03, 0.5, 1.5, 0.8]);
        assert_eq!([label(1.), label(0.8), label(1.25)], ["1×", "0.8×", "1.25×"]);
        let mut s = 1.;
        for _ in 0..20 {
            s = stepped(s, -1)
        }
        assert_eq!((s, label(stepped(1., 1)), label(stepped(0.83, 1))), (0.5, "1.05×".into(), "0.9×".into()));
        assert_eq!((tenths(-3.86), tenths(3.86)), ("−3.9".into(), "+3.9".into()));
    }
}
