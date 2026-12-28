//! Lines of the lyrics that repeat. The listener drags over them, pulls their ends, and sings along slower, in another
//! key, or a little faster each time. A click beside them lets the song go on as it was.
use super::*;
use rust_glass::accessibility::Role;
use rust_glass::animation::Spring;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::paint::{Feather, Painter};
use rustify_player::AbRepeatAction;
use sung::Row;

/// A press becomes a choice after this way along its line, in points.
const DRAG: f32 = 24.;
/// Where "a little faster each time" begins, and by how much it goes up.
const SLOW: f32 = 0.7;
const CLIMB: f32 = 0.05;
/// This long after its last word a line is still heard where nobody knows the beats, in ms.
const LINGER: u64 = 1200;
/// Shorter than this nothing repeats.
const LEAST: u64 = 600;
const STEPS: f32 = 92.;
const TALL: f32 = 26.;
const GAP: f32 = 6.;

#[derive(Default)]
pub struct Lines {
    /// The line with the press, where that was, and whether it is a choice already.
    press: Option<(usize, Vec2, bool)>,
    /// The end that the pointer has.
    pulled: Option<usize>,
    now: Option<Now>,
    /// What was chosen last. It is still seen while it goes.
    shown: [usize; 2],
    /// The button for the line that is sung was pressed.
    ask: bool,
    /// How much the lyrics are pulled along up or down.
    pub pull: f32,
    /// When the song came back to the first line.
    pass: Option<Instant>,
}
struct Now {
    uri: String,
    rows: [usize; 2],
    /// Where the first line begins, where the last word ends and where the next line begins, in ms of the song.
    want: [u64; 3],
    /// What repeats.
    span: [u64; 2],
    /// It is on the beats, or where the listener wants it.
    set: bool,
    /// Another window has moved the ends, so the lines are to be found again.
    moved: bool,
    /// When the player was told, until it does so.
    told: Option<Instant>,
    /// Where the song was, and until when it may be somewhere else without having come around.
    seen: u64,
    jumps: Option<Instant>,
    climbs: bool,
    /// The song's own speed and key before that, and what became of them here.
    before: (Option<f32>, Option<i8>),
    /// How fast it went before, by itself or with all songs.
    top: f32,
    speed: Option<f32>,
    key: Option<i8>,
}
impl Lines {
    pub fn on(&self) -> bool {
        self.now.is_some()
    }
    /// The pointer is on them, so they stay where they are.
    pub fn touched(&self) -> bool {
        self.press.is_some() || self.pulled.is_some()
    }
    fn busy(&self) -> bool {
        self.pulled.is_some() || self.press.is_some_and(|p| p.2)
    }
    /// The song goes somewhere else, which is not another time around.
    pub fn sought(&mut self) {
        if let Some(n) = &mut self.now {
            n.jumps = Some(Instant::now() + Duration::from_millis(900))
        }
    }
    /// The pointer went down on line `n`.
    pub fn pressed(&mut self, n: usize, at: Option<Vec2>) {
        if self.pulled.is_none() {
            self.press = at.map(|p| (n, p, false))
        }
    }
}

/// The lines that repeat, as they are seen in this frame.
pub struct Held {
    pub first: usize,
    pub last: usize,
    pub there: f32,
    /// How much room there is below them for the buttons, and how much there will be.
    pub room: f32,
    pub wants: f32,
    pub on: bool,
}
impl Held {
    /// How much line `n` is one of them, and how much it is not.
    pub fn sides(&self, n: usize) -> (f32, f32) {
        if (self.first..=self.last).contains(&n) { (self.there, 0.) } else { (0., self.there) }
    }
}
/// How the lines lie: where the first one begins, how high each is, and the room between their words.
pub struct Laid<'a> {
    pub view: Rect,
    pub top: f32,
    pub height: &'a dyn Fn(usize) -> f32,
    pub pad: f32,
    pub rows: &'a [(Row, f32)],
    /// How wide the words of the chosen ones are, and on which side they stand: 0 is left and 1 right.
    pub wide: f32,
    pub side: f32,
}
impl Laid<'_> {
    fn y(&self, n: usize) -> f32 {
        self.top + (0..n).map(self.height).sum::<f32>()
    }
    /// The line at `y`, or the one next to it if there are no words.
    fn at(&self, y: f32) -> usize {
        let (mut below, mut found) = (self.top, 0);
        for n in 0..self.rows.len() {
            below += (self.height)(n);
            if self.rows[n].0.line.is_some() {
                found = n;
                if y < below {
                    break;
                }
            }
        }
        found
    }
}

