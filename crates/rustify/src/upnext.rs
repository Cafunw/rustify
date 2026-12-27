//! The card with the next song. Shortly before a song ends it comes from the edge of the screen, over the
//! windows of other programs, says when the next one begins, and goes again.
use super::*;
use beside::{settle, tool, Place, NEXT};
use rust_glass::{animation::Spring, geometry::lerp, Screen, WindowInfo, WindowPlace, WindowSpec};
use rustify_player::{AbRepeat, Longer};

/// The window. The plate has room around it for its shadow, and the window stands at the very edge of the
/// screen, so that the card comes from there.
const SIZE: [f32; 2] = [372., 116.];
const EDGE: f32 = 16.;
/// It comes so many seconds before the end of a song, if at least so many are left to read it.
const AHEAD: f64 = 10.;
const LEAST: f64 = 2.;
/// How long it says that the song has begun.
const STAYS: f64 = 2.6;
/// Between two songs there is nothing to announce for a moment, which is no reason to go.
const WAITS: f64 = 1.2;
/// The player counts a song as taken from the queue a little before it plays. Only another next song that is
/// there for longer than this is one.
const SETTLES: f64 = 0.6;
/// How long it is there to be seen and put in its place after it was switched on.
const TRIAL: f64 = 6.;

#[derive(Default)]
pub struct Next {
    open: bool,
    /// The window has just opened.
    fresh: bool,
    at: Option<(i32, i32)>,
    /// Which way it is to the edge of the screen that it comes from. Zero when none is near.
    out: Vec2,
    /// The song it is about, and the one that plays before it. A song may follow itself, so that one has the
    /// number of its start too.
    song: Track,
    during: (String, u64),
    /// Another song that is the next one now, and since when.
    other: Option<(String, f64)>,
    /// Since when its song plays.
    begun: Option<f64>,
    /// Since when there is nothing to announce.
    lost: Option<f64>,
    /// It has done what it is for, or the listener does not want to see it.
    gone: bool,
    /// The song during which the listener sent it away.
    unwanted: Option<u64>,
    /// It is only shown to be seen, until then.
    trial: bool,
    until: Option<f64>,
}

/// The song after the one that plays, as its number among [`PlayerState::upcoming`].
fn after(a: &PlayerState) -> Option<usize> {
    a.now_playing.as_ref()?;
    // What the DJ says before it is no song.
    a.upcoming.iter().position(|i| i.track.narration.is_none())
}
/// For how many ms the song is still heard. Nothing for one without an end.
pub fn still_plays(a: &PlayerState, longer: Option<&Longer>) -> Option<f64> {
    // Behind the end that the listener has set, the rest of it is heard.
    let end = a.ends_ms.filter(|end| *end > a.position_ms).unwrap_or(a.duration_ms);
    // One that was made longer goes back before it ends.
    let adds = longer.map_or(Some(0.), |l| l.adds())?;
    Some((end.saturating_sub(a.position_ms) as f64 + adds).max(0.) / a.speed().max(0.1) as f64)
}
/// The song that comes by itself when this one ends, and in how many seconds that is.
fn comes(a: &PlayerState) -> Option<(usize, f64)> {
    a.now_playing.as_ref().filter(|t| t.narration.is_none())?;
    let stays = !a.auto_advance || a.repeat == RepeatMode::Track || matches!(a.ab_repeat, AbRepeat::Active { .. });
    if stays || !a.is_playing() || a.duration_ms == 0 {
        return None;
    }
    Some((after(a)?, still_plays(a, a.longer.as_ref())? / 1000.))
}
fn playing_now(a: &PlayerState) -> (String, u64) {
    (a.now_playing.as_ref().map(|t| t.uri.clone()).unwrap_or_default(), a.playback_generation)
}
/// Whether the timer stops the music before the next song.
fn sleeps(timer: Option<&SleepTimer>, left: f64) -> bool {
    match timer {
        None => false,
        Some(SleepTimer::EndOfTrack { .. }) => true,
        Some(SleepTimer::Minutes { until, .. }) => until.saturating_duration_since(Instant::now()).as_secs_f64() < left,
    }
}
/// The way to the edge of the screen that a window of so many pixels stands at. In a corner it is the side.
fn way_out(at: (i32, i32), [w, h]: [i32; 2], screens: &[Screen]) -> Vec2 {
    let middle = (at.0 + w / 2, at.1 + h / 2);
    let has = |s: &&Screen| (0..s.size.0 as i32).contains(&(middle.0 - s.at.0)) && (0..s.size.1 as i32).contains(&(middle.1 - s.at.1));
    let Some(s) = screens.iter().find(has) else { return Vec2::ZERO };
    let near = (8. * s.scale) as i32;
    let (right, bottom) = (s.free_at.0 + s.free_size.0 as i32, s.free_at.1 + s.free_size.1 as i32);
    let edges = [
        (right - at.0 - w, vec2(1., 0.)),
        (at.0 - s.free_at.0, vec2(-1., 0.)),
        (bottom - at.1 - h, vec2(0., 1.)),
        (at.1 - s.free_at.1, vec2(0., -1.)),
    ];
    edges.into_iter().find(|e| e.0 <= near).map_or(Vec2::ZERO, |e| e.1)
}

