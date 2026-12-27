//! Headphones by their model: filters that make up for what a pair of them does to the sound, in the last row of the
//! card of the equalizer. The measurements and the filters are those of the AutoEq project. Its list is only asked
//! for when somebody looks for a model, and every output keeps its own.
use super::*;
use rust_glass::widgets::popup::{popup, popup_shown, PopupFrom};
use rust_glass::widgets::scroll::{restore_scroll_offset, scroll_offset, scroll_to};
use rustify_player::{Correction, Unusable};
use serde::{Deserialize, Serialize};

const SOURCE: &str = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results";
const HOME: &str = "https://github.com/jaakkopasanen/AutoEq";
/// The list gets longer now and then.
const FRESH: Duration = Duration::from_secs(30 * 24 * 3600);
/// More than any of these files has, in bytes.
const MOST: u64 = 8 << 20;
const WIDTH: f32 = 350.;
const ROW: f32 = 46.;
/// The curve in the row goes so far up and down, in dB.
const SPAN: f32 = 12.;
const POINTS: usize = 49;

/// What an output has.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Headphones {
    pub name: String,
    /// Who measured them. Nobody that is known for a file of the listener.
    pub by: String,
    /// Kept, but not heard.
    pub off: bool,
    pub correction: Correction,
}
/// A line of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    name: String,
    by: String,
    /// Where its filters are, as it stands in an address.
    path: String,
}
pub enum News {
    List(Option<Vec<Model>>),
    /// For the output that was there when they were asked for.
    Got(Option<String>, Headphones),
    Missed(String),
    Unusable(Unusable),
}

#[derive(Default)]
pub struct Chooser {
    from: Option<PopupFrom>,
    query: String,
    list: Option<Vec<Model>>,
    missed: bool,
    asked: bool,
    /// Places in the list, and for which words.
    found: Vec<usize>,
    found_for: Option<String>,
    /// The line that Enter takes.
    at: usize,
    waits: Option<String>,
    focus: bool,
    typing: bool,
    curve: Option<(Correction, u32, Vec<f32>)>,
}

#[cfg(feature = "lab")]
impl Chooser {
    /// As if the list had not loaded.
    pub fn forget(&mut self) {
        (self.list, self.missed) = (None, true)
    }
}