/// What repeats when the words are sung from `from` to `sung` and the next ones from `next` on. It takes whole bars, so
/// that the beat goes on where the end meets the start. Lines often begin a little before their bar.
fn on_bars(beats: &[(u32, bool)], [from, sung, next]: [u64; 3], length: u64) -> Option<[u64; 2]> {
    let at = |n: usize| beats[n].0 as i64;
    let (from, sung, next) = (from as i64, sung as i64, next as i64);
    let n = beats.partition_point(|b| (b.0 as i64) <= from).checked_sub(1)?;
    let beat = (at((n + 1).min(beats.len() - 1)) - at(n)).clamp(200, 2000);
    // A little after a beat is meant to be on it, and the next one can be nearer.
    let n = if n + 1 < beats.len() && at(n + 1) - from <= beat / 4 { n + 1 } else { n };
    let start = if !beats[n].1 && n > 0 && beats[n - 1].1 { n - 1 } else { n };
    let bar = (0..=start).rev().find(|n| beats[*n].1)?;
    let within = start - bar;
    let cost = |end: i64| (sung - end - beat / 4).max(0) * 3 + (end - next).max(0) + (end - sung).max(0) / 8;
    let ends = (start + 1..beats.len()).filter(|n| beats[*n].1).filter_map(|n| beats.get(n + within)).map(|b| b.0 as i64);
    let end = ends.take_while(|end| *end <= length as i64 && *end < next + 16 * beat).min_by_key(|end| cost(*end))?;
    let start = at(start);
    // Far from the words there are no beats that say anything.
    ((end - start) as u64 >= LEAST && from - start < 3 * beat && end > sung - 2 * beat).then_some([start as u64, end as u64])
}
/// The same without beats.
fn as_sung([from, sung, next]: [u64; 3], length: u64) -> [u64; 2] {
    let end = next.min(sung + LINGER).max(from + LEAST).min(length);
    [from.min(end.saturating_sub(LEAST)), end]
}
/// The next speed on the way up to `top`.
fn faster(speed: f32, top: f32) -> f32 {
    (((speed + CLIMB) * 100.).round() / 100.).min(top)
}
/// The lines that are heard from `start` to `end`.
fn rows_in(rows: &[(Row, f32)], [start, end]: [u64; 2]) -> Option<[usize; 2]> {
    let heard = |r: &Row| {
        let there = r.until.min(end).saturating_sub(r.from.max(start));
        r.line.is_some() && (there * 2 > r.until - r.from || there * 2 > end - start)
    };
    let first = rows.iter().position(|r| heard(&r.0))?;
    Some([first, rows.iter().rposition(|r| heard(&r.0))?])
}
/// How things go into lines of this width.
fn flow(widths: &[f32], most: f32) -> Vec<std::ops::Range<usize>> {
    let (mut out, mut from, mut taken) = (Vec::new(), 0, 0.);
    for (n, w) in widths.iter().enumerate() {
        if n > from && taken + w > most {
            out.push(from..n);
            (from, taken) = (n, 0.)
        }
        taken += w + GAP
    }
    if from < widths.len() {
        out.push(from..widths.len())
    }
    out
}
/// A point on the edge of `a`, `t` of the way around it.
fn on_edge(a: Rect, r: f32, t: f32) -> Vec2 {
    use std::f32::consts::FRAC_PI_2;
    let r = r.min(a.width() * 0.5).min(a.height() * 0.5);
    let (w, h, bend) = (a.width() - 2. * r, a.height() - 2. * r, r * FRAC_PI_2);
    let mut way = t.rem_euclid(1.) * 2. * (w + h + 2. * bend);
    let corner = |x: f32, y: f32, from: f32, way: f32| vec2(x, y) + vec2((from + way / r.max(0.1)).cos(), (from + way / r.max(0.1)).sin()) * r;
    for (n, straight) in [w, h, w, h].into_iter().enumerate() {
        if way < straight {
            return match n {
                0 => vec2(a.left() + r + way, a.top()),
                1 => vec2(a.right(), a.top() + r + way),
                2 => vec2(a.right() - r - way, a.bottom()),
                _ => vec2(a.left(), a.bottom() - r - way),
            };
        }
        way -= straight;
        if way < bend {
            return match n {
                0 => corner(a.right() - r, a.top() + r, -FRAC_PI_2, way),
                1 => corner(a.right() - r, a.bottom() - r, 0., way),
                2 => corner(a.left() + r, a.bottom() - r, FRAC_PI_2, way),
                _ => corner(a.left() + r, a.top() + r, 2. * FRAC_PI_2, way),
            };
        }
        way -= bend
    }
    vec2(a.left() + r, a.top())
}
/// Light that runs along the edge of a drop, with its tail. The edge is seen where soft spots lie on it.
fn runner(p: &mut Painter<'_>, a: Rect, r: f32, t: f32, strength: f32) {
    const SPOTS: usize = 9;
    let around = 2. * (a.width() + a.height());
    let step = (around * 0.036).min(32.);
    let head = on_edge(a, r, t);
    p.shadow(Rect::from_center_size(head, Vec2::splat(16.)), Corner::Capsule, 9., Color::white(0.34 * strength));
    for n in 0..SPOTS {
        let left = 1. - n as f32 / SPOTS as f32;
        let at = on_edge(a, r, t - n as f32 * step / around);
        let mask = p.add_soft_mask(Rect::from_center_size(at, Vec2::splat(step * 2.8)), Corner::Capsule, step * 1.4);
        p.with_mask(mask, |p| p.stroke(a, Corner::Radius(r), 1. + 1.4 * left, Color::white(0.95 * left * left * strength)))
    }
}
fn tuning() -> Tuning {
    match css::skin() {
        Skin::Glass => Tuning::new(0.42, 0.74),
        Skin::Spotify => motion::SWIFT,
        Skin::Apple => Tuning::SMOOTH,
    }
}

