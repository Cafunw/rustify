//! The drawer and the stage share the playback timeline and highlight settings.
use super::*;
use rust_glass::{
    geometry::smoothstep,
    text::TextLayout,
    animation::Spring,
    widgets::scroll::{restore_scroll_offset, scroll_offset, scroll_on, scroll_position, scroll_to},
};
use rustify_core::readings::{self, LineReading};
use std::rc::Rc;
use sung::{look_of, looks, rest, rows, Row};

/// Kana above the words, in em of the line.
const RUBY: f32 = 0.42;
/// Part of the panel on the right that stays free below the last line in the Apple Music version. The
/// lyrics cannot be scrolled further than that.
const PANEL_REST: f32 = 0.3;
/// Lines are this much further apart where kana stand between them.
const RUBY_LEADING: f32 = 1.5;

/// The player tells its position 40 times a second, which light that moves over a letter shows.
/// This goes on evenly in between, `speed` times as fast as other clocks.
pub fn clock(ui: &mut Ui, pos: u64, playing: bool, speed: f32) -> u64 {
    let (id, time) = (ui.make_id("clock"), ui.ctx.time);
    let ms = match ui.ctx.try_get::<(f64, f64)>(id) {
        Some((ms, at)) if playing => steady(ms, (time - at) * 1000. * speed as f64, pos as f64),
        _ => pos as f64,
    };
    ui.ctx.set(id, (ms, time));
    ms as u64
}
/// A covered surface can miss all frames, so a frame number alone does not
/// tell whether the lyrics have just come into view.
fn lyrics_reappeared(last: Option<(u64, f64)>, frame: u64, time: f64, playing: bool) -> bool {
    last.is_none_or(|(f, at)| f.saturating_add(1) < frame || playing && time - at > 0.75)
}

fn steady(shown: f64, passed: f64, told: f64) -> f64 {
    let off = told - shown - passed;
    // After a seek the player waits at one place until that is heard, and so does this.
    if off.abs() > 250. { told } else { (shown + passed + off * 0.12).min(told + 60.).max(shown) }
}

/// Asks for the next frame of words that light up, in `ms` and not before `least`.
pub fn next_light(ctx: &mut Context, ms: u64, least: Duration) {
    match Duration::from_millis(ms).max(least) {
        Duration::ZERO => ctx.request_repaint(),
        wait => ctx.request_repaint_after(wait),
    }
}
impl Desk {
    /// The least time between two frames of them.
    pub fn light_gap(&self) -> Duration {
        if self.extra.eco { Duration::from_millis(33) } else { self.pace.calm() }
    }
}

/// A line with what stands above and below it.
pub struct Stack {
    pub main: Rc<TextLayout>,
    /// Where what stands below begins.
    base: f32,
    /// First and last byte, where it goes, and the kana.
    ruby: Vec<(usize, usize, Vec2, Rc<TextLayout>)>,
    latin: Option<Rc<TextLayout>>,
    pub height: f32,
}
/// How the words of a [`Stack`] are sung.
pub struct Voice<'a> {
    pub text: &'a str,
    pub words: &'a [sung::Word],
    pub now: u64,
    pub rtl: bool,
    /// Words light up at once instead of from one end to the other.
    pub whole: bool,
    /// How much the letters move while they are sung. `None` lights the line without its words.
    pub moves: Option<f32>,
    /// Not sung yet, and sung.
    pub colors: [Color; 2],
    /// Of what stands below in Latin letters.
    pub below: Color,
    /// The line is scaled around this point, where its beginning is with a `side` of 0, and its end with 1.
    pub origin: Vec2,
    pub scale: f32,
    pub side: f32,
}
impl Stack {
    /// What a line says in another language, below everything else.
    fn meaning(ui: &mut Ui, words: &str, style: &TextStyle) -> Rc<TextLayout> {
        ui.layout_text(words, &TextStyle { size: (style.size * 0.58).max(13.), weight: Weight::Semibold, ..*style })
    }
    pub fn new(ui: &mut Ui, words: &str, reading: Option<&LineReading>, show: [bool; 2], style: &TextStyle) -> Self {
        let size = style.size;
        let kana = reading.map_or(&[][..], |r| if show[0] { &r.ruby } else { &[] });
        let main = ui.layout_text(words, &if kana.is_empty() { *style } else { style.leading(RUBY_LEADING) });
        let small = TextStyle::new(size * RUBY).weight(Weight::Bold);
        let mut ruby = Vec::with_capacity(kana.len());
        for r in kana {
            let Some((a, b)) = main.span(r.start, r.end) else { continue };
            let l = ui.layout_text(&r.text, &small);
            let (_, top, height) = main.caret(r.start);
            ruby.push((r.start, r.end, vec2((a + b - l.size.x) * 0.5, top + height * 0.5 - size * 0.46 - l.size.y), l))
        }
        let below = TextStyle { size: (size * 0.52).max(12.), weight: Weight::Semibold, ..*style };
        let latin = reading.filter(|r| show[1] && !r.roman.is_empty()).map(|r| ui.layout_text(&r.roman, &below));
        // The last line has no kana below it that need room.
        let base = main.size.y.max(size) - if ruby.is_empty() { 0. } else { size * 0.24 };
        let height = base + latin.as_ref().map_or(0., |l| l.size.y);
        Self { main, base, ruby, latin, height }
    }
    /// Draws it from `top` down.
    pub fn sing(&self, ui: &mut Ui, top: f32, v: &Voice) {
        let left = |l: &TextLayout| v.origin.x - l.size.x * v.side;
        let at = vec2(left(&self.main), top);
        let Voice { text, colors, scale, origin, .. } = *v;
        if let Some(moves) = v.moves {
            let mut looks = looks(v.words, text, &self.main, v.now, v.rtl, v.whole);
            for l in &mut looks {
                (l.1.lift, l.1.grow) = (l.1.lift * moves, l.1.grow * moves)
            }
            ui.painter().text_sung(at, &self.main, colors, scale, origin, |byte| look_of(&looks, byte));
            for (start, end, to, kana) in &self.ruby {
                // Kana go with the kanji they stand over.
                let word = &text[*start..*end];
                let count = word.chars().count();
                let below = |byte: usize| {
                    let x = kana.span(byte, byte + 1).map_or(0., |s| (s.0 + s.1) * 0.5 / kana.size.x.max(1.));
                    let n = ((x * count as f32) as usize).min(count - 1);
                    start + word.char_indices().nth(n).map_or(0, |c| c.0)
                };
                ui.painter().text_sung(at + *to, kana, colors, scale, origin, |byte| look_of(&looks, below(byte)).beside(to.x, RUBY))
            }
        } else {
            ui.painter().text_scaled(at, &self.main, colors[1], scale, origin);
            for (_, _, to, kana) in &self.ruby {
                ui.painter().text_scaled(at + *to, kana, colors[1], scale, origin)
            }
        }
        if let Some(l) = &self.latin {
            ui.painter().text_scaled(vec2(left(l), at.y + self.base), l, v.below, scale, origin)
        }
    }
}