/// From the page with the best measurement of every model.
fn read_list(page: &str) -> Vec<Model> {
    let mut out: Vec<Model> = page
        .lines()
        .filter_map(|line| {
            let (name, path) = line.trim_end().strip_prefix("- [")?.split_once("](./")?;
            let path = path.strip_suffix(')')?;
            let mut parts = path.split('/');
            let by = plain(parts.next()?);
            (parts.count() >= 1 && !by.is_empty() && !path.contains("..")).then(|| Model { name: name.to_owned(), by, path: path.to_owned() })
        })
        .collect();
    out.sort_by_cached_key(|m| m.name.to_lowercase());
    out
}
/// An address with its signs written out.
fn plain(part: &str) -> String {
    let mut out = Vec::with_capacity(part.len());
    let mut rest = part.as_bytes();
    while let [first, more @ ..] = rest {
        let hex = more.get(..2).filter(|_| *first == b'%').and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(*first));
        rest = if hex.is_some() { &more[2..] } else { more };
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// Only its letters and numbers, as nobody knows where the dashes are.
fn squeezed(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}
fn find(list: &[Model], query: &str) -> Vec<usize> {
    let words: Vec<String> = query.split_whitespace().map(squeezed).filter(|w| !w.is_empty()).collect();
    let whole = squeezed(query);
    let mut out: Vec<(u8, usize)> = list
        .iter()
        .enumerate()
        .filter_map(|(n, m)| {
            let name = squeezed(&m.name);
            if !words.iter().all(|w| name.contains(w.as_str())) {
                return None;
            }
            // The maker is often left out.
            let short = m.name.split_once(' ').map_or(String::new(), |(_, model)| squeezed(model));
            Some((if name == whole || short == whole { 0 } else if name.starts_with(&whole) || short.starts_with(&whole) { 1 } else { 2 }, n))
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, n)| n).collect()
}
/// The name of a model from that of its file.
fn name_of(path: &std::path::Path) -> String {
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name = name.trim_end_matches("ParametricEQ").trim();
    let short: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    if short.is_empty() { tr("My headphones").to_owned() } else { short }
}

impl Headphones {
    /// What is heard of them.
    pub fn heard(&self) -> Option<&Correction> {
        Some(&self.correction).filter(|c| !self.off && c.is_sane())
    }
}
impl Jobs {
    async fn headphone_file(&self, path: &str) -> Option<String> {
        let url = format!("{SOURCE}/{path}");
        let data = tokio::time::timeout(Duration::from_secs(20), self.api.get_public_bytes(&url, &[("User-Agent", "Rustify")])).await;
        String::from_utf8(data.ok()?.ok()?).ok()
    }
    /// The list of all models, from this computer if it is not old.
    fn headphone_list(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                return j.send(Event::Headphones(News::List(Some(read_list(lab::fixture::HEADPHONES)))));
            }
            let file = user_data::data_dir().join("headphones.md");
            let kept = |fresh: bool| {
                let file = file.clone();
                tokio::task::spawn_blocking(move || {
                    let meta = std::fs::metadata(&file).ok().filter(|m| m.len() <= MOST)?;
                    let young = meta.modified().ok()?.elapsed().is_ok_and(|age| age < FRESH);
                    (young || !fresh).then(|| std::fs::read_to_string(&file).ok())?
                })
            };
            let list = |page: Option<String>| page.map(|p| read_list(&p)).filter(|l| !l.is_empty());
            let mut found = list(kept(true).await.ok().flatten());
            if found.is_none() {
                let page = j.headphone_file("README.md").await;
                found = list(page.clone());
                if let Some(page) = page.filter(|_| found.is_some()) {
                    let file = file.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let part = file.with_extension("part");
                        std::fs::write(&part, page).and_then(|_| std::fs::rename(&part, &file))
                    })
                    .await;
                }
            }
            // An old one is better than none.
            if found.is_none() {
                found = list(kept(false).await.ok().flatten())
            }
            j.send(Event::Headphones(News::List(found)))
        });
    }
    fn headphone_filters(&self, output: Option<String>, m: Model) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let text = lab::fixture::headphone_filters(&m.name);
                return j.send(Event::Headphones(got(output, m.name, m.by, text)));
            }
            let last = m.path.rsplit('/').next().unwrap_or_default();
            let news = match j.headphone_file(&format!("{}/{last}%20ParametricEQ.txt", m.path)).await {
                Some(text) => got(output, m.name, m.by, &text),
                None => News::Missed(m.name),
            };
            j.send(Event::Headphones(news))
        });
    }
}
fn got(output: Option<String>, name: String, by: String, text: &str) -> News {
    match Correction::parse(text) {
        Ok(correction) => News::Got(output, Headphones { name, by, off: false, correction }),
        Err(why) => News::Unusable(why),
    }
}
/// The filters in a file of the listener.
fn read_file(output: Option<String>, path: &std::path::Path) -> News {
    let small = std::fs::metadata(path).is_ok_and(|m| m.len() < 1 << 20);
    match std::fs::read(path).ok().filter(|_| small) {
        Some(bytes) => got(output, name_of(path), String::new(), &String::from_utf8_lossy(&bytes)),
        None => News::Missed(name_of(path)),
    }
}

/// How the row is laid out: on a narrow card the name of the model has a line of its own.
pub fn height(narrow: bool) -> f32 {
    if narrow { 134. } else { 92. }
}

