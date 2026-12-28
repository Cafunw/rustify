//! What the line of the time tells about the parts of a song. Where it is thin nobody hears it: before the start and
//! after the end that the listener has set, outside of what repeats, and in silence that is skipped. What is often
//! jumped over is thinner too, and it glows where somebody often comes back to. It is drawn on its own, so that the
//! plain line and the wave of the song can both have it.
use super::*;
use crate::worn::{Traces, PLACES};
use rust_glass::geometry::lerp;
use rust_glass::widgets::popup::tooltip;

/// How high the line is where the song is not heard.
const THIN: f32 = 0.34;

/// A place somebody often comes back to.
struct Spot {
    at: f32,
    strong: f32,
    count: u32,
    /// How much of it is there. It comes and goes slowly.
    now: f32,
}
#[derive(Default)]
pub struct Groove {
    /// What is heard, as parts of the song, on its way to where that has moved.
    part: [f32; 2],
    skips: Vec<[f32; 2]>,
    /// That part plays over and over.
    round: f32,
    /// How much of all this there is.
    shown: f32,
    /// How high the traces of the song make it, for each part of it as it is and as it will be. Nothing where it has none.
    worn: Vec<[f32; 2]>,
    worn_shown: f32,
    spots: Vec<Spot>,
    /// Which traces these are.
    pub traces_at: u64,
}
impl Groove {
    /// How much of the plain line is to be left out, as this is there.
    pub fn shown(&self) -> f32 {
        self.shown.max(self.worn_shown)
    }
    /// How high the song is at this part of it, of all that it can be.
    pub fn high(&self, v: f32) -> f32 {
        let heard = (self.part[0]..=self.part[1]).contains(&v) && !self.skips.iter().any(|s| (s[0]..s[1]).contains(&v));
        let worn = self.worn.get(((v * PLACES as f32) as usize).min(PLACES - 1)).map_or(1., |w| w[0]);
        if heard || self.shown < 0.01 { worn } else { lerp(1., THIN, self.shown).min(worn) }
    }
    /// Turns into other traces, if there are `new` ones.
    pub fn wear(&mut self, ctx: &mut Context, new: Option<Option<Traces>>) {
        if let Some(new) = new {
            let Traces { high, spots } = new.unwrap_or_default();
            if self.worn.is_empty() && !high.is_empty() {
                self.worn = vec![[1.; 2]; PLACES]
            }
            for (n, w) in self.worn.iter_mut().enumerate() {
                w[1] = high.get(n).copied().unwrap_or(1.)
            }
            self.spots.iter_mut().for_each(|s| s.strong = 0.);
            for (at, strong, count) in spots {
                match self.spots.iter_mut().find(|s| (s.at - at).abs() < 0.015) {
                    Some(s) => (s.at, s.strong, s.count) = (at, strong, count),
                    None => self.spots.push(Spot { at, strong, count, now: 0. }),
                }
            }
        }
        let step = if ctx.theme.reduce_motion { 1. } else { 1. - (-ctx.dt * if css::spotify() { 14. } else { 6. }).exp() };
        let mut moves = false;
        let mut go = |now: &mut f32, to: f32| {
            let left = to - *now;
            if left.abs() < 0.004 {
                *now = to
            } else {
                *now += left * step;
                moves = true
            }
        };
        self.worn.iter_mut().for_each(|[now, to]| go(now, *to));
        self.spots.iter_mut().for_each(|s| go(&mut s.now, s.strong));
        self.spots.retain(|s| s.now > 0. || s.strong > 0.);
        self.worn_shown = ctx.animate_bool(Id::new("groove-worn"), self.worn.iter().any(|w| w[1] < 1.) || self.spots.iter().any(|s| s.strong > 0.), Tuning::SMOOTH).clamp(0., 1.);
        if !moves && self.worn_shown < 0.01 {
            self.worn.clear()
        }
        if moves {
            ctx.request_repaint()
        }
    }
    /// How much of that light a bar of the wave has at this part of the song.
    pub fn light(&self, v: f32) -> f32 {
        self.spots.iter().map(|s| s.now * (-((v - s.at) / 0.009).powi(2)).exp()).sum::<f32>().min(1.)
    }
    /// The light at places somebody often comes back to. `near` says how much the pointer is on the line `a`, `value`
    /// where the song is, and `wave` how much of the line is a wave, whose bars have a part of the light.
    pub fn glow(&self, ui: &mut Ui, a: Rect, inset: f32, value: f32, near: f32, wave: f32) {
        let (from, to, mid) = (a.left() + inset, a.right() - inset, a.center().y);
        let accent = accent_color();
        let mut p = ui.painter();
        for s in &self.spots {
            let x = lerp(from, to, s.at);
            match css::skin() {
                // It lies deeper in the glass, and catches the light of the thumb that passes over it.
                Skin::Glass => {
                    let light = (-((x - lerp(from, to, value)) / 22.).powi(2)).exp().max(0.6 * near);
                    let soft = Rect::from_center_size(vec2(x, mid), vec2(14., a.height() + 3.));
                    p.shadow(soft, Corner::Capsule, 7., accent.lerp(WHITE, 0.35).fade(s.now * (0.42 + 0.45 * light)));
                    p.fill(Rect::from_center_size(vec2(x, mid), vec2(9., a.height() * 0.5)), Corner::Capsule, WHITE.fade(s.now * (0.35 + 0.4 * light) * (1. - wave)))
                }
                // A second tone, which grows out of the line under the pointer.
                Skin::Spotify => {
                    let tall = a.height() + 11. * near * s.now;
                    p.fill(Rect::from_center_size(vec2(x, mid), vec2(9., tall)), 1., accent.lerp(WHITE, 0.55).fade(s.now * (0.4 + 0.2 * near) * (1. - wave)))
                }
                // Only a haze above the line, while that is under the pointer.
                Skin::Apple => {
                    let haze = Rect::from_center_size(vec2(x, a.top() - 2.), vec2(26., 7.));
                    p.shadow(haze, Corner::Capsule, 9., WHITE.fade(s.now * near * 0.6))
                }
            }
        }
    }
    /// Says how often somebody came back to the place under the pointer.
    pub fn tell(&self, ui: &mut Ui, id: Id, a: Rect, inset: f32) {
        let Some(p) = ui.ctx.input.pointer else { return };
        let place = |s: &Spot| lerp(a.left() + inset, a.right() - inset, s.at);
        let far = |s: &Spot| (place(s) - p.x).abs();
        let Some(s) = self.spots.iter().filter(|s| s.strong > 0. && far(s) < 9.).min_by(|a, b| far(a).total_cmp(&far(b))) else { return };
        let words = i18n::tn("You came back here {count} time", "You came back here {count} times", s.count as u64);
        let at = Rect::from_center_size(vec2(place(s), a.center().y), vec2(18., a.height() + 12.));
        tooltip(ui.ctx, id.with("came-back"), at, &words)
    }
    /// Draws the line in `a` with `value` of it in the first of the `colors` and the rest in the other one. The song
    /// begins and ends as far as `inset` inside of it.
    pub fn line(&self, ui: &mut Ui, a: Rect, inset: f32, value: f32, [past, rest]: [Color; 2]) {
        let shown = self.shown();
        if shown < 0.01 {
            return;
        }
        let (from, to) = (a.left() + inset, a.right() - inset);
        let high = |x: f32| self.high(((x - from) / (to - from).max(1.)).clamp(0., 1.)) * a.height();
        let mut runs: Vec<(f32, f32, f32)> = Vec::new();
        for n in 0..a.width().ceil() as usize {
            let x = a.left() + n as f32;
            let (end, h) = ((x + 1.).min(a.right()), high(x + 0.5));
            match runs.last_mut() {
                Some(run) if (run.2 - h).abs() < 0.05 => run.1 = end,
                _ => runs.push((x, end, h)),
            }
        }
        let (clip, edge) = (ui.clip, lerp(from, to, value.clamp(0., 1.)));
        for (color, from, to) in [(past, a.left(), edge), (rest, edge, a.right())] {
            ui.clip = clip.intersect(rect(from, a.top() - 2., (to - from).max(0.), a.height() + 4.));
            let mut p = ui.painter();
            for (x, end, h) in &runs {
                p.fill(rect(*x, a.center().y - h * 0.5, end - x, *h), Corner::Circular(h * 0.5), color.fade(shown))
            }
        }
        ui.clip = clip
    }
    /// Marks the ends of what is heard, `tall` points high.
    pub fn ends(&self, ui: &mut Ui, a: Rect, inset: f32, tall: f32) {
        if self.shown < 0.01 {
            return;
        }
        let color = Color::white(0.72).lerp(accent_color(), self.round);
        for v in self.part {
            let there = (v.min(1. - v) * 200.).clamp(0., 1.);
            let x = lerp(a.left() + inset, a.right() - inset, v);
            ui.painter().fill(Rect::from_center_size(vec2(x, a.center().y), vec2(2., tall)), Corner::Circular(1.), color.fade(self.shown * there))
        }
    }
}