/// `−  0.8×  +`, small enough to stand among the lyrics. A press on the number takes it back.
fn steps(ui: &mut Ui, key: &str, a: Rect, i: Option<Icon>, value: &str, other: bool, names: [&str; 3], can: [bool; 2]) -> Option<i8> {
    let mut picked = None;
    let corner = button_corner(a.height());
    ui.painter().fill(a, corner, Color::white(0.12));
    let side = a.height() + 2.;
    let (r, h) = hit(ui, (key, 0), a.shrink2(vec2(side, 0.)), &format!("{}: {value}", names[2]));
    if r.hovered {
        tooltip(ui.ctx, r.id, a, names[2])
    }
    if r.clicked() && other {
        picked = Some(0)
    }
    let color = Color::white(0.72 + 0.28 * h).lerp(accent_color().lerp(WHITE, 0.35), if other { 1. - 0.4 * h } else { 0. });
    let wide = ui.ctx.measure(value, 12.5, Weight::Semibold).x;
    let mid = a.center() + vec2(if i.is_some() { 6. } else { 0. }, 0.);
    if let Some(i) = i {
        ui.painter().icon(vec2(mid.x - wide * 0.5 - 7., mid.y), 11., i, color)
    }
    center(ui, Rect::from_center_size(mid, vec2(a.width() - 2. * side + 6., a.height())), value, 12.5, Weight::Semibold, color);
    for (n, by, i) in [(0, -1, Icon::Minus), (1, 1, Icon::Plus)] {
        let enabled = ui.enabled;
        ui.enabled &= can[n];
        let b = rect(if n == 0 { a.left() } else { a.right() - side }, a.top(), side, a.height());
        let (r, h) = hit(ui, (key, by), b, names[n]);
        let d = press(ui, &r);
        if h > 0.01 {
            ui.painter().fill(b.shrink(1.5 + d), corner, Color::white(0.14 * h))
        }
        ui.painter().icon(b.center(), 12. * (1. - 0.12 * d), i, Color::white(if can[n] { 0.72 + 0.28 * h } else { 0.26 }));
        if r.hovered {
            tooltip(ui.ctx, r.id, b, names[n])
        }
        if r.clicked() {
            picked = Some(by)
        }
        ui.enabled = enabled
    }
    picked
}

impl Desk {
    /// Whether these are the words of the song that plays.
    pub fn plays_words(&self, uri: &str) -> bool {
        self.audio.ab_repeat_available && self.audio.now_playing.as_ref().is_some_and(|t| t.uri == uri)
    }
    /// Whether lines of it can repeat now. A song that is still on its way cannot.
    pub fn can_loop(&self, uri: &str) -> bool {
        self.plays_words(uri) && self.ab_available()
    }
    /// Has the player go around the lines. The song goes to the first one if it is somewhere else.
    fn tell_lines(&mut self) {
        let Some(n) = &mut self.v.lines.now else { return };
        let [start_ms, end_ms] = n.span;
        n.told = Some(Instant::now());
        self.v.lines.sought();
        self.ab_action(AbRepeatAction::Span { start_ms, end_ms })
    }
    fn hold_lines(&mut self, uri: &str, rows: &[(Row, f32)], [a, b]: [usize; 2]) {
        let (Some((first, _)), Some((last, _))) = (rows.get(a), rows.get(b)) else { return };
        let words = last.words.iter().chain(last.also.iter().flat_map(|a| &a.1));
        let sung = words.map(|w| w.until).max().unwrap_or(last.until);
        let length = self.audio.duration_ms;
        // The lyrics may run ahead of the song or behind it.
        let own = |ms: u64| ms.saturating_add_signed(-(self.extra.offset as i64)).min(length);
        let want = [own(first.from), own(sung), own(last.until)];
        let span = as_sung(want, length);
        match &mut self.v.lines.now {
            Some(n) if n.uri == uri => (n.rows, n.want, n.span, n.set, n.moved) = ([a, b], want, span, false, false),
            _ => {
                self.leave_lines();
                let key = self.extra.transpose.songs.get(uri).copied();
                let speed = self.extra.paces.songs.get(uri).copied();
                self.v.lines.now = Some(Now {
                    uri: uri.into(),
                    rows: [a, b],
                    want,
                    span,
                    set: false,
                    moved: false,
                    told: None,
                    seen: self.audio.position_ms,
                    jumps: None,
                    climbs: false,
                    before: (speed, key),
                    top: self.song_speed(),
                    speed,
                    key,
                })
            }
        }
        self.v.lines.shown = [a, b];
        self.put_on_bars();
        self.tell_lines()
    }
    /// Moves the ends to the bars once they are known. Returns whether that was now.
    fn put_on_bars(&mut self) -> bool {
        let Some(uri) = self.v.lines.now.as_ref().filter(|n| !n.set).map(|n| n.uri.clone()) else { return false };
        let Some(grid) = self.grid(&uri) else { return false };
        let length = self.audio.duration_ms;
        let Some(n) = &mut self.v.lines.now else { return false };
        n.set = true;
        match on_bars(&grid.beats, n.want, length) {
            Some(span) => std::mem::replace(&mut n.span, span) != span,
            None => false,
        }
    }
    fn loop_speed(&mut self, uri: &str, to: Option<f32>) {
        self.change_paces(|p| match to {
            Some(to) => p.set(uri, to),
            None => _ = p.songs.remove(uri),
        });
        self.save();
        let speed = self.extra.paces.songs.get(uri).copied();
        if let Some(n) = &mut self.v.lines.now {
            n.speed = speed
        }
    }
    fn loop_key(&mut self, uri: &str, to: Option<i8>) {
        self.change_transpose(|t| match to {
            Some(by) => t.set(uri, by),
            None => _ = t.songs.remove(uri),
        });
        let key = self.extra.transpose.songs.get(uri).copied();
        if let Some(n) = &mut self.v.lines.now {
            n.key = key
        }
    }
    /// The lines are like the others again. What was changed for them goes back, unless somebody else changed it since.
    fn leave_lines(&mut self) {
        let Some(n) = self.v.lines.now.take() else { return };
        if n.speed != n.before.0 && self.extra.paces.songs.get(&n.uri).copied() == n.speed {
            self.loop_speed(&n.uri, n.before.0)
        }
        if n.key != n.before.1 && self.extra.transpose.songs.get(&n.uri).copied() == n.key {
            self.loop_key(&n.uri, n.before.1)
        }
    }
    /// The song goes on. Returns whether anything repeated or was about to.
    pub fn end_lines(&mut self) -> bool {
        let l = &mut self.v.lines;
        let busy = l.busy();
        (l.press, l.pulled, l.ask) = (None, None, false);
        if busy {
            return true;
        }
        let on = l.on();
        if on {
            self.leave_lines();
            self.ab_action(AbRepeatAction::Clear)
        }
        on
    }
    /// Follows the player around the lines.
    pub fn lines_tick(&mut self) {
        if !self.v.lines.on() {
            return;
        }
        if self.put_on_bars() {
            self.tell_lines()
        }
        let audio = self.audio.clone();
        let patience = Duration::from_millis(if self.remote_target().is_some() { 6000 } else { 1500 });
        let Some(n) = &mut self.v.lines.now else { return };
        if audio.now_playing.as_ref().is_none_or(|t| t.uri != n.uri) {
            return self.leave_lines();
        }
        let near = |(a, b): (u64, u64)| a.abs_diff(n.span[0]).max(b.abs_diff(n.span[1])) < 60;
        match audio.ab_repeat.bounds() {
            Some(at) if near(at) => n.told = None,
            _ if n.told.is_some_and(|at| at.elapsed() < patience) => (),
            // Somebody has pulled the ends elsewhere.
            Some((a, b)) if n.told.is_none() => (n.span, n.set, n.moved) = ([a, b], true, true),
            _ => return self.leave_lines(),
        }
        let at = audio.position_ms;
        // Another speed can take the song back by a moment as well.
        let least = ((n.span[1] - n.span[0]) / 3).max(250);
        let back = at + least < std::mem::replace(&mut n.seen, at);
        if back && n.jumps.is_none_or(|until| Instant::now() > until) {
            let (climbs, top, uri) = (n.climbs, n.top, n.uri.clone());
            self.v.lines.pass = Some(Instant::now());
            if climbs && self.song_speed() < top {
                self.loop_speed(&uri, Some(faster(self.song_speed(), top)))
            }
        }
    }

