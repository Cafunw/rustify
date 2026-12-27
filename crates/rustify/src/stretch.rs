//! The length of the song that plays, which is pulled at the end of its bar. It gets longer by going back to places
//! that sound like where it is, on the beat, and shorter by leaving parts out. Thin arcs over the bar show where it
//! jumps. The bar itself stays that of the song, so the position, the lyrics and all counting stay true.
use super::*;
use menus::Menu;
use rust_glass::{geometry::{lerp, smoothstep}, Painter};
use rustify_player::{Leap, Length, Longer, Places, LONGEST_MS};

/// The pointer goes so far from the length of the song to ten minutes, or to the shortest. Next to the edge of the
/// window it is less.
const REACH: f32 = 150.;
/// Beyond ten minutes there is no end.
const NO_END: f32 = 1.06;
/// So little is no pull.
const STILL: f32 = 0.03;
/// Spotify says where the beats are, unless it takes so long.
const PATIENCE: f64 = 2.5;
/// How many jumps are drawn at most.
const ARCS: usize = 6;

/// What is known of the places of a song.
#[derive(Default)]
enum Found {
    #[default]
    Nothing,
    /// Waits for the beats, since then.
    Beats(f64),
    Looking,
    There(Arc<Places>),
    /// The song is not on this computer yet. It is looked through once it plays.
    Later,
    /// No place sounds like another, or nobody can read the song. The words are in English until they are shown.
    Never(&'static str),
}

struct Pull {
    /// Where it began: the pointer, and the length on the scale of [`scale`].
    at: f32,
    from: f32,
    by: f32,
    moved: bool,
}

#[derive(Default)]
pub struct Stretch {
    song: String,
    found: Found,
    /// What was asked for before the places were known.
    wanted: Option<Length>,
    pull: Option<Pull>,
    /// The end that was let go: how far out it was, and when.
    back: Option<(f32, f64)>,
    without: Vec<Leap>,
    /// The number of the last change, for Undo, and what was there before it.
    before: Option<(u64, Option<Length>, Vec<Leap>)>,
    /// Another number for every new plan, so its arcs grow again.
    plan: u64,
    /// The jump that is played now, and since when.
    run: Option<(Leap, f64)>,
    taken: usize,
    /// Until then the arcs are shown where they would wait for the pointer.
    shown: f64,
}

/// The length a pull means that began at `from` on the scale and went `by` points. `None` is that of the song.
fn pulled(duration: f64, lengths: &[u32], from: f32, by: f32, reach: f32) -> Option<Length> {
    let s = from + by / if by > 0. { reach } else { REACH };
    let longest = LONGEST_MS.max(duration);
    if s.abs() < STILL {
        return None;
    }
    // Some songs can only get shorter, or only longer.
    let lengths = if lengths.is_empty() {
        lengths
    } else {
        let own = lengths.partition_point(|l| (*l as f64) < duration);
        let side = if s > 0. { &lengths[own..] } else { &lengths[..own] };
        if side.is_empty() {
            return None;
        }
        side
    };
    if s > NO_END || s > 0.2 && longest - duration < 10_000. {
        return Some(Length::Endless);
    }
    let shortest = lengths.first().map_or(duration * 0.4, |l| *l as f64).min(duration);
    let s = s.clamp(-1., 1.) as f64;
    let ms = if s > 0. { duration + (longest - duration) * s.powf(1.5) } else { duration + (duration - shortest) * s };
    let near = lengths.iter().map(|l| *l as f64).min_by(|a, b| (a - ms).abs().total_cmp(&(b - ms).abs())).unwrap_or((ms / 2000.).round() * 2000.);
    ((near - duration).abs() > 1_500.).then_some(Length::Ms(near as u64))
}
/// Where a length is on that scale.
fn scale(duration: f64, lengths: &[u32], length: Option<Length>) -> f32 {
    match length {
        None => 0.,
        Some(Length::Endless) => NO_END + 0.04,
        Some(Length::Ms(ms)) if ms as f64 >= duration => ((ms as f64 - duration) / (LONGEST_MS - duration).max(1.)).clamp(0., 1.).powf(1. / 1.5) as f32,
        Some(Length::Ms(ms)) => {
            let shortest = lengths.first().map_or(duration * 0.4, |l| *l as f64).min(duration);
            -((duration - ms as f64) / (duration - shortest).max(1.)).clamp(0., 1.) as f32
        }
    }
}
/// Where the end is so many seconds after it was let go, as a part of how far out it was, and how far it swings.
fn springs_back(skin: Skin, t: f32) -> (f32, f32) {
    match skin {
        // It swings past its place, like something soft that was pulled.
        Skin::Glass if t < 0.8 => ((-8. * t).exp() * (15. * t).cos(), (-8. * t).exp()),
        Skin::Spotify if t < 0.14 => ((1. - t / 0.14).powi(2), (1. - t / 0.14).powi(2)),
        Skin::Apple if t < 0.7 => ((-10. * t).exp() * (1. + 10. * t), (-10. * t).exp() * (1. + 10. * t)),
        _ => (0., 0.),
    }
}
/// The sign for no end is small among the digits.
pub fn label_size(label: &str, size: f32) -> f32 {
    if label == "∞" { size * 1.45 } else { size }
}
/// To the nearest second, as jumps are as long as whole bars but for a few milliseconds.
fn near_ms(ms: u64) -> String {
    format_ms(ms + 500)
}
/// A point of the arc of a jump over the bar, from its beginning to its end.
pub fn on_arc(line: Rect, [from, to]: [f32; 2], t: f32) -> Vec2 {
    let high = (2. + 0.42 * (from - to).abs().sqrt()).clamp(4., 9.);
    vec2(lerp(from, to, t), line.top() - 2. - high * 4. * t * (1. - t))
}

#[cfg(feature = "lab")]
impl Stretch {
    pub fn show(&mut self, until: f64) {
        self.shown = until
    }
}
impl Desk {
    /// Whether the song that plays can get another length: only one that this computer plays, and no speech.
    pub fn can_stretch(&self) -> bool {
        self.audio.duration_ms > 0 && self.movable().is_some_and(|t| !rustify_player::is_speech(t))
    }
    pub fn longer(&self) -> Option<&Longer> {
        self.audio.longer.as_ref().filter(|_| !self.plays_elsewhere())
    }
    /// How long it still goes on after `past`. `None` where there is no end.
    fn left_ms(&self, past: u64) -> Option<u64> {
        let left = self.audio.duration_ms.saturating_sub(past);
        self.longer().map_or(Some(left), |l| Some((left as f64 + l.adds()?).max(0.) as u64))
    }
    /// The same for the end of a bar, as time that runs down.
    pub fn left_label(&self, past: u64) -> String {
        self.left_ms(past).map_or_else(|| "∞".into(), |ms| format!("−{}", format_ms(ms)))
    }
    /// How long the song is, with everything that is heard twice.
    pub fn length_label(&self) -> String {
        self.longer().map_or_else(|| format_ms(self.audio.duration_ms), |l| l.total_ms(self.audio.duration_ms).map_or_else(|| "∞".into(), near_ms))
    }
    #[cfg(feature = "lab")]
    pub fn is_stretched(&self) -> bool {
        self.longer().is_some()
    }
    fn alike_places(&self) -> Option<&Arc<Places>> {
        match &self.v.stretch.found {
            Found::There(p) => Some(p),
            _ => None,
        }
    }
    #[cfg(feature = "lab")]
    pub fn knows_places(&self) -> bool {
        self.alike_places().is_some()
    }
    #[cfg(feature = "lab")]
    pub fn keeps_its_length(&self) -> bool {
        matches!(self.v.stretch.found, Found::Never(_))
    }
    /// Why the song cannot get longer, or shorter, if it is known that it cannot.
    fn never(&self, longer: bool) -> Option<&'static str> {
        let duration = self.audio.duration_ms as f64;
        match &self.v.stretch.found {
            Found::Never(why) => Some(tr(why)),
            Found::There(p) if longer && !p.can_grow() => Some(tr("This song can only get shorter.")),
            Found::There(p) if !longer && p.lengths().first().is_none_or(|l| *l as f64 >= duration) => Some(tr("This song can only get longer.")),
            _ => None,
        }
    }
    fn lengths(&self) -> &[u32] {
        self.alike_places().map_or(&[], |p| p.lengths())
    }