impl Desk {
    pub fn headphones_id() -> Id {
        Id::new("headphones")
    }
    pub fn headphone_news(&mut self, ctx: &mut Context, news: News) {
        let c = &mut self.v.headphones;
        match news {
            News::List(list) => {
                c.missed = list.is_none();
                // Nobody looks at it any more.
                if ctx.popup_open(Self::headphones_id()) {
                    c.list = list
                }
                (c.asked, c.found_for) = (false, None)
            }
            News::Got(output, headphones) => {
                c.waits = None;
                if output == self.extra.output {
                    self.change_profile(|e| e.eq_headphones = Some(headphones))
                }
            }
            News::Missed(name) => {
                c.waits = None;
                ctx.toast(Some(Icon::Warning), tf("The filters for {name} did not load.", &[("name", &name)]))
            }
            News::Unusable(why) => {
                c.waits = None;
                ctx.toast(Some(Icon::Warning), match why {
                    Unusable::Nothing => tr("There are no filters in this file. AutoEq calls the right one ParametricEQ."),
                    Unusable::Graphic => tr("This file is for a graphic equalizer. AutoEq calls the right one ParametricEQ."),
                    Unusable::Unknown => tr("This file has filters that Rustify does not know."),
                })
            }
        }
        ctx.request_repaint()
    }
    fn pick_headphone_file(&mut self, ctx: &mut Context) {
        if !self.can_pick(ctx) {
            return;
        }
        let (j, output) = (self.jobs.clone(), self.extra.output.clone());
        tokio::task::spawn_blocking(move || {
            if let Some(path) = native::pick_filters() {
                j.send(Event::Headphones(read_file(output, std::path::Path::new(&path))))
            }
        });
    }
    fn open_headphones(&mut self, ctx: &mut Context, from: PopupFrom) {
        let c = &mut self.v.headphones;
        c.from = Some(from);
        ctx.toggle_popup(Self::headphones_id());
        if ctx.popup_open(Self::headphones_id()) {
            c.query.clear();
            (c.found_for, c.at, c.focus) = (None, 0, true);
            self.ask_headphones()
        }
    }
    fn ask_headphones(&mut self) {
        let c = &mut self.v.headphones;
        if c.list.is_none() && !std::mem::replace(&mut c.asked, true) {
            c.missed = false;
            self.jobs.headphone_list()
        }
    }