    /// The button for it beside the others below the lyrics.
    pub fn lines_chip(&mut self, ui: &mut Ui, a: Rect) {
        let (on, enabled) = (self.v.lines.on(), ui.enabled);
        ui.enabled &= self.ab_available();
        let name = if on { tr("Let the song go on") } else { tr("Repeat this line") };
        let (r, h) = hit(ui, "loop-lines", a, name);
        let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
        let gel = PressEffect::update(ui.ctx, &r, 1.);
        let corner = button_corner(gel.rect.height());
        ui.painter().fill(gel.rect, corner, Color::white(0.08 + 0.07 * h + 0.17 * t));
        touch_light(&mut ui.painter(), &gel, corner, 0.2);
        ui.painter().icon(gel.rect.center(), 14., Icon::Repeat, Color::white(0.62 + 0.38 * h.max(t)));
        if r.hovered {
            tooltip(ui.ctx, r.id, a, if on { tr("Let the song go on") } else { tr("Repeat this line. Drag over lines to repeat them.") })
        }
        if r.clicked() {
            if on {
                self.end_lines();
            } else {
                self.v.lines.ask = true;
                ui.ctx.request_repaint()
            }
        }
        ui.enabled = enabled
    }

    /// What can be changed beside the lines, and how wide each of it is.
    fn line_tools(&self, ui: &mut Ui) -> Vec<(u8, f32)> {
        let Some(n) = &self.v.lines.now else { return Vec::new() };
        let mut out = Vec::new();
        let speed = self.has_speed();
        if speed {
            out.push((0, STEPS))
        }
        if self.movable().is_some() {
            out.push((1, STEPS))
        }
        out.push((2, ui.ctx.measure(&Self::times(n), 12., Weight::Semibold).x + 22.));
        if speed {
            out.push((3, ui.ctx.measure(tr("Faster each time"), 12., Weight::Semibold).x + 24.))
        }
        out
    }
    fn times(n: &Now) -> String {
        format!("{}–{}", format_ms(n.span[0]), format_ms(n.span[1]))
    }
    /// The lines that repeat or are being chosen, for the lyrics of `uri` that are `wide`.
    pub fn lines_held(&mut self, ui: &mut Ui, id: Id, uri: &str, rows: &[(Row, f32)], wide: f32, fresh: bool) -> Option<Held> {
        let id = id.with("loop");
        let l = &mut self.v.lines;
        if let Some(n) = l.now.as_mut().filter(|n| n.moved) {
            n.moved = false;
            n.rows = rows_in(rows, n.span.map(|ms| ms.saturating_add_signed(self.extra.offset as i64))).unwrap_or(n.rows)
        }
        let kept = l.now.as_ref().filter(|n| n.uri == uri).map(|n| n.rows);
        let choosing = l.press.is_some_and(|p| p.2);
        if let Some(rows) = kept.filter(|_| !l.busy()) {
            l.shown = rows
        }
        let shown = l.shown;
        let on = kept.is_some() || choosing;
        if fresh {
            ui.ctx.set(id, Spring::new(on as u8 as f32));
            ui.ctx.set(id.with("room"), Spring::new((kept.is_some() && !choosing) as u8 as f32))
        }
        let there = ui.ctx.animate_bool(id, on, tuning()).clamp(0., 1.);
        let open = ui.ctx.animate_bool(id.with("room"), kept.is_some() && !choosing, tuning()).clamp(0., 1.);
        if there < 0.004 && !on || shown[1] >= rows.len() {
            return None;
        }
        // While it goes its buttons are gone already, but not the room for them.
        let tall = if kept.is_some() {
            let widths: Vec<f32> = self.line_tools(ui).iter().map(|t| t.1).collect();
            let tall = flow(&widths, wide).len() as f32 * (TALL + GAP) + 8.;
            ui.ctx.set(id.with("tall"), tall);
            tall
        } else {
            ui.ctx.try_get(id.with("tall")).unwrap_or(0.)
        };
        Some(Held { first: shown[0], last: shown[1], there, room: tall * open, wants: if kept.is_some() { tall } else { 0. }, on: kept.is_some() && !choosing })
    }
    /// Lets the pointer choose lines, before the lines themselves. Returns whether it does, as a press on a line is
    /// something else then.
    pub fn lines_chosen(&mut self, ui: &mut Ui, uri: &str, l: &Laid, active: Option<usize>) -> bool {
        let id = ui.make_id("beside-lines");
        let can = self.can_loop(uri);
        // All that is not a line.
        let r = ui.interact(id, l.view, Sense::Click);
        if r.pressed && can {
            let n = r.pointer.map_or(0, |p| l.at(p.y));
            self.v.lines.pressed(n, r.pointer)
        }
        let ask = std::mem::take(&mut self.v.lines.ask);
        if ask && can {
            let from = active.unwrap_or(0);
            if let Some(n) = (from..l.rows.len()).chain(0..from).find(|n| l.rows[*n].0.line.is_some()) {
                self.hold_lines(uri, l.rows, [n, n])
            }
        }
        let (down, pointer) = (ui.ctx.input.down, ui.ctx.input.pointer);
        if let (Some(end), Some(p)) = (self.v.lines.pulled, pointer.filter(|_| down)) {
            let n = l.at(p.y);
            let s = &mut self.v.lines.shown;
            s[end] = if end == 0 { n.min(s[1]) } else { n.max(s[0]) };
        }
        if let Some((n, from, chosen)) = self.v.lines.press.filter(|_| down) {
            if let Some(p) = pointer {
                let over = l.at(p.y);
                if chosen || can && (over != n || (p.x - from.x).abs() > DRAG) {
                    self.v.lines.press = Some((n, from, true));
                    self.v.lines.shown = [n.min(over), n.max(over)]
                }
            }
        }
        let busy = self.v.lines.busy();
        if busy {
            ui.ctx.cursor = if self.v.lines.pulled.is_some() { rust_glass::context::Cursor::ResizeVertical } else { rust_glass::context::Cursor::Default };
            self.lines_scroll(ui, l.view)
        }
        if !down {
            let pulled = self.v.lines.pulled.take().is_some();
            if self.v.lines.press.take().is_some_and(|p| p.2) || pulled {
                let rows = self.v.lines.shown;
                if can {
                    self.hold_lines(uri, l.rows, rows)
                }
            } else if r.clicked() && self.v.lines.on() {
                // Between the lines that repeat is not beside them.
                let [first, last] = self.v.lines.shown;
                if !pointer.is_some_and(|p| (l.y(first)..l.y(last + 1)).contains(&p.y)) {
                    self.end_lines();
                }
            }
        }
        busy
    }
    /// Close to an end of what is seen the lines come along.
    fn lines_scroll(&mut self, ui: &mut Ui, view: Rect) {
        let Some(p) = ui.ctx.input.pointer else { return };
        let near = (view.height() * 0.13).min(44.);
        let pull = ((p.y - view.bottom() + near) / near).clamp(0., 1.4) - ((view.top() + near - p.y) / near).clamp(0., 1.4);
        // Slow at first, so that the last line that is seen can be chosen as well.
        self.v.lines.pull = pull * pull.abs();
        if pull != 0. {
            ui.ctx.request_repaint()
        }
    }

