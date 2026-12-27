//! What the line of the time tells about the parts of a song. Where it is thin nobody hears it: before the start and
//! after the end that the listener has set, outside of what repeats, and in silence that is skipped. It is drawn on
//! its own, so that the plain line and the wave of the song can both have it.
use super::*;
use rust_glass::geometry::lerp;

/// How high the line is where the song is not heard.
const THIN: f32 = 0.34;

#[derive(Default)]
pub struct Groove {
    /// What is heard, as parts of the song, on its way to where that has moved.
    part: [f32; 2],
    skips: Vec<[f32; 2]>,
    /// That part plays over and over.
    round: f32,
    /// How much of all this there is.
    shown: f32,
}
impl Groove {
    /// How much of the plain line is to be left out, as this is there.
    pub fn shown(&self) -> f32 {
        self.shown
    }
    /// How high the song is at this part of it, of all that it can be.
    pub fn high(&self, v: f32) -> f32 {
        let heard = (self.part[0]..=self.part[1]).contains(&v) && !self.skips.iter().any(|s| (s[0]..s[1]).contains(&v));
        if heard { 1. } else { lerp(1., THIN, self.shown) }
    }
    /// Draws the line in `a` with `value` of it in the first of the `colors` and the rest in the other one. The song
    /// begins and ends as far as `inset` inside of it.
    pub fn line(&self, ui: &mut Ui, a: Rect, inset: f32, value: f32, [past, rest]: [Color; 2]) {
        if self.shown < 0.01 {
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
                p.fill(rect(*x, a.center().y - h * 0.5, end - x, *h), Corner::Circular(h * 0.5), color.fade(self.shown))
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
            Skin::Spotify => Tuning::SNAP,
            Skin::Apple => Tuning::SMOOTH,
        };
        let [from, to] = round.or(own).unwrap_or([0., 1.]);
        let id = Id::new("groove");
        let g = &mut self.v.wave.groove;
        // While a line is pulled the bar goes with it.
        let tuning = if self.v.part.held() { Tuning::new(0.05, 1.) } else { tuning };
        g.part = [ctx.animate(id.with("from"), from, tuning).clamp(0., 1.), ctx.animate(id.with("to"), to, tuning).clamp(0., 1.)];
        g.round = ctx.animate_bool(id.with("round"), round.is_some(), Tuning::SNAP).clamp(0., 1.);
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
        let g = Groove { part: [0.2, 0.8], skips: vec![[0.5, 0.6]], round: 0., shown: 1. };
        assert!([0., 0.1, 0.55, 0.9].iter().all(|v| (g.high(*v) - THIN).abs() < 1e-3));
        assert_eq!([0.2, 0.3, 0.7, 0.8].map(|v| g.high(v)), [1.; 4]);
        assert_eq!(Groove { shown: 0., ..g }.high(0.1), 1., "it comes slowly");
    }
}