    /// Follows the song. Runs in every frame.
    pub fn stretch_tick(&mut self, ctx: &mut Context) {
        let song = self.audio.now_playing.as_ref().map_or("", |t| &t.uri);
        if self.v.stretch.song != song {
            let song = song.to_owned();
            // Nobody has to wait for the end to come back from the song before.
            self.v.stretch = Stretch { song, plan: self.v.stretch.plan + 1, ..Default::default() }
        }
        if let Found::Beats(since) = self.v.stretch.found {
            let song = self.v.stretch.song.clone();
            let known = self.grid(&song).filter(|g| g.beats.len() >= 16);
            if known.is_some() || !song.starts_with("spotify:track:") || ctx.time - since > PATIENCE {
                let (jobs, uri) = (self.jobs.clone(), song.clone());
                let found = Box::new(move |places: Option<Places>| jobs.send(Event::Places(uri, places.map(Arc::new))));
                self.player.send(PlayerCommand::FindPlaces { uri: song, beats: known.map_or_else(Vec::new, |g| g.beats.clone()), found });
                self.v.stretch.found = Found::Looking
            }
            ctx.request_repaint_after(Duration::from_millis(100))
        }
        if matches!(self.v.stretch.found, Found::Later) && self.local.source.is_some() {
            self.v.stretch.found = Found::Beats(ctx.time)
        }
        // The menu asks as soon as it is open, to offer only what the song can be.
        if self.v.menu_exit.is_none() && matches!(self.v.menu, Some(Menu::Length)) {
            self.look_for_places(ctx)
        }
        let taken = self.audio.longer.as_ref().map_or(0, |l| l.taken);
        if taken > self.v.stretch.taken {
            let leap = self.audio.longer.as_ref().and_then(|l| l.plan.get(taken - 1)).copied();
            self.v.stretch.run = leap.map(|l| (l, ctx.time));
            self.v.stretch.shown = ctx.time + 1.5
        }
        self.v.stretch.taken = taken
    }
    /// Looks for places that sound alike, if that was not done yet.
    fn look_for_places(&mut self, ctx: &mut Context) {
        if matches!(self.v.stretch.found, Found::Nothing) {
            self.v.stretch.found = Found::Beats(ctx.time);
            ctx.request_repaint()
        }
    }
    pub fn places_found(&mut self, ctx: &mut Context, uri: String, places: Option<Arc<Places>>) {
        if self.v.stretch.song != uri {
            return;
        }
        self.v.stretch.found = match places {
            Some(p) if !p.lengths().is_empty() => Found::There(p),
            Some(_) => Found::Never("No two places of this song sound alike."),
            None if self.local.source.is_none() => Found::Later,
            None => Found::Never("This song could not be analyzed."),
        };
        if let Some(length) = self.v.stretch.wanted.take() {
            self.set_song_length(ctx, Some(length))
        }
    }
    /// Makes the song as long as that, from where it is now. `None` gives it back its own length.
    pub fn set_song_length(&mut self, ctx: &mut Context, length: Option<Length>) {
        self.change_length(ctx, length, self.v.stretch.without.clone())
    }
    fn change_length(&mut self, ctx: &mut Context, length: Option<Length>, without: Vec<Leap>) {
        let old = (self.audio.longer.as_ref().map(|l| l.length), std::mem::replace(&mut self.v.stretch.without, without));
        if self.apply_length(ctx, length) && (old.0 != length || old.1 != self.v.stretch.without) {
            self.v.stretch.before = Some((self.v.undo_number, old.0, old.1));
            self.v.undo_number += 1
        }
    }
    /// The number of the last change of the length, while it can be taken back.
    pub fn length_deed(&self) -> Option<u64> {
        self.v.stretch.before.as_ref().filter(|_| self.can_stretch()).map(|b| b.0)
    }
    pub fn undo_length(&mut self, ctx: &mut Context, number: u64) -> bool {
        let Some((_, length, without)) = self.v.stretch.before.take_if(|b| b.0 == number) else { return false };
        self.v.stretch.without = without;
        self.apply_length(ctx, length);
        true
    }
    /// `false` if it is not to be, or has to wait.
    fn apply_length(&mut self, ctx: &mut Context, length: Option<Length>) -> bool {
        if !self.can_stretch() {
            return false;
        }
        // From another length to a new one the time the pointer would need is over too.
        self.v.stretch.shown = ctx.time + 2.5;
        ctx.request_repaint();
        let duration = self.audio.duration_ms;
        let longer = length.map(|l| !matches!(l, Length::Ms(ms) if ms < duration));
        if let Some(why) = longer.and_then(|longer| self.never(longer)) {
            ctx.toast(Some(Icon::Warning), why);
            return false;
        }
        let Found::There(places) = &self.v.stretch.found else {
            self.v.stretch.wanted = length;
            if length.is_some() {
                if matches!(self.v.stretch.found, Found::Later) {
                    ctx.toast(Some(Icon::Clock), tr("Follows as soon as the song plays"))
                }
                self.look_for_places(ctx)
            }
            return false;
        };
        let places = places.clone();
        let length = length.map(|l| match l {
            // Only so long as the song can get.
            Length::Ms(ms) => {
                let same_way = places.lengths().iter().map(|l| *l as u64).filter(|l| (*l < duration) == (ms < duration));
                Length::Ms(same_way.min_by_key(|l| l.abs_diff(ms)).unwrap_or(ms))
            }
            l => l,
        });
        if length.is_none() {
            self.v.stretch.without.clear()
        }
        self.v.stretch.plan += 1;
        self.player.send(PlayerCommand::SetLength { generation: self.audio.playback_generation, places, length, without: self.v.stretch.without.clone() });
        true
    }
    /// What a listener does with one of the jumps.
    pub fn hear_leap(&mut self, leap: Leap) {
        self.player.send(PlayerCommand::HearLeap { generation: self.audio.playback_generation, leap })
    }
    pub fn leave_out_leap(&mut self, ctx: &mut Context, leap: Leap) {
        let without = self.v.stretch.without.iter().copied().chain([leap]).collect();
        self.change_length(ctx, self.audio.longer.as_ref().map(|l| l.length), without)
    }
    pub fn bring_back_leaps(&mut self, ctx: &mut Context) {
        self.change_length(ctx, self.audio.longer.as_ref().map(|l| l.length), Vec::new())
    }
    pub fn left_out_leaps(&self) -> bool {
        !self.v.stretch.without.is_empty()
    }
    /// The lengths to choose from in the menu, and which one it has now.
    pub fn song_lengths(&self) -> (Vec<(&'static str, Option<Length>, String, bool)>, Option<&'static str>) {
        let duration = self.audio.duration_ms;
        let now = self.longer().map(|l| l.length);
        let near = |ms: u64| self.lengths().iter().map(|l| *l as u64).min_by_key(|l| l.abs_diff(ms)).unwrap_or(ms);
        let mut out = vec![(tr("As recorded"), None, format_ms(duration), now.is_none())];
        if let Found::Never(why) = self.v.stretch.found {
            return (out, Some(tr(why)));
        }
        let short = near(duration * 13 / 20);
        if short + 10_000 < duration && self.never(false).is_none() {
            out.push((tr("Shorter"), Some(Length::Ms(short)), near_ms(short), matches!(now, Some(Length::Ms(ms)) if ms < duration)))
        }
        for (label, minutes) in [(tr("5 minutes"), 5), (tr("10 minutes"), 10)] {
            let ms = near(minutes * 60_000);
            if ms > duration + 15_000 && ms.abs_diff(minutes * 60_000) < 20_000 {
                out.push((label, Some(Length::Ms(ms)), String::new(), now == Some(Length::Ms(ms))))
            }
        }
        // The one it was pulled to.
        if let Some(Length::Ms(ms)) = now.filter(|_| !out.iter().any(|l| l.3)) {
            out.push((tr("Your length"), now, near_ms(ms), true))
        }
        if self.never(true).is_none() {
            out.push((tr("Endless"), Some(Length::Endless), "∞".into(), now == Some(Length::Endless)))
        }
        (out, None)
    }
    /// Escape leaves the length as it was, however far the end is pulled.
    pub fn let_go_of_end(&mut self, ctx: &mut Context) -> bool {
        if self.v.stretch.pull.is_none() || !ctx.input.take_key(Key::Escape) {
            return false;
        }
        let by = self.v.stretch.pull.take().map_or(0., |p| p.by);
        self.v.stretch.back = Some((by, ctx.time));
        ctx.request_repaint();
        true
    }
    /// The next jumps, each of them once.
    pub fn next_leaps(&self) -> Vec<Leap> {
        let mut out: Vec<Leap> = Vec::new();
        for l in self.longer().map_or(&[][..], |l| l.to_come()) {
            if out.len() < ARCS && !out.contains(l) {
                out.push(*l)
            }
        }
        out
    }

    /// The end of the bar that can be pulled, at `end`, and the arcs over it. `line` is where its times are. Returns how much of the time behind it is to be seen meanwhile.
    pub fn stretch_bar(&mut self, ui: &mut Ui, line: Rect, end: f32) -> f32 {
        if !self.can_stretch() {
            return 1.;
        }
        let (skin, time, id) = (css::skin(), ui.ctx.time, ui.make_id("stretch"));
        let end = vec2(end, line.center().y);
        self.arcs(ui, id, line);
        let near = Rect { min: end - vec2(54., 15.), max: end + vec2(20., 15.) };
        let grip = Rect { min: end - vec2(5., 13.), max: end + vec2(13., 13.) };
        let r = ui.interact(id, grip, Sense::Drag);
        ui.focusable(id);
        if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Button, grip) {
            n.label(tr("Song length"));
        }
        ui.focus_ring(id, grip, 6.);
        let pointer = ui.ctx.input.pointer;
        if r.hovered || r.held {
            ui.ctx.cursor = rust_glass::context::Cursor::ResizeHorizontal
        }
        if r.hovered || r.focused {
            self.look_for_places(ui.ctx);
            tooltip(ui.ctx, id, grip, tr("Pull to make the song longer or shorter"))
        }
        let duration = self.audio.duration_ms as f64;
        let now = self.longer().map(|l| l.length);
        if let (true, Some(p)) = (r.pressed, pointer) {
            let from = scale(duration, self.lengths(), now);
            self.v.stretch.pull = Some(Pull { at: p.x, from, by: 0., moved: false });
            self.v.stretch.back = None
        }
        // Another window may have the pointer.
        let mine = r.held || r.released || r.clicked;
        let mut said = None;
        let room = ui.ctx.screen.right() - 14. - end.x;
        let reach = (room / (NO_END + 0.08)).clamp(48., REACH);
        if let Some(mut pull) = self.v.stretch.pull.take_if(|_| mine) {
            if let Some(p) = pointer {
                pull.by = p.x - pull.at;
                pull.moved |= pull.by.abs() > 3.
            }
            let to = pulled(duration, self.lengths(), pull.from, pull.by, reach);
            if r.held && !r.released {
                if pull.moved {
                    said = Some(to)
                }
                self.v.stretch.pull = Some(pull)
            } else if pull.moved {
                self.v.stretch.back = Some((pull.by, time));
                let wish = (pull.from + pull.by / if pull.by > 0. { reach } else { REACH }).abs() > 0.2;
                if let Some(why) = self.never(pull.by > 0.).filter(|_| wish && to.is_none() && now.is_none()) {
                    ui.ctx.toast(Some(Icon::Warning), why)
                } else if to != now {
                    self.set_song_length(ui.ctx, to)
                }
            } else {
                self.popup_from(ui.ctx, Menu::Length, Some(grip))
            }
            ui.ctx.request_repaint()
        } else if r.clicked {
            self.popup_from(ui.ctx, Menu::Length, Some(grip))
        }
        // What is dragged does not hear the keyboard by itself.
        if r.secondary_clicked || ui.ctx.shows_focus(id) && ui.ctx.input.take_key(Key::Enter) {
            self.popup_from(ui.ctx, Menu::Length, Some(grip))
        }
        // How far out the end is. It gets harder to pull the further it is.
        let soft = |by: f32| if by > reach { reach + (by - reach) * 0.12 } else { by.max(-line.width() * 0.6) }.min(room);
        let mut swing = 0.;
        let out = match (&self.v.stretch.pull, self.v.stretch.back) {
            (Some(p), _) if p.moved => {
                swing = 99.;
                soft(p.by)
            }
            (None, Some((by, at))) if !ui.ctx.theme.reduce_motion => {
                let (k, far) = springs_back(skin, (time - at) as f32);
                swing = soft(by).abs() * far;
                if far == 0. {
                    self.v.stretch.back = None
                }
                ui.ctx.request_repaint();
                soft(by) * k
            }
            _ => 0.,
        };
        let held = said.is_some();
        let close = held || r.hovered || r.focused || pointer.is_some_and(|p| near.contains(p)) && !ui.ctx.input.down;
        let cannot = self.v.stretch.pull.as_ref().filter(|p| p.by.abs() > 12. && now.is_none()).and_then(|p| self.never(p.by > 0.));
        let shows = ui.ctx.animate_bool(id.with("near"), close, Tuning::SNAP).clamp(0., 1.);
        draw_end(ui, id, end, line.height().min(5.), out, [shows, swing], skin);
        if let Some(to) = said {
            let text = match to {
                None => format_ms(self.audio.duration_ms),
                Some(Length::Ms(ms)) => near_ms(ms),
                Some(Length::Endless) => format!("∞  {}", tr("Endless")),
            };
            bubble(ui.ctx, id.with("said"), vec2(end.x + out, line.top() - 8.), cannot.unwrap_or(&text))
        } else if self.v.stretch.wanted.is_some() && !matches!(self.v.stretch.found, Found::Later) {
            bubble(ui.ctx, id.with("looks"), vec2(end.x, line.top() - 8.), tr("Looking for places that sound alike…"));
            ui.ctx.request_repaint_after(Duration::from_millis(100))
        }
        let hidden = smoothstep(2., 14., out);
        1. - hidden
    }