impl Desk {
    pub fn quiet_setting(&mut self, ui: &mut Ui) {
        use rustify_player::SkipQuiet::{self, *};
        let names = [tr("Off"), tr("At the start"), tr("Everywhere")];
        let Some(b) = self.setting_of(ui, tr("Skip silence"), &names) else { return };
        let all: [SkipQuiet; 3] = [Off, Start, Everywhere];
        let mut at = all.iter().position(|s| *s == self.extra.skip_quiet).unwrap_or(0);
        if ui.in_rect("skip-silence", b, |ui| ui.add(Segmented::new(&mut at, &names).width(b.width()))).changed() {
            self.extra.skip_quiet = all[at];
            self.save();
            self.player.send(PlayerCommand::SkipQuiet(all[at]))
        }
        if self.v.settings_query.trim().is_empty() {
            let s = tr("Leaves out long silence, also the minutes before a hidden song. Albums played in their order keep their pauses.");
            ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    }
    /// Looks at what is heard of the song that plays.
    pub fn groove_tick(&mut self, ctx: &mut Context) {
        let a = self.audio.clone();
        let here = self.remote_target().is_none();
        let length = a.duration_ms.max(1) as f32;
        let part = |(from, to): (u64, u64)| [(from as f32 / length).clamp(0., 1.), (to as f32 / length).clamp(0., 1.)];
        let round = a.ab_repeat.bounds().map(part);
        // Another device plays all of it.
        let song = a.now_playing.as_ref().filter(|t| here && t.narration.is_none());
        let own = song.map(|t| self.extra.marks.part(&t.uri, a.duration_ms)).map(part).filter(|p| *p != [0., 1.]);
        let tuning = match css::skin() {
            Skin::Glass => Tuning::new(0.45, 0.75),
            Skin::Spotify => motion::SWIFT,
            Skin::Apple => Tuning::SMOOTH,
        };
        let [from, to] = round.or(own).unwrap_or([0., 1.]);
        let id = Id::new("groove");
        let g = &mut self.v.wave.groove;
        // While a line is pulled the bar goes with it.
        let tuning = if self.v.part.held() { Tuning::new(0.05, 1.) } else { tuning };
        g.part = [ctx.animate(id.with("from"), from, tuning).clamp(0., 1.), ctx.animate(id.with("to"), to, tuning).clamp(0., 1.)];
        g.round = ctx.animate_bool(id.with("round"), round.is_some(), motion::SWIFT).clamp(0., 1.);
        let skips = song.is_some_and(|_| !a.skips.is_empty());
        if skips {
            g.skips.clear();
            g.skips.extend(a.skips.iter().map(|s| part((s.0 as u64, s.1 as u64))))
        }
        let any = round.is_some() || own.is_some() || skips;
        g.shown = ctx.animate_bool(id, any, Tuning::SMOOTH).clamp(0., 1.);
        if !any && g.shown < 0.01 {
            g.skips.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_heard_is_thin() {
        let mut g = Groove { part: [0.2, 0.8], skips: vec![[0.5, 0.6]], shown: 1., ..Default::default() };
        assert!([0., 0.1, 0.55, 0.9].iter().all(|v| (g.high(*v) - THIN).abs() < 1e-3));
        assert_eq!([0.2, 0.3, 0.7, 0.8].map(|v| g.high(v)), [1.; 4]);
        g.shown = 0.;
        assert_eq!(g.high(0.1), 1., "it comes slowly");
        g.worn = vec![[0.5, 0.72]; PLACES];
        assert_eq!([0., 0.1, 1.].map(|v| g.high(v)), [0.5; 3]);
    }
}
