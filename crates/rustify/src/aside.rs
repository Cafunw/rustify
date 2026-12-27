//! The big player in a window of its own, which can stay on a second screen while the main window is used to
//! browse. It is the same player: [`Own`] has what each of the two windows needs for itself, and takes the
//! place of what the main one has while this one is drawn.
use super::*;
use beside::{pixels, within_reach, Place, PLAYER};
use rust_glass::{animation::Spring, input::Key, Screen, WindowInfo, WindowPlace, WindowSpec};
use ui_kit::Wall;

/// How large it opens, and the least that has room for the controls.
const SIZE: [f32; 2] = [1040., 680.];
const LEAST: (f32, f32) = (520., 560.);
/// Where the line with the buttons of the window begins, and its height.
const TOP: f32 = 12.;
pub const LINE: f32 = 40.;
/// What is left of the player next to a panel, or the panel lies over it.
const BESIDE: f32 = 480.;

#[derive(Default)]
pub struct Aside {
    /// It is wanted. It opens after this frame.
    pub on: bool,
    open: bool,
    /// It fills its screen.
    full: bool,
    /// Its button to close it was pressed.
    leaves: bool,
    at: Option<(i32, i32)>,
    size: [f32; 2],
    /// The middle of the main window on the desktop.
    main_at: Option<(i32, i32)>,
    pub own: Own,
    wall: Wall,
}
impl Aside {
    /// Notes where the main window is before this one opens, which then takes another screen.
    pub fn look(&mut self, main: &Window) {
        if self.on && !self.open {
            let size = main.outer_size();
            self.main_at = main.outer_position().ok().map(|p| (p.x + size.width as i32 / 2, p.y + size.height as i32 / 2))
        }
    }
    /// The cover is seen there, and with it its video.
    pub fn shows_cover(&self) -> bool {
        self.on && self.own.stage.mode == 0
    }
}

macro_rules! own {
    ($($name:ident: $kind:ty,)*) => {
        /// What the two windows have each for themselves, with the names it has in [`View`].
        #[derive(Default)]
        pub struct Own { $(pub $name: $kind,)* }
        impl Own {
            fn trade(&mut self, v: &mut View) {
                $(std::mem::swap(&mut self.$name, &mut v.$name);)*
            }
        }
    };
}
own! {
    expanded: bool,
    fullscreen: bool,
    whole_screen: bool,
    stage: stage::Stage,
    pane: Pane,
    last_pane: Pane,
    pane_at_once: bool,
    pane_seen: Option<Pane>,
    pane_prev: Option<Pane>,
    pane_at: f64,
    seek: Option<f32>,
    editing: bool,
    menu: Option<menus::Menu>,
    menu_pos: Vec2,
    menu_anchor: Option<Rect>,
    menu_time: f64,
    menu_focus: bool,
    menu_exit: Option<menus::MenuExit>,
    menu_from: Option<Id>,
    submenu: Option<menus::Submenu>,
    submenu_pos: Vec2,
    submenu_anchor: Rect,
    submenu_time: f64,
    submenu_leaves: bool,
    submenu_from: Option<Id>,
    create_add_track: Option<Arc<[Track]>>,
    right_targets: Vec<(Rect, menus::Menu)>,
    page_targets: usize,
    floating: [Rect; 5],
    afloat: [Rect; 2],
    more: Rect,
    more_has_volume: bool,
    key_from: Option<rust_glass::widgets::popup::PopupFrom>,
    key_from_more: bool,
    key_at: Option<f32>,
    signal: signal::Shown,
    away: distance::Away,
    speed_from: speed::Opener,
    part: part::Part,
    player_bar: Rect,
    player_art: Rect,
    queue_tab: u8,
    queue_rows: Vec<(usize, Rect)>,
    queue_top: f32,
    queue_seats: glide::Seats,
}