    /// Where the song will jump, over its bar. The next jump is the brightest.
    fn arcs(&mut self, ui: &mut Ui, id: Id, line: Rect) {
        let Some(longer) = self.longer().cloned() else { return };
        let (skin, time, duration) = (css::skin(), ui.ctx.time, self.audio.duration_ms.max(1) as f64);
        let next = longer.to_come().first().copied();
        let mut all: Vec<(Leap, bool)> = self.next_leaps().into_iter().map(|l| (l, true)).collect();
        for l in longer.plan[..longer.taken].iter().rev().take(ARCS) {
            if all.len() < ARCS && !all.iter().any(|(o, _)| o == l) {
                all.push((*l, false))
            }
        }
        let x = |ms: f64| line.left() + (ms / duration).clamp(0., 1.) as f32 * line.width();
        let ends = |l: &Leap| [x(l.from), x(l.to)];
        let pointer = ui.ctx.input.pointer.filter(|_| !ui.ctx.input.down || ui.ctx.is_active(id.with("arc")));
        let zone = Rect { min: line.min - vec2(4., 14.), max: vec2(line.right() + 4., line.top() - 1.) };
        let reaches = pointer.filter(|p| zone.contains(*p));
        // The arc under the pointer, or the nearest one.
        let chosen = reaches.and_then(|p| {
            let far = |l: &Leap| (0..=16).map(|n| (on_arc(line, ends(l), n as f32 / 16.) - p).length()).fold(f32::MAX, f32::min);
            // The buttons over the bar are near.
            all.iter().map(|(l, _)| (*l, far(l))).min_by(|a, b| a.1.total_cmp(&b.1)).filter(|l| l.1 < 5.)
        }).map(|l| l.0);
        // Music shows them only to a pointer that is there, and for a moment when something changes.
        let around = Rect { min: line.min - vec2(6., 30.), max: line.max + vec2(24., 22.) };
        let asked = skin != Skin::Apple || time < self.v.stretch.shown || ui.ctx.input.pointer.is_some_and(|p| around.contains(p));
        if skin == Skin::Apple && time < self.v.stretch.shown {
            ui.ctx.request_repaint_after(Duration::from_secs_f64((self.v.stretch.shown - time).max(0.01)))
        }
        let seen = ui.ctx.animate_bool(id.with("arcs"), asked, Tuning::new(0.5, 1.)).clamp(0., 1.);
        let mut pressed = None;
        if let (Some(leap), Some(p)) = (chosen, reaches) {
            let spot = Rect::from_center_size(p, Vec2::splat(6.));
            let r = ui.interact(id.with("arc"), spot, Sense::Click);
            if r.hovered {
                ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
                tooltip(ui.ctx, r.id, Rect::from_center_size(on_arc(line, ends(&leap), 0.5), Vec2::splat(8.)), &leap_name(&leap))
            }
            if r.clicked || r.secondary_clicked {
                pressed = Some(leap)
            }
        }
        let accent = accent_color();
        let white = always_white(ui.ctx);
        for (n, (leap, comes)) in all.iter().enumerate() {
            let key = id.with(("grown", self.v.stretch.plan, leap.from as i64, leap.to as i64));
            if ui.ctx.try_get::<Spring>(key).is_none() {
                ui.ctx.set(key, Spring::new(0.))
            }
            let pace = match skin {
                Skin::Glass => Tuning::new(0.55 + 0.05 * n as f32, 0.85),
                Skin::Spotify => Tuning::new(0.2, 1.),
                Skin::Apple => Tuning::new(0.6, 1.),
            };
            let grown = ui.ctx.animate_bool(key, true, pace).clamp(0., 1.);
            let lit = ui.ctx.animate_bool(key.with("lit"), chosen == Some(*leap), Tuning::SNAP).clamp(0., 1.);
            let strong = if !comes { 0.16 } else if next == Some(*leap) { 0.95 } else { 0.42 };
            let strong = lerp(strong, 1., lit) * seen;
            if strong * grown < 0.01 {
                continue;
            }
            let mut p = ui.painter();
            let ends = ends(leap);
            match skin {
                Skin::Glass => {
                    // A thread of glass: soft around it, and a fine light on top.
                    thread(&mut p, line, ends, grown, 3.2, white.fade(0.16 * strong));
                    thread(&mut p, line, ends, grown, lerp(1.1, 1.6, lit), white.lerp(accent, 0.25).fade(0.85 * strong))
                }
                Skin::Spotify => thread(&mut p, line, ends, grown, lerp(1.4, 2., lit), accent.fade(strong)),
                Skin::Apple => thread(&mut p, line, ends, grown, lerp(1.2, 1.7, lit), white.fade(0.8 * strong)),
            }
            for (at, big) in [(ends[0], 2.6), (ends[1], 3.6)] {
                let c = vec2(at, line.top() - 2.);
                if at == ends[0] || grown > 0.97 {
                    p.fill(Rect::from_center_size(c, Vec2::splat(big)), Corner::Capsule, if skin == Skin::Spotify { accent } else { white }.fade(strong))
                }
            }
        }
        // A light goes along the one that is played.
        if let Some((leap, at)) = self.v.stretch.run {
            let long = if skin == Skin::Spotify { 0.25 } else { 0.5 };
            let t = ((time - at) as f32 / long).max(0.);
            if t >= 1. || ui.ctx.theme.reduce_motion {
                self.v.stretch.run = None
            } else {
                let c = on_arc(line, ends(&leap), smoothstep(0., 1., t));
                let mut p = ui.painter();
                p.shadow(Rect::from_center_size(c, Vec2::splat(6.)), Corner::Capsule, 8., white.fade(0.5 * (1. - t)));
                p.fill(Rect::from_center_size(c, Vec2::splat(5.)), Corner::Capsule, white);
                drop(p);
                ui.ctx.request_repaint()
            }
        }
        if let Some(leap) = pressed {
            let top = on_arc(line, ends(&leap), 0.5);
            self.popup_from(ui.ctx, Menu::Leap(leap), Some(Rect::from_center_size(top, Vec2::splat(10.))))
        }
    }
}

