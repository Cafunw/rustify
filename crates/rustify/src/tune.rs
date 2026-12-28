//! What similar songs and radios are like: genres and moods that the listener does not want there are left out, now and
//! the next time. Spotify takes no genres for its radio, so songs with such a tag are passed over by the player.
use super::*;
use columns::TAGS;
use rust_glass::widgets::popup::{popup, popup_shown};
use rustify_player::{Guest, UpcomingItem, UpcomingSource};

/// So many genres can be picked from, and how many are asked for songs that are remembered.
const MOST: usize = 18;
const KNOWN: usize = 3000;
/// Width of the panel, the height of its chips and the space between them.
const WIDTH: f32 = 320.;
const CHIP: f32 = 30.;
const GAP: f32 = 7.;

#[derive(Default)]
pub struct State {
    /// The list, the queue, the genres that are left out and the number of songs with known ones: what the player was
    /// told last was made from these.
    revision: u64,
    seen: Option<Arc<Vec<UpcomingItem>>>,
    of: (usize, bool, Vec<String>),
    /// Songs that came or would have come without the listener having picked them.
    known: HashSet<String>,
    out: HashSet<String>,
    /// The radio that plays, and the one that the player was told of.
    radio: Option<String>,
    told: Option<String>,
    /// The genres in the panel, which stay in their places while it is open.
    chips: Vec<String>,
    of_chips: usize,
    open: bool,
    button: Rect,
    pub button_id: Option<Id>,
    /// Whether the line below the queue opened the panel, where it is then.
    by_line: bool,
    opened: f64,
}

#[cfg(test)]
impl State {
    /// The first genre of the panel.
    pub fn first(&self) -> Option<String> {
        self.chips.first().cloned()
    }
}

