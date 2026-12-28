//! Where a song begins and where it ends. The listener pulls both ends over the song, or presses a button at the right
//! moment, and from then on the rest is skipped wherever the song plays. The same part can also play over and over.
use super::*;
use crate::speed::Opener;
use rust_glass::accessibility::Role;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::paint::Feather;
use rust_glass::widgets::popup::{popup, popup_shown, PopupFrom};
use rustify_player::{AbRepeatAction, Mark};

/// These buttons of messages are not changes on Spotify, which count up from zero.
pub const UNDO: u64 = u64::MAX - 9;

const WIDTH: f32 = 352.;
const TALL: f32 = 54.;
/// As much is left of a song at least, in ms.
const LEAST: f32 = 1_000.;
/// What is closer than this to an end of the song is meant to be there, in points.
const CLOSE: f32 = 4.;
/// The room for the grips beside the song.
const SIDE: f32 = 13.;

#[derive(Default)]
pub struct Part {
    opener: Opener,
    song: String,
    /// Where both ends stand, in ms.
    span: [f32; 2],
    /// The end that the pointer has.
    held: Option<usize>,
    /// The one that was touched last, which the arrows move.
    last: Option<usize>,
    /// What a song had before all of it was to play again.
    before: Option<(String, Mark)>,
}
impl Part {
    pub fn held(&self) -> bool {
        self.held.is_some()
    }
}

/// Both ends after the one of them has gone to `to`. The other one makes room, and so do the ends of the song.
fn moved(span: [f32; 2], end: usize, to: f32, length: f32) -> [f32; 2] {
    if end == 0 {
        let from = to.clamp(0., (length - LEAST).max(0.));
        [from, if span[1] - from < LEAST { length } else { span[1] }]
    } else {
        let to = to.clamp(LEAST.min(length), length);
        [if to - span[0] < LEAST { 0. } else { span[0] }, to]
    }
}
/// An end that is pulled does not go through the other one.
fn pulled(span: [f32; 2], end: usize, to: f32, length: f32) -> f32 {
    if end == 0 { to.clamp(0., (span[1] - LEAST).max(0.)) } else { to.clamp((span[0] + LEAST).min(length), length) }
}
/// How far an end goes with the pointer. Away from the song it goes slower, for the last bit.
fn rate(beside: f32) -> f32 {
    1. / (1. + (beside.abs() - TALL * 0.5 - 6.).max(0.) / 14.)
}
/// The time with tenths of a second.
fn exact(ms: f32) -> String {
    let tenths = (ms.max(0.) / 100.).round() as u64;
    speed::local(format!("{}.{}", format_ms(tenths / 10 * 1000), tenths % 10))
}

