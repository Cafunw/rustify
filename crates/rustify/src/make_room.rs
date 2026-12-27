//! What is seen while the music makes room for another program: a line that names it in the place of the artists, and a
//! player that stands back. A click on the line keeps the music loud next to that program from then on.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rustify_player::{Others, Program, Room};

/// What "Undo" does on the message about a program next to which the music stays loud.
pub const UNDO: u64 = u64::MAX - 8;

/// Goes to 1 while `on` and back to 0: in one straight move in the Spotify version, and slowly in Music, as the light in
/// a cinema does.
fn stands_back(ctx: &mut Context, id: Id, on: bool) -> f32 {
    match css::skin() {
        Skin::Glass => ctx.animate_bool(id, on, Tuning::new(0.62, if on { 0.86 } else { 0.7 })),
        Skin::Spotify => straight(ctx, id, on as u8 as f32, 0.3),
        Skin::Apple => ctx.animate_bool(id, on, Tuning::new(1.1, 1.)).clamp(0., 1.),
    }
}
/// Goes to `to` at an even pace that takes `secs` for the whole way.
pub fn straight(ctx: &mut Context, id: Id, to: f32, secs: f32) -> f32 {
    let was: f32 = ctx.try_get(id).unwrap_or(0.);
    let step = if ctx.theme.reduce_motion { 1. } else { ctx.dt / secs };
    let now = was + (to - was).clamp(-step, step);
    if now != to {
        ctx.request_repaint()
    }
    ctx.set(id, now);
    now
}
fn words(room: &Room) -> String {
    tf("Making room for {name}", &[("name", &room.program.name)])
}
/// What the sign before the words takes in a line of this size.
fn sign_room(size: f32) -> f32 {
    (size * 1.4).round()
}

/// What the player is told about it.
pub fn command(extra: &Extras) -> PlayerCommand {
    PlayerCommand::MakeRoom { on: extra.make_room && Others::KNOWN, loud: extra.loud_for.keys().cloned().collect() }
}

impl Desk {
    /// The program that the music here makes room for.
    pub fn room(&self) -> Option<Arc<Room>> {
        self.local.room.clone().filter(|_| self.remote_target().is_none())
    }
    /// How far the player stands back. Each place that shows it has a name of its own.
    pub fn moved_back(&self, ctx: &mut Context, place: &str) -> f32 {
        stands_back(ctx, Id::new(("stands-back", place)), self.room().is_some())
    }
    /// Stays paused, also when the other program is quiet again.
    pub fn stay_paused(&self) {
        if self.room().is_some_and(|r| r.paused) {
            self.player.send(PlayerCommand::SetPaused(true))
        }
    }
    /// The width of the lines about the song when one of them has to name the program as well.
    pub fn with_room(&self, ui: &mut Ui, w: f32, size: f32) -> f32 {
        let room = self.room();
        let id = ui.make_id("room-wide");
        let t = stands_back(ui.ctx, id, room.is_some()).clamp(0., 1.);
        let named = room.map(|r| ui.ctx.measure(&words(&r), size, Weight::Medium).x + sign_room(size) + 1.);
        let most: f32 = named.unwrap_or_else(|| ui.ctx.get(id.with("w")));
        ui.ctx.set(id.with("w"), most);
        lerp(w, w.max(most), t)
    }
    /// Names the program in the place `a` of the artists. Returns how much of that it needs, from 0 to 1.
    pub fn room_line(&mut self, ui: &mut Ui, a: Rect, size: f32) -> f32 {
        let room = self.room();
        let id = ui.make_id("room-line");
        let t = stands_back(ui.ctx, id, room.is_some()).clamp(0., 1.);
        if room.is_some() {
            ui.ctx.set(id.with("last"), room.clone())
        }
        let last: Option<Arc<Room>> = ui.ctx.get(id.with("last"));
        let Some(last) = last.filter(|_| t > 0.005) else { return 0. };
        let (gone, seen) = (smoothstep(0., 0.55, t), smoothstep(0.4, 1., t));
        let s = words(&last);
        let (sign, high) = (sign_room(size), size * 1.5);
        // Where it does not fit, who it is says more than the beginning of the sentence.
        let full = ui.ctx.measure(&s, size, Weight::Medium).x + sign + 1.;
        let shown = if full > a.width() { &last.program.name } else { &s };
        let w = (ui.ctx.measure(shown, size, Weight::Medium).x + sign + 1.).min(a.width());
        let comes = match css::skin() {
            Skin::Glass => 6. * (1. - t),
            Skin::Spotify => high * (1. - t),
            Skin::Apple => 0.,
        };
        let b = rect(a.left(), a.center().y - high * 0.5, w, high);
        let (opacity, clip, enabled) = (ui.opacity, ui.clip, ui.enabled);
        let tip = tf("Keep the music loud for {name}", &[("name", &last.program.name)]);
        ui.enabled &= room.is_some();
        let (r, h) = hit(ui, "room", b, &format!("{s}. {tip}"));
        ui.opacity = opacity * seen;
        ui.clip = clip.intersect(b);
        let c = WHITE.lerp(accent_color(), h);
        let i = if last.paused { Icon::Pause } else { Icon::VolumeLow };
        ui.painter().icon(vec2(b.left() + size * 0.55, b.center().y + comes), size * 1.15, i, accent_color());
        text(ui, sub(b, sign, comes, w - sign, high), shown, size, Weight::Medium, c);
        (ui.opacity, ui.clip, ui.enabled) = (opacity, clip, enabled);
        if r.hovered && room.is_some() {
            tooltip(ui.ctx, r.id, b, &tip)
        }
        if r.clicked() {
            self.keep_loud(ui.ctx, last.program.clone())
        }
        gone
    }
    /// The name of the program below the slider for the volume, which it has pushed down.
    pub fn room_name(&self, ui: &mut Ui, a: Rect) -> bool {
        let room = self.room();
        let id = ui.make_id("room-name");
        let t = stands_back(ui.ctx, id, room.is_some());
        if let Some(room) = &room {
            ui.ctx.set(id.with("last"), room.program.name.clone())
        }
        if t > 0.005 {
            let name: String = ui.ctx.get(id.with("last"));
            let l = clamp(ui, &name, 10.5, Weight::Medium, a.width(), 1);
            let at = vec2(a.center().x - l.size.x * 0.5, a.top() + 6. * (1. - t));
            ui.painter().text(vec2(at.x.round(), at.y.round()), &l, muted_color().fade(t))
        }
        room.is_some()
    }
    /// The volume as a slider shows it: what is heard, and what was chosen once somebody is about to change it.
    pub fn heard_volume(&self, ui: &mut Ui, a: Rect, slider: Option<Id>, v: f32) -> f32 {
        let id = ui.make_id("heard-volume");
        let gain = self.room().map_or(1., |r| r.gain);
        let touched = self.over(ui, a);
        let t = stands_back(ui.ctx, id, gain < 1. && !touched);
        if gain < 1. {
            ui.ctx.set(id.with("gain"), gain)
        }
        if t.abs() < 0.001 || slider.is_some_and(|id| ui.ctx.shows_focus(id)) {
            return v;
        }
        let least: f32 = ui.ctx.get(id.with("gain"));
        (v * lerp(1., least, t)).clamp(0., 1.)
    }
    /// A cover in Music, darker while the music makes room.
    pub fn dim_cover(&self, ui: &mut Ui, a: Rect) {
        let id = ui.make_id("dim-cover");
        let t = stands_back(ui.ctx, id, css::apple() && self.room().is_some());
        if t > 0.002 {
            on_color(ui, |ui| ui.painter().fill(a, cover_radius(a.width()), Color::black(0.5 * t)))
        }
    }