/// Three dots that light up one after the other until the singing goes on.
pub fn dots(ui: &mut Ui, at: Vec2, size: f32, part: f32, shown: f32, dim: Color, still: bool) {
    let r = size * 0.14;
    for k in 0..3 {
        let x = (part * 3. - k as f32).clamp(0., 1.);
        let hop = if still { 0. } else { (x * std::f32::consts::PI).sin() };
        let c = at + vec2((k as f32 - 1.) * size * 0.46, -hop * size * 0.14);
        let r = r * (1. + hop * 0.22) * shown;
        ui.painter().fill(Rect::from_center_size(c, Vec2::splat(r * 2.)), r, dim.lerp(WHITE, x * x * (3. - 2. * x)).fade(shown))
    }
}

/// Where the lyrics are while the song goes back to the start of its line: how far all of them are off, how far the
/// line is that will be sung, and how much of its light there is. `t` is 1 when that is over.
fn came_back(t: f32, height: f32, size: f32, rtl: bool) -> (f32, Vec2, f32) {
    if t == 1. {
        return (0., Vec2::ZERO, 1.);
    }
    let left = 1. - t;
    match css::skin() {
        // Its light comes up with it.
        Skin::Glass => (0., vec2(0., size * 0.6 * left), t.clamp(0., 1.)),
        Skin::Spotify => (0., vec2(size * if rtl { 1.2 } else { -1.2 } * left, 0.), 1.),
        // They were at the next one already.
        Skin::Apple => (-height * left, Vec2::ZERO, ((t - 0.4) / 0.6).clamp(0., 1.)),
    }
}

/// A quiet switch below the lyrics. It breathes while what it turns on is on its way.
fn chip(ui: &mut Ui, key: &str, a: Rect, label: &str, on: bool, busy: bool) -> bool {
    let (r, h) = hit(ui, key, a, label);
    let mut t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
    let busy = ui.ctx.animate_bool(r.id.with("busy"), busy, Tuning::SMOOTH).clamp(0., 1.);
    if busy > 0.01 {
        let wave = if ui.ctx.theme.reduce_motion { 0.5 } else { 0.5 + 0.5 * (ui.ctx.time as f32 * 5.).sin() };
        t *= 1. - busy * 0.75 * wave;
        ui.ctx.request_repaint()
    }
    let gel = PressEffect::update(ui.ctx, &r, 1.);
    let corner = button_corner(gel.rect.height());
    let mut p = ui.painter();
    p.fill(gel.rect, corner, Color::white(0.08 + 0.07 * h + 0.17 * t));
    touch_light(&mut p, &gel, corner, 0.2);
    button_words(ui, a.expand2(vec2(4., 0.)), &gel, label, None, 12., Weight::Semibold, Color::white(0.62 + 0.38 * h.max(t)));
    r.clicked()
}