impl Desk {
    pub fn part_id() -> Id {
        Id::new("song-part")
    }
    /// A song plays, here or elsewhere. Podcasts go on where they were left.
    pub fn has_part(&self) -> bool {
        let song = self.audio.now_playing.as_ref().is_some_and(|t| t.narration.is_none() && !rustify_player::is_speech(t));
        song && self.audio.duration_ms as f32 >= 2. * LEAST
    }
    /// The part of this song that is heard, in words, if that is not all of it.
    pub fn part_label(&self) -> Option<String> {
        let t = self.audio.now_playing.as_ref()?;
        let (from, to) = self.extra.marks.part(&t.uri, self.audio.duration_ms);
        (from > 0 || to < self.audio.duration_ms).then(|| format!("{}–{}", format_ms(from), format_ms(to)))
    }
    /// Opens it from the button with the three dots.
    pub fn open_part(&mut self, ctx: &mut Context) {
        self.v.part.song.clear();
        self.v.part.opener.toggle(ctx, Self::part_id(), None, self.v.more)
    }
    /// A right press on the time of the song opens it there.
    pub fn part_from_bar(&mut self, ui: &mut Ui, a: Rect) {
        let Some(p) = ui.ctx.input.pointer.filter(|p| ui.enabled && ui.ctx.input.secondary_clicked && a.intersect(ui.clip).contains(*p)) else { return };
        if self.has_part() {
            ui.ctx.input.secondary_clicked = false;
            self.part_here(ui.ctx, Rect::from_center_size(vec2(p.x, a.center().y), Vec2::splat(10.)))
        }
    }
    /// Opens it from `a`.
    pub fn part_here(&mut self, ctx: &mut Context, a: Rect) {
        self.v.part.song.clear();
        self.v.part.opener = Opener { from: Some(PopupFrom::Fill { rect: a, corner: Corner::Capsule }), elsewhere: true };
        ctx.set_popup(Self::part_id(), true)
    }
    /// A song begins and ends there from now on.
    pub fn set_mark(&mut self, uri: &str, mark: Mark) {
        if self.extra.marks.of(uri) != mark {
            self.extra.marks.set(uri, mark);
            self.save();
            self.player.send(PlayerCommand::SetMarks(self.extra.marks.clone()))
        }
    }
    fn part_whole(&self) -> bool {
        let [from, to] = self.v.part.span;
        from < 50. && to > self.audio.duration_ms as f32 - 50.
    }
    fn keep_part(&mut self, on: bool) {
        let ([from, to], uri) = (self.v.part.span, self.v.part.song.clone());
        let end = if to > self.audio.duration_ms as f32 - 50. { 0. } else { to };
        self.set_mark(&uri, if on { Mark { from: if from < 50. { 0 } else { from as u32 }, to: end as u32 } } else { Mark::default() })
    }
    fn round_part(&mut self, on: bool) {
        let [from, to] = self.v.part.span;
        self.ab_action(if on { AbRepeatAction::Span { start_ms: from as u64, end_ms: to as u64 } } else { AbRepeatAction::Clear })
    }
    /// Both ends stand still again.
    fn part_done(&mut self) {
        let round = self.audio.ab_repeat.bounds().is_some();
        if !round || self.extra.marks.0.contains_key(&self.v.part.song) {
            self.keep_part(true)
        }
        if round {
            self.round_part(!self.part_whole())
        }
    }
    /// All of the song plays again.
    fn part_reset(&mut self, ctx: &mut Context) {
        let uri = self.v.part.song.clone();
        let was = self.extra.marks.of(&uri);
        self.v.part.span = [0., self.audio.duration_ms as f32];
        if self.audio.ab_repeat.bounds().is_some() {
            self.round_part(false)
        }
        if was != Mark::default() {
            self.v.part.before = Some((uri.clone(), was));
            self.set_mark(&uri, Mark::default());
            ctx.toast_action(Some(Icon::Undo), tr("All of the song plays again"), tr("Undo"), UNDO)
        }
    }
    pub fn part_back(&mut self) {
        if let Some((uri, mark)) = self.v.part.before.take() {
            self.set_mark(&uri, mark);
            self.v.part.song.clear()
        }
    }

