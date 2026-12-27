//! A year or a month for itself: how much was heard, and what has changed since the one before.
use super::*;
use stats::iso;
use std::sync::{mpsc, Arc};
use tally::{Moved, Recap, Span};

pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The year or the month that is shown.
#[derive(Default)]
pub struct Shown {
    span: Option<Span>,
    data: Option<Arc<Recap>>,
    /// What is on its way or there, and how much was counted by then.
    of: Option<(Span, u64)>,
    coming: Option<mpsc::Receiver<Recap>>,
}
impl Shown {
    /// What is left of it when the page is closed.
    pub fn closed(&self) -> Self {
        Self { span: self.span, ..Default::default() }
    }
}
/// What it is called: a year, or a month with its year.
pub fn called(span: Span) -> String {
    match span.month {
        Some(m) => tf("{month} {year}", &[("month", tr(MONTHS[m as usize - 1])), ("year", &span.year.to_string())]),
        None => span.year.to_string(),
    }
}
/// The place that a song or an artist has gone up or down since the last time, below its number.
pub fn moved(ui: &mut Ui, a: Rect, m: Moved, seen: f32) {
    let (icon, words, c) = match m {
        Moved::New => (None, tr("New|in the list").to_owned(), accent_color()),
        Moved::Up(n) => (Some(Icon::ArrowUp), n.to_string(), accent_color()),
        Moved::Down(n) => (Some(Icon::ArrowDown), n.to_string(), muted_color()),
        Moved::Same => return,
    };
    let size = ui.ctx.measure(&words, 10., Weight::Bold).x;
    let whole = size + if icon.is_some() { 10. } else { 0. };
    let x = a.center().x - whole * 0.5;
    if let Some(i) = icon {
        ui.painter().icon(vec2(x + 4., a.center().y), 9., i, c.fade(seen))
    }
    text(ui, rect(x + whole - size, a.top(), size + 2., a.height()), &words, 10., Weight::Bold, c.fade(seen))
}