impl Desk {
    /// What the settings say about the card, and about the button in the taskbar.
    pub fn next_settings(&mut self, ui: &mut Ui) {
        if self.v.beside.floats() {
            if self.setting_switch(ui, tr("Show the next song before it starts"), self.extra.next_card) {
                self.show_next_card(!self.extra.next_card);
                self.save()
            }
            let how = tr("On a small card over other windows, while Rustify is not in front. Drag it where you like.");
            library::setting_note(ui, how, !self.v.settings_query.trim().is_empty())
        }
        #[cfg(windows)]
        if self.setting_switch(ui, tr("Show progress on the taskbar button"), self.extra.taskbar_progress) {
            self.extra.taskbar_progress ^= true;
            self.save()
        }
    }
    /// Switches the card on or off. It shows itself at once, to be put where the listener wants it.
    pub fn show_next_card(&mut self, on: bool) {
        self.extra.next_card = on;
        let st = &mut self.v.beside.next;
        (st.trial, st.until, st.unwanted) = (on, None, None);
        st.gone &= !on
    }
    /// Whether this is a moment for the card. In front of the listener the window itself shows what is next.
    fn next_fits(&self) -> bool {
        let v = &self.v;
        // What comes on another device is not known well enough, nor when.
        let can = self.extra.next_card && v.beside.floats() && v.connect_remote.is_empty();
        can && (v.beside.next.trial || v.behind && !v.mini_there)
    }
    /// The song to announce now, as its number among the next ones.
    fn next_due(&self) -> Option<usize> {
        let (st, a) = (&self.v.beside.next, &self.local);
        if !self.next_fits() {
            return None;
        }
        if st.trial {
            return after(a);
        }
        let (n, left) = comes(a)?;
        let least = if st.open { 0. } else { LEAST };
        let now = (least..=AHEAD).contains(&left) && st.unwanted != Some(a.playback_generation);
        (now && !sleeps(self.v.sleep.as_ref(), left)).then_some(n)
    }
    pub fn next_window(&mut self, screens: &dyn Fn() -> Vec<Screen>) -> Option<WindowSpec> {
        if !self.v.beside.next.open {
            let Some(n) = self.next_due() else {
                // There is no next song to show it with.
                self.v.beside.next.trial = false;
                return None;
            };
            if !self.v.beside.next.trial && tray::quiet() {
                return None;
            }
            let screens = screens();
            let at = settle(&screens, self.extra.next_card_place, SIZE, |s, [w, h]| {
                (s.free_at.0 + s.free_size.0 as i32 - w, s.free_at.1 + s.free_size.1 as i32 - h)
            });
            let out = at.map_or(Vec2::ZERO, |at| {
                let on = |s: &&Screen| (s.at.0..s.at.0 + s.size.0 as i32).contains(&at.0) && (s.at.1..s.at.1 + s.size.1 as i32).contains(&at.1);
                let scale = screens.iter().find(on).or(screens.first()).map_or(1., |s| s.scale);
                way_out(at, SIZE.map(|v| (v as f64 * scale).round() as i32), &screens)
            });
            let old = std::mem::take(&mut self.v.beside.next);
            let song = self.local.upcoming[n].track.clone();
            self.v.beside.next =
                Next { open: true, fresh: true, at, out, song, during: playing_now(&self.local), trial: old.trial, unwanted: old.unwanted, ..Default::default() }
        }
        let st = &self.v.beside.next;
        Some(WindowSpec {
            key: NEXT,
            title: format!("Rustify: {}", tr("Up next")),
            size: SIZE.into(),
            min_size: SIZE.into(),
            at: st.at,
            see_through: true,
            on_top: true,
            resizable: false,
            news: self.news_beside() ^ self.local.playback_generation ^ (self.next_fits() as u64) << 32,
            ..Default::default()
        })
    }
    pub fn next_moved(&mut self, place: WindowPlace) -> bool {
        let st = &mut self.v.beside.next;
        // The system may put it a pixel beside the place that was asked for.
        let by_hand = |at: (i32, i32)| st.at.is_none_or(|was| (was.0 - at.0).abs().max((was.1 - at.1).abs()) > 2);
        let Some(at) = place.at.filter(|at| !place.filled && by_hand(*at)) else { return false };
        // Away from the edge there is nothing it could go behind.
        (st.at, st.out) = (Some(at), Vec2::ZERO);
        self.extra.next_card_place = Some(Place { at: at.into(), size: SIZE });
        true
    }
    /// The system took it away.
    pub fn next_closed(&mut self) {
        let playing = self.local.playback_generation;
        let st = &mut self.v.beside.next;
        (st.open, st.trial, st.unwanted) = (false, false, Some(playing))
    }

