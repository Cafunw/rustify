//! The lyrics over the windows of other programs: the line that is sung, and what comes after it. The window
//! stays on top and where the listener put it, and lets the pointer through once it is locked.
use super::*;
use beside::{below_the_edge, settle, tool, Place, LYRICS};
use rust_glass::{animation::Spring, context::Cursor, geometry::lerp, text::TextLayout, Screen, WindowInfo, WindowPlace, WindowSpec};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use sung::{rest, rows, Row};
use verse::{clock, dots, Stack, Voice};

/// Sizes of the letters. [`Extras::desk_lyrics_size`] counts from the usual one.
const SIZES: [f32; 7] = [18., 22., 27., 33., 40., 49., 60.];
const USUAL: i8 = 2;
/// Width of the window until the listener changes it, and its least size.
const WIDTH: f32 = 760.;
const LEAST: (f32, f32) = (320., 64.);
/// From the edge of the window to the plate, for its shadow and for the hand that changes the size.
const EDGE: f32 = 8.;
/// From the edge of the plate to the words.
const PAD: Vec2 = Vec2 { x: 24., y: 12. };
/// Size of the lines that follow, next to the one that is sung.
const SMALL: f32 = 0.66;
/// Height of a line and the room between two, in em.
const LINE: f32 = 1.46;
const GAP: f32 = 0.16;
/// No more lines than this follow, however high the window is.
const MOST: usize = 4;
/// How long the name of a song without lyrics is there, and the last line once the music has stopped.
const STAYS: f64 = 4.;
/// How long all of it is there after it was switched on, so that it can be put in its place without music.
const FIRST: f64 = 6.;
/// How long it takes lines to come that are not the next ones, after a jump or for another song.
const COMES: f64 = 0.24;

/// The size of the letters after so many steps from the usual one.
fn letters(steps: i8) -> f32 {
    SIZES[(USUAL + steps).clamp(0, SIZES.len() as i8 - 1) as usize]
}
/// How high the window is for a line and the one after it.
fn tall(size: f32) -> f32 {
    (2. * (EDGE + PAD.y) + size * (LINE * (1. + SMALL) + GAP)).ceil()
}

#[derive(Default)]
pub struct Over {
    open: bool,
    /// Its place. The system keeps it once the window is there.
    at: Option<(i32, i32)>,
    /// The window has just opened.
    fresh: bool,
    /// It has another height. Where the screens end is only known a moment later.
    resized: bool,
    /// What there was when nothing was left to show. The window stays away until that is something else.
    rests: Option<u64>,
    /// Counts how often the listener asked for it, and what of that was drawn.
    asked: u32,
    heard: u32,
    /// It is shown until then, whatever plays.
    until: f64,
    /// The song and since when it plays.
    song: (String, f64),
    /// Music was heard while it was open, and since when it is paused.
    played: bool,
    paused: Option<f64>,
    /// Until when it says how to unlock it.
    hint: f64,
}

/// The words of a song, and when each of its rows is sung.
struct Words {
    page: Arc<Page>,
    rows: Rc<Vec<Row>>,
    readings: Option<Arc<Vec<rustify_core::readings::LineReading>>>,
}
impl Words {
    fn lyrics(&self) -> &lyrics::Lyrics {
        match &*self.page {
            Page::Lyrics(l) => l,
            _ => unreachable!("only made of lyrics"),
        }
    }
}
/// One of the rows as it is laid out. The first one of a song is its name.
struct Block {
    kind: Kind,
    height: f32,
    /// Smaller than wanted, where the window has no room for it.
    fits: f32,
}
enum Kind {
    Name([Option<Rc<TextLayout>>; 2]),
    Pause(usize),
    Sung(usize, Vec<Stack>),
}
/// What the rows after the line that is sung look like: how much each one is there, and how high all are.
#[derive(Debug, PartialEq)]
struct Stand {
    there: Vec<f32>,
    height: f32,
}
/// Lines of these heights, the first one being sung, in this much room.
fn stand(heights: &[f32], gap: f32, room: f32) -> Stand {
    let mut height = heights.first().copied().unwrap_or(0.);
    let mut there = vec![1.];
    let mut full = false;
    for h in heights.iter().skip(1) {
        // Music without words is not worth a line before its time.
        let next = height + gap + h * SMALL;
        if *h <= 0. || full || next > room + 0.5 {
            full |= *h > 0.;
            there.push(0.);
            continue;
        }
        height = next;
        let before = there.iter().filter(|t| **t > 0.).count() as f32;
        there.push((1. - 0.3 * (before - 1.)).max(0.2))
    }
    Stand { there, height }
}