/// Where it opens for the first time: in the middle of a screen that does not have the main window, if there
/// is one. A small screen makes it smaller.
fn first_place(screens: &[Screen], main_at: Option<(i32, i32)>) -> (Option<(i32, i32)>, [f32; 2]) {
    let has = |s: &Screen, (x, y): (i32, i32)| (s.at.0..s.at.0 + s.size.0 as i32).contains(&x) && (s.at.1..s.at.1 + s.size.1 as i32).contains(&y);
    let other = main_at.and_then(|p| screens.iter().find(|s| !has(s, p)));
    let Some(s) = other.or(screens.iter().find(|s| s.primary)).or(screens.first()) else { return (None, SIZE) };
    let most = [s.free_size.0, s.free_size.1].map(|v| (v as f64 / s.scale * 0.92) as f32);
    let size = [SIZE[0].min(most[0]).max(LEAST.0), SIZE[1].min(most[1]).max(LEAST.1)];
    let [w, h] = pixels(size, s);
    // Its buttons are at the top, so that has to be there if it does not fit.
    let start = |at: i32, room: u32, len: i32| at + ((room as i32 - len) / 2).max(0);
    (Some((start(s.free_at.0, s.free_size.0, w), start(s.free_at.1, s.free_size.1, h))), size)
}

/// How much of the player is there since its window opened.
pub fn shown(ctx: &mut Context, pace: Tuning) -> f32 {
    let id = Id::new("aside-shown");
    if ctx.try_get::<Spring>(id).is_none() {
        ctx.set(id, Spring::new(0.))
    }
    ctx.animate_bool(id, true, pace).clamp(0., 1.)
}

impl Desk {
    /// Whether the big player can have a window of its own, and does not have it here already.
    pub fn can_stand_aside(&self) -> bool {
        self.v.beside.draws() && !self.v.apart
    }
    /// Opens the big player in a window of its own, or closes that.
    pub fn show_aside(&mut self, on: bool) {
        if !on {
            self.v.beside.aside.on = false;
            return;
        }
        if !self.can_stand_aside() {
            return;
        }
        // It moves out of this window as it is. Otherwise it begins with the lyrics.
        let mut own = Own::default();
        own.stage.mode = if self.v.expanded { self.v.stage.mode } else { 1 };
        if self.v.expanded && self.v.pane == Pane::Queue {
            own.pane = std::mem::take(&mut self.v.pane)
        }
        (self.v.expanded, self.v.fullscreen) = (false, false);
        self.v.beside.aside = Aside { on: true, own, ..Default::default() }
    }
    /// Lets it fill its screen, or no longer.
    pub fn fill_aside(&mut self) {
        self.v.beside.aside.full ^= true;
        self.v.fullscreen = self.v.beside.aside.full
    }
    /// What its button to close it does.
    pub fn leave_aside(&mut self) {
        self.v.beside.aside.leaves = true
    }
    pub fn aside_window(&mut self, screens: &dyn Fn() -> Vec<Screen>) -> Option<WindowSpec> {
        let news = self.news_beside();
        let st = &mut self.v.beside.aside;
        if !st.on {
            st.open = false;
            return None;
        }
        if !std::mem::replace(&mut st.open, true) {
            let screens = screens();
            let left = self.extra.own_player_place.filter(|p| within_reach(p, &screens));
            (st.at, st.size) = left.map_or_else(|| first_place(&screens, st.main_at), |p| (Some(p.at.into()), p.size))
        }
        let song = self.audio.now_playing.as_ref().map(|t| t.title.as_str()).filter(|t| !t.is_empty());
        Some(WindowSpec {
            key: PLAYER,
            // The name alone is that of the main window, by which another start of the program finds it.
            title: format!("{} · Rustify", song.unwrap_or(tr("Now playing"))),
            size: st.size.into(),
            min_size: LEAST,
            at: st.at,
            takes_focus: true,
            in_taskbar: true,
            full_screen: st.full,
            corner: 14.,
            news,
            ..Default::default()
        })
    }
    pub fn aside_moved(&mut self, place: WindowPlace) -> bool {
        let st = &mut self.v.beside.aside;
        let now = place.at.or(st.at);
        let size: [f32; 2] = place.size.into();
        // On the whole screen it is where it will come back from.
        if place.filled || st.full || now == st.at && size.iter().zip(st.size).all(|(a, b)| (a - b).abs() < 1.) {
            return false;
        }
        (st.at, st.size) = (now, size);
        self.extra.own_player_place = Some(Place { at: now.unwrap_or_default().into(), size });
        true
    }

