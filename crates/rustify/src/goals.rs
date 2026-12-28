//! What the listener wants to reach in a year: hours, songs, artists and albums, next to what is there already.
use super::*;
use stats::arrives;
use tally::Sum;

/// Hours, songs, artists and albums. 0 is for none.
pub type Goals = [u32; 4];
const MOST: u32 = 20_000;

fn names() -> [&'static str; 4] {
    [tr("Hours"), tr("Songs"), tr("Artists"), tr("Albums")]
}
fn reached(s: &Sum) -> [u64; 4] {
    [s.ms / 3_600_000, s.songs as u64, s.artists as u64, s.albums as u64]
}
/// How far apart the goals around `n` are.
fn step(n: u32, up: bool) -> u32 {
    match if up { n } else { n.saturating_sub(1) } {
        0..100 => 10,
        100..1000 => 50,
        1000..5000 => 100,
        _ => 500,
    }
}
/// The goal after `n`. The first one is about where the year leads by itself, `part` of which has passed.
fn next(n: u32, up: bool, now: u64, part: f64) -> u32 {
    match (n, up) {
        (0, false) => 0,
        (0, true) => {
            let ends = (now as f64 / part.max(0.02)).min(MOST as f64) as u32;
            let by = step(ends, true);
            (ends.div_ceil(by) * by).clamp(10, MOST)
        }
        (n, true) => (n + step(n, true)).min(MOST),
        (n, false) => n.saturating_sub(step(n, false)),
    }
}
/// How much of the year `today` is in has passed when that day is over.
fn passed(today: i64) -> f64 {
    let year = civil_from_days(today).0;
    let (from, to) = tally::Span { year, month: None }.days();
    (today - from + 1) as f64 / (to - from + 1) as f64
}
/// What is written below a goal.
fn stands(now: u64, goal: u32, part: f64) -> (String, bool) {
    let due = (goal as f64 * part).floor() as u64;
    if now >= goal as u64 {
        (tr("Reached").into(), true)
    } else if now >= due {
        (tr("On track").into(), false)
    } else {
        (tf("{count} behind", &[("count", &i18n::format_count(due - now))]), false)
    }
}

/// The window in which they are set, for somebody who has reached so much this year.
pub struct Open {
    year: i64,
    now: [u64; 4],
    part: f64,
}
impl Open {
    pub fn head(&self) -> (String, String, f32) {
        (tf("Goals for {year}", &[("year", &self.year.to_string())]), tr("Choose what you want to reach this year.").into(), 368.)
    }
}