impl Desk {
    /// What the settings say about them.
    pub fn overlay_settings(&mut self, ui: &mut Ui) {
        if !self.v.beside.floats() {
            return;
        }
        if self.setting_switch(ui, tr("Lyrics over other windows"), self.extra.desk_lyrics) {
            self.show_overlay(!self.extra.desk_lyrics);
            self.save()
        }
        if self.extra.desk_lyrics && self.setting_switch(ui, tr("Click through the lyrics"), self.extra.desk_lyrics_locked) {
            self.lock_overlay(!self.extra.desk_lyrics_locked);
            self.save()
        }
        let how = tr("They stay on top in a small window. Drag it where you like, and pull its edges to change its size.");
        library::setting_note(ui, how, !self.v.settings_query.trim().is_empty())
    }
    /// Switches the lyrics over other windows on or off.
    pub fn show_overlay(&mut self, on: bool) {
        self.extra.desk_lyrics = on && self.v.beside.floats();
        self.v.beside.lyrics.asked += 1
    }
    /// Lets the pointer through them, or no longer.
    pub fn lock_overlay(&mut self, on: bool) {
        self.extra.desk_lyrics_locked = on;
        self.v.beside.lyrics.asked += 1
    }
    /// What decides whether there is something to show.
    fn over_key(&self) -> u64 {
        let song = self.audio.now_playing.as_ref().map(|t| &t.uri);
        let words = song.and_then(|uri| self.pages.get(&Route::Lyrics(uri.clone()))).is_some_and(|p| synced(p));
        let mut h = DefaultHasher::new();
        (song, words, self.audio.is_on(), self.v.beside.lyrics.asked, self.extra.desk_lyrics).hash(&mut h);
        h.finish()
    }
    pub fn overlay_window(&mut self, screens: &dyn Fn() -> Vec<Screen>) -> Option<WindowSpec> {
        if !self.extra.desk_lyrics && !self.v.beside.lyrics.open {
            return None;
        }
        let (key, news, size) = (self.over_key(), self.news_beside(), letters(self.extra.desk_lyrics_size));
        let st = &mut self.v.beside.lyrics;
        let on = self.extra.desk_lyrics;
        // Nothing plays, and nobody asked to see it.
        let quiet = !st.open && !self.audio.is_on() && st.asked == st.heard;
        let idle = quiet || st.rests == Some(key);
        // What another device plays is only known while something is drawn here.
        let waits = idle && on && !self.v.connect_remote.is_empty();
        if !on && !st.open || idle && !waits {
            st.open = false;
            return None;
        }
        let place = self.extra.desk_lyrics_place;
        let size = place.map_or([WIDTH, tall(size)], |p| p.size);
        if !st.open {
            (st.open, st.fresh, st.resized, st.played) = (true, true, true, false);
            st.at = settle(&screens(), place, size, |s, [w, h]| {
                let up = (48. * s.scale) as i32;
                (s.free_at.0 + (s.free_size.0 as i32 - w) / 2, s.free_at.1 + s.free_size.1 as i32 - h - up)
            })
        }
        if let Some(at) = st.at.filter(|_| std::mem::take(&mut st.resized)) {
            let lower = below_the_edge(Place { at: at.into(), size }, &screens()).at;
            if lower != <[i32; 2]>::from(at) {
                st.at = Some(lower.into());
                if let Some(p) = &mut self.extra.desk_lyrics_place {
                    p.at = lower
                }
                self.v.beside.moved = Some(Instant::now())
            }
        }
        let st = &self.v.beside.lyrics;
        Some(WindowSpec {
            key: LYRICS,
            title: format!("Rustify: {}", tr("Lyrics")),
            size: size.into(),
            min_size: LEAST,
            at: st.at,
            see_through: true,
            on_top: true,
            click_through: self.extra.desk_lyrics_locked || waits,
            news: news ^ u64::from(st.asked),
            ..Default::default()
        })
    }
    pub fn overlay_moved(&mut self, place: WindowPlace) -> bool {
        let st = &mut self.v.beside.lyrics;
        let now = place.at.or(st.at);
        let new = Place { at: now.unwrap_or_default().into(), size: place.size.into() };
        let old = self.extra.desk_lyrics_place;
        let usual = [WIDTH, tall(letters(self.extra.desk_lyrics_size))];
        // Where it opened by itself is no choice of the listener.
        let same = now == st.at && new.size.iter().zip(old.map_or(usual, |p| p.size)).all(|(a, b)| (a - b).abs() < 1.);
        if place.filled || same {
            return false;
        }
        st.at = now;
        self.extra.desk_lyrics_place = Some(new);
        true
    }
    /// Makes the letters larger or smaller, and the window as high as they need. Its lower edge stays, unless there is no
    /// room above it.
    fn resize_overlay(&mut self, info: &WindowInfo<'_>, by: i8) {
        let was = self.extra.desk_lyrics_size;
        let steps = (was + by).clamp(-USUAL, SIZES.len() as i8 - 1 - USUAL);
        if steps == was {
            return;
        }
        self.extra.desk_lyrics_size = steps;
        let st = &mut self.v.beside.lyrics;
        let at = info.window.and_then(|w| w.outer_position().ok()).map_or(st.at.unwrap_or_default(), Into::into);
        let old = self.extra.desk_lyrics_place.map_or([WIDTH, tall(letters(was))], |p| p.size);
        let size = [old[0], tall(letters(steps)).max(LEAST.1)];
        let up = (size[1] - old[1]) as f64 * info.window.map_or(1., |w| w.scale_factor());
        let at = (at.0, at.1 - up.round() as i32);
        (st.at, st.resized) = (Some(at), true);
        self.extra.desk_lyrics_place = Some(Place { at: at.into(), size });
        self.save()
    }
    /// The words of the song that plays, once they are there and if it is known when they are sung.
    fn over_words(&mut self, ctx: &mut Context, song: &Track) -> Option<Words> {
        let key = Route::Lyrics(song.uri.clone());
        if song.uri.starts_with("spotify:track:") {
            self.ensure(&key)
        }
        let page = self.pages.get(&key).filter(|p| synced(p))?.clone();
        let Page::Lyrics(l) = &*page else { return None };
        let readings = self.readings(&song.uri, l);
        let id = Id::new("over-rows");
        let of = (Arc::as_ptr(&page) as usize, song.duration_ms);
        let kept = ctx.try_get::<((usize, u64), Rc<Vec<Row>>)>(id).filter(|k| k.0 == of);
        let rows = kept.map(|k| k.1).unwrap_or_else(|| {
            let all = Rc::new(rows(l, song.duration_ms));
            ctx.set(id, (of, all.clone()));
            all
        });
        (!rows.is_empty()).then_some(Words { page, rows, readings })
    }