    /// What of it belongs into the main window: a page, and what lies over pages.
    fn elsewhere(&self) -> (Route, u64, [bool; 6]) {
        let over = [self.v.sheet.is_some(), self.v.credits.is_some(), self.v.artist_modal.is_some(), self.v.cover_view.is_some(), self.v.feed.is_some(), self.dj.open];
        (self.route.clone(), self.v.radio_seq as u64, over)
    }
    pub fn draw_aside(&mut self, ctx: &mut Context, info: &WindowInfo<'_>, glow: ImageId) {
        let before = self.elsewhere();
        let mut own = std::mem::take(&mut self.v.beside.aside.own);
        own.trade(&mut self.v);
        // No button of the system is in the way of its own ones.
        (self.v.apart, self.v.expanded, self.v.whole_screen) = (true, true, true);
        self.v.fullscreen = self.v.beside.aside.full;
        self.v.right_targets.clear();
        (self.v.floating, self.v.afloat) = Default::default();
        if self.v.menu.is_none() || self.menu_leaves() {
            self.aside_keys(ctx)
        }
        self.v.editing = false;
        self.aside_frame(ctx, info);
        if css::apple() { self.aside_apple(ctx) } else { self.aside_plain(ctx, glow) }
        self.more_menu(ctx, f32::MAX);
        self.key_menu(ctx);
        self.speed_menu(ctx);
        self.part_menu(ctx);
        self.signal_path(ctx);
        self.reasons_popup(ctx);
        self.away_room(ctx);
        self.menu(ctx);
        self.drag_preview(ctx);
        // Whatever opens a page closes the big player.
        let opened = !self.v.expanded;
        own.trade(&mut self.v);
        self.v.apart = false;
        self.v.beside.aside.own = own;
        let after = self.elsewhere();
        if opened || after != before {
            (self.v.expanded, self.v.fullscreen) = (false, false);
            if after.0 != before.0 {
                self.uncover(&after.0)
            }
            ctx.show_window()
        }
        self.share(ctx, info.window.map(|w| &**w));
        if std::mem::take(&mut self.v.beside.aside.leaves) {
            self.show_aside(false)
        }
    }
    fn aside_keys(&mut self, ctx: &mut Context) {
        if !ctx.input.keys.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(30))
        }
        if self.let_go_of_end(ctx) {
            return;
        }
        if !ctx.input.take_key(Key::Escape) {
            return self.player_shortcuts(ctx);
        }
        if ctx.close_popups() {
        } else if self.v.fullscreen {
            self.fill_aside()
        } else if self.v.pane != Pane::None {
            self.v.pane = Pane::None
        } else {
            self.leave_aside()
        }
    }
    /// Every place without something to press moves the window.
    fn aside_frame(&mut self, ctx: &mut Context, info: &WindowInfo<'_>) {
        let (id, all, full) = (Id::new("aside"), ctx.screen, self.v.fullscreen);
        let layer = ctx.layer(id, Order::Background);
        let act = chrome::frame(&mut Ui::new(ctx, layer, id, all), full, all);
        match act {
            Some(chrome::Action::Maximize) => self.fill_aside(),
            Some(a) if !full => chrome::obey(ctx, info.window.map(|w| &**w), a),
            _ => {}
        }
    }
    /// The buttons of the window, in the corner where the system has them.
    fn aside_buttons(&mut self, ctx: &mut Context) {
        let (id, s) = (Id::new("aside-buttons"), ctx.screen);
        let left = if cfg!(target_os = "macos") { TOP } else { s.right() - TOP - 2. * LINE };
        let a = rect(left, TOP, 2. * LINE, LINE);
        let layer = ctx.layer(id, Order::Bar);
        let mut ui = Ui::new(ctx, layer, id, a);
        let (glyph, name) = if self.v.fullscreen { (Icon::ArrowsIn, tr("Leave full screen")) } else { (Icon::ArrowsOut, tr("Full screen")) };
        let (whole, close) = if cfg!(target_os = "macos") { (LINE, 0.) } else { (0., LINE) };
        if icon(&mut ui, "whole", sub(a, whole, 0., LINE, LINE), glyph, name, false) {
            self.fill_aside()
        }
        if icon(&mut ui, "close", sub(a, close, 0., LINE, LINE), Icon::Close, tr("Close window"), false) {
            self.leave_aside()
        }
    }
    /// The versions without a window of its own for the big player: a background, the player, and a panel
    /// that comes in from the right.
    fn aside_plain(&mut self, ctx: &mut Context, glow: ImageId) {
        let (s, gap, spotify) = (ctx.screen, self.look.gap, css::spotify());
        if spotify && self.v.pane == Pane::Lyrics {
            // There they are no panel.
            self.show_mode(1)
        }
        let song = self.audio.now_playing.clone();
        if spotify {
            let color = self.cover_color(song.as_ref().map(|t| (&t.art, t.color)));
            ctx.background().gradient(s, 0., color.lerp(Color::BLACK, 0.35), color.lerp(Color::BLACK, 0.82), vec2(0., 1.))
        } else {
            let color = song.as_ref().and_then(|t| t.color.or_else(|| self.art.color(&t.art)));
            let art = song.as_ref().map(|t| &t.art).filter(|a| !a.sources.is_empty() && !self.extra.plain);
            self.art.trade_wall(&mut self.v.beside.aside.wall);
            self.art.wallpaper(ctx, art, glow, color.unwrap_or(0x9a60ac), self.look.light);
            self.art.trade_wall(&mut self.v.beside.aside.wall)
        }
        let shown = shown(ctx, shell::SLIDE);
        let open = self.v.pane != Pane::None;
        if open {
            self.v.last_pane = self.v.pane
        }
        let part = ctx.animate_bool(Id::new("inspector"), open, shell::SLIDE).clamp(0., 1.);
        let wide = if spotify { self.side_width() } else { self.look.side }.min(s.width() - 2. * gap);
        let covers = s.width() - wide - gap < BESIDE;
        let at = |part: f32| {
            let right = s.right() - if covers { 0. } else { (wide + gap) * part };
            Rect { min: vec2(20., TOP), max: vec2(right - 20., s.bottom() - 16.) }
        };
        self.stage(ctx, at(part), at(open as u8 as f32), shown);
        if part > 0.001 {
            // Below the buttons of the window.
            let top = TOP + LINE + 8.;
            let a = rect(s.right() - (wide + gap) * part, top, wide, s.bottom() - gap - top);
            if spotify {
                spotify::slab("inspector", a).show(ctx, |ui| self.side_panel(ui))
            } else {
                Panel::new("inspector", a).padding(16.).corner(self.look.radius).show(ctx, |ui| self.inspector(ui))
            };
        }
        self.aside_buttons(ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beside::tests::screen;

    #[test]
    fn the_player_opens_on_the_other_screen() {
        let (main, second) = (screen((0, 0), (1920, 1080), 1., true), screen((1920, 0), (2560, 1440), 1.25, false));
        let on = |screens: &[Screen], at| first_place(screens, at);
        assert_eq!(on(&[main, second], Some((900, 500))), (Some((1920 + 630, 271)), SIZE));
        assert_eq!(on(&[main, second], Some((2500, 500))), (Some((440, 176)), SIZE), "the main window is on the second one");
        assert_eq!(on(&[main], Some((900, 500))), (Some((440, 176)), SIZE));
        assert_eq!(on(&[main, second], None).0, Some((440, 176)), "nobody knows where that is");
        let small = screen((0, 0), (1280, 720), 1.5, true);
        let (at, size) = on(&[small], None);
        assert!(size[0] < 853. * 0.93 && size[1] == LEAST.1 && at.unwrap().0 > 0 && at.unwrap().1 == 0, "{at:?} {size:?}");
        assert_eq!(on(&[], None), (None, SIZE));
    }
}