impl Desk {
    pub fn has_goals(&self) -> bool {
        self.extra.goals.iter().any(|g| *g > 0)
    }
    pub fn open_goals(&mut self, ctx: &mut Context, s: &Sum, today: i64) {
        let o = Open { year: civil_from_days(today).0, now: reached(s), part: passed(today) };
        self.open_sheet(ctx, sheet::What::Goals(o))
    }
    /// A line for each, with less, how much, and more.
    pub fn goals_sheet(&mut self, ui: &mut Ui, o: &Open) {
        const TALL: f32 = 62.;
        for (n, name) in names().into_iter().enumerate() {
            let a = row(ui, TALL);
            if n > 0 {
                ui.painter().fill(sub(a, 0., 0., a.width(), 1.), 0., Color::white(0.08))
            }
            let goal = self.extra.goals[n];
            let far = tf("So far {count}", &[("count", &i18n::format_count(o.now[n]))]);
            sheet::words(ui, a, 0., 190., name, &far, text_color());
            let b = sub(a, a.width() - 178., 13., 178., 36.);
            let mut turn = None;
            for (key, x, i, label, up) in [("less", 0., Icon::Minus, tr("Lower goal"), false), ("more", 142., Icon::Plus, tr("Higher goal"), true)] {
                let enabled = ui.enabled;
                ui.enabled &= if up { goal < MOST } else { goal > 0 };
                let opacity = ui.opacity;
                ui.opacity *= if ui.enabled || !enabled { 1. } else { 0.3 };
                // Four pairs of the same buttons say what they are for.
                if icon(ui, (key, n), sub(b, x, 0., 36., 36.), i, &format!("{label}: {name}"), false) {
                    turn = Some(up)
                }
                (ui.enabled, ui.opacity) = (enabled, opacity)
            }
            if let Some(up) = turn {
                self.extra.goals[n] = next(goal, up, o.now[n], o.part);
                self.save()
            }
            let goal = self.extra.goals[n];
            // The number runs to the next one, and nothing takes its place slowly.
            let id = ui.make_id(("goal", n));
            let shown = ui.ctx.animate(id, goal as f32, Tuning::new(0.3, 1.)).round().max(0.) as u64;
            let there = ui.ctx.animate_bool(id.with("there"), goal > 0, motion::SWIFT).clamp(0., 1.);
            let c = sub(b, 36., 0., 106., 36.);
            if there > 0.01 {
                center(ui, c, &i18n::format_count(shown), 17., Weight::Bold, text_color().fade(there))
            }
            if there < 0.99 {
                center_snug(ui, c, tr("No goal"), 14., Weight::Medium, muted_color().fade(1. - there))
            }
        }
    }
    /// How far the listener is on the way to each goal.
    pub fn goals_card(&mut self, ui: &mut Ui, s: &Sum, today: i64) {
        const CELL: f32 = 74.;
        let at = self.v.stats.at;
        let set: Vec<(usize, u32)> = self.extra.goals.into_iter().enumerate().filter(|g| g.1 > 0).collect();
        let w = ui.available_width();
        // All that are set have the same width, and as many stand next to each other as have room.
        let cols = (((w - 40. + 28.) / (150. + 28.)) as usize).clamp(1, set.len().max(1));
        let cols = if set.len() == 4 && cols == 3 { 2 } else { cols };
        let lines = set.len().div_ceil(cols);
        let a = row(ui, 62. + lines as f32 * CELL + 4.);
        stats::card(ui, a);
        let title = tf("Goals for {year}", &[("year", &civil_from_days(today).0.to_string())]);
        mark_heading(ui, sub(a, 20., 16., w - 40., 18.), &title);
        text(ui, sub(a, 20., 16., w - 80., 18.), &title, 13., Weight::Medium, MUTED);
        if icon(ui, "goals-change", sub(a, w - 46., 8., 34., 34.), Icon::Pencil, tr("Change goals"), false) {
            self.open_goals(ui.ctx, s, today)
        }
        let part = passed(today);
        let (now, names) = (reached(s), names());
        let wide = (w - 40. - 28. * (cols - 1) as f32) / cols as f32;
        for (k, (n, goal)) in set.into_iter().enumerate() {
            let b = sub(a, 20. + (k % cols) as f32 * (wide + 28.), 50. + (k / cols) as f32 * CELL, wide, CELL - 10.);
            let id = Id::new(("goal-bar", n));
            let grown = arrives(ui.ctx, id, at, k as f32 / 4.).max(0.);
            let count = ui.ctx.animate(id.with("count"), now[n] as f32, Tuning::new(0.5, 1.)).round().max(0.) as u64;
            text_snug(ui, sub(b, 0., 0., wide * 0.5, 22.), names[n], 14.5, Weight::Semibold, WHITE);
            let far = tf("{count} of {total}", &[("count", &i18n::format_count(count)), ("total", &i18n::format_count(goal.into()))]);
            right(ui, sub(b, 0., 0., wide, 22.), &far, 13., Weight::Medium, MUTED);
            let line = sub(b, 0., 28., wide, 7.);
            let share = ui.ctx.animate(id.with("share"), (now[n] as f32 / goal as f32).min(1.), Tuning::SMOOTH) * grown;
            ui.painter().fill(line, Corner::Capsule, Color::white(0.1));
            ui.painter().fill(sub(line, 0., 0., (wide * share).clamp(7., wide), 7.), Corner::Capsule, accent_color());
            let (says, done) = stands(now[n], goal, part);
            if !done {
                // Where one would have to be today.
                let x = line.left() + wide * part as f32;
                ui.painter().fill(Rect::from_center_size(vec2(x, line.center().y), vec2(2., 13.)), 1., Color::white(0.55 * grown.min(1.)))
            }
            let lead = if done { 18. } else { 0. };
            if done {
                ui.painter().icon(vec2(b.left() + 7., b.top() + 51.), 13., Icon::Check, accent_color())
            }
            text_snug(ui, sub(b, lead, 42., wide - lead, 18.), &says, 12.5, Weight::Medium, if done { accent_color() } else { MUTED });
            if let Some(m) = ui.access(id, rust_glass::accessibility::Role::Meter, b) {
                m.label(format!("{}: {far}, {says}", names[n]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goals_go_up_and_down_in_steps() {
        // Half a year with 130 hours leads to 260.
        assert_eq!(next(0, true, 130, 0.5), 300);
        assert_eq!(next(0, true, 0, 0.5), 10, "somewhere it has to begin");
        assert_eq!((next(300, true, 0, 0.5), next(300, false, 0, 0.5)), (350, 250));
        assert_eq!((next(100, true, 0, 0.5), next(100, false, 0, 0.5)), (150, 90));
        assert_eq!((next(1000, false, 0, 0.5), next(10, false, 0, 0.5), next(0, false, 0, 0.5)), (950, 0, 0));
        assert_eq!(next(MOST, true, 0, 0.5), MOST);
        let mut n = 10;
        while n < MOST {
            let up = next(n, true, 0, 1.);
            assert_eq!(next(up, false, 0, 1.), n, "the way back is the same");
            n = up
        }
        assert_eq!(stands(500, 500, 0.4), ("Reached".into(), true));
        assert_eq!(stands(200, 500, 0.4), ("On track".into(), false));
        assert_eq!(stands(150, 500, 0.4), ("50 behind".into(), false));
    }
}