    pub fn part_menu(&mut self, ctx: &mut Context) {
        let id = Self::part_id();
        let Some(from) = self.v.part.opener.from.filter(|_| popup_shown(ctx, id)) else {
            self.v.part.held = None;
            return;
        };
        if !self.has_part() {
            ctx.set_popup(id, false);
            return;
        }
        let Some(uri) = self.audio.now_playing.as_ref().map(|t| t.uri.clone()) else { return };
        let length = self.audio.duration_ms;
        if self.v.part.song != uri {
            let (from, to) = self.audio.ab_repeat.bounds().unwrap_or_else(|| self.extra.marks.part(&uri, length));
            self.v.part.span = [from as f32, to as f32];
            (self.v.part.song, self.v.part.held, self.v.part.last) = (uri, None, None)
        }
        popup(ctx, id, from, WIDTH, |ui| {
            let line = |ui: &mut Ui, h: f32| row(ui, h).shrink2(vec2(8., 0.));
            let (kept, round) = (self.extra.marks.0.contains_key(&self.v.part.song), self.audio.ab_repeat.bounds().is_some());
            let whole = self.part_whole();
            let [from, to] = self.v.part.span.map(|ms| format_ms(ms as u64));
            let a = line(ui, 52.);
            // All of it is one press away while there is something to take back.
            let back = ui.ctx.animate_bool(ui.make_id("whole-there"), kept || round || !whole, Tuning::SMOOTH).clamp(0., 1.);
            let wide = (ui.ctx.measure(tr("Whole song"), 13., Weight::Semibold).x + 26.).min(130.);
            let words = sub(a, 0., 0., a.width() - (wide + 10.) * back, 52.);
            text_snug(ui, sub(words, 0., 6., words.width(), 22.), tr("Start and end"), 15.5, Weight::Bold, WHITE);
            let about = match () {
                _ if round => tf("Repeats from {from} to {to}", &[("from", &from), ("to", &to)]),
                _ if kept && !whole => tf("Plays from {from} to {to}", &[("from", &from), ("to", &to)]),
                _ => tr("Plays as a whole").to_owned(),
            };
            text_snug(ui, sub(words, 0., 28., words.width(), 18.), &about, 12.5, Weight::Regular, MUTED);
            if back > 0.02 {
                let (opacity, enabled) = (ui.opacity, ui.enabled);
                ui.opacity *= back;
                ui.enabled &= back > 0.6;
                let b = Rect::from_center_size(vec2(a.right() - wide * 0.5, a.center().y), vec2(wide, 30.) * lerp(0.85, 1., back));
                if chip(ui, "whole", b, tr("Whole song"), 13., false) {
                    self.part_reset(ui.ctx)
                }
                (ui.opacity, ui.enabled) = (opacity, enabled)
            }

            let a = line(ui, TALL + 12.);
            self.part_line(ui, sub(a, 0., 6., a.width(), TALL));

            let a = line(ui, 60.);
            let w = (a.width() - 8.) * 0.5;
            for (n, name) in [tr("Start here"), tr("End here")].into_iter().enumerate() {
                self.part_tile(ui, n, sub(a, n as f32 * (w + 8.), 4., w, 50.), name)
            }

            let whole = self.part_whole();
            for (n, (name, on, can)) in [(tr("Every time this song plays"), kept, !whole || kept), (tr("Repeat this part now"), round, (!whole || round) && self.ab_available())].into_iter().enumerate() {
                let a = line(ui, 38.);
                let (opacity, enabled) = (ui.opacity, ui.enabled);
                ui.enabled &= can;
                ui.opacity *= lerp(0.5, 1., ui.ctx.animate_bool(ui.make_id(("can", n)), can, Tuning::SNAP).clamp(0., 1.));
                let mut to = on;
                text(ui, sub(a, 0., 0., a.width() - 60., 38.), name, 14., Weight::Medium, WHITE);
                let t = ui.in_rect(("part-switch", n), speed::switch_place(a), |ui| ui.add(Toggle::new(&mut to).scale(0.86).tint(accent_color())));
                ui.ctx.access_label(t.id, name);
                (ui.opacity, ui.enabled) = (opacity, enabled);
                match n {
                    _ if to == on => (),
                    0 => self.keep_part(to),
                    _ => self.round_part(to),
                }
            }
            let hint = match () {
                _ if self.remote_target().is_some() => tr("The other device plays all of the song. This applies only on this computer."),
                _ if round => tr("Esc lets the song go on."),
                _ if kept && !whole => tr("The rest is skipped in every playlist, and in a mix too."),
                _ => tr("Pull the ends, or press a button at the right moment."),
            };
            speed::hint(ui, hint)
        })
    }
    /// The button for one of the ends, with its time.
    fn part_tile(&mut self, ui: &mut Ui, n: usize, a: Rect, name: &str) {
        let (r, h) = hit(ui, ("part-here", n), a, name);
        let d = press(ui, &r);
        let b = a.shrink(d * 1.5);
        let corner = if css::spotify() { Corner::Radius(6.) } else { Corner::Radius(14.) };
        ui.painter().fill(b, corner, Color::white(0.07 + 0.06 * h));
        // The same mark as on the song says which one it is.
        let own = ui.ctx.animate_bool(r.id.with("own"), self.v.part.last == Some(n), Tuning::SNAP).clamp(0., 1.);
        let mark = rect(if n == 0 { b.left() + 9. } else { b.right() - 12. }, b.center().y - 11. - 3. * own, 3., 22. + 6. * own);
        ui.painter().fill(mark, Corner::Capsule, accent_color());
        let words = Rect { min: vec2(b.left() + if n == 0 { 20. } else { 10. }, b.top()), max: vec2(b.right() - if n == 0 { 10. } else { 20. }, b.bottom()) };
        let time = exact(self.v.part.span[n]);
        let put = |ui: &mut Ui, y: f32, s: &str, size: f32, weight: Weight, color: Color| {
            let a = sub(words, 0., y, words.width(), 20.);
            if n == 0 { text(ui, a, s, size, weight, color) } else { right(ui, a, s, size, weight, color) }
        };
        put(ui, 6., &time, 15., Weight::Semibold, WHITE.lerp(accent_color(), own));
        put(ui, 25., name, 12., Weight::Medium, muted_color().lerp(text_color(), h));
        if r.hovered {
            tooltip(ui.ctx, r.id, b, tr("Sets it to what is heard now"))
        }
        if r.clicked() {
            self.v.part.last = Some(n);
            self.v.part.span = moved(self.v.part.span, n, self.shown_position(ui.ctx) as f32, self.audio.duration_ms as f32);
            self.part_done()
        }
    }
    /// The song from left to right, with both ends in it.
    fn part_line(&mut self, ui: &mut Ui, a: Rect) {
        let id = ui.make_id("part-line");
        let length = self.audio.duration_ms.max(1) as f32;
        let b = a.shrink2(vec2(SIDE, 0.));
        let place = |ms: f32| b.left() + b.width() * (ms / length).clamp(0., 1.);
        // Anywhere else a press goes there, to hear what that is.
        let r = ui.interact(id, b, Sense::Click);
        if r.clicked() {
            if let Some(p) = r.pointer {
                self.seek_active((((p.x - b.left()) / b.width()).clamp(0., 1.) * length) as u64)
            }
        }
        let tuning = match css::skin() {
            Skin::Glass => Tuning::new(0.45, 0.72),
            Skin::Spotify => motion::SWIFT,
            Skin::Apple => Tuning::SMOOTH,
        };
        let mut shown = [0.; 2];
        let mut hot = [0.; 2];
        let whole = id;
        for n in 0..2 {
            let id = whole.with(n);
            let at = place(self.v.part.span[n]);
            let zone = if n == 0 { rect(at - 18., a.top() - 4., 24., a.height() + 8.) } else { rect(at - 6., a.top() - 4., 24., a.height() + 8.) };
            let r = ui.interact(id, zone, Sense::Drag);
            ui.focusable(id);
            let was = self.v.part.span[n];
            if r.pressed {
                (self.v.part.held, self.v.part.last) = (Some(n), Some(n))
            }
            if let (true, Some(p)) = (r.held && self.v.part.held == Some(n), r.pointer) {
                let to = was + r.delta.x * rate(p.y - a.center().y) / b.width() * length;
                self.v.part.span[n] = pulled(self.v.part.span, n, to, length)
            }
            if self.v.part.held == Some(n) && !r.held {
                self.v.part.held = None;
                let near = CLOSE / b.width() * length;
                let to = match n {
                    0 if was < near => 0.,
                    1 if was > length - near => length,
                    _ => was,
                };
                self.v.part.span[n] = pulled(self.v.part.span, n, to, length);
                self.part_done()
            } else if r.focused || self.v.part.last == Some(n) && !ui.ctx.key_focus().is_some_and(|f| f == whole.with(1 - n)) {
                if r.focused {
                    self.v.part.last = Some(n)
                }
                for (key, by) in [(Key::Left, -100.), (Key::Right, 100.), (Key::Down, -1000.), (Key::Up, 1000.)] {
                    if ui.ctx.input.take_key(key) {
                        self.v.part.span[n] = pulled(self.v.part.span, n, self.v.part.span[n] + by, length)
                    }
                }
                if let Some(to) = ui.ctx.take_access_number(id) {
                    self.v.part.span[n] = pulled(self.v.part.span, n, to as f32 * 1000., length)
                }
                if self.v.part.span[n] != was {
                    self.part_done()
                }
            }
            if let Some(node) = ui.access(id, Role::Slider, zone) {
                node.label([tr("Start|of a song"), tr("End|of a song")][n]).numeric(self.v.part.span[n] as f64 / 1000., 0., length as f64 / 1000., Some(0.1));
            }
            if r.hovered || r.held {
                ui.ctx.cursor = rust_glass::context::Cursor::Grab
            }
            hot[n] = ui.ctx.animate_bool(id.with("hot"), r.hovered || r.held, Tuning::SNAP).clamp(0., 1.) * 0.5 + ui.ctx.animate_bool(id.with("held"), r.held, Tuning::SNAP).clamp(0., 1.) * 0.5;
            shown[n] = ui.ctx.animate(id.with("at"), self.v.part.span[n] / length, if r.held { Tuning::new(0.05, 1.) } else { tuning }).clamp(0., 1.);
        }
        let [from, to] = shown.map(|v| b.left() + b.width() * v);
        self.part_wave(ui, a, b, [from, to], hot);
        let now = place(self.shown_position(ui.ctx) as f32);
        ui.painter().fill(Rect::from_center_size(vec2(now, a.center().y), vec2(2., a.height() - 6.)), Corner::Capsule, WHITE);
        for (n, x) in [from, to].into_iter().enumerate() {
            ui.focus_ring(id.with(n), Rect::from_center_size(vec2(x + if n == 0 { -5. } else { 5. }, a.center().y), vec2(16., a.height() + 2.)), 6.)
        }
    }
    /// How the song and the part of it look. What is left out lies low and is dim.
    fn part_wave(&mut self, ui: &mut Ui, a: Rect, b: Rect, [from, to]: [f32; 2], hot: [f32; 2]) {
        let skin = css::skin();
        self.v.wave.wanted = Some(Instant::now());
        let wave = self.v.wave.of(&self.v.part.song);
        let there = ui.ctx.animate_bool(ui.make_id("part-wave"), wave.is_some(), Tuning::SMOOTH).clamp(0., 1.);
        let (mid, accent) = (a.center().y, accent_color());
        let held = hot[0].max(hot[1]);
        let body = Rect { min: vec2(from, a.top()), max: vec2(to, a.bottom()) };
        if skin == Skin::Spotify {
            ui.painter().fill(body, 0., Color::white(0.09))
        }
        let count = ((b.width() + 1.) / 3.) as usize;
        for n in 0..count {
            let x = b.left() + n as f32 * 3. + 1.;
            let tall = wave.as_ref().map_or(0., |w| w[n * w.len() / count] as f32 / 255.) * there;
            // It comes up behind the end that goes over it.
            let inside = smoothstep(from - 5., from + 5., x) * (1. - smoothstep(to - 5., to + 5., x));
            let h = lerp(0.45, 1., inside) * (3. + (a.height() * 0.62 - 3.) * tall);
            ui.painter().fill(Rect::from_center_size(vec2(x, mid), vec2(2., h.max(2.))), Corner::Circular(1.), Color::white(lerp(0.2, 0.86, inside)))
        }
        let ends = [from, to];
        match skin {
            Skin::Glass => on_color(ui, |ui| {
                // A drop of glass lies over the part, and it gets thicker while it is pulled.
                let lens = Rect { min: body.min - vec2(11., 0.), max: body.max + vec2(11., 0.) }.expand(1.5 * held);
                let material = Material { blur: 0., shadow: 0.12, refraction: 10. + 8. * held, depth: 8., rim: 0.6 + 0.3 * held, ..Material::CLEAR };
                ui.painter().glass(&Glass::new(lens, Corner::Radius(17.), material).glow(vec2(lerp(from, to, 0.5), a.top()), 0.05 + 0.08 * held));
                for (n, x) in ends.into_iter().enumerate() {
                    let x = x + if n == 0 { -5. } else { 5. };
                    let grip = Rect::from_center_size(vec2(x, mid), vec2(4. + 1.5 * hot[n], 20. + 8. * hot[n]));
                    ui.painter().fill(grip, Corner::Capsule, Color::white(0.94))
                }
            }),
            Skin::Spotify => {
                for (n, x) in ends.into_iter().enumerate() {
                    let w = 4. + 2. * hot[n];
                    let grip = rect(if n == 0 { x - w } else { x }, a.top(), w, a.height());
                    ui.painter().fill(grip, 2., accent.lerp(WHITE, 0.3 * hot[n]))
                }
            }
            Skin::Apple => {
                let frame = Rect { min: body.min - vec2(11., 0.), max: body.max + vec2(11., 0.) };
                let mut p = ui.painter();
                p.stroke(frame, Corner::Radius(9.), 2.5, accent);
                for (n, x) in ends.into_iter().enumerate() {
                    let side = if n == 0 { rect(frame.left(), a.top(), 11., a.height()) } else { rect(x, a.top(), 11., a.height()) };
                    let round = Rect { min: vec2(if n == 0 { side.left() } else { side.right() - 24. }, a.top()), max: vec2(if n == 0 { side.left() + 24. } else { side.right() }, a.bottom()) };
                    let mask = p.add_mask(side, 0., false, Feather::default());
                    p.with_mask(mask, |p| p.fill(round, Corner::Radius(9.), accent));
                    p.fill(Rect::from_center_size(side.center(), vec2(2.5, 16. + 6. * hot[n])), Corner::Capsule, Color::white(0.95))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_other_end_makes_room() {
        let length = 200_000.;
        assert_eq!(moved([0., length], 0, 42_000., length), [42_000., length]);
        assert_eq!(moved([42_000., length], 1, 180_000., length), [42_000., 180_000.]);
        // A start behind the end, and an end before the start.
        assert_eq!(moved([10_000., 60_000.], 0, 90_000., length), [90_000., length]);
        assert_eq!(moved([90_000., length], 1, 30_000., length), [0., 30_000.]);
        assert_eq!(moved([0., length], 0, 1e9, length), [length - LEAST, length]);
        assert_eq!(moved([0., length], 1, 0., length), [0., LEAST]);
    }
    #[test]
    fn a_pulled_end_stops_at_the_other_one() {
        let length = 200_000.;
        assert_eq!(pulled([10_000., 60_000.], 0, 90_000., length), 59_000.);
        assert_eq!(pulled([10_000., 60_000.], 1, 0., length), 11_000.);
        assert_eq!((pulled([0., 60_000.], 0, -5., length), pulled([0., 60_000.], 1, 1e9, length)), (0., length));
        assert!(rate(0.) == 1. && rate(TALL * 0.5) == 1. && rate(80.) < 0.3 && rate(-80.) == rate(80.));
        assert_eq!([exact(42_340.), exact(59_960.), exact(0.)], ["0:42.3", "1:00.0", "0:00.0"]);
    }
}