    pub fn draw_next(&mut self, ctx: &mut Context, info: &WindowInfo<'_>) {
        ctx.toasts_in_main = true;
        let (now, a) = (ctx.time, ctx.screen);
        let audio = self.local.clone();
        let hover = ctx.input.pointer.is_some() || ctx.any_active();
        let st = &mut self.v.beside.next;
        if std::mem::take(&mut st.fresh) {
            ctx.set(Id::new("next"), Spring::new(0.));
            ctx.set(Id::new("next-begun"), Spring::new(0.))
        }
        if st.trial {
            let until = *st.until.get_or_insert(now + TRIAL);
            st.trial = hover || now < until
        }
        let (fits, due) = (self.next_fits(), self.next_due());
        // The system tells of the song itself, if the listener wants that.
        let stays = if self.extra.song_notes && tray::NOTES { 0. } else { STAYS };
        let st = &mut self.v.beside.next;
        let playing = playing_now(&audio);
        // The next song is the one that plays before its start is counted.
        if st.begun.is_none() && playing.0 == st.song.uri && playing != st.during {
            st.begun = Some(now)
        }
        let same = playing.0 == if st.begun.is_some() { &st.song.uri } else { &st.during.0 }.as_str();
        if let Some(n) = due.filter(|_| same && st.begun.is_none()) {
            let next = &audio.upcoming[n].track;
            let since = st.other.take().filter(|o| o.0 == next.uri).map_or(now, |o| o.1);
            if next.uri != st.song.uri && now - since < SETTLES {
                st.other = Some((next.uri.clone(), since));
                ctx.request_repaint_after(Duration::from_secs_f64(SETTLES))
            } else if next.uri != st.song.uri {
                st.song = next.clone()
            }
            st.lost = None
        }
        let left = match st.begun {
            Some(at) => at + stays - now,
            None if due.is_some() => WAITS,
            None => *st.lost.get_or_insert(now) + WAITS - now,
        };
        let wanted = fits && !st.gone && same && (hover || left > 0.);
        if wanted && left > 0. {
            ctx.request_repaint_after(Duration::from_secs_f64(left))
        }
        let pace = if css::spotify() { Tuning::new(0.2, 1.) } else if css::apple() { Tuning::new(0.6, 1.) } else { Tuning::new(0.52, 0.8) };
        let shown = ctx.animate_bool(Id::new("next"), wanted, pace);
        if !wanted && shown < 0.004 {
            (st.open, st.trial) = (false, false);
            return;
        }
        let (song, out, begun) = (st.song.clone(), st.out, st.begun.is_some());
        let color = self.cover_color(Some((&song.art, song.color)));
        let mut act = None;
        region(ctx, "next", a, |ui| {
            // Glass and Apple's sheet come all the way from the edge, and the flat one only a little.
            let slides = info.see_through && !self.extra.reduce;
            let way = if css::spotify() { vec2(28., 28.) } else { vec2(a.width() - EDGE, a.height() - EDGE) };
            let away = if slides { vec2(out.x * way.x, out.y * way.y) * (1. - shown) } else { Vec2::ZERO };
            let near = !slides || css::spotify() || out == Vec2::ZERO;
            ui.opacity = if near { shown } else { shown * 4. }.clamp(0., 1.);
            let plate = if info.see_through { a.shrink(EDGE) } else { a }.translate(away);
            act = self.next_plate(ui, plate, &song, color, begun, due.filter(|_| !begun), hover && wanted, info)
        });
        if let Some(chrome::Action::Move) = act {
            chrome::obey(ctx, info.window.map(|w| &**w), chrome::Action::Move)
        }
    }
    /// The card itself. Returns what is to be done with its window.
    #[allow(clippy::too_many_arguments)]
    fn next_plate(&mut self, ui: &mut Ui, plate: Rect, song: &Track, color: Color, begun: bool, skip: Option<usize>, hover: bool, info: &WindowInfo<'_>) -> Option<chrome::Action> {
        const SIDE: f32 = 60.;
        let title = if song.title.is_empty() { tr("Untitled") } else { item_title(&song.uri, &song.title) };
        let says = [tr("Up next"), tr("Now playing")];
        let held = ui.ctx.animate_bool(ui.make_id("held"), hover, Tuning::SNAP).clamp(0., 1.);
        let (r, _) = hit(ui, "open", plate, &format!("{}: {title}", says[begun as usize]));
        let from = ui.ctx.input.press_origin;
        let pulled = r.held && r.pointer.is_some_and(|p| (p - from).length() > 3.);
        let gel = PressEffect::update(ui.ctx, &r, 1.);
        overlay::over_plate(ui, plate, color, held, 0.6, info.see_through);
        ui.clip = ui.clip.intersect(plate);
        // Another song comes into the card instead of jumping there.
        let id = Id::new("next-song").with(&song.uri);
        if ui.ctx.try_get::<Spring>(id).is_none() {
            ui.ctx.set(id, Spring::new(0.))
        }
        let there = ui.ctx.animate_bool(id, true, Tuning::new(0.4, 1.)).clamp(0., 1.);
        let all = ui.opacity;
        let art = Rect::from_center_size(vec2(plate.left() + 12. + SIDE * 0.5, plate.center().y), Vec2::splat(SIDE * gel.scale));
        ui.opacity = all * there;
        self.cover(ui, art, &song.art, false, Icon::Music);
        let area = sub(plate, 24. + SIDE, 0., plate.width() - 40. - SIDE, plate.height());
        let title = clamp(ui, title, 16., Weight::Semibold, area.width(), 1);
        let by = clamp(ui, i18n::label(&song.artist_names), 13.5, Weight::Medium, area.width(), 1);
        let slide = if self.extra.reduce { 0. } else { 6. * (1. - there) };
        let mid = plate.center().y;
        ui.painter().text(vec2(area.left(), mid - 9.) + vec2(0., slide), &title, WHITE);
        ui.painter().text(vec2(area.left(), mid + 13.) + vec2(0., slide), &by, Color::white(0.72));
        // One line goes up and the other one comes after it.
        let turn = ui.ctx.animate_bool(Id::new("next-begun"), begun, Tuning::new(0.36, 1.)).clamp(0., 1.);
        for (n, s) in says.into_iter().enumerate() {
            let on = if n == 0 { 1. - 2. * turn } else { 2. * turn - 1. };
            if on > 0.01 {
                ui.opacity = all * on;
                let l = clamp(ui, s, 12.5, Weight::Semibold, area.width(), 1);
                let y = if self.extra.reduce { 0. } else { (n as f32 - turn) * 10. };
                ui.painter().text(vec2(area.left(), mid - 30. + y), &l, accent_color().lerp(WHITE, 0.25))
            }
        }
        ui.opacity = all;
        let mut done = false;
        if held > 0.01 {
            done = self.next_tools(ui, plate, all * held, skip)
        }
        if r.clicked() && !done {
            ui.ctx.show_window();
            done = true
        }
        done |= ui.ctx.input.take_key(Key::Escape);
        if done {
            let playing = self.local.playback_generation;
            let st = &mut self.v.beside.next;
            st.gone = true;
            // The song after the one that has begun is another matter.
            if !begun {
                st.unwanted = Some(playing)
            }
            ui.ctx.request_repaint()
        }
        pulled.then_some(chrome::Action::Move)
    }
    /// What is there for the pointer. Returns whether the card is to go.
    fn next_tools(&mut self, ui: &mut Ui, plate: Rect, opacity: f32, skip: Option<usize>) -> bool {
        const SIDE: f32 = 28.;
        let all = std::mem::replace(&mut ui.opacity, opacity);
        let (w, h) = ((1. + skip.is_some() as u8 as f32) * SIDE + 8., SIDE + 6.);
        let bar = sub(plate, plate.width() - w - 8., lerp(3., 7., opacity.clamp(0., 1.)), w, h);
        let corner = button_corner(h);
        ui.painter().shadow(bar, corner, 10., Color::black(0.35));
        ui.painter().fill(bar, corner, Color::hex(0x26262c));
        ui.painter().stroke(bar, corner, 1., Color::white(0.10));
        let at = |right: f32| sub(bar, w - 4. - right * SIDE, 3., SIDE, SIDE);
        if let Some(n) = skip {
            if tool(ui, "skip", at(2.), Icon::Forward, tr("Next track"), false) {
                self.play_next_up(ui.ctx, n)
            }
        }
        let close = tool(ui, "close", at(1.), Icon::Close, tr("Close"), false);
        ui.opacity = all;
        close
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beside::tests::screen;
    use rustify_player::{UpcomingItem, UpcomingSource};

    fn song(id: &str) -> Track {
        Track { uri: format!("spotify:track:{id}"), duration_ms: 200_000, playable: true, ..Default::default() }
    }
    fn playing(position_ms: u64, next: &[Track]) -> PlayerState {
        let upcoming = next.iter().enumerate().map(|(n, t)| UpcomingItem { source: UpcomingSource::Context(n + 1), track: t.clone() }).collect();
        PlayerState { now_playing: Some(song("a")), playing: true, auto_advance: true, position_ms, duration_ms: 200_000, pace: 2., upcoming: Arc::new(upcoming), ..Default::default() }
    }

    #[test]
    fn only_a_song_that_really_comes_is_announced() {
        let next = [song("b"), song("c")];
        assert_eq!(comes(&playing(192_000, &next)), Some((0, 8.)));
        assert_eq!(comes(&playing(192_000, &[])), None, "it is the last one");
        assert_eq!(comes(&PlayerState { paused: true, ..playing(192_000, &next) }), None);
        assert_eq!(comes(&PlayerState { auto_advance: false, ..playing(192_000, &next) }), None);
        assert_eq!(comes(&PlayerState { repeat: RepeatMode::Track, ..playing(192_000, &next) }), None);
        assert_eq!(comes(&PlayerState { ab_repeat: AbRepeat::Active { start_ms: 1, end_ms: 9 }, ..playing(192_000, &next) }), None);
        assert_eq!(comes(&PlayerState { duration_ms: 0, ..playing(0, &next) }), None, "nobody knows when");
        // A song that was made longer or shorter ends at another time.
        let longer = |length, plan: &[(f64, f64)]| {
            let plan = plan.iter().map(|(from, to)| rustify_player::Leap { from: *from, to: *to }).collect::<Vec<_>>();
            Some(rustify_player::Longer { uri: "spotify:track:a".into(), length, plan: Arc::new(plan), taken: 1, gained: 0., without: Default::default() })
        };
        let ms = rustify_player::Length::Ms(230_000);
        let at = |longer| comes(&PlayerState { longer, ..playing(192_000, &next) });
        assert_eq!(at(longer(ms, &[(100_000., 90_000.), (195_000., 165_000.)])), Some((0, 38.)), "it goes back once more");
        assert_eq!(at(longer(ms, &[(100_000., 90_000.)])), Some((0, 8.)), "that was the last time");
        assert_eq!(at(longer(ms, &[(100_000., 110_000.), (194_000., 198_000.)])), Some((0, 4.)));
        assert_eq!(at(longer(rustify_player::Length::Endless, &[(100_000., 90_000.)])), None);
        // The clock of an episode runs faster than the one on the wall.
        let episode = Track { uri: "spotify:episode:a".into(), ..song("a") };
        assert_eq!(comes(&PlayerState { now_playing: Some(episode), ..playing(192_000, &next) }), Some((0, 4.)));
    }

    #[test]
    fn the_timer_may_end_the_music_first() {
        let minutes = |s: u64| SleepTimer::Minutes { until: Instant::now() + Duration::from_secs(s), minutes: 5 };
        assert!(!sleeps(None, 8.) && !sleeps(Some(&minutes(60)), 8.));
        assert!(sleeps(Some(&minutes(4)), 8.) && sleeps(Some(&SleepTimer::EndOfTrack { uri: "a".into() }), 8.));
    }

    #[test]
    fn the_card_comes_from_the_edge_it_stands_at() {
        let all = [screen((0, 0), (1920, 1080), 1., true), screen((1920, 0), (2560, 1440), 1.5, false)];
        let out = |x, y| way_out((x, y), [372, 116], &all);
        assert_eq!(out(1920 - 372, 1032 - 116), vec2(1., 0.), "in a corner it is the side");
        assert_eq!(out(0, 0), vec2(-1., 0.));
        assert_eq!(out(700, 1032 - 116), vec2(0., 1.));
        assert_eq!(out(700, 3), vec2(0., -1.));
        assert_eq!(out(700, 400), Vec2::ZERO, "and in the middle there is none");
        assert_eq!(out(1925, 300), vec2(-1., 0.), "each screen has its own edges");
        assert_eq!(out(-3000, 0), Vec2::ZERO);
    }
}