impl Desk {
    /// How the lines of a song are read, once that is worked out.
    pub fn readings(&mut self, uri: &str, l: &lyrics::Lyrics) -> Option<Arc<Vec<LineReading>>> {
        let (furigana, latin) = readings::wanted(l.lines.iter().map(|l| l.words.as_str()));
        if !(furigana && !self.extra.no_furigana || latin && self.extra.lyric_latin) {
            return None;
        }
        if let Some(found) = self.v.readings.get(uri) {
            return found.clone();
        }
        if self.v.readings.len() >= 60 {
            self.v.readings.clear()
        }
        self.v.readings.insert(uri.to_owned(), None);
        self.jobs.readings(uri.to_owned(), l.lines.iter().map(|l| l.words.clone()).collect());
        None
    }
    /// Who wrote the lyrics down, and how they can be read.
    fn verse_foot(&mut self, ui: &mut Ui, a: Rect, uri: &str, l: &lyrics::Lyrics, flat: bool) {
        let provider = l.provider_display_name.as_deref().or(l.provider.as_deref()).unwrap_or(tr("Lyrics"));
        let (furigana, latin) = readings::wanted(l.lines.iter().map(|l| l.words.as_str()));
        let (means, busy) = self.translation_state(uri, l);
        let chips = [(furigana, tr("Furigana"), !self.extra.no_furigana), (latin, tr("Romanization"), self.extra.lyric_latin), (means, tr("Translation"), self.extra.translate)];
        let mut chips: Vec<_> = chips.into_iter().enumerate().filter(|c| c.1 .0).map(|(n, c)| (n, c.1, ui.ctx.measure(c.1, 12., Weight::Semibold).x + 20., c.2)).collect();
        // The button for lines that repeat keeps its size.
        let round = if l.sync_type != "UNSYNCED" && self.plays_words(uri) { 36. } else { 0. };
        let mut taken = chips.iter().map(|c| c.2 + 6.).sum::<f32>() + round;
        if taken > a.width() {
            // All of them in a narrow panel. Their words get smaller.
            let less = (a.width() - round) / (taken - round);
            chips.iter_mut().for_each(|c| c.2 = (c.2 + 6.) * less - 6.);
            taken = a.width()
        }
        let (size, color) = if flat { (13., Color::white(0.7)) } else { (12., MUTED) };
        let wide = (ui.ctx.measure(provider, size, Weight::Medium).x + 2.).min((a.width() - taken - 12.).max(0.));
        let mut x = if flat { 6. } else { (a.width() - wide - taken) * 0.5 };
        text(ui, sub(a, x, 0., wide, a.height()), provider, size, Weight::Medium, color);
        x = if flat { a.width() - taken } else { x + wide };
        let mut pressed = None;
        for (n, label, w, on) in chips {
            if chip(ui, label, sub(a, x + 6., a.height() * 0.5 - 12., w, 24.), label, on, n == 2 && busy) {
                pressed = Some(n)
            }
            x += w + 6.
        }
        if round > 0. {
            self.lines_chip(ui, sub(a, x + 6., a.height() * 0.5 - 12., round - 6., 24.))
        }
        match pressed {
            Some(0) => self.extra.no_furigana ^= true,
            Some(1) => self.extra.lyric_latin ^= true,
            Some(_) => return self.toggle_translation(),
            None => return,
        }
        self.save()
    }
    pub fn verse(&mut self, ui: &mut Ui, a: Rect, song: &Track, pos: u64, big: bool) {
        self.verse_in(ui, a, song, pos, big, None)
    }
    /// The preview starts with the current line. The expandable Apple Music card centers it
    /// and supports seeking when open.
    pub fn verse_card(&mut self, ui: &mut Ui, a: Rect, song: &Track, pos: u64, open: bool) {
        self.verse_in(ui, a, song, pos, false, Some(open))
    }
    fn verse_in(&mut self, ui: &mut Ui, a: Rect, song: &Track, pos: u64, big: bool, card: Option<bool>) {
        let key = Route::Lyrics(song.uri.clone());
        if song.uri.starts_with("spotify:track:") {
            self.ensure(&key)
        }
        let page = self.pages.get(&key).cloned();
        let Some(Page::Lyrics(l)) = page.as_deref() else {
            if self.loading.contains_key(&key) {
                spinner(ui, a.center(), 1.);
                return;
            }
            if css::apple() {
                return Self::no_lyrics_apple(ui, a);
            }
            center(ui, a, tr("Lyrics unavailable"), 21., Weight::Bold, WHITE);
            if song.uri.starts_with("spotify:track:")
                && pill(
                    ui,
                    "retry",
                    Rect::from_center_size(a.center() + vec2(0., 54.), vec2(112., 36.)),
                    tr("Retry"),
                    Some(Icon::Refresh),
                    false,
                )
            {
                self.reload(key)
            }
            return;
        };
        let found = self.readings(&song.uri, l);
        let (means, means_on) = self.translation(&song.uri, l);
        let show = [!self.extra.no_furigana, self.extra.lyric_latin];
        let synced = l.sync_type != "UNSYNCED";
        let playing = self.audio.is_playing();
        let width = a.width().min(1380.);
        // Something that slides in is a fraction of a point wider in one frame than in the next. The lines
        // must not be laid out anew for that.
        let wide_id = ui.make_id(("verse-width", big, card.is_some()));
        let laid_width = ui.ctx.try_get::<f32>(wide_id).filter(|w| (w - width).abs() < 1.).unwrap_or(width);
        ui.ctx.set(wide_id, laid_width);
        // Left aligned on the color of the cover, and what is sung stays white.
        let flat = big && css::spotify();
        let preview = card.is_some() && !css::apple();
        // Large and on the left, everything but the line that is sung faint.
        let music = big && css::apple();
        // Black text needs a cover that is bright enough, and the big player is dark at the bottom.
        let dark = self.v.expanded || self.v.visual.open || css::see_through() || self.cover_color(Some((&song.art, song.color))).luma() < 0.36;
        let size = if flat {
            (laid_width * 0.034).clamp(24., 48.)
        } else if music {
            (laid_width * 0.062).clamp(26., 46.)
        } else if big {
            (laid_width * 0.045).clamp(29., 64.)
        } else if card.is_some() && !preview {
            18.
        } else {
            20.
        } * [0.85, 1., 1.16][self.extra.lyric_size.min(2)];
        let centered = big && !flat && !music;
        // How far down the line that is sung stands.
        let full = a.height() - if card.is_some() { 0. } else { 34. };
        let panel = css::apple() && !big;
        let focus = if preview { 0. } else if card.is_some() { 0.5 } else if music { 0.36 } else if panel { 0.3 } else { 0.5 };
        let wrap = if preview { (laid_width - 12.) / 1.065 } else { laid_width * if big { 0.83 } else { 0.90 } };
        let style = TextStyle::new(size).weight(Weight::Bold).wrap(wrap).align(if centered {
            TextAlign::Center
        } else if l.is_rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
        });
        let small_style = TextStyle { size: size * 0.72, weight: Weight::Semibold, ..style };
        let b = rect(a.center().x - width * 0.5, a.top(), width, full);
        let paper = card.map(|_| self.cover_color(Some((&song.art, song.color))).lerp(Color::WHITE, 0.72));
        let back = self.stepped_back(ui.ctx);
        let done = ui.in_rect(("verse", &song.uri, big, card.is_some()), b, |ui| {
            let now = clock(ui, pos, playing, self.audio.speed()).saturating_add_signed(self.extra.offset as i64);
            let source = (Arc::as_ptr(page.as_ref().unwrap()) as usize, found.as_ref().map_or(0, |r| Arc::as_ptr(r) as usize));
            let metric = ui.make_id(("metric", wrap.to_bits(), size.to_bits(), source, show, song.duration_ms));
            // What moves is kept apart from that, so it goes on when the lines are laid out anew.
            let id = ui.make_id(("motion", source.0));
            let frame = ui.ctx.frame;
            // The song went on while the lines were not shown. They come at their place, instead of going there
            // while the panel or the player around them still moves.
            let time = ui.ctx.time;
            let previous: Option<(u64, f64)> = ui.ctx.try_get(id.with("last-drawn"));
            let new_view = previous.is_none_or(|(f, _)| f.saturating_add(1) < frame);
            let fresh = lyrics_reappeared(previous, frame, time, playing);
            ui.ctx.set(id.with("last-drawn"), (frame, time));
            let pad = size * if preview { 0.58 } else { 0.78 };
            let voice_gap = size * 0.24;
            let reading = |i: usize| found.as_ref().and_then(|r| r.get(i));
            // The rows and how high they are while they are shown.
            let laid: Rc<Vec<(Row, f32)>> = ui.ctx.try_get(metric).unwrap_or_else(|| {
                let height = |r: &Row| match r.line {
                    Some(i) => {
                        let mut h = Stack::new(ui, &l.lines[i].words, reading(i), show, &style).height;
                        for (j, _) in &r.also {
                            h += voice_gap + Stack::new(ui, &l.lines[*j].words, reading(*j), show, &small_style).height;
                        }
                        h
                    }
                    None => size * 1.28,
                };
                let heights: Vec<f32> = rows(l, song.duration_ms).iter().map(height).collect();
                let v = Rc::new(rows(l, song.duration_ms).into_iter().zip(heights).map(|(r, h)| (r, h + pad)).collect::<Vec<_>>());
                ui.ctx.set(metric, v.clone());
                v
            });
            if laid.is_empty() {
                return false;
            }
            // How far the translation is there, and the room that each row has for it then. Lyrics that come into
            // sight have it already.
            let meaning = |i: usize| means.as_ref().and_then(|t| t.lines.get(i)).filter(|w| !w.is_empty());
            let means_id = id.with("means");
            let on = means_on && means.is_some();
            if fresh {
                ui.ctx.set(means_id, Spring::new(on as u8 as f32))
            }
            let before = ui.ctx.try_get::<Spring>(means_id).map_or(0., |s| s.value).clamp(0., 1.);
            let shown = ui.ctx.animate_bool(means_id, on, motion::tune(Move::Lyrics, Tuning::SMOOTH)).clamp(0., 1.);
            let below: Rc<Vec<f32>> = if shown.max(before) == 0. {
                Rc::new(vec![0.; laid.len()])
            } else {
                let key = metric.with(means.as_ref().map_or(0, |t| Arc::as_ptr(t) as usize));
                ui.ctx.try_get(key).unwrap_or_else(|| {
                    let mut room = |i: usize, style: &TextStyle| meaning(i).map_or(0., |w| Stack::meaning(ui, w, style).size.y);
                    let all = laid.iter().map(|(r, _)| r.line.map_or(0., |i| room(i, &style) + r.also.iter().map(|(j, _)| room(*j, &small_style)).sum::<f32>()));
                    let v = Rc::new(all.collect::<Vec<_>>());
                    ui.ctx.set(key, v.clone());
                    v
                })
            };
            let active = if synced { laid.partition_point(|r| r.0.from <= now).checked_sub(1) } else { None };
            let fade = (b.height() * 0.22).min(size * 2.7);
            // Dots take no room before and after their time.
            let height_at = |n: usize, t: f32| if laid[n].0.line.is_some() || active == Some(n) { laid[n].1 + below[n] * t } else { 0. };
            // Lines that repeat have their buttons below them.
            let held = if synced && card.is_none() { self.lines_held(ui, id, &song.uri, &laid, b.width() - 16., fresh) } else { None };
            let height = |n: usize| height_at(n, shown) + held.as_ref().filter(|h| h.last == n).map_or(0., |h| h.room);
            let (lead, tail) = if synced { (if css::apple() { fade * 0.3 } else { (b.height() - size - pad).max(0.) * focus }, (b.height() - height(laid.len() - 1).max(laid.last().unwrap().1)).max(0.) * (1. - focus)) } else { (0., 0.) };
            // The preview can move even the last line to the top. The expandable card
            // leaves room for its button instead.
            let (lead, tail) = if preview { (0., b.height()) } else if card.is_some() { (0., 46.) } else { (lead, if panel { b.height() * PANEL_REST } else { tail }) };
            let manual = ui.make_id("manual");
            if card.is_none() && ui.ctx.input.scroll.y != 0. && ui.pointer_in(b) {
                ui.ctx.set(manual, ui.ctx.time + 3.)
            }
            // Lyrics that come into sight are at their line already and have it lit. Only one that
            // comes next rolls and lights up.
            if fresh {
                // A slow frame while the user is scrolling is not proof the
                // view was hidden. Keep their short manual-scroll grace period.
                if new_view || ui.ctx.try_get::<f64>(manual).is_none_or(|at| at <= time) {
                    ui.ctx.set(manual, 0f64);
                }
                for n in 0..laid.len() {
                    ui.ctx.set(id.with(("focus", n)), Spring::new((active == Some(n)) as u8 as f32))
                }
            }
            let resume = ui.ctx.try_get::<f64>(manual).unwrap_or(0.);
            let n = active.unwrap_or(0);
            // While the lines move apart for the translation, the one that is sung stays where it is, or the one
            // that is read.
            if before != shown && !fresh {
                let (to, at) = (scroll_offset(ui, "lines"), scroll_position(ui, "lines"));
                let still = if synced && ui.ctx.time >= resume {
                    n
                } else {
                    let (mut y, mid) = (lead, at.y + b.height() * 0.4);
                    (0..laid.len()).find(|n| {
                        y += height_at(*n, before);
                        y > mid
                    }).unwrap_or(laid.len() - 1)
                };
                let place = |t: f32| (0..still).map(|n| height_at(n, t)).sum::<f32>() + height_at(still, t) * focus;
                let by = vec2(0., if at.y <= 0. && !synced { 0. } else { place(shown) - place(before) });
                restore_scroll_offset(ui, "lines", at + by);
                if (to - at).length() > 0.5 {
                    scroll_on(ui, "lines", to + by)
                }
            }
            if card.is_none() && self.v.lines.touched() {
                ui.ctx.set(manual, ui.ctx.time + 0.3)
            }
            // Close to an end the lines that are being chosen come along.
            let pull = std::mem::take(&mut self.v.lines.pull);
            if held.is_some() && pull != 0. {
                let at = scroll_position(ui, "lines") + vec2(0., pull * 460. * ui.ctx.dt.min(0.05));
                restore_scroll_offset(ui, "lines", at)
            }
            // All of the lines that repeat stay where they are if they can be seen at once.
            let whole = held.as_ref().filter(|h| h.on).map(|h| (h, (h.first..=h.last).map(height).sum::<f32>() + h.wants - h.room)).filter(|h| h.1 < b.height() * 0.88);
            let aim = whole.map_or(n, |(h, _)| laid.len() * (h.first + 1) + h.last);
            // The line and the layout it was scrolled to.
            let last = ui.ctx.try_get::<(usize, Id)>(id.with("last")).filter(|l| !fresh && l.1 == metric).map(|l| l.0);
            // While a card grows the line goes along with its middle.
            let grown = card.is_some() && ui.ctx.try_get::<f32>(id.with("height")).is_some_and(|h| h != b.height());
            ui.ctx.set(id.with("height"), b.height());
            let follow = synced && ui.ctx.time >= resume && (last != Some(aim) || resume > 0. || grown);
            if follow {
                let (first, tall) = whole.map_or((n, height(n)), |(h, tall)| (h.first, tall));
                let y = (lead + (0..first).map(height).sum::<f32>() + (tall - b.height()) * focus).max(0.);
                // The last lines light up where they are.
                let end = lead + (0..laid.len()).map(height).sum::<f32>() + tail - b.height();
                let y = if panel { y.min(end.max(0.)) } else { y };
                if last.is_none() || grown {
                    restore_scroll_offset(ui, "lines", vec2(0., y));
                    ui.ctx.request_repaint()
                } else {
                    scroll_to(ui, "lines", vec2(0., y))
                }
                ui.ctx.set(id.with("last"), (aim, metric));
                ui.ctx.set(manual, 0f64)
            }
            let mode = if preview || self.extra.reduce { LyricMode::Line } else { self.extra.lyric_mode };
            let tint = song.color.map(Color::hex).unwrap_or(accent_color()).lerp(WHITE, 0.80);
            let mut next = laid.get(active.map_or(0, |n| n + 1)).map(|r| r.0.from.saturating_sub(now).max(1));
            let mut wake = |ms: u64| next = Some(next.map_or(ms, |n| n.min(ms)));
            let mut tools = None;
            // Two bars next to each other, that of the page and one here, are one too many.
            let above = if card.is_some() { 6. } else if css::apple() { fade * 0.5 } else { fade };
            let end = if preview { 28. } else if card.is_some() { 44. } else { fade };
            ScrollArea::new().id("lines").speed(motion::speed(Move::Lyrics)).bars(!css::apple() && card.is_none()).height(b.height()).fade(above, end).show(ui, |ui| {
                ui.spacing = 0.;
                ui.space(lead);
                let top = ui.next_pos().y;
                let lies = loops::Laid {
                    view: b,
                    top,
                    height: &height,
                    pad,
                    rows: &laid,
                    // The words of the chosen lines, as large as they get while they are sung.
                    wide: held.as_ref().map_or(0., |h| {
                        let words = laid[h.first..=h.last].iter().filter_map(|r| r.0.line).map(|i| ui.layout_text(&l.lines[i].words, &style).size.x);
                        words.fold(0., f32::max) * if self.extra.reduce { 1. } else if flat { 1.07 } else if big { 1.12 } else { 1.065 }
                    }),
                    side: if centered { 0.5 } else if l.is_rtl { 1. } else { 0. },
                };
                let choosing = synced && card.is_none() && self.lines_chosen(ui, &song.uri, &lies, active);
                let block = held.as_ref().map(|h| self.lines_ground(ui, id, h, &lies, now, song));
                let drift = held.as_ref().map_or(0., |_| self.lines_drift(ui, size));
                for (n, (line, full)) in laid.iter().enumerate() {
                    let full = &(full + below[n] * shown);
                    let (inside, aside) = held.as_ref().map_or((0., 0.), |h| h.sides(n));
                    let on = active == Some(n);
                    let lit = ui.ctx.animate_bool(id.with(("focus", n)), on, motion::tune(Move::Lyrics, Tuning::new(0.42, 0.86))).clamp(0., 1.);
                    let r = row(ui, if line.line.is_some() { *full } else { full * lit });
                    if let Some(h) = held.as_ref().filter(|h| h.last == n) {
                        ui.space(h.room)
                    }
                    // The song went back to the start of this line after a pause.
                    let (list, own, light) = came_back(back, height(active.unwrap_or(0)), size, l.is_rtl);
                    let (own, lit) = if on { (own, lit * light) } else { (Vec2::ZERO, lit) };
                    let r = r.translate(vec2(0., list + drift * inside));
                    if !ui.clip.intersects(&r) {
                        continue;
                    }
                    let distance = ((r.center().y - b.center().y) / b.height()).abs();
                    let shade = |sung: bool, h: f32| {
                        if !synced {
                            WHITE
                        } else if css::apple() {
                            Color::white((0.36 - distance * 0.34).clamp(0.12, 0.36) + 0.2 * h)
                        } else if flat {
                            match (sung, dark) {
                                (true, _) => Color::white(if css::see_through() { 0.8 } else { 0.7 }),
                                (_, true) => Color::white(if css::see_through() { 0.5 } else { 0.42 }),
                                _ => Color::black(0.62),
                            }
                            .lerp(WHITE, h)
                        } else {
                            tint.fade((0.43 - distance * 0.78).clamp(0.16, 0.43)).lerp(WHITE, h * 0.24)
                        }
                    };
                    // Lines grow from here.
                    let origin = vec2(
                        if centered {
                            b.center().x
                        } else if l.is_rtl {
                            b.right() - 8.
                        } else {
                            b.left() + 6.
                        },
                        r.center().y,
                    ) + own + vec2(if css::apple() { 0. } else { (lies.side * -2. + 1.) * 7. * inside }, 0.);
                    let Some(i) = line.line else {
                        if lit > 0.02 {
                            let side = if centered { 0. } else if l.is_rtl { -0.6 } else { 0.6 };
                            let part = now.saturating_sub(line.from) as f32 / (line.until - line.from).max(1) as f32;
                            dots(ui, origin + vec2(side * size, 0.), size, part, lit, shade(false, 0.), self.extra.reduce);
                            if on {
                                wake(if self.extra.reduce { 100 } else { 0 })
                            }
                        }
                        continue;
                    };
                    let voices = std::iter::once((i, &line.words, &style))
                        .chain(line.also.iter().map(|(j, words)| (*j, words, &small_style)));
                    let mut voice_y = r.top() + pad * 0.5 + own.y;
                    for (j, vwords, vstyle) in voices {
                        let text = &l.lines[j].words;
                        let stack = Stack::new(ui, text, reading(j), show, vstyle);
                        let means = meaning(j).filter(|_| shown > 0.).map(|w| Stack::meaning(ui, w, vstyle));
                        let means_top = stack.height;
                        let height = stack.height + means.as_ref().map_or(0., |l| l.size.y * shown);
                        let vr = rect(r.left(), voice_y, r.width(), height);
                        voice_y += height + voice_gap;
                        let (pressed, h) = if card == Some(false) {
                            (false, 0.)
                        } else {
                            let (r, h) = hit(ui, j, vr, text);
                            if r.pressed && synced && self.can_loop(&song.uri) {
                                self.v.lines.pressed(n, r.pointer)
                            }
                            (r.clicked() && !choosing, h)
                        };
                        if pressed && synced {
                            // A press beside the lines that repeat lets the song go on, from there.
                            if aside > 0. {
                                self.end_lines();
                            }
                            self.seek_active(l.lines[j].start_ms.saturating_add_signed(-(self.extra.offset as i64)));
                            ui.ctx.set(manual, 0.01f64)
                        }
                        let distance = ((vr.center().y - b.center().y) / b.height()).abs();
                        let shade = |sung: bool, h: f32| {
                            if let Some(paper) = paper {
                                if preview {
                                    return paper.fade(if synced && active.is_some() && !on { 0.55 } else { 1. });
                                }
                                paper.fade(if sung { 0.4 } else if synced && active.is_some() { 0.9 } else { 1. }).lerp(WHITE, h * 0.5)
                            } else if !synced {
                                WHITE
                            } else if css::apple() {
                                Color::white((0.36 - distance * 0.34).clamp(0.12, 0.36) + 0.2 * h)
                            } else if flat {
                                match (sung, dark) {
                                    (true, _) => Color::white(if css::see_through() { 0.8 } else { 0.7 }),
                                    (_, true) => Color::white(if css::see_through() { 0.5 } else { 0.42 }),
                                    _ => Color::black(0.62),
                                }
                                .lerp(WHITE, h)
                            } else {
                                tint.fade((0.43 - distance * 0.78).clamp(0.16, 0.43)).lerp(WHITE, h * 0.24)
                            }
                        };
                        let origin = vec2(origin.x, vr.center().y);
                        let scale = 1. + if self.extra.reduce { 0. } else { lit * if flat { 0.07 } else if big { 0.12 } else { 0.065 } };
                        let dim = shade(active.is_some_and(|x| n < x), h);
                        // The lines that repeat can be read as a whole, and the others are quiet meanwhile.
                        let dim = dim.lerp(Color::white(0.6 + 0.2 * h), inside);
                        let bright = if preview { dim } else { dim.lerp(WHITE, if on { 1. } else { lit.max(if flat { 0. } else { h * 0.5 }) }) };
                        let [dim, bright] = [dim, bright].map(|c| c.fade(1. - 0.55 * aside * (1. - 0.6 * h)));
                        // The last letters settle while the next line begins.
                        let sung = synced && mode != LyricMode::Line && (on || lit > 0.01);
                        let top = vr.center().y - height * 0.5;
                        let side = if centered { 0.5 } else if l.is_rtl { 1. } else { 0. };
                        stack.sing(ui, top, &Voice {
                            text,
                            words: vwords,
                            now,
                            rtl: l.is_rtl,
                            whole: mode == LyricMode::Word,
                            moves: sung.then_some(if on { 1. } else { lit }),
                            colors: [dim, bright],
                            below: dim.lerp(WHITE, lit).fade(0.72),
                            origin,
                            scale,
                            side,
                        });
                        if let Some(ms) = rest(vwords, now).filter(|_| on && sung) {
                            wake(ms)
                        }
                        if let Some(l) = &means {
                            // It comes out from under the line.
                            let y = top + means_top - l.size.y * 0.4 * (1. - shown);
                            ui.painter().text_scaled(vec2(origin.x - l.size.x * side, y), l, dim.lerp(WHITE, lit * 0.8).fade(0.82 * smoothstep(0.3, 1., shown)), scale, origin)
                        }
                    }
                }
                if let (Some(h), Some(block)) = (&held, block) {
                    tools = Some((self.lines_above(ui, id, h, &lies, block, &song.uri), lies.side, block));
                    if h.on && playing {
                        wake(if self.extra.reduce { 200 } else { 0 })
                    }
                }
                ui.space(tail);
            });
            if let (Some(h), Some((y, side, block))) = (&held, tools) {
                self.lines_bar(ui, h, b, y, side, block, &song.uri)
            }
            if let Some(ms) = next.filter(|_| synced && playing) {
                next_light(ui.ctx, ms, self.light_gap())
            }
            true
        });
        if !done {
            center(ui, a, tr("Instrumental"), 22., Weight::Bold, MUTED);
            return;
        }
        if card.is_some() {
            return;
        }
        self.verse_foot(ui, rect(b.left(), a.top() + full + 6., width, 26.), &song.uri, l, flat || css::apple())
    }
}