    fn tell_room(&mut self) {
        self.player.send(command(&self.extra));
        self.save()
    }
    pub fn keep_loud(&mut self, ctx: &mut Context, program: Program) {
        let text = tf("The music stays loud for {name}", &[("name", &program.name)]);
        self.v.kept_loud = Some(program.key.clone());
        self.extra.loud_for.insert(program.key, program.name);
        self.tell_room();
        ctx.toast_action(Some(Icon::Volume), text, tr("Undo"), UNDO)
    }
    /// Makes room for the program again that was picked last.
    pub fn room_again(&mut self) {
        if let Some(key) = self.v.kept_loud.take() {
            self.extra.loud_for.remove(&key);
            self.tell_room()
        }
    }
    /// Whether the music makes room, among the settings, and the programs for which it does not.
    pub fn room_setting(&mut self, ui: &mut Ui) {
        if !Others::KNOWN {
            return;
        }
        if self.setting_switch(ui, tr("Make room for other programs"), self.extra.make_room) {
            self.extra.make_room ^= true;
            self.tell_room()
        }
        if !self.v.settings_query.trim().is_empty() {
            return;
        }
        library::setting_note(ui, tr("The music gets quieter while a call or a video is heard, and waits if that goes on for longer."), false);
        if !self.extra.make_room || self.extra.loud_for.is_empty() {
            return;
        }
        ui.space(2.);
        library::setting_note(ui, tr("It stays loud for these:"), false);
        let names: Vec<(String, String)> = self.extra.loud_for.iter().map(|(k, n)| (k.clone(), n.clone())).collect();
        let w = ui.available_width();
        let widths: Vec<f32> = names.iter().map(|(_, n)| (ui.ctx.measure(n, 13., Weight::Semibold).x + 48.).min(w)).collect();
        let places = flow(&widths, 8., w);
        let lines = places.last().map_or(0, |p| p.1 + 1);
        let a = row(ui, lines as f32 * 40. - 8.);
        for (((key, name), wide), (x, line)) in names.iter().zip(&widths).zip(places) {
            let b = sub(a, x, line as f32 * 40., *wide, 32.);
            let gone = button(ui, ("loud-for", key), b, name, Some(Icon::Close), 13., Tone::Main, false);
            let id = ui.make_id(("loud-for", key));
            ui.ctx.access_label(id, &tf("Make room for {name} again", &[("name", name)]));
            if gone {
                self.extra.loud_for.remove(key);
                self.tell_room()
            }
        }
        ui.space(4.)
    }
}