/// The genres of these songs, those of the most songs first.
fn common<'a>(songs: impl Iterator<Item = (&'a [String], usize)>) -> Vec<String> {
    let mut all: Vec<(String, usize)> = Vec::new();
    for (tags, weight) in songs {
        for tag in tags {
            let tag = tag.trim().to_lowercase();
            match all.iter_mut().find(|a| a.0 == tag) {
                Some(a) => a.1 += weight,
                None if !tag.is_empty() => all.push((tag, weight)),
                None => (),
            }
        }
    }
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    all.into_iter().map(|a| a.0).collect()
}
/// How a genre is written on its chip.
fn name(tag: &str) -> String {
    let mut c = tag.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

impl Desk {
    fn tags_of(&self, uri: &str) -> Option<&[String]> {
        self.v.moods.tags.get(uri).map(Vec::as_slice)
    }
    /// Whether this song has a genre that the listener does not want among similar songs.
    pub fn tuned_out(&self, uri: &str) -> bool {
        let out = &self.extra.tuned_out;
        !out.is_empty() && self.tags_of(uri).is_some_and(|tags| tags.iter().any(|t| out.iter().any(|o| o.eq_ignore_ascii_case(t.trim()))))
    }
    /// Whether what plays goes on with songs that nobody picked, or can.
    pub fn has_tune_button(&self) -> bool {
        let a = &self.local;
        self.remote_target().is_none() && a.now_playing.as_ref().is_some_and(|t| t.uri.starts_with("spotify:track:")) && a.context_uri != rustify_core::dj::URI
    }
    /// Tells the player which songs are left out, whenever others come or more is known of them.
    pub fn tune_tick(&mut self) {
        if self.extra.tuned_out.is_empty() && self.v.tune.out.is_empty() && !self.v.tune.open {
            return;
        }
        let a = self.local.clone();
        if self.v.tune.revision != a.context_revision {
            let radio = a.context_uri.starts_with("spotify:station:") || self.is_radio(&a.context_label, &a.context_uri);
            let s = &mut self.v.tune;
            (s.revision, s.seen) = (a.context_revision, None);
            s.known.clear();
            s.radio = radio.then(|| a.context_uri.clone())
        }
        let known = (self.v.moods.tags.len(), self.v.facts.waiting(TAGS));
        let same = self.v.tune.seen.as_ref().is_some_and(|s| Arc::ptr_eq(s, &a.upcoming));
        if same && (self.v.tune.of.0, self.v.tune.of.1) == known && self.v.tune.of.2 == self.extra.tuned_out {
            return;
        }
        if !same {
            let radio = self.v.tune.radio.is_some();
            let by_itself = |u: &&UpcomingItem| match u.source {
                UpcomingSource::Autoplay(_) | UpcomingSource::Guest(_) => true,
                UpcomingSource::Context(_) => radio,
                _ => false,
            };
            let songs: Vec<Track> = a.upcoming.iter().filter(by_itself).map(|u| u.track.clone()).collect();
            let s = &mut self.v.tune;
            if s.known.len() > KNOWN {
                s.known.clear()
            }
            s.known.extend(songs.iter().map(|t| t.uri.clone()));
            s.seen = Some(a.upcoming.clone());
            self.ask_facts(TAGS, &songs)
        }
        self.v.tune.of = (known.0, known.1, self.extra.tuned_out.clone());
        self.wander_anew();
        let out: HashSet<String> = self.v.tune.known.iter().filter(|u| self.tuned_out(u)).cloned().collect();
        let s = &mut self.v.tune;
        if out != s.out || !out.is_empty() && s.told != s.radio {
            s.out.clone_from(&out);
            s.told.clone_from(&s.radio);
            let list = s.radio.clone();
            self.player.send(PlayerCommand::Guests(Guest::PassOver { songs: Arc::new(out), list }))
        }
    }

    // ----- the panel -----

    fn tune_id() -> Id {
        Id::new("tune")
    }
    /// The button of the panel as a symbol of its own. The Apple Music version has one next to AutoPlay.
    pub fn tune_button(&mut self, ui: &mut Ui, a: Rect) {
        if icon(ui, "tune", a, Icon::Sliders, tr("Tune similar songs"), !self.extra.tuned_out.is_empty()) {
            self.toggle_tune(ui.ctx)
        }
        let id = ui.make_id("tune");
        self.tune_from(a, id)
    }
    pub fn tune_from(&mut self, a: Rect, id: Id) {
        (self.v.tune.button, self.v.tune.button_id) = (a, Some(id))
    }
    pub fn toggle_tune(&mut self, ctx: &mut Context) {
        ctx.toggle_popup(Self::tune_id());
        self.v.tune.opened = ctx.time;
        (self.v.tune.open, self.v.tune.by_line) = (true, false);
        self.v.tune.chips.clear();
        self.v.tune.of_chips = usize::MAX
    }
    /// The line below the queue that says how many songs are left out, at `a`. It leads here if some of them have a
    /// genre that is not wanted. Returns whether it does.
    pub fn tune_line(&mut self, ui: &mut Ui, a: Rect, pressed: bool) -> bool {
        let leads = pressed && !self.v.tune.out.is_empty();
        if leads {
            self.toggle_tune(ui.ctx);
            self.v.tune.by_line = true
        }
        if self.v.tune.by_line {
            let id = ui.make_id("queue-skipped");
            self.tune_from(a, id)
        }
        leads
    }
    /// The genres of what comes, and those that were left out before.
    fn tune_chips(&mut self) {
        let known = self.v.moods.tags.len();
        if self.v.tune.of_chips == known {
            return;
        }
        let a = self.local.clone();
        // Before there are any similar songs, those of the list say what they will be like.
        let near: Vec<Track> = a.now_playing.iter().chain(a.upcoming.iter().map(|u| &u.track)).cloned().collect();
        self.ask_facts(TAGS, &near);
        let rest = near.iter().filter(|t| !self.v.tune.known.contains(&t.uri)).map(|t| (&t.uri, 1));
        let all = common(self.v.tune.known.iter().map(|u| (u, 3)).chain(rest).filter_map(|(u, n)| Some((self.tags_of(u)?, n))));
        let s = &mut self.v.tune;
        if s.chips.is_empty() {
            s.chips.clone_from(&self.extra.tuned_out)
        }
        for tag in all {
            if s.chips.len() >= MOST.max(self.extra.tuned_out.len()) {
                break;
            }
            if !s.chips.contains(&tag) {
                s.chips.push(tag)
            }
        }
        s.of_chips = known
    }
    pub fn tune_panel(&mut self, ctx: &mut Context) {
        let id = Self::tune_id();
        let from = std::mem::take(&mut self.v.tune.button);
        if !popup_shown(ctx, id) {
            if std::mem::take(&mut self.v.tune.open) {
                self.v.tune.chips = Vec::new()
            }
            return;
        }
        if !from.is_positive() && ctx.popup_open(id) {
            return ctx.set_popup(id, false);
        }
        self.tune_chips();
        let since = (ctx.time - self.v.tune.opened) as f32;
        let mark = ctx.focus_mark();
        popup(ctx, id, from, WIDTH.min(ctx.screen.width() - 24.), |ui| {
            ui.spacing = 0.;
            let a = row(ui, 50.);
            text(ui, sub(a, 12., 5., a.width() - 80., 20.), tr("AutoPlay"), 14.5, Weight::Semibold, WHITE);
            text_snug(ui, sub(a, 12., 25., a.width() - 80., 18.), tr("Goes on with similar songs."), 12.5, Weight::Regular, MUTED);
            if library::toggle_in(ui, sub(a, a.width() - 60., 6., 52., 38.), tr("AutoPlay"), self.audio.autoplay) {
                self.player.set_autoplay(!self.audio.autoplay)
            }
            let a = row(ui, 34.);
            text(ui, sub(a, 12., 6., a.width() - 100., 22.), tr("Leave out"), 13., Weight::Semibold, MUTED);
            let any = !self.extra.tuned_out.is_empty();
            let id = ui.make_id("reset-there");
            let t = ui.ctx.animate_bool(id, any, Tuning::SNAP).clamp(0., 1.);
            if t > 0.01 {
                let (before, words) = ((ui.opacity, ui.enabled), tr("Reset"));
                (ui.opacity, ui.enabled) = (before.0 * t, before.1 && any);
                let w = ui.ctx.measure(words, 13., Weight::Semibold).x + 2.;
                if link_text_ex(ui, "tune-reset", sub(a, a.width() - w - 12., 6., w, 22.), words, 13., Weight::Semibold, accent_color()).0 {
                    self.extra.tuned_out.clear();
                    self.save()
                }
                (ui.opacity, ui.enabled) = before
            }
            self.genre_chips(ui, since);
            let s = self.tune_told();
            let l = clamp(ui, &s, 12.5, Weight::Regular, ui.available_width() - 24., 2);
            let id = ui.make_id("told-tall");
            let tall = ui.ctx.animate(id, l.size.y + 14., Tuning::SMOOTH);
            let a = row(ui, tall);
            ui.painter().text(a.min + vec2(12., 4.), &l, muted_color())
        });
        if let Some(button) = self.v.tune.button_id {
            wander::focus_around(ctx, id, mark, button)
        }
    }
    fn genre_chips(&mut self, ui: &mut Ui, since: f32) {
        let chips = self.v.tune.chips.clone();
        let words: Vec<String> = chips.iter().map(|c| name(c)).collect();
        let widths: Vec<f32> = words.iter().map(|s| (ui.ctx.measure(s, 13., Weight::Semibold).x + 26.).min(ui.available_width() - 24.)).collect();
        let places = flow(&widths, GAP, ui.available_width() - 24.);
        let lines = places.last().map_or(1, |p| p.1 + 1);
        // More of them come once their songs are known.
        let id = ui.make_id("genres-tall");
        let tall = ui.ctx.animate(id, lines as f32 * (CHIP + GAP), Tuning::SMOOTH);
        let all = row(ui, tall);
        if chips.is_empty() {
            let b = sub(all, 12., 0., all.width() - 24., CHIP);
            if self.v.facts.waiting(TAGS) {
                sized_spinner(ui, vec2(b.left() + 8., b.center().y), 0.8, 7.);
                ui.ctx.request_repaint()
            } else {
                text(ui, b, tr("Nobody knows the genres of these songs."), 13., Weight::Regular, MUTED)
            }
            return;
        }
        let opacity = ui.opacity;
        let clip = ui.clip;
        ui.clip = clip.intersect(all.expand(4.));
        for (n, (tag, (s, (w, (x, line))))) in chips.iter().zip(words.iter().zip(widths.iter().zip(places))).enumerate() {
            let (off, there) = wander::comes_in(ui.ctx, since, n / 2);
            let b = sub(all, 12. + x, line as f32 * (CHIP + GAP) + off, *w, CHIP);
            ui.opacity = opacity * there;
            let on = self.extra.tuned_out.contains(tag);
            if chip_switch(ui, ("genre", tag), b, s, on) {
                if on {
                    self.extra.tuned_out.retain(|t| t != tag)
                } else {
                    self.extra.tuned_out.push(tag.clone())
                }
                self.save()
            }
        }
        (ui.opacity, ui.clip) = (opacity, clip)
    }
    /// What becomes of the songs that come.
    fn tune_told(&self) -> String {
        let s = &self.v.tune;
        let (all, out) = (s.known.len(), s.out.len());
        if self.extra.tuned_out.is_empty() || out == 0 {
            tr("This is for similar songs and radio, now and later.").into()
        } else if out == all {
            tr("No song is left. Take some of these back.").into()
        } else {
            tf("{count} of {all} songs left out", &[("count", &out.to_string()), ("all", &all.to_string())])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_genres_of_most_songs_come_first() {
        let tags = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let songs = [(tags("Indie rock"), 1), (tags("indie folk"), 1), (tags("jazz"), 3), (tags("folk "), 1)];
        assert_eq!(common(songs.iter().map(|(t, n)| (&**t, *n))), ["jazz", "folk", "indie", "rock"]);
        assert!(common(std::iter::empty()).is_empty());
    }
    #[test]
    fn a_genre_begins_with_a_large_letter() {
        assert_eq!([name("dream pop"), name("émo"), name("")], ["Dream pop", "Émo", ""]);
    }
}