#[test]
fn lyrics_catch_up_after_a_compositor_stops_drawing() {
    assert!(lyrics_reappeared(None, 1, 0., true));
    assert!(!lyrics_reappeared(Some((2, 1.)), 3, 1.13, true));
    assert!(lyrics_reappeared(Some((2, 1.)), 3, 6., true));
    assert!(lyrics_reappeared(Some((2, 1.)), 4, 1.13, true));
    assert!(!lyrics_reappeared(Some((2, 1.)), 3, 6., false));
}

#[test]
fn visible_unfocused_lyrics_still_request_the_next_frame() {
    use rust_glass::input::Event;
    let mut ctx = Context::new();
    for (time, focused) in [(1., true), (2., false)] {
        ctx.begin_frame(vec2(100., 100.), 1., time, &[Event::Focus(focused)]);
        next_light(&mut ctx, 35, Duration::from_millis(16));
        let at = ctx.repaint_deadline().expect("lyrics ask for a frame");
        assert!(((at - time) * 1000. - 35.).abs() < 0.1);
        ctx.end_frame();
    }
}

#[test]
fn the_clock_runs_evenly_and_jumps_with_a_seek() {
    // Told every 25 ms, shown every 7.
    let (mut shown, mut steps) = (1000f64, Vec::new());
    for n in 1..200 {
        let told = 1000. + ((n * 7) / 25 * 25) as f64;
        let next = steady(shown, 7., told);
        steps.push(next - shown);
        shown = next
    }
    assert!((shown - 2393.).abs() < 25., "{shown}");
    assert!(steps[20..].iter().all(|s| (4. ..10.).contains(s)), "{steps:?}");
    assert_eq!(steady(5000., 7., 90_000.), 90_000.);
    assert_eq!(steady(5000., 7., 4900.), 5000., "never backwards for a little");
}

