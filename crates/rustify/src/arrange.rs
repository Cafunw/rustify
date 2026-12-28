//! Puts the songs of a playlist into an order in which each goes over into the next, by tempo and key. The listener
//! sees the songs go to their new places first, and the playlist changes only when the order is saved.
use super::*;
use changes::Change;
use rust_glass::geometry::lerp;
use rustify_core::{mix::Tempo, order};
use sheet::{comes, words, What, LINE};
use std::sync::Arc;

pub struct Arrange {
    uri: String,
    name: String,
    came: f64,
    songs: Option<Songs>,
    /// The first song stays the first one.
    first: bool,
    /// The new order is looked at, and not the one the playlist has.
    new: bool,
}
struct Songs {
    list: Arc<[Track]>,
    /// All rows have ids, so they can be moved.
    whole: bool,
    /// Tempo and key of each song, once they are all here.
    tempos: Option<Vec<Option<Tempo>>>,
    /// Orders that were worked out, without and with the first song in its place.
    orders: [Option<Vec<usize>>; 2],
    asked: [bool; 2],
    /// Where each song is on its way from, and the order they go to.
    from: Vec<f32>,
    order: Vec<usize>,
    since: f64,
}
/// The songs that need no order: with two of them there is only one transition.
const FEW: usize = 3;