pub fn leap_name(leap: &Leap) -> String {
    tf("Jump from {from} to {to}", &[("from", &format_ms(leap.from as u64)), ("to", &format_ms(leap.to as u64))])
}

/// An arc from its beginning, as far as it has `grown`.
fn thread(p: &mut Painter, line: Rect, ends: [f32; 2], grown: f32, wide: f32, color: Color) {
    let parts = ((ends[0] - ends[1]).abs() / 9.).clamp(8., 28.) as usize;
    let mut last = on_arc(line, ends, 0.);
    for n in 1..=parts {
        let t = (n as f32 / parts as f32).min(grown);
        let now = on_arc(line, ends, t);
        // The round ends of two parts would lie on each other, and shine through as dots.
        let short = (now - last).normalized() * (0.7 * wide).min((now - last).length() * 0.5);
        p.line(last, now - short, wide, color);
        last = now;
        if t >= grown {
            break;
        }
    }
}

/// The end of the bar where it is pulled `out` points away from its place. At rest it `shows` near the pointer, and
/// it fades with how far it still swings.
fn draw_end(ui: &mut Ui, id: Id, end: Vec2, wide: f32, out: f32, [shows, swing]: [f32; 2], skin: Skin) {
    let (end, y) = (end.x, end.y);
    let far = out.abs();
    let tip = end + out;
    let white = always_white(ui.ctx);
    // At rest only a small handle comes up under the pointer.
    if swing < 0.5 {
        if shows > 0.01 {
            let high = lerp(4., 13., shows);
            let c = if skin == Skin::Spotify { white } else { white.fade(0.9) };
            ui.painter().fill(Rect::from_center_size(vec2(end + 4.5, y), vec2(3., high)), Corner::Capsule, c.fade(shows))
        }
        return;
    }
    let whole = ui.opacity;
    ui.opacity = whole * smoothstep(0.5, 9., swing);
    let span = |a: f32, b: f32, high: f32| Rect { min: vec2(a.min(b), y - high * 0.5), max: vec2(a.max(b), y + high * 0.5) };
    match skin {
        Skin::Glass => {
            // Like honey: a drop at the pointer, and a neck that gets thinner the further it is pulled.
            let neck = lerp(wide + 3., 2.4, smoothstep(0., REACH, far));
            let drop = lerp(9., 17., smoothstep(0., 60., far));
            let shapes = vec![
                GlassShape::new(Rect::from_center_size(vec2(end - 4., y), vec2(14., wide + 5.)), Corner::Capsule),
                GlassShape::new(span(end - 4., tip, neck), Corner::Capsule),
                GlassShape::new(Rect::from_center_size(vec2(tip, y), vec2(drop * lerp(1.25, 1., smoothstep(0., 60., far)), drop)), Corner::Capsule),
            ];
            let mut g = Glass::group(shapes, Material { shadow: 0.2, ..ui.ctx.theme.regular }).presence(ui.opacity);
            g.fuse = 14.;
            ui.ctx.prepare_glass(id.with("honey"), &mut g, false);
            let mut p = ui.painter();
            p.glass(&g);
            p.fill(span(end - 2., tip, neck * 0.45), Corner::Capsule, white.fade(0.4));
            p.fill(Rect::from_center_size(vec2(tip, y), Vec2::splat(drop * 0.42)), Corner::Capsule, white.fade(0.85))
        }
        Skin::Spotify => {
            // One small block for every step, the last of them under the pointer.
            let mut p = ui.painter();
            let accent = accent_color();
            let steps = (far / 7.).floor() as usize;
            for n in 0..steps {
                let x = end + out.signum() * (n as f32 * 7. + 4.5);
                p.fill(Rect::from_center_size(vec2(x, y), vec2(5., wide.max(4.))), 1.5, accent)
            }
            p.fill(Rect::from_center_size(vec2(end + out.signum() * (steps as f32 * 7. + 3.), y), vec2(3., 14.)), 1.5, white)
        }
        Skin::Apple => {
            let mut p = ui.painter();
            if out > 0. {
                p.gradient(span(end - wide * 0.4, tip, wide * 1.2), Corner::Capsule, white.fade(0.12), white.fade(0.6), vec2(1., 0.))
            } else {
                p.fill(span(tip, end, wide * 0.5), Corner::Capsule, Color::black(0.35))
            }
            p.fill(Rect::from_center_size(vec2(tip, y), vec2(4., wide * 1.35 + 7.)), Corner::Capsule, white)
        }
    }
    ui.opacity = whole
}