    pub fn draw_overlay(&mut self, ctx: &mut Context, info: &WindowInfo<'_>) {
        // It is too small for messages.
        ctx.toasts_in_main = true;
        let (now, a) = (ctx.time, ctx.screen);
        let song = self.audio.now_playing.clone().filter(|t| t.narration.is_none());
        let words = song.as_ref().and_then(|t| self.over_words(ctx, t));
        let locked = self.extra.desk_lyrics_locked;
        let on = self.audio.is_on();
        let key = self.over_key();
        let st = &mut self.v.beside.lyrics;
        if std::mem::replace(&mut st.heard, st.asked) != st.asked {
            st.until = now + FIRST;
            if locked {
                st.hint = now + STAYS
            }
        }
        if st.fresh {
            // What was asked for while it was away counts from now on.
            st.fresh = false;
            ctx.set(Id::new("over"), Spring::new(0.))
        }
        let uri = song.as_ref().map_or("", |t| &t.uri);
        if st.song.0 != uri {
            st.song = (uri.to_owned(), now)
        }
        st.played |= on;
        let paused = if on { st.paused = None; now } else { *st.paused.get_or_insert(now) };
        let hover = !locked && (ctx.input.pointer.is_some() || ctx.any_active());
        // Until when it is there if nothing else happens.
        let ends = if on && words.is_some() { f64::INFINITY } else if on { st.song.1 + STAYS } else if st.played { paused + STAYS } else { 0. }.max(st.until);
        let wanted = self.extra.desk_lyrics && (hover || now < ends);
        if wanted && ends.is_finite() && now < ends {
            ctx.request_repaint_after(Duration::from_secs_f64(ends - now))
        }
        let pace = if css::spotify() { motion::SWIFT } else if css::apple() { Tuning::new(0.6, 1.) } else { Tuning::new(0.46, 0.78) };
        let shown = ctx.animate_bool(Id::new("over"), wanted, pace);
        if !wanted && shown < 0.004 {
            st.rests = Some(key);
            return;
        }
        st.rests = None;
        let hint = now < st.hint;
        if hint {
            ctx.request_repaint_after(Duration::from_secs_f64(st.hint - now))
        }
        let color = song.as_ref().map(|t| self.cover_color(Some((&t.art, t.color)))).unwrap_or(Color::hex(0x202028));
        let mut act = None;
        region(ctx, "over", a, |ui| {
            // Glass comes with a little swing, and the others only fade.
            let away = if css::spotify() || self.extra.reduce { 0. } else { 10. * (1. - shown) };
            ui.opacity = shown.clamp(0., 1.);
            let plate = if info.see_through { a.shrink(EDGE) } else { a };
            let plate = plate.translate(vec2(0., away));
            if !locked {
                act = chrome::frame(ui, false, a);
                if ui.ctx.cursor == Cursor::Default && ui.ctx.input.pointer.is_some_and(|p| plate.contains(p)) {
                    ui.ctx.cursor = Cursor::Grab
                }
            }
            let held = ui.ctx.animate_bool(ui.make_id("held"), hover, Tuning::SNAP).clamp(0., 1.);
            over_plate(ui, plate, color, held, 0., info.see_through);
            let area = plate.shrink2(PAD);
            ui.clip = ui.clip.intersect(plate);
            if locked && hint {
                let how = if tray::enabled() { tr("Clicks go through the lyrics now. You can turn that off in the tray or in the settings.") } else { tr("Clicks go through the lyrics now. You can turn that off in the settings.") };
                let l = clamp(ui, how, 17., Weight::Semibold, area.width(), 2);
                ui.painter().text(area.center() - l.size * 0.5, &l, WHITE);
                return;
            }
            self.over_lines(ui, area, song.as_ref(), words.as_ref());
            if held > 0.01 {
                self.over_tools(ui, plate, held, info)
            }
        });
        match act {
            Some(a @ (chrome::Action::Move | chrome::Action::Resize(_))) => chrome::obey(ctx, info.window.map(|w| &**w), a),
            // A double click.
            Some(chrome::Action::Maximize) => ctx.show_window(),
            _ => {}
        }
    }
    /// What is there for the pointer, in the upper right corner.
    fn over_tools(&mut self, ui: &mut Ui, plate: Rect, shown: f32, info: &WindowInfo<'_>) {
        const SIDE: f32 = 28.;
        let all = ui.opacity;
        ui.opacity = all * shown;
        let (w, h) = (4. * SIDE + 8., SIDE + 6.);
        let top = 6f32.min((plate.height() - h) * 0.5) - 4. * (1. - shown);
        let bar = sub(plate, plate.width() - w - 8., top, w, h);
        let corner = button_corner(h);
        ui.painter().shadow(bar, corner, 10., Color::black(0.35));
        ui.painter().fill(bar, corner, Color::hex(0x26262c));
        ui.painter().stroke(bar, corner, 1., Color::white(0.10));
        let at = |n: usize| sub(bar, 4. + n as f32 * SIDE, 3., SIDE, SIDE);
        if tool(ui, "smaller", at(0), Icon::Minus, tr("Smaller text"), false) {
            self.resize_overlay(info, -1)
        }
        if tool(ui, "larger", at(1), Icon::Plus, tr("Larger text"), false) {
            self.resize_overlay(info, 1)
        }
        if tool(ui, "lock", at(2), Icon::Lock, tr("Click through the lyrics"), false) {
            self.lock_overlay(true);
            self.save()
        }
        if tool(ui, "close", at(3), Icon::Close, tr("Close"), false) {
            self.show_overlay(false);
            self.save()
        }
        ui.opacity = all
    }
    fn over_block(&self, ui: &mut Ui, n: usize, size: f32, area: Rect, song: Option<&Track>, words: Option<&Words>) -> Block {
        let style = TextStyle::new(size).weight(Weight::Bold).wrap(area.width()).align(rust_glass::text::TextAlign::Center);
        let small = TextStyle { size: size * 0.62, weight: Weight::Semibold, ..style };
        let (kind, height) = match n.checked_sub(1).and_then(|n| Some((n, words?))) {
            None => {
                let title = song.map_or(tr("Lyrics show here while music plays"), |t| if t.title.is_empty() { tr("Untitled") } else { item_title(&t.uri, &t.title) });
                let by = song.map(|t| i18n::label(&t.artist_names)).filter(|s| !s.is_empty());
                let title = clamp(ui, title, size, Weight::Bold, area.width(), if by.is_some() { 1 } else { 2 });
                let by = by.map(|s| clamp(ui, s, small.size, Weight::Semibold, area.width(), 1));
                let height = title.size.y + by.as_ref().map_or(0., |l| l.size.y);
                (Kind::Name([Some(title), by]), height)
            }
            Some((n, w)) => {
                let (row, l) = (&w.rows[n], w.lyrics());
                let show = [!self.extra.no_furigana, self.extra.lyric_latin];
                let of = |ui: &mut Ui, i: usize, style: &TextStyle| Stack::new(ui, &l.lines[i].words, w.readings.as_ref().and_then(|r| r.get(i)), show, style);
                match row.line {
                    Some(i) => {
                        let mut all = vec![of(ui, i, &style)];
                        all.extend(row.also.iter().map(|(j, _)| of(ui, *j, &small)));
                        let height = all.iter().map(|s| s.height).sum();
                        (Kind::Sung(n, all), height)
                    }
                    None => (Kind::Pause(n), 0.),
                }
            }
        };
        let fits = (area.height() / height.max(1.)).min(1.);
        Block { kind, height: height * fits, fits }
    }
    /// The line that is sung and those after it. The next one grows into its place while the old one leaves.
    fn over_lines(&mut self, ui: &mut Ui, area: Rect, song: Option<&Track>, words: Option<&Words>) {
        let size = letters(self.extra.desk_lyrics_size).min(area.height() / 1.2);
        let gap = size * GAP;
        let playing = self.audio.is_playing();
        let now = clock(ui, self.audio.position_ms, playing, self.audio.speed()).saturating_add_signed(self.extra.offset as i64);
        let last = words.map_or(0, |w| w.rows.len());
        let sung = words.map_or(0, |w| w.rows.partition_point(|r| r.from <= now));
        let (id, time) = (ui.make_id("line"), ui.ctx.time);
        // Another song, other words, or a jump: those lines are not the next ones and only come into sight.
        let of = (song.map_or(0, |t| number(&t.uri)), words.map_or(0, |w| Arc::as_ptr(&w.page) as usize));
        let at: Spring = ui.ctx.try_get(id).unwrap_or(Spring::new(sung as f32));
        let seen = ui.ctx.try_get::<((u64, usize), f64)>(id.with("of"));
        let since = match seen {
            Some((was, since)) if was == of && (at.value - sung as f32).abs() < 1.6 => since,
            _ => {
                ui.ctx.set(id, Spring::new(sung as f32));
                time
            }
        };
        ui.ctx.set(id.with("of"), (of, since));
        let comes = if self.extra.reduce { 1. } else { ((time - since) / COMES).clamp(0., 1.) as f32 };
        if comes < 1. {
            ui.ctx.request_repaint()
        }
        let at = ui.ctx.animate(id, sung as f32, motion::tune(Move::Lyrics, Tuning::new(0.44, 0.9))).clamp(0., last as f32);
        let first = at.floor() as usize;
        let part = at - first as f32;
        let blocks: Vec<Block> = (first..=(first + MOST).min(last)).map(|n| self.over_block(ui, n, size, area, song, words)).collect();
        // Music without words has its dots, once it is its turn.
        let own = |b: &Block, near: f32| if matches!(b.kind, Kind::Pause(_)) { size * 1.2 * near } else { b.height * lerp(SMALL, 1., near) };
        // As it all stands with this line in its place.
        let still = |n: usize| {
            let mut heights: Vec<f32> = blocks[n..].iter().map(|b| b.height).collect();
            heights[0] = own(&blocks[n], 1.);
            stand(&heights, gap, area.height())
        };
        let (from, to) = (still(0), still(1.min(blocks.len() - 1)));
        let near = |n: usize| if n == 0 { 1. } else { (1. - (n as f32 - part)).clamp(0., 1.) };
        let height = lerp(from.height, to.height, part);
        let mut y = area.center().y - height * 0.5 - part * (own(&blocks[0], 1.) + gap);
        let all = ui.opacity * comes * comes * (3. - 2. * comes);
        let glass = !css::spotify() && !css::apple();
        let tint = if glass { song.and_then(|t| t.color).map(Color::hex).unwrap_or(accent_color()).lerp(WHITE, 0.82) } else { WHITE };
        let mode = if self.extra.reduce { LyricMode::Line } else { self.extra.lyric_mode };
        let mut wake: Option<u64> = words.and_then(|w| w.rows.get(sung)).map(|r| r.from.saturating_sub(now).max(1));
        for (n, b) in blocks.iter().enumerate() {
            let there = lerp(from.there.get(n).copied().unwrap_or(0.), n.checked_sub(1).and_then(|n| to.there.get(n)).copied().unwrap_or(0.), part);
            // What was sung is gone before the next line is in its place.
            let there = if n == 0 { (1. - part * 1.5).max(0.) } else if matches!(b.kind, Kind::Pause(_)) { near(n) } else { there };
            let (near, h) = (near(n), own(b, near(n)));
            let origin = vec2(area.center().x, y + h * 0.5);
            y += if h > 0. { h + gap * if matches!(b.kind, Kind::Pause(_)) { near } else { 1. } } else { 0. };
            if there < 0.004 {
                continue;
            }
            ui.opacity = all * there;
            let scale = lerp(SMALL, 1., near) * b.fits;
            let dim = tint.fade(lerp(0.66, 0.46, near));
            let bright = dim.lerp(WHITE, near);
            let top = origin.y - b.height / b.fits * 0.5;
            match &b.kind {
                Kind::Name([title, by]) => {
                    let mut y = top;
                    for (l, c) in [(title, WHITE), (by, Color::white(0.7))] {
                        let Some(l) = l else { continue };
                        ui.painter().text_scaled(vec2(origin.x - l.size.x * 0.5, y), l, c, scale, origin);
                        y += l.size.y
                    }
                }
                Kind::Pause(i) => {
                    let row = &words.expect("rows are of words").rows[*i];
                    let done = now.saturating_sub(row.from) as f32 / (row.until - row.from).max(1) as f32;
                    dots(ui, origin, size, done, near, dim, self.extra.reduce);
                    if playing && *i + 1 == sung {
                        wake = Some(if self.extra.reduce { 100 } else { 0 })
                    }
                }
                Kind::Sung(i, stacks) => {
                    let w = words.expect("rows are of words");
                    let (row, l) = (&w.rows[*i], w.lyrics());
                    let line = row.line.expect("a row that is sung");
                    let voices = std::iter::once((line, &row.words)).chain(row.also.iter().map(|(j, words)| (*j, words)));
                    let mut y = top;
                    let on = *i + 1 == sung;
                    for ((j, words), s) in voices.zip(stacks) {
                        s.sing(ui, y, &Voice {
                            text: &l.lines[j].words,
                            words,
                            now,
                            rtl: l.is_rtl,
                            whole: mode == LyricMode::Word,
                            moves: (mode != LyricMode::Line).then_some(if on { 1. } else { near }),
                            colors: [dim, if mode == LyricMode::Line { bright } else { WHITE }],
                            below: bright.fade(0.72),
                            origin,
                            scale,
                            side: 0.5,
                        });
                        y += s.height;
                        if let Some(ms) = rest(words, now).filter(|_| on && mode != LyricMode::Line) {
                            wake = Some(wake.map_or(ms, |w| w.min(ms)))
                        }
                    }
                }
            }
        }
        ui.opacity = all;
        if let Some(ms) = wake.filter(|_| playing) {
            ui.ctx.request_repaint_after(Duration::from_millis(ms.max(if self.extra.eco { 33 } else { 8 })))
        }
    }
}
/// Whether it is known when each line of these lyrics is sung.
fn synced(p: &Page) -> bool {
    matches!(p, Page::Lyrics(l) if l.sync_type != "UNSYNCED" && !l.lines.is_empty())
}
fn number(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}
/// What the words stand on, so that they can be read over anything. `held` is how much the pointer is on it,
/// and `dense` hides more of what is behind it, up to 1.
pub fn over_plate(ui: &mut Ui, a: Rect, cover: Color, held: f32, dense: f32, see_through: bool) {
    let mut p = ui.painter();
    let dark = Color::hex(0x0c0c10);
    if !see_through {
        p.fill(a, 0., cover.lerp(dark, 0.82));
        return p.stroke(a, 0., 1., Color::white(0.10 + 0.14 * held));
    }
    if css::spotify() {
        let c = cover.lerp(Color::BLACK, 0.62);
        p.shadow(a, 8., 8., Color::black(0.4));
        p.fill(a, 8., c.fade(lerp(0.93, 1., dense)));
        p.stroke(a, 8., 1., Color::white(0.12 * held))
    } else if css::apple() {
        p.shadow(a, 18., 8., Color::black(0.3));
        p.fill(a, 18., cover.lerp(dark, 0.86).fade(lerp(0.76 + 0.08 * held, 1., dense)));
    } else {
        p.shadow(a, 22., 8., Color::black(0.38));
        let alpha = lerp(0.80, 1., dense);
        p.gradient(a, 22., cover.lerp(dark, 0.68).fade(alpha), cover.lerp(dark, 0.90).fade(alpha), vec2(0.3, 1.));
        p.stroke(a, 22., 1., Color::white(0.16 + 0.14 * held))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_many_lines_follow_as_the_window_has_room_for() {
        assert_eq!(stand(&[30., 30., 30.], 5., 30.), Stand { there: vec![1., 0., 0.], height: 30. });
        let two = stand(&[30., 30., 30.], 5., 60.);
        assert_eq!((two.there, two.height), (vec![1., 1., 0.], 35. + 30. * SMALL));
        assert_eq!(stand(&[30., 30., 30.], 5., 90.).there, [1., 1., 0.7]);
        // A long line leaves out the one after it, and no later one comes in its place.
        assert_eq!(stand(&[30., 80., 10.], 5., 60.).there, [1., 0., 0.]);
        // Dots have no height before their time, and the line after them is the next one.
        assert_eq!(stand(&[30., 0., 30.], 5., 60.).there, [1., 0., 1.]);
        assert_eq!(stand(&[], 5., 60.).height, 0.);
    }

    #[test]
    fn a_line_and_the_next_one_fit_at_every_size() {
        for steps in -9..=9 {
            let size = letters(steps);
            let room = tall(size) - 2. * (EDGE + PAD.y);
            assert_eq!(stand(&[size * LINE, size * LINE], size * GAP, room).there, [1., 1.], "{size}");
        }
        assert_eq!((letters(0), letters(-9), letters(9)), (27., 18., 60.));
    }
}