/// How far the songs are on the way to their places after so many seconds.
fn way(t: f32) -> f32 {
    match css::skin() {
        Skin::Glass => 1. - (-7. * t).exp() * ((6. * t).cos() + 7. / 6. * (6. * t).sin()),
        Skin::Spotify => 1. - (1. - (t / 0.3).min(1.)).powi(2),
        Skin::Apple => 1. - (1. - (t / 0.6).min(1.)).powi(3),
    }
}
/// The orders look for a long time in a long list, which must not hold up the window.
fn work(jobs: &Jobs, uri: String, songs: &Songs, first: bool) {
    let Some(tempos) = songs.tempos.clone() else { return };
    let (jobs, list) = (jobs.clone(), songs.list.clone());
    tokio::task::spawn_blocking(move || {
        let all: Vec<(&str, Option<&Tempo>)> = list.iter().map(|t| t.uri.as_str()).zip(tempos.iter().map(Option::as_ref)).collect();
        let found = order::arrange(&all, first.then_some(0));
        let cost = |o: &mut dyn Iterator<Item = usize>| order::judge(o.map(|i| tempos[i].as_ref())).1;
        // What fits already stays as it is.
        let own = cost(&mut (0..all.len())) <= cost(&mut found.iter().copied()) + 0.01;
        let own = own && tempos.iter().skip_while(|t| t.is_some()).all(Option::is_none);
        jobs.send(Event::Care(care::News::Arranged(uri, first, if own { (0..all.len()).collect() } else { found })));
        tray::wake()
    });
}
impl Songs {
    fn of(l: &PlaylistPage) -> Self {
        let n = l.tracks.len();
        Self {
            list: l.tracks.clone().into(),
            whole: l.uids.len() == n,
            tempos: None,
            orders: [None, None],
            asked: [false; 2],
            from: (0..n).map(|i| i as f32).collect(),
            order: (0..n).collect(),
            since: f64::MIN,
        }
    }
    fn known(&self) -> usize {
        self.tempos.iter().flatten().flatten().count()
    }
    /// How many songs fit after the one before, in the order that is shown.
    fn fits(&self) -> usize {
        self.tempos.as_ref().map_or(0, |t| order::judge(self.order.iter().map(|i| t[*i].as_ref())).0)
    }
    /// Sends the songs to the places they have in `order`, from where they are now.
    fn turn(&mut self, order: Vec<usize>, now: f64) {
        if self.order == order {
            return;
        }
        let k = way((now - self.since).min(9.) as f32);
        for (place, i) in self.order.iter().enumerate() {
            self.from[*i] = lerp(self.from[*i], place as f32, k)
        }
        (self.order, self.since) = (order, now)
    }
}
impl Arrange {
    pub fn head(&self) -> (String, String, f32) {
        let tall = self.songs.as_ref().map_or(330., |s| if s.tempos.is_some() && s.known() < FEW { 330. } else { (s.list.len() as f32 * LINE + 250.).clamp(330., 640.) });
        (tr("Smart order").into(), self.name.clone(), tall)
    }
}
impl Desk {
    pub fn open_arrange(&mut self, ctx: &mut Context, uri: &str, name: &str) {
        self.ensure(&Route::item(uri));
        self.open_sheet(ctx, What::Arrange(Arrange { uri: uri.into(), name: name.into(), came: ctx.time, songs: None, first: false, new: true }))
    }
    /// The way to it next to Mix, while that is on: there the order of the songs is heard.
    pub fn order_beside(&mut self, ui: &mut Ui, a: Rect, uri: &str, name: &str, shown: bool) {
        let t = ui.ctx.animate_bool(ui.make_id("order-beside"), shown, motion::SWIFT).clamp(0., 1.);
        if t < 0.01 {
            return;
        }
        let (label, old, enabled) = (tr("Smart order"), ui.opacity, ui.enabled);
        (ui.opacity, ui.enabled) = (old * t, enabled && shown);
        let a = a.translate(vec2(-10. * (1. - t), 0.));
        let pressed = match css::skin() {
            Skin::Glass => icon(ui, "smart-order", a, Icon::Wave, label, false),
            Skin::Spotify => pill(ui, "smart-order", a, label, Some(Icon::Wave), false),
            Skin::Apple => apple::round(ui, "smart-order", a.center(), 36., Icon::Wave, label, false),
        };
        (ui.opacity, ui.enabled) = (old, enabled);
        if pressed {
            self.open_arrange(ui.ctx, uri, name)
        }
    }
    pub fn arranged(&mut self, ctx: &mut Context, list: &str, first: bool, order: Vec<usize>) {
        let Some(What::Arrange(a)) = self.v.sheet.as_mut().map(|s| &mut s.what) else { return };
        if let Some(s) = a.songs.as_mut().filter(|s| a.uri == list && s.list.len() == order.len()) {
            if a.new && a.first == first {
                s.turn(order.clone(), ctx.time)
            }
            s.orders[first as usize] = Some(order)
        }
    }
    /// Draws the songs in their new order. Returns whether that is all.
    pub fn arrange(&mut self, ui: &mut Ui, a: &mut Arrange) -> bool {
        if a.songs.is_none() {
            if let Some(Page::List(l)) = self.pages.get(&Route::item(&a.uri)).map(AsRef::as_ref) {
                (a.songs, a.came) = (Some(Songs::of(l)), ui.ctx.time)
            }
        }
        let Some(s) = a.songs.as_mut() else {
            let b = ui.available();
            if self.errors.contains_key(&Route::item(&a.uri)) {
                center(ui, b, tr("Couldn’t load this playlist"), 15., Weight::Regular, MUTED)
            } else {
                spinner(ui, b.center(), 1.)
            }
            return false;
        };
        if s.tempos.is_none() {
            self.want_tempos(&a.uri, s.list.len(), s.list.iter().map(|t| t.uri.as_str()));
            if self.tempos_come() {
                ui.ctx.request_repaint()
            } else {
                s.tempos = Some(s.list.iter().map(|t| self.tempo(&t.uri).cloned()).collect())
            }
        }
        if s.tempos.is_some() && s.known() < FEW {
            state(ui, Icon::Wave, tr("No tempos for these songs"), tr("Spotify knows the tempo and key of too few songs here to put them in order."), None);
            return false;
        }
        if s.tempos.is_some() && !std::mem::replace(&mut s.asked[a.first as usize], true) {
            work(&self.jobs, a.uri.clone(), s, a.first)
        }
        let (now, still) = (ui.ctx.time, ui.ctx.theme.reduce_motion);
        let found = s.orders[a.first as usize].is_some();

        // Which order is shown, and how well its songs go after each other.
        let top = row(ui, 32.);
        let labels = [tr("Order now"), tr("Smart order")];
        let mut x = 0.;
        let places = labels.map(|l| {
            let w = button_width(ui, l, 13., 26., 70.);
            x += w + 8.;
            (sub(top, x - w - 8., 0., w, 30.), l)
        });
        if let Some(n) = choose(ui, Choices::Chips, &places, 13., Some(a.new as usize)) {
            a.new = n == 1
        }
        let first = tr("Keep the first song");
        let w = button_width(ui, first, 13., 40., 60.);
        let wide = x + w <= top.width();
        let keep = if wide { sub(top, top.width() - w, 0., w, 30.) } else { sub(row(ui, 34.), 0., 2., w, 30.) };
        let (r, h) = hit(ui, "arrange-first", keep, first);
        if let Some(node) = ui.ctx.access_edit(r.id) {
            node.selected(a.first);
        }
        a.first ^= r.clicked();
        let on = ui.ctx.animate_bool(r.id.with("on"), a.first, picking::mark_motion());
        picking::mark(ui, vec2(keep.left() + 12., keep.center().y), 1., on, h, text_color());
        text_snug(ui, sub(keep, 30., 5., w - 30., 20.), first, 13., Weight::Medium, muted_color().lerp(text_color(), 0.5 * h + 0.5 * on.clamp(0., 1.)));

        let want = if a.new { s.orders[a.first as usize].clone() } else { Some((0..s.list.len()).collect()) };
        if let Some(want) = want {
            s.turn(want, now)
        }
        let line = row(ui, 34.);
        let all = s.list.len() - 1;
        let id = ui.make_id("arrange-fits");
        let share = ui.ctx.animate(id, s.fits() as f32 / all.max(1) as f32, Tuning::new(if css::spotify() { 0.3 } else { 0.6 }, 1.)).clamp(0., 1.);
        let bar = sub(line, 0., 27., line.width(), 4.);
        if s.tempos.is_some() {
            let said = tf("{fit} of {all} transitions fit", &[("fit", &((share * all as f32).round() as usize).to_string()), ("all", &all.to_string())]);
            let missing = s.list.len() - s.known();
            let said = if missing > 0 { format!("{said} · {}", i18n::tn("{count} song without a tempo goes last", "{count} songs without a tempo go last", missing as u64)) } else { said };
            text_snug(ui, sub(line, 0., 4., line.width(), 20.), &said, 13., Weight::Medium, muted_color());
            ui.painter().fill(bar, 2., Color::white(0.1));
            ui.painter().fill(sub(bar, 0., 0., bar.width() * share, 4.), 2., accent_color())
        }
        if !found || s.tempos.is_none() {
            sized_spinner(ui, vec2(line.right() - 10., line.top() + 13.), 0.9, 6.)
        }
        ui.space(6.);

        let foot = 54.;
        let (tall, age) = (ui.available_height() - foot, now - a.came);
        let since = (now - s.since).min(9.) as f32;
        let k = if still || since > 1.4 { 1. } else { way(since) };
        if k != 1. || since < 1.4 {
            ui.ctx.request_repaint()
        }
        ScrollArea::new().id("arrange").height(tall).fade(10., 22.).show(ui, |ui| {
            ui.spacing = 0.;
            let whole = row(ui, s.list.len() as f32 * LINE);
            let side = 40.;
            let seen = ui.clip.expand(LINE);
            let through = k.clamp(0., 1.);
            // Far away nothing can be followed with the eyes. Such a song goes out here while it comes in there.
            let far = |i: usize, to: f32| (s.from[i] - to).abs() > 9.;
            let spots = s.order.iter().enumerate().flat_map(|(place, i)| {
                let (from, to) = (s.from[*i], place as f32);
                let far = far(*i, to) && through < 1.;
                [Some((place, i, if far { to } else { lerp(from, to, k) }, if far { through } else { 1. })), far.then_some((place, i, from, 1. - through))]
            });
            for (place, i, y, shown) in spots.flatten() {
                let b = sub(whole, 0., y * LINE, whole.width(), LINE);
                if !b.intersects(&seen) {
                    continue;
                }
                let came = comes(ui, age, ((b.top() - ui.clip.top()) / LINE).max(0.) as usize);
                let b = b.translate(vec2(0., lerp(14., 0., came)));
                let t = &s.list[*i];
                let old = ui.opacity;
                ui.opacity *= shown * came.clamp(0., 1.);
                let art = sub(b, 6., (LINE - side) * 0.5, side, side);
                self.cover(ui, art, &t.art, false, Icon::Music);
                let tempo = s.tempos.as_ref().and_then(|t| t[*i].as_ref());
                words(ui, b, side + 18., 116., if t.title.is_empty() { tr("Untitled") } else { &t.title }, &t.artist_names, text_color());
                if let Some(tempo) = tempo {
                    let key = mixer::key_chip_width(ui, &tempo.key);
                    mixer::key_chip(ui, sub(b, b.width() - 6. - key, 0., key, b.height()), tempo);
                    right(ui, sub(b, b.width() - 110., 0., 68., b.height()), &tf("{bpm} BPM", &[("bpm", &(tempo.bpm.round() as u32).to_string())]), 12.5, Weight::Regular, MUTED)
                }
                // A song that fits hangs on the one before.
                let before = place.checked_sub(1).and_then(|p| s.tempos.as_ref()?[s.order[p]].as_ref());
                let there = ((through - 0.55) / 0.45).clamp(0., 1.);
                if there > 0. && before.zip(tempo).is_some_and(|(a, b)| order::fit(a, b).good()) {
                    let gap = LINE - side;
                    let bond = Rect::from_center_size(vec2(art.center().x, b.top()), vec2(lerp(2., 5., there), gap + 2.));
                    ui.painter().fill(bond, 2.5, accent_color().fade(there))
                }
                ui.opacity = old
            }
        });
        let b = row(ui, foot);
        let same = s.order.iter().enumerate().all(|(n, i)| n == *i);
        let new = s.orders[a.first as usize].as_ref();
        let ready = s.whole && new.is_some_and(|o| o.iter().enumerate().any(|(n, i)| n != *i));
        if new.is_some() && !ready && same {
            text_snug(ui, sub(b, 0., foot - 30., b.width() - 130., 20.), if s.whole { tr("These songs are in a good order already.") } else { tr("Wait for the current edit to finish") }, 13., Weight::Regular, MUTED)
        }
        let there = ui.ctx.animate_bool(ui.make_id("arrange-ready"), ready, Tuning::SMOOTH).clamp(0., 1.);
        let (enabled, old) = (ui.enabled, ui.opacity);
        (ui.enabled, ui.opacity) = (enabled && ready, old * lerp(OFF, 1., there));
        let label = tr("Save order");
        let w = button_width(ui, label, 14., 54., 120.);
        let saves = pill(ui, "arrange-save", sub(b, b.width() - w, foot - 38., w, 38.), label, Some(Icon::Check), true);
        (ui.enabled, ui.opacity) = (enabled, old);
        if let Some(order) = new.filter(|_| saves) {
            let songs: Vec<Track> = order.iter().map(|i| s.list[*i].clone()).collect();
            self.change(ui.ctx, Change::Put(a.uri.clone(), songs.into(), s.list.clone(), tr("Songs are in their new order")));
            // Sorted by something else, nobody would see it.
            self.extra.playlist_sort.insert(a.uri.clone(), PlaylistSortSetting::new(PlaylistSort::Custom));
            self.save()
        }
        saves
    }
}