#[test]
#[ignore = "requires a graphics adapter"]
fn render_lyric_progress() {
    struct Demo;
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            let a = ctx.screen;
            ctx.background().fill(a, 0., Color::hex(0x191927));
            region(ctx, "steps", a, |ui| {
                let line = lyrics::LyricLine { words: "Rustify".into(), ..Default::default() };
                let words = sung::words(&line, 1000);
                let layout = ui.layout_text(&line.words, &TextStyle::new(44.).weight(Weight::Bold));
                for (i, ms) in [0, 250, 500, 2000].into_iter().enumerate() {
                    let p = vec2(236., 92. + 65. * i as f32);
                    let looks = looks(&words, &line.words, &layout, ms, false, false);
                    ui.painter().text_sung(p - layout.size * 0.5, &layout, [WHITE.fade(0.39), WHITE], 1., p, |byte| look_of(&looks, byte));
                }
            });
        }
    }
    let mut host = rust_glass::headless::Headless::new(472, 340, 1.).unwrap();
    host.settle(&mut Demo, 0.5);
    let frame = host.pixels();
    if let Some(path) = std::env::var_os("RUSTIFY_TEST_PREVIEW") {
        image::save_buffer(path, &frame, 472, 340, image::ColorType::Rgba8).unwrap();
    }
    let light = |y: usize| {
        frame[472 * 4 * y..472 * 4 * (y + 60)]
            .chunks_exact(4)
            .map(|p| p[0] as u64)
            .sum::<u64>()
    };
    assert!(light(62) < light(127) && light(127) < light(192) && light(192) < light(257));
}