/// A few words over a place that follow it at once, unlike a tooltip.
fn bubble(ctx: &mut Context, id: Id, at: Vec2, words: &str) {
    let l = ctx.text.layout(words, &TextStyle::new(13.).weight(Weight::Semibold));
    let size = l.size + vec2(20., 11.);
    let a = Rect::from_center_size(at - vec2(0., size.y * 0.5), size).clamp_inside(ctx.screen.shrink(6.));
    let fresh = ctx.try_get::<u64>(id).is_none_or(|f| f + 1 < ctx.frame);
    let frame = ctx.frame;
    ctx.set(id, frame);
    if fresh {
        ctx.set(id.with("shown"), Spring::new(0.))
    }
    let pace = match css::skin() {
        Skin::Glass => Tuning::new(0.32, 0.7),
        Skin::Spotify => Tuning::new(0.1, 1.),
        Skin::Apple => Tuning::new(0.35, 1.),
    };
    let t = ctx.animate_bool(id.with("shown"), true, pace).clamp(0., 1.2);
    let layer = ctx.layer(id, Order::Toast);
    let mut ui = Ui::new(ctx, layer, id, a);
    ui.opacity = t.min(1.);
    let a = a.scale_from_center(0.8 + 0.2 * t, 0.8 + 0.2 * t);
    if css::spotify() {
        let mut p = ui.painter();
        p.shadow(a, 5., 14., Color::black(0.5));
        p.fill(a, 5., Color::gray(0.18))
    } else {
        let mut g = Glass::new(a, Corner::Capsule, Material { ..ui.ctx.theme.regular }).presence(t.min(1.));
        ui.ctx.prepare_glass(id.with("glass"), &mut g, false);
        ui.painter().glass(&g)
    }
    ui.painter().text_centered(a, &l, WHITE, 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pull_says_how_long_the_song_gets() {
        let duration = 200_000.;
        let lengths: Vec<u32> = (60..=300).map(|n| n * 2000).collect();
        let to = |from: f32, by: f32| pulled(duration, &lengths, from, by, REACH);
        assert_eq!((to(0., 0.), to(0., 3.)), (None, None), "a small pull is none");
        let ms = |l: Option<Length>| match l {
            Some(Length::Ms(ms)) => ms,
            l => panic!("{l:?}"),
        };
        let steps: Vec<u64> = (1..=15).map(|n| ms(to(0., n as f32 * 10.))).collect();
        assert!(steps.is_sorted() && steps[0] > 200_000 && steps[14] == 600_000, "{steps:?}");
        assert!(steps.iter().all(|l| lengths.contains(&(*l as u32))));
        assert_eq!(to(0., REACH * 1.2), Some(Length::Endless));
        assert_eq!(ms(to(0., -REACH)), 120_000);
        assert_eq!(ms(to(0., -REACH * 3.)), 120_000, "never shorter than that");
        // From any length it goes on where it is, and all the way back.
        for l in [Some(Length::Ms(300_000)), Some(Length::Ms(150_000)), Some(Length::Endless), None] {
            let at = scale(duration, &lengths, l);
            match (l, to(at, 0.)) {
                (Some(Length::Ms(a)), Some(Length::Ms(b))) => assert!(a.abs_diff(b) <= 2000, "{a} {b}"),
                (a, b) => assert_eq!(a, b),
            }
            assert_eq!(to(at, -at * REACH), None);
        }
        // A song that is as long as it can get can only be without an end.
        assert_eq!(pulled(620_000., &[400_000, 620_000], 0., 60., REACH), Some(Length::Endless));
        assert!(matches!(pulled(620_000., &[400_000, 620_000], 0., -REACH, REACH), Some(Length::Ms(400_000))));
        // One that can only get shorter does not get longer, and the other way round.
        assert_eq!((pulled(duration, &[120_000, 150_000], 0., 80., REACH), pulled(duration, &[250_000], 0., -80., REACH)), (None, None));
        assert_eq!(pulled(duration, &[120_000, 150_000], 0., REACH * 2., REACH), None);
        // Before anything is known it goes in steps of two seconds.
        assert_eq!(ms(pulled(duration, &[], 0., 60., REACH)) % 2000, 0);
        // With little room to the right a shorter way does it, and the other way stays as it is.
        assert_eq!(pulled(duration, &lengths, 0., 30., 60.), pulled(duration, &lengths, 0., 75., REACH));
        assert_eq!(pulled(duration, &lengths, 0., -30., 60.), pulled(duration, &lengths, 0., -30., REACH));
    }
    #[test]
    fn the_end_comes_back_to_its_place() {
        for skin in [Skin::Glass, Skin::Spotify, Skin::Apple] {
            assert_eq!((springs_back(skin, 0.), springs_back(skin, 1.)), ((1., 1.), (0., 0.)));
            assert!((0..100).map(|n| springs_back(skin, n as f32 * 0.01)).all(|(at, far)| at.abs() <= far && far <= 1.));
        }
        // An arc begins and ends on the bar, and its middle is above it.
        let line = rect(100., 50., 300., 4.);
        let [a, b, c] = [0., 0.5, 1.].map(|t| on_arc(line, [350., 150.], t));
        assert_eq!((a.x, c.x, a.y, c.y), (350., 150., 48., 48.));
        assert!(b.x == 250. && b.y < 42. && b.y > 38.);
    }
}
