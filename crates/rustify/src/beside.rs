//! The windows beside the main one: the lyrics over other programs, the big player in a window of its own,
//! and the card with the next song. Each of them has its own file. Here is where they open, and what all of
//! them need before they draw.
use super::*;
use rust_glass::{Screen, WindowInfo, WindowPlace, WindowSpec};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Their keys.
pub const LYRICS: &str = "lyrics";
pub const PLAYER: &str = "player";
pub const NEXT: &str = "next";

/// Without a frame of the main window for this long, one beside it does what comes with every frame: it
/// takes what was loaded and follows the player.
const GONE: f64 = 0.7;
/// While a window is dragged it tells of many places, and only the last one is worth writing down.
const SETTLES: Duration = Duration::from_millis(800);

/// Where the listener left a window: its upper left corner in pixels of the desktop, and its size in points.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Place {
    pub at: [i32; 2],
    pub size: [f32; 2],
}

/// What is known about them all.
#[derive(Default)]
pub struct Beside {
    /// They can be drawn. The software renderer has only the one window.
    draws: bool,
    /// One of them is open.
    pub any: bool,
    /// When the main window drew last.
    main_at: f64,
    /// One was moved at this time, which is not saved yet.
    pub moved: Option<Instant>,
    pub lyrics: overlay::Over,
    pub aside: aside::Aside,
    pub next: upnext::Next,
}
impl Beside {
    /// The main window draws a frame.
    pub fn main_draws(&mut self, ctx: &Context) {
        self.main_at = ctx.time;
        self.draws = !ctx.software_renderer()
    }
    /// Windows beside the main one can be drawn at all.
    pub fn draws(&self) -> bool {
        self.draws
    }
    /// Windows can stay on top and stand where they are put. Wayland leaves neither to a program.
    pub fn floats(&self) -> bool {
        self.draws && tray::can_hide()
    }
}

/// A size in points on a screen, in pixels.
pub fn pixels(size: [f32; 2], s: &Screen) -> [i32; 2] {
    size.map(|v| (v as f64 * s.scale).round() as i32)
}
/// Whether enough of a window would be on a screen to see it and to take hold of it.
pub fn within_reach(p: &Place, screens: &[Screen]) -> bool {
    const ENOUGH: [f64; 2] = [120., 40.];
    screens.iter().any(|s| {
        let size = pixels(p.size, s);
        let on = |at: i32, len: i32, from: i32, room: u32, enough: f64| {
            let seen = (at as i64 + len as i64).min(from as i64 + room as i64) - (at as i64).max(from as i64);
            seen >= (len as i64).min((enough * s.scale) as i64)
        };
        on(p.at[0], size[0], s.at.0, s.size.0, ENOUGH[0]) && on(p.at[1], size[1], s.at.1, s.size.1, ENOUGH[1])
    })
}
/// Where a window opens: where it was left, unless that screen is gone. Otherwise `usual` picks the place on
/// the main screen for a window of so many pixels.
pub fn settle(screens: &[Screen], left: Option<Place>, size: [f32; 2], usual: impl Fn(&Screen, [i32; 2]) -> (i32, i32)) -> Option<(i32, i32)> {
    if let Some(p) = left.filter(|p| within_reach(p, screens)) {
        return Some((p.at[0], p.at[1]));
    }
    let s = screens.iter().find(|s| s.primary).or(screens.first())?;
    Some(usual(s, pixels(size, s)))
}
/// The place of a window that has grown upwards, lower where its upper edge would be outside the free part of the
/// screen that has most of it.
pub fn below_the_edge(p: Place, screens: &[Screen]) -> Place {
    let seen = |s: &&Screen| {
        let size = pixels(p.size, s);
        let on = |at: i32, len: i32, from: i32, room: u32| ((at as i64 + len as i64).min(from as i64 + room as i64) - (at as i64).max(from as i64)).max(0);
        on(p.at[0], size[0], s.at.0, s.size.0) * on(p.at[1], size[1], s.at.1, s.size.1)
    };
    let top = screens.iter().max_by_key(seen).map_or(i32::MIN, |s| s.free_at.1);
    Place { at: [p.at[0], p.at[1].max(top)], ..p }
}

/// A small button of these windows, on something dark in every look.
pub fn tool(ui: &mut Ui, key: impl Hash, a: Rect, i: Icon, label: &str, on: bool) -> bool {
    let (r, h) = hit(ui, key, a, label);
    let gel = PressEffect::update(ui.ctx, &r, 1.);
    let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
    let mut p = ui.painter();
    p.fill(gel.rect, button_corner(gel.rect.height()), Color::white(0.14 * h));
    p.icon(gel.rect.center(), a.height() * 0.54 * gel.scale, i, Color::white(0.74 + 0.26 * h).lerp(accent_color(), t));
    if r.hovered {
        rust_glass::widgets::popup::tooltip(ui.ctx, r.id, r.rect, label)
    }
    r.clicked()
}