    /// Where the chosen lines are, going there.
    fn lines_block(&self, ui: &mut Ui, id: Id, h: &Held, l: &Laid) -> Rect {
        // As much around the words as there is between two lines at most.
        let edge = l.pad * 0.5 - (l.pad * 0.5).min(15.);
        let top = l.y(h.first) - l.top + edge;
        let bottom = l.y(h.last + 1) - l.top - edge - if h.room > 0. { edge.min(6.) } else { 0. };
        let bar = if h.wants > 0. { self.line_tools(ui).iter().map(|t| t.1 + GAP).sum::<f32>() + 18. } else { 0. };
        let wide = (l.wide + 2. * (l.pad * 0.6).min(26.)).max(bar.min(l.view.width())).min(l.view.width() - 2.);
        let to = [top, bottom, wide];
        let tuning = if self.v.lines.busy() { Tuning::new(0.24, 0.8) } else { tuning() };
        let mut now = [0.; 3];
        for (n, to) in to.into_iter().enumerate() {
            let id = id.with(("loop-edge", n));
            // Below another line it does not come from where it was the last time. The room is on its way already.
            if h.there < 0.05 || n == 1 && h.room != h.wants && !self.v.lines.busy() {
                ui.ctx.set(id, Spring::new(to))
            }
            now[n] = ui.ctx.animate(id, to, tuning)
        }
        let [top, bottom, wide] = now;
        let left = match l.side {
            0. => l.view.left() + 1.,
            1. => l.view.right() - 1. - wide,
            _ => l.view.center().x - wide * 0.5,
        };
        rect(left, l.top + top, wide, (bottom - top).max(8.))
    }
    /// How far the song has come between the ends, at `now` in the lyrics.
    fn lines_part(&self, now: u64) -> Option<f32> {
        let n = self.v.lines.now.as_ref()?;
        let at = now.saturating_add_signed(-(self.extra.offset as i64)) as f32;
        let [a, b] = n.span.map(|ms| ms as f32);
        Some(((at - a) / (b - a).max(1.)).clamp(0., 1.))
    }
    /// What the chosen lines lie on. It is below their words.
    pub fn lines_ground(&mut self, ui: &mut Ui, id: Id, h: &Held, l: &Laid, now: u64, song: &Track) -> Rect {
        let block = self.lines_block(ui, id, h, l);
        let there = h.there;
        let part = self.lines_part(now).filter(|_| h.on);
        let still = self.extra.reduce;
        let busy = ui.ctx.animate_bool(id.with("loop-busy"), self.v.lines.busy(), Tuning::SNAP).clamp(0., 1.);
        match css::skin() {
            Skin::Glass => on_color(ui, |ui| {
                let a = Rect::from_center_size(block.center(), block.size() * lerp(0.96, 1., there)).expand(1.5 * busy);
                let r = 22f32.min(a.height() * 0.5);
                // When the light comes around the drop takes some of it in.
                let flash = self.v.lines.pass.map_or(0., |at| (1. - at.elapsed().as_secs_f32() / 0.7).max(0.)) * if still { 0. } else { 1. };
                let material = Material { blur: 2.5, shadow: 0.14, refraction: 11. + 8. * busy, depth: 10., rim: 0.62 + 0.3 * busy, ..Material::CLEAR };
                let mut g = Glass::new(a, Corner::Radius(r), material).glow(vec2(a.left() + r, a.top()), 0.05 + 0.1 * busy + 0.2 * flash * flash);
                g.presence = there;
                ui.painter().glass(&g);
                if let Some(t) = part.filter(|_| !still) {
                    runner(&mut ui.painter(), a.shrink(0.5), r, t, there)
                }
            }),
            Skin::Spotify => {
                let cover = self.cover_color(Some((&song.art, song.color)));
                let color = if cover.luma() < 0.16 { cover.lerp(WHITE, 0.17) } else { cover.lerp(Color::BLACK, 0.42) };
                let mut p = ui.painter();
                p.fill(block, 8., color.lerp(WHITE, 0.06 * busy).fade(there));
                if let Some(t) = part {
                    let mask = p.add_mask(block, 8., false, Feather::default());
                    p.with_mask(mask, |p| {
                        let bar = rect(block.left(), block.bottom() - 3., block.width(), 3.);
                        p.fill(bar, 0., Color::white(0.16 * there));
                        p.fill(rect(bar.left(), bar.top(), bar.width() * t, 3.), 0., Color::white(0.95 * there))
                    })
                }
            }
            Skin::Apple => (),
        }
        block
    }
    /// How far the chosen lines still are from their place after they came back to the first one.
    pub fn lines_drift(&self, ui: &mut Ui, size: f32) -> f32 {
        if !css::apple() || self.extra.reduce {
            return 0.;
        }
        let Some(at) = self.v.lines.pass else { return 0. };
        let left = 1. - smoothstep(0., 0.75, at.elapsed().as_secs_f32());
        if left > 0. {
            ui.ctx.request_repaint()
        }
        -size * 0.42 * left * left
    }
    /// What is above the lines: the others get out of focus, and the ends can be pulled. Returns where the room for
    /// the buttons begins.
    pub fn lines_above(&mut self, ui: &mut Ui, id: Id, h: &Held, l: &Laid, block: Rect, uri: &str) -> f32 {
        if css::apple() {
            let (view, soft) = (l.view, 14.);
            let above = Rect { max: vec2(view.right(), block.top().min(view.bottom())), ..view };
            let below = Rect { min: vec2(view.left(), block.bottom().max(view.top())), ..view };
            let mut p = ui.painter();
            for (part, feather) in [(above, Feather { bottom: soft, ..Feather::default() }), (below, Feather { top: soft, ..Feather::default() })] {
                if part.is_positive() {
                    let mask = p.add_mask(part, 0., false, feather);
                    p.with_mask(mask, |p| p.blur(part, 0., 5. * h.there))
                }
            }
        }
        let y = l.y(h.last + 1) - h.room - 2.;
        if self.v.lines.now.as_ref().is_some_and(|n| n.uri == uri) && (h.on || self.v.lines.busy()) {
            for n in 0..2 {
                self.lines_end(ui, id.with(("loop-end", n)), n, h, l, block)
            }
        }
        y
    }
    fn lines_end(&mut self, ui: &mut Ui, id: Id, end: usize, h: &Held, l: &Laid, block: Rect) {
        // The bar that fills runs along the lower edge.
        let off = if css::spotify() { 5. } else { 0. };
        let at = vec2(block.center().x, if end == 0 { block.top() - off } else { block.bottom() + off });
        let zone = Rect::from_center_size(at, vec2((block.width() * 0.4).clamp(60., 200.), 18.));
        let r = ui.interact(id, zone, Sense::Drag);
        ui.focusable(id);
        if r.pressed {
            (self.v.lines.pulled, self.v.lines.press) = (Some(end), None)
        }
        let mut rows = [h.first, h.last];
        let Some(now) = &mut self.v.lines.now else { return };
        if let Some(node) = ui.access(id, Role::Slider, zone) {
            node.label([tr("Start|of a song"), tr("End|of a song")][end]).numeric(now.span[end] as f64 / 1000., 0., self.audio.duration_ms as f64 / 1000., Some(0.1));
        }
        let mut to = now.span[end];
        if let Some(seconds) = ui.ctx.take_access_number(id) {
            to = (seconds.max(0.) * 1000.) as u64
        }
        if r.focused {
            for (key, by) in [(Key::Up, -1i64), (Key::Down, 1)] {
                if ui.ctx.input.take_key(key) {
                    let words = |n: &usize| l.rows[*n].0.line.is_some();
                    let next = if by < 0 { (0..rows[end]).rev().find(words) } else { (rows[end] + 1..l.rows.len()).find(words) };
                    rows[end] = next.filter(|n| if end == 0 { *n <= rows[1] } else { *n >= rows[0] }).unwrap_or(rows[end])
                }
            }
            for (key, later) in [(Key::Left, false), (Key::Right, true)] {
                if ui.ctx.input.take_key(key) {
                    // By beats, so that it stays in time.
                    let beats = self.mixer.grids.get(&now.uri).and_then(Option::as_deref).map_or(&[][..], |g| &g.beats);
                    let next = if later {
                        beats.iter().map(|b| b.0 as u64).find(|b| *b > to)
                    } else {
                        beats.iter().rev().map(|b| b.0 as u64).find(|b| *b < to)
                    };
                    to = next.unwrap_or(if later { to + 100 } else { to.saturating_sub(100) })
                }
            }
        }
        let mut span = now.span;
        span[end] = to.min(self.audio.duration_ms);
        if span != now.span && span[1] >= span[0] + LEAST {
            (now.span, now.set) = (span, true);
            self.tell_lines()
        } else if rows != [h.first, h.last] {
            let uri = now.uri.clone();
            self.hold_lines(&uri, l.rows, rows)
        }
        let held = self.v.lines.pulled == Some(end);
        if r.hovered || held {
            ui.ctx.cursor = rust_glass::context::Cursor::ResizeVertical
        }
        let hot = ui.ctx.animate_bool(id.with("hot"), r.hovered || held, Tuning::SNAP).clamp(0., 1.);
        let grip = Rect::from_center_size(at, vec2(34. + 10. * hot, 4. + hot));
        let color = Color::white(if css::apple() { lerp(0.42, 0.95, hot) } else { lerp(0.8, 1., hot) } * h.there);
        let corner = if css::spotify() { Corner::Radius(2.) } else { Corner::Capsule };
        if css::skin() == Skin::Glass {
            ui.painter().shadow(grip, corner, 4., Color::black(0.3 * h.there))
        }
        ui.painter().fill(grip, corner, color);
        ui.focus_ring(id, grip.expand(4.), 6.)
    }
    /// How fast and how high it is sung, and where it begins and ends. It is in the room that begins at `y`. Below
    /// more lines than `view` can show at once it would move with each of them, so there it is at the lower edge.
    pub fn lines_bar(&mut self, ui: &mut Ui, h: &Held, view: Rect, y: f32, side: f32, block: Rect, uri: &str) {
        if self.v.lines.now.as_ref().is_none_or(|n| n.uri != uri) {
            return;
        }
        let seen = if h.wants > 0. { smoothstep(0.45, 1., h.room / h.wants) } else { 0. };
        if seen < 0.01 {
            return;
        }
        let (opacity, enabled) = (ui.opacity, ui.enabled);
        ui.opacity *= seen;
        ui.enabled &= seen > 0.6 && !self.v.lines.busy();
        let tools = self.line_tools(ui);
        let widths: Vec<f32> = tools.iter().map(|t| t.1).collect();
        let within = block.shrink2(vec2(if css::apple() { 0. } else { 8. }, 0.));
        let lines = flow(&widths, view.width() - 16.);
        let taken = |line: &std::ops::Range<usize>| widths[line.clone()].iter().sum::<f32>() + GAP * (line.len() - 1) as f32;
        let tall = lines.len() as f32 * (TALL + GAP);
        let y = if block.height() < view.height() * 0.88 { y } else { view.bottom() };
        let away = y > view.bottom() - tall || y < view.top() + GAP;
        let away = ui.ctx.animate_bool(ui.make_id("loop-bar-away"), away, motion::SWIFT).clamp(0., 1.);
        let mut y = y.min(view.bottom() - tall).max(view.top() + GAP);
        if away > 0.01 {
            let wide = lines.iter().map(taken).fold(0., f32::max);
            let left = match side {
                0. => within.left() + if css::apple() { 5. } else { 0. },
                1. => within.right() - wide,
                _ => within.center().x - wide * 0.5,
            };
            let a = rect(left, y, wide, tall - GAP).expand(5.);
            if css::spotify() {
                ui.painter().fill(a, 8., Color::hex(0x1f1f1f).fade(away))
            } else {
                on_color(ui, |ui| {
                    let mut g = Glass::new(a, Corner::Radius(17.), Material { shadow: 0.2, ..Material::REGULAR }.tinted(Color::hex(0x141318).fade(0.62)));
                    g.presence = away;
                    ui.painter().glass(&g)
                })
            }
        }
        let mut picked = None;
        for line in lines {
            let taken = taken(&line);
            let mut x = match side {
                0. => within.left() + if css::apple() { 5. } else { 0. },
                1. => within.right() - taken,
                _ => within.center().x - taken * 0.5,
            };
            for n in line {
                let a = rect(x, y, widths[n], TALL);
                x += widths[n] + GAP;
                match tools[n].0 {
                    0 => {
                        let now = self.song_speed();
                        let names = [tr("Slower"), tr("Faster"), tr("Playback speed")];
                        let by = steps(ui, "loop-speed", a, None, &speed::label(now), now != 1., names, [now > speed::SLOWEST, now < speed::FASTEST]);
                        picked = picked.or(by.map(|by| (0, by)))
                    }
                    1 => {
                        let now = self.extra.transpose.of(uri);
                        let most = rustify_player::MAX_TRANSPOSE;
                        let names = [tr("A semitone lower"), tr("A semitone higher"), tr("Key")];
                        let by = steps(ui, "loop-key", a, Some(Icon::Note), &transpose::signed(now), now != 0, names, [now > -most, now < most]);
                        picked = picked.or(by.map(|by| (1, by)))
                    }
                    kind => {
                        let Some(n) = &self.v.lines.now else { continue };
                        let (from, to) = (format_ms(n.span[0]), format_ms(n.span[1]));
                        let (words, name, on) = if kind == 2 {
                            (Self::times(n), tf("Repeats from {from} to {to}", &[("from", &from), ("to", &to)]), false)
                        } else {
                            (tr("Faster each time").to_owned(), tr("Faster each time").to_owned(), n.climbs)
                        };
                        let (r, h) = hit(ui, ("loop-tool", kind), a, &name);
                        let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
                        let gel = PressEffect::update(ui.ctx, &r, 1.);
                        let corner = button_corner(gel.rect.height());
                        let (rest, lit) = (Color::white(0.12 + 0.08 * h), Color::white(0.92));
                        ui.painter().fill(gel.rect, corner, rest.lerp(lit, t));
                        touch_light(&mut ui.painter(), &gel, corner, 0.2);
                        button_words(ui, a.expand2(vec2(4., 0.)), &gel, &words, None, 12., Weight::Semibold, Color::white(0.78 + 0.22 * h).lerp(Color::hex(0x15151a), t));
                        if kind == 2 && r.hovered {
                            tooltip(ui.ctx, r.id, a, tr("Start and end"))
                        }
                        if r.clicked() {
                            picked = Some((kind, 0));
                            if kind == 2 {
                                self.part_here(ui.ctx, a)
                            }
                        }
                    }
                }
            }
            y += TALL + GAP
        }
        (ui.opacity, ui.enabled) = (opacity, enabled);
        match picked {
            Some((0, 0)) => self.loop_speed(uri, Some(1.)),
            Some((0, by)) => self.loop_speed(uri, Some(speed::stepped(self.song_speed(), by as i32))),
            Some((1, 0)) => self.loop_key(uri, Some(0)),
            Some((1, by)) => self.loop_key(uri, Some(self.extra.transpose.of(uri) + by)),
            Some((3, _)) => {
                let Some(n) = &mut self.v.lines.now else { return };
                n.climbs ^= true;
                // All the way up is as fast as the song went before.
                let to = if n.climbs { n.top * SLOW } else { n.top };
                self.loop_speed(uri, Some(to))
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bars of two seconds, the first one at 200 ms.
    fn beats() -> Vec<(u32, bool)> {
        (0..100).map(|n| (200 + n * 500, n % 4 == 0)).collect()
    }
    fn row(from: u64, until: u64, words: bool) -> (Row, f32) {
        (Row { line: words.then_some(0), from, until, words: Vec::new(), also: Vec::new() }, 40.)
    }

    #[test]
    fn lines_repeat_in_whole_bars() {
        let b = beats();
        // A little early, a little late, and with a pause after them.
        assert_eq!(on_bars(&b, [4_100, 7_900, 8_100], 50_000), Some([4_200, 8_200]));
        assert_eq!(on_bars(&b, [4_280, 7_900, 8_300], 50_000), Some([4_200, 8_200]));
        assert_eq!(on_bars(&b, [4_200, 7_900, 16_000], 50_000), Some([4_200, 8_200]));
        // One that begins in the middle of a bar ends there as well.
        assert_eq!(on_bars(&b, [5_200, 8_900, 9_200], 50_000), Some([5_200, 9_200]));
        // Just after the first beat the whole bar is heard.
        assert_eq!(on_bars(&b, [4_720, 7_900, 8_200], 50_000), Some([4_200, 8_200]));
    }
    #[test]
    fn without_beats_nearby_they_repeat_as_they_are_sung() {
        let b = beats();
        assert_eq!(on_bars(&b, [100, 2_000, 2_200], 50_000), None, "before the first one");
        assert_eq!(on_bars(&b, [80_000, 82_000, 82_200], 90_000), None, "after the last one");
        assert_eq!(on_bars(&[], [4_100, 7_900, 8_100], 50_000), None);
        assert_eq!(as_sung([4_100, 7_900, 8_100], 50_000), [4_100, 8_100]);
        assert_eq!(as_sung([4_100, 7_900, 60_000], 50_000), [4_100, 9_100], "not all of the music after it");
        assert_eq!(as_sung([49_800, 49_900, 50_000], 50_000), [49_400, 50_000]);
    }
    #[test]
    fn they_get_faster_up_to_the_speed_of_the_song() {
        let (mut speed, mut times) = (SLOW, 0);
        while speed < 1. {
            speed = faster(speed, 1.);
            times += 1
        }
        assert_eq!((speed, times, faster(1., 1.)), (1., 6, 1.));
    }
    #[test]
    fn lines_are_found_by_what_is_heard_of_them() {
        let rows = [row(0, 4_000, false), row(4_000, 6_000, true), row(6_000, 8_000, true), row(8_000, 9_000, false), row(9_000, 12_000, true)];
        assert_eq!(rows_in(&rows, [4_200, 8_200]), Some([1, 2]));
        assert_eq!(rows_in(&rows, [6_100, 12_000]), Some([2, 4]));
        assert_eq!(rows_in(&rows, [9_200, 9_800]), Some([4, 4]), "a part of one line");
        assert_eq!(rows_in(&rows, [500, 3_000]), None);
    }
    #[test]
    fn buttons_go_to_the_next_line_where_they_must() {
        assert_eq!(flow(&[92., 92., 80., 160.], 300.), [0..3, 3..4]);
        assert_eq!(flow(&[92., 92., 80., 160.], 900.), [0..4]);
        assert_eq!(flow(&[92., 400., 80.], 300.), [0..1, 1..2, 2..3]);
        assert!(flow(&[], 300.).is_empty());
    }
    #[test]
    fn the_light_stays_on_the_edge() {
        let a = rect(10., 20., 300., 90.);
        let mut last = on_edge(a, 20., 0.);
        assert_eq!(last, vec2(30., 20.));
        for n in 1..=400 {
            let p = on_edge(a, 20., n as f32 / 400.);
            assert!(a.expand(0.01).contains(p) && !a.shrink(6.).contains(p), "{p:?}");
            assert!((p - last).length() < 2.2, "{p:?} after {last:?}");
            last = p
        }
        assert!((last - vec2(30., 20.)).length() < 0.1);
    }
}