    /// The last row of the card.
    pub fn headphone_row(&mut self, ui: &mut Ui, a: Rect, narrow: bool) {
        let w = a.width();
        ui.painter().fill(sub(a, 0., 0., w, 1.), 0., Color::white(0.08));
        let own = self.extra.eq_headphones.clone();
        let label = tr("Headphone correction");
        let b = sub(a, 0., 12., w, 36.);
        // The switch comes with the first model.
        let there = ui.ctx.animate_bool(ui.make_id("headphones-there"), own.is_some(), motion::tune(motion::Move::Panel, Tuning::SMOOTH)).clamp(0., 1.);
        let x = 60. * there;
        let words = ui.ctx.measure(label, 14., Weight::Semibold).x.ceil() + 8.;
        text(ui, sub(b, x, 0., words, 36.), label, 14., Weight::Semibold, WHITE);
        let mut on = own.as_ref().is_some_and(|h| !h.off);
        let opacity = ui.opacity;
        if there > 0.01 {
            ui.opacity *= there;
            ui.enabled &= own.is_some();
            if equalizer::switch_with(ui, "headphones-on", sub(b, 0., 0., x + words, 36.), &mut on, label).0 {
                if let Some(h) = &mut self.extra.eq_headphones {
                    h.off = !on
                }
            }
            ui.enabled = true;
            ui.opacity = opacity
        }

        let name = own.as_ref().map_or(tr("Choose headphones"), |h| h.name.as_str());
        let line = if narrow { sub(a, 0., 52., w, 36.) } else { sub(b, x + words + 8., 0., w - x - words - 8., 36.) };
        let wide = (ui.ctx.measure(name, 14., Weight::Semibold).x.ceil() + 48.).clamp(120., 300.).min(line.width());
        let button = if narrow { sub(line, 0., 0., wide.max(line.width().min(256.)), 36.) } else { sub(line, line.width() - wide, 0., wide, 36.) };
        let (r, hot) = hit(ui, "headphones", button, &format!("{label}: {name}"));
        let open = ui.ctx.popup_open(Self::headphones_id());
        let down = press(ui, &r);
        ui.painter().fill(button, Corner::Capsule, Color::white(0.09 + 0.06 * hot.max(open as u8 as f32) - 0.03 * down));
        text(ui, sub(button, 16., 0., button.width() - 44., 36.), name, 14., Weight::Semibold, WHITE);
        ui.painter().icon(vec2(button.right() - 18., button.center().y), 15., Icon::ChevronDown, muted_color().lerp(WHITE, hot));
        if r.hovered && !open && ui.ctx.measure(name, 14., Weight::Semibold).x > button.width() - 44. {
            tooltip(ui.ctx, r.id, button, name)
        }
        let from = PopupFrom::Fill { rect: button, corner: Corner::Capsule };
        if r.clicked() {
            self.open_headphones(ui.ctx, from)
        } else {
            self.v.headphones.from = Some(from)
        }

        let graph = if narrow { sub(line, button.width() + 14., 3., (line.width() - button.width() - 14.).min(150.), 30.) } else { sub(line, 6., 3., (line.width() - wide - 24.).min(170.), 30.) };
        if let Some(h) = own.as_ref().filter(|_| graph.width() > 50.) {
            self.headphone_curve(ui, graph, h, there)
        }
        let hint = match &own {
            None => tr("Evens out what a model does to the sound, by measurements of the AutoEq project.").to_owned(),
            Some(h) => {
                let count = h.correction.filters.len().to_string();
                let gain = format!("{} dB", equalizer::signed(h.correction.preamp));
                let all = tf("{count} filters, preamp {gain}", &[("count", &count), ("gain", &gain)]);
                if h.by.is_empty() { all } else { format!("{}, {all}", tf("Measured by {name}", &[("name", &h.by)])) }
            }
        };
        let l = clamp(ui, &hint, 12.5, Weight::Regular, w, 2);
        let color = if on { accent_color() } else { muted_color() };
        ui.painter().text(vec2(a.left(), a.top() + if narrow { 96. } else { 58. }), &l, color)
    }
    /// What the filters do from the lowest to the highest tone.
    fn headphone_curve(&mut self, ui: &mut Ui, g: Rect, h: &Headphones, shown: f32) {
        let rate = self.player.equalizer().sample_rate();
        if !matches!(&self.v.headphones.curve, Some((c, hz, _)) if *c == h.correction && *hz == rate) {
            let hz: Vec<f32> = (0..POINTS).map(|n| 20. * 1000f32.powf(n as f32 / (POINTS - 1) as f32)).collect();
            self.v.headphones.curve = Some((h.correction.clone(), rate, h.correction.response_db(rate as f32, &hz)))
        }
        let Some((_, _, values)) = &self.v.headphones.curve else { return };
        // Without the preamp, which is the same for all.
        let values: Vec<f32> = values.iter().map(|v| v - h.correction.preamp).collect();
        let id = ui.make_id("headphone-curve");
        let on = ui.ctx.animate_bool(id, !h.off, Tuning::SMOOTH).clamp(0., 1.);
        let scale = g.height() * 0.5 / SPAN;
        let still = self.extra.reduce;
        let points: Vec<Vec2> = values
            .iter()
            .enumerate()
            .map(|(n, v)| {
                let v = v.clamp(-SPAN, SPAN) * shown;
                let v = if still { v } else { ui.ctx.animate(id.with(n), v, Tuning::new(0.4, 1.)) };
                vec2(g.left() + g.width() * n as f32 / (POINTS - 1) as f32, g.center().y - v * scale)
            })
            .collect();
        let color = muted_color().lerp(accent_color(), on).fade(shown);
        let mut p = ui.painter();
        p.fill(rect(g.left(), g.center().y - 0.5, g.width(), 1.), 0., Color::white(0.12 * shown));
        points.windows(2).for_each(|l| p.line(l[0], l[1], 1.8, color))
    }