impl Desk {
    /// Adds up the year or the month, and again when there is more.
    fn look_at_recap(&mut self, ctx: &mut Context, span: Span, today: i64) {
        let lines = self.v.meter.lines();
        let s = &mut self.v.stats.recap;
        if let Some(coming) = &s.coming {
            match coming.try_recv() {
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(30)),
                new => {
                    s.coming = None;
                    if let Ok(new) = new {
                        if s.data.as_ref().is_none_or(|d| d.span != new.span) {
                            self.v.stats.at = ctx.time
                        }
                        self.v.stats.recap.data = Some(Arc::new(new))
                    }
                }
            }
        }
        let s = &mut self.v.stats.recap;
        if s.of != Some((span, lines)) {
            s.of = Some((span, lines));
            let (tx, rx) = mpsc::channel();
            let file = self.v.meter.file.clone();
            std::thread::spawn(move || tx.send(tally::recap(stats::all(file), span, today)));
            s.coming = Some(rx);
            ctx.request_repaint_after(Duration::from_millis(15))
        }
    }
    /// The page of a year or a month. `since` is the first day with something.
    pub fn recap_page(&mut self, ui: &mut Ui, today: i64, since: Option<i64>) {
        let (year, month, _) = civil_from_days(today);
        let first = since.map_or(year, |d| civil_from_days(d).0).min(year);
        // In January the year that is over is of interest, and the new one has hardly begun.
        let usual = Span { year: if month == 1 && first < year { year - 1 } else { year }, month: None };
        let span = self.v.stats.recap.span.unwrap_or(usual);
        self.look_at_recap(ui.ctx, span, today);
        let data = self.v.stats.recap.data.clone();
        let mut next = self.recap_head(ui, span, (first, year), data.as_deref());
        ui.space(14.);
        let there = data.as_ref().filter(|r| r.now.plays > 0);
        // Goals are for the year that runs.
        let runs = there.is_some_and(|r| r.runs && r.span.month.is_none());
        if let Some(r) = there {
            self.recap_buttons(ui, r, runs && !self.has_goals(), today);
            ui.space(16.)
        }
        if let Some(r) = there.filter(|_| runs && self.has_goals()) {
            self.goals_card(ui, &r.now, today);
            ui.space(12.)
        }
        match &data {
            None => {
                let a = row(ui, 260.);
                sized_spinner(ui, a.center(), 0.8, 11.)
            }
            Some(r) if r.now.ms == 0 => {
                if state(ui, Icon::Calendar, &tf("Nothing played in {time}", &[("time", &called(r.span))]), tr("Pick another month or year."), None) {
                    next = None
                }
            }
            Some(r) => {
                let heat = if r.span.month.is_none() { &r.heat[..] } else { &[] };
                let name = match r.span.month {
                    Some(_) => iso(r.span.days().0)[..7].to_owned(),
                    None => r.span.year.to_string(),
                };
                self.stats_sum(ui, &stats::Shown { sum: &r.now, name: Some(name), heat, today, recap: Some(r) })
            }
        }
        if let Some(next) = next {
            self.v.stats.recap.span = Some(next);
            ui.ctx.request_repaint()
        }
    }
    /// What can be done with it: seeing it as a show, keeping it as a picture, and setting goals.
    fn recap_buttons(&mut self, ui: &mut Ui, r: &Arc<Recap>, goals: bool, today: i64) {
        let mut all = vec![(tr("Watch recap"), Icon::Play), (tr("Save as picture"), Icon::Download)];
        if goals {
            all.push((tr("Set goals"), Icon::Plus))
        }
        let widths: Vec<f32> = all.iter().map(|b| button_width(ui, b.0, 14., 51., 96.)).collect();
        let at = flow(&widths, 8., ui.available_width());
        let a = row(ui, 36. + 44. * at.last().map_or(0, |p| p.1) as f32);
        for (n, (label, i)) in all.into_iter().enumerate() {
            let b = sub(a, at[n].0, at[n].1 as f32 * 44., widths[n], 36.);
            if n == 1 && self.v.diary.busy {
                sized_spinner(ui, b.center(), 0.8, 8.);
                continue;
            }
            if pill(ui, label, b, label, Some(i), n == 0) {
                match n {
                    0 => self.open_reel(ui.ctx, r.clone()),
                    1 => self.keep_recap(ui.ctx, r.clone()),
                    _ => self.open_goals(ui.ctx, &r.now, today),
                }
            }
        }
    }
    /// The year with a way to those around it, and the months in which something was heard. Returns what was chosen.
    fn recap_head(&mut self, ui: &mut Ui, span: Span, (first, last): (i64, i64), data: Option<&Recap>) -> Option<Span> {
        const STEP: f32 = 148.;
        const TALL: f32 = 34.;
        let months: Vec<i64> = data.filter(|r| r.span.year == span.year).map_or(Vec::new(), |r| (1..=12).filter(|m| r.months[*m as usize - 1]).collect());
        let labels: Vec<&str> = std::iter::once(tr("Whole year")).chain(months.iter().map(|m| tr(MONTHS[*m as usize - 1]))).collect();
        let w = ui.available_width();
        let widths: Vec<f32> = labels.iter().map(|l| ui.ctx.measure(l, 13., Weight::Semibold).x + 24.).collect();
        // The months stand next to the year, or below it where that is not enough.
        let beside = w - STEP - 12. >= 360.;
        let room = if beside { w - STEP - 12. } else { w };
        let at = flow(&widths, 6., room);
        let lines = at.last().map_or(0, |p| p.1) as f32 * 40. + TALL;
        let a = row(ui, if beside { lines } else { lines + TALL + 10. });
        let mut next = None;
        let mut step = |ui: &mut Ui, key: &str, x: f32, i: Icon, label: &str, by: i64| {
            let there = (first..=last).contains(&(span.year + by));
            let (enabled, opacity) = (ui.enabled, ui.opacity);
            (ui.enabled, ui.opacity) = (enabled && there, opacity * if there { 1. } else { 0.3 });
            if icon(ui, key, sub(a, x, 0., TALL, TALL), i, label, false) {
                next = Some(Span { year: span.year + by, month: None })
            }
            (ui.enabled, ui.opacity) = (enabled, opacity)
        };
        step(ui, "year-before", 0., Icon::ChevronLeft, tr("Year before"), -1);
        step(ui, "year-after", STEP - TALL, Icon::ChevronRight, tr("Year after"), 1);
        // The number of the year runs to the next one.
        let shown = ui.ctx.animate(Id::new("recap-year"), span.year as f32, Tuning::new(0.35, 1.)).round() as i64;
        center(ui, sub(a, TALL, 0., STEP - 2. * TALL, TALL), &shown.to_string(), 22., Weight::Bold, WHITE);
        let from = if beside { vec2(STEP + 12., 0.) } else { vec2(0., TALL + 10.) };
        let items: Vec<(Rect, &str)> = labels.iter().zip(&at).zip(&widths).map(|((l, at), w)| (sub(a, from.x + at.0, from.y + at.1 as f32 * 40. + 1., *w, 32.), *l)).collect();
        let on = match span.month {
            None => Some(0),
            Some(m) => months.iter().position(|x| *x == m).map(|n| n + 1),
        };
        if let Some(n) = choose(ui, Choices::Chips, &items, 13., on) {
            next = Some(Span { year: span.year, month: n.checked_sub(1).map(|n| months[n]) })
        }
        next.filter(|n| *n != span)
    }
}