impl Desk {
    /// The windows that are to be open right now. Asked for again and again, so it only looks at what is there.
    pub fn windows_beside(&mut self, screens: &dyn Fn() -> Vec<Screen>) -> Vec<WindowSpec> {
        let mut all = Vec::new();
        if self.v.beside.draws {
            all.extend(self.overlay_window(screens));
            all.extend(self.aside_window(screens));
            all.extend(self.next_window(screens));
        }
        self.v.beside.any = !all.is_empty();
        all
    }
    /// Another number whenever a window that rests has something new to show.
    pub fn news_beside(&self) -> u64 {
        let song = self.audio.now_playing.as_ref().map(|t| &t.uri);
        let words = song.is_some_and(|uri| self.pages.contains_key(&Route::Lyrics(uri.clone())));
        let mut h = DefaultHasher::new();
        (song, self.audio.is_on(), words, self.extra.skin.map(|s| s as u8), self.extra.lyric_mode as u8, self.extra.offset, self.extra.reduce).hash(&mut h);
        h.finish()
    }
    /// Draws a frame of one of them. `glow` is the light behind the player.
    pub fn draw_beside(&mut self, key: &'static str, ctx: &mut Context, info: &WindowInfo<'_>, glow: ImageId) {
        self.art.beside(true);
        if ctx.time - self.v.beside.main_at > GONE {
            self.tick(ctx)
        } else {
            self.toast_pressed(ctx);
            self.follow_player(ctx)
        }
        self.apply_look(ctx);
        // The desktop shows around what is painted, or there has to be something.
        ctx.clear_color = if info.see_through { Color::TRANSPARENT } else { Color::hex(0x101014) };
        match key {
            LYRICS => self.draw_overlay(ctx, info),
            PLAYER => self.draw_aside(ctx, info, glow),
            NEXT => self.draw_next(ctx, info),
            _ => {}
        }
        self.art.beside(false);
        // Something may have happened that nobody said here, such as a jump within the song.
        ctx.request_repaint_after(Duration::from_millis(if self.audio.is_on() { 250 } else { 1000 }));
        if self.v.beside.moved.is_some_and(|t| t.elapsed() > SETTLES) {
            self.v.beside.moved = None;
            self.save()
        }
    }
    /// One was moved or got another size, by the listener or by the system.
    pub fn moved_beside(&mut self, key: &'static str, place: WindowPlace) {
        let moved = match key {
            LYRICS => self.overlay_moved(place),
            PLAYER => self.aside_moved(place),
            NEXT => self.next_moved(place),
            _ => false,
        };
        if moved {
            self.v.beside.moved = Some(Instant::now())
        }
    }
    /// The system closed one, or could not open it.
    pub fn closed_beside(&mut self, key: &'static str) {
        match key {
            LYRICS => self.show_overlay(false),
            PLAYER => self.show_aside(false),
            NEXT => self.next_closed(),
            _ => {}
        }
        self.save()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn screen(at: (i32, i32), size: (u32, u32), scale: f64, primary: bool) -> Screen {
        Screen { at, size, free_at: at, free_size: (size.0, size.1 - 48), scale, primary }
    }

    #[test]
    fn a_window_opens_where_it_was_left_unless_that_screen_is_gone() {
        let (main, second) = (screen((0, 0), (1920, 1080), 1., true), screen((-2560, -200), (2560, 1440), 1.5, false));
        let place = |x, y| Some(Place { at: [x, y], size: [600., 100.] });
        let corner = |s: &Screen, size: [i32; 2]| (s.at.0 + s.size.0 as i32 - size[0], s.at.1 + s.size.1 as i32 - size[1]);
        let opens = |screens: &[Screen], left| settle(screens, left, [600., 100.], corner).unwrap();
        assert_eq!(opens(&[main, second], place(-2000, 300)), (-2000, 300));
        assert_eq!(opens(&[main], place(-2000, 300)), (1320, 980), "its screen is unplugged");
        assert_eq!(opens(&[main], None), (1320, 980));
        assert_eq!(opens(&[second], None), (-900, 1090), "there is no main one, and its points are larger");
        assert_eq!(opens(&[main], place(1790, 500)), (1790, 500), "partly outside, and still to be taken hold of");
        assert_eq!(opens(&[main], place(1890, 500)), (1320, 980), "only an edge of it would show");
        assert_eq!(opens(&[main], place(500, 1070)), (1320, 980));
        assert_eq!(settle(&[], None, [600., 100.], corner), None);
    }
    #[test]
    fn a_window_that_grows_stays_below_the_edge_of_its_screen() {
        let bar = Screen { free_at: (0, 30), ..screen((0, 0), (1920, 1080), 1., true) };
        let above = screen((0, -1440), (2560, 1440), 1.5, false);
        let grown = |screens: &[Screen], x, y| below_the_edge(Place { at: [x, y], size: [760., 196.] }, screens).at;
        assert_eq!(grown(&[bar], 300, -57), [300, 30], "it grows downwards");
        assert_eq!(grown(&[bar], 300, 500), [300, 500], "there is room above");
        assert_eq!(grown(&[bar, above], 300, -57), [300, 30], "most of it is on the lower one");
        assert_eq!(grown(&[bar, above], 300, -900), [300, -900]);
        assert_eq!(grown(&[bar, above], 300, -1500), [300, -1440]);
        assert_eq!(grown(&[], 300, -57), [300, -57])
    }
}