    /// The list of the models, with a field to look for one.
    pub fn headphones_menu(&mut self, ctx: &mut Context) {
        let id = Self::headphones_id();
        let Some(from) = self.v.headphones.from.filter(|_| popup_shown(ctx, id)) else {
            // Thousands of names are only kept while somebody looks at them.
            if self.v.headphones.list.is_some() {
                (self.v.headphones.list, self.v.headphones.found) = Default::default()
            }
            return;
        };
        if self.route != Route::Settings {
            ctx.set_popup(id, false)
        }
        let own = self.extra.eq_headphones.as_ref().map(|h| (h.name.clone(), h.by.clone()));
        let tall = (ctx.screen.height() * 0.5).clamp(170., 340.);
        let (mut take, mut file, mut remove, mut again) = (None, false, false, false);
        let c = &mut self.v.headphones;
        popup(ctx, id, from, WIDTH, |ui| {
            // The field would take them for itself, and Enter would end it.
            let mut taken = |key| c.typing && ui.ctx.input.take_key(key);
            let (down, up, enter) = (taken(Key::Down), taken(Key::Up), taken(Key::Enter));
            let a = row(ui, 42.);
            let r = ui.in_rect("headphone-search", a, |ui| ui.add(TextEdit::new(&mut c.query).search().hint(tr("Search for a model")).width(a.width()).corner(14.)));
            if std::mem::take(&mut c.focus) {
                ui.ctx.set_focus(Some(r.id))
            }
            c.typing = r.focused;
            let fresh = c.found_for.as_ref() != Some(&c.query);
            if fresh {
                c.found = c.list.as_ref().map_or(Vec::new(), |l| find(l, &c.query));
                c.found_for = Some(c.query.clone());
                // Without a word it begins with what is in use.
                let used = c.list.as_ref().and_then(|l| c.found.iter().position(|n| own.as_ref().is_some_and(|(name, by)| l[*n].name == *name && l[*n].by == *by)));
                c.at = used.filter(|_| c.query.trim().is_empty()).unwrap_or(0)
            }
            let before = c.at;
            c.at = (c.at + down as usize).saturating_sub(up as usize).min(c.found.len().saturating_sub(1));
            if enter {
                take = c.found.get(c.at).copied()
            }

            let a = row(ui, tall);
            let ready = ui.ctx.animate_bool(ui.make_id("ready"), c.list.is_some(), Tuning::SMOOTH).clamp(0., 1.);
            match &c.list {
                None if c.missed => {
                    center(ui, sub(a, 0., a.height() * 0.5 - 44., a.width(), 30.), tr("The list of models did not load."), 14., Weight::Medium, muted_color());
                    let w = button_width(ui, tr("Try again"), 14., 18., 0.) + 24.;
                    again = pill(ui, "headphones-again", rect(a.center().x - w * 0.5, a.center().y, w, 36.), tr("Try again"), Some(Icon::Repeat), false)
                }
                None => spinner(ui, a.center(), 1.),
                Some(_) if c.found.is_empty() => center(ui, a, tr("No model with this name"), 14., Weight::Medium, muted_color()),
                Some(list) => {
                    let opacity = ui.opacity;
                    ui.opacity *= ready;
                    ui.in_rect("headphone-models", a, |ui| {
                        ui.spacing = 0.;
                        let (top, seen) = (c.at as f32 * ROW, scroll_offset(ui, "headphone-list").y);
                        if fresh {
                            restore_scroll_offset(ui, "headphone-list", vec2(0., (top - tall * 0.4).max(0.)))
                        } else if c.at != before && (top < seen || top + ROW > seen + tall) {
                            scroll_to(ui, "headphone-list", vec2(0., if top < seen { top } else { top + ROW - tall }))
                        }
                        ScrollArea::new().id("headphone-list").height(tall).fade(6., 14.).show_rows(ui, ROW, c.found.len(), |ui, rows| {
                            for n in rows {
                                let m = &list[c.found[n]];
                                let b = row(ui, ROW);
                                let (r, h) = hit_line(ui, ("model", &m.path), b, &format!("{}, {}", m.name, m.by));
                                let used = own.as_ref().is_some_and(|(name, by)| m.name == *name && m.by == *by);
                                let marked = c.typing && n == c.at;
                                ui.painter().fill(b.shrink2(vec2(0., 1.)), 11., Color::white(0.08 * h.max(marked as u8 as f32 * 0.9)));
                                let end = if used || c.waits.is_some() { 40. } else { 14. };
                                let color = if used { accent_color() } else { WHITE };
                                text(ui, sub(b, 12., 4., b.width() - 12. - end, 21.), &m.name, 14., Weight::Semibold, color);
                                text(ui, sub(b, 12., 23., b.width() - 12. - end, 18.), &m.by, 12., Weight::Regular, muted_color());
                                if c.waits.as_ref() == Some(&m.path) {
                                    spinner(ui, vec2(b.right() - 22., b.center().y), 0.7)
                                } else if used {
                                    ui.painter().icon(vec2(b.right() - 22., b.center().y), 18., Icon::Check, accent_color())
                                }
                                if r.clicked() {
                                    take = Some(c.found[n])
                                }
                            }
                        })
                    });
                    ui.opacity = opacity
                }
            }

            let a = row(ui, 1.).shrink2(vec2(8., 0.));
            ui.painter().fill(a, 0., Color::white(0.1));
            let a = row(ui, 40.).shrink2(vec2(4., 0.));
            let label = tr("Open a file");
            let w = button_width(ui, label, 13., 15., 0.);
            file = chip(ui, "headphone-file", sub(a, 0., 5., w, 30.), label, 13., false);
            if own.is_some() {
                let label = tr("Remove");
                let w = button_width(ui, label, 13., 15., 0.);
                remove = chip(ui, "headphone-remove", sub(a, a.width() - w, 5., w, 30.), label, 13., false)
            }
            // Those who did the work, and on which terms it may be used.
            let a = row(ui, 24.).shrink2(vec2(8., 0.));
            if link_text_ex(ui, "autoeq", a, "AutoEq, Jaakko Pasanen, MIT License", 12., Weight::Regular, muted_color()).0 {
                ui.ctx.host_commands.push(HostCommand::OpenUrl(HOME.into()))
            }
        });
        let picked = take.and_then(|n| c.list.as_ref()?.get(n).cloned());
        self.v.editing |= c.typing;
        if let Some(m) = picked {
            self.v.headphones.waits = Some(m.path.clone());
            self.jobs.headphone_filters(self.extra.output.clone(), m)
        }
        if again {
            self.ask_headphones()
        }
        if file {
            ctx.set_popup(id, false);
            self.pick_headphone_file(ctx)
        }
        if remove {
            ctx.set_popup(id, false);
            self.change_profile(|e| e.eq_headphones = None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "# Recommended Results\nThis list has a [link](./somewhere).\n\n- [Sony WH-1000XM4](./oratory1990/over-ear/Sony%20WH-1000XM4)\n- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600)\n- [Sennheiser HD 6XX](./oratory1990/over-ear/Sennheiser%20HD%206XX)\n- [Apple AirPods Pro 2 (51dB + ANC)](./crinacle/711%20in-ear/Apple%20AirPods%20Pro%202%20(51dB%20+%20ANC))\n- [Wrong](./x/../../y)\n- [Also wrong](https://example.com)\n- [Acme HD 600 Copy](./Super%20Review/in-ear/Acme%20HD%20600%20Copy)\n";

    #[test]
    fn the_list_is_read_from_its_page() {
        let list = read_list(PAGE);
        assert_eq!(list.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Acme HD 600 Copy", "Apple AirPods Pro 2 (51dB + ANC)", "Sennheiser HD 600", "Sennheiser HD 6XX", "Sony WH-1000XM4"]);
        assert_eq!((list[0].by.as_str(), list[1].by.as_str()), ("Super Review", "crinacle"));
        assert_eq!(list[1].path, "crinacle/711%20in-ear/Apple%20AirPods%20Pro%202%20(51dB%20+%20ANC)");
        assert_eq!((plain("a%20b%2"), plain("100%"), plain("%C3%A9")), ("a b%2".into(), "100%".into(), "é".into()));
    }
    #[test]
    fn a_model_is_found_however_it_is_written() {
        let list = read_list(PAGE);
        let names = |q: &str| find(&list, q).into_iter().map(|n| list[n].name.as_str()).collect::<Vec<_>>();
        assert_eq!(names("wh1000xm4"), ["Sony WH-1000XM4"]);
        assert_eq!(names("airpods pro"), ["Apple AirPods Pro 2 (51dB + ANC)"]);
        assert_eq!(names("HD 600"), ["Sennheiser HD 600", "Acme HD 600 Copy"], "the one that is called just that comes first");
        assert_eq!(names("hd6 senn"), ["Sennheiser HD 600", "Sennheiser HD 6XX"]);
        assert_eq!((names("").len(), names("walkman").len()), (5, 0));
    }
    #[test]
    fn a_file_is_named_after_its_model() {
        let name = |p: &str| name_of(std::path::Path::new(p));
        assert_eq!((name("Sony WH-1000XM4 ParametricEQ.txt"), name("mine.txt")), ("Sony WH-1000XM4".into(), "mine".into()));
        let dir = std::env::temp_dir().join(format!("rustify-headphones-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Test ParametricEQ.txt");
        std::fs::write(&file, "Preamp: -1 dB\nFilter 1: ON PK Fc 100 Hz Gain 1 dB Q 1").unwrap();
        let News::Got(output, h) = read_file(Some("dac".into()), &file) else { panic!("filters") };
        assert_eq!((output.as_deref(), h.name.as_str(), h.by.as_str(), h.correction.filters.len()), (Some("dac"), "Test", "", 1));
        std::fs::write(&file, "GraphicEQ: 20 0; 30 1").unwrap();
        assert!(matches!(read_file(None, &file), News::Unusable(Unusable::Graphic)));
        assert!(matches!(read_file(None, &dir.join("gone.txt")), News::Missed(_)));
        std::fs::remove_dir_all(dir).unwrap()
    }
    #[test]
    fn every_output_has_its_own_headphones() {
        let mut e = Extras::default();
        let correction = Correction::parse("Preamp: -1 dB\nFilter 1: ON PK Fc 100 Hz Gain 1 dB Q 1").unwrap();
        let mine = Headphones { name: "Mine".into(), correction, ..Default::default() };
        assert!(mine.heard().is_some() && Headphones { off: true, ..mine.clone() }.heard().is_none());
        e.eq_headphones = Some(mine.clone());
        e.switch_eq_output(Some("speakers".into()));
        assert_eq!(e.eq_headphones, None, "speakers do not get those of the headphones");
        let mut e: Extras = serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
        e.switch_eq_output(None);
        assert_eq!(e.eq_headphones, Some(mine));
        let old: Extras = serde_json::from_str(r#"{"eq_enabled":true,"eq_devices":{"dac":{"curve":{},"enabled":true,"preset":0,"name":null}}}"#).unwrap();
        assert_eq!(old.eq_headphones, None);
        // One that is broken is not heard.
        let mut broken = old;
        broken.eq_headphones = Some(Headphones::default());
        broken.validate_eq();
        assert_eq!(broken.eq_headphones, None);
    }
}
