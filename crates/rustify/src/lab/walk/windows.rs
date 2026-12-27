//! Walks: more than one window.
use super::*;
use crate::beside::{LYRICS, NEXT, PLAYER};
use rust_glass::context::HostCommand;

/// The desktop of these walks: one monitor with a task bar, and more pixels than points.
const DESKTOP: Screen = Screen { at: (0, 0), size: (2400, 1350), free_at: (0, 0), free_size: (2400, 1290), scale: 1.25, primary: true };

/// What the system does for the windows beside the main one.
impl Walk {
    fn wanted(&mut self) -> Vec<WindowSpec> {
        self.app.windows(&|| vec![DESKTOP])
    }
    fn want(&mut self, key: &'static str) -> WindowSpec {
        self.wanted().into_iter().find(|s| s.key == key).unwrap_or_else(|| panic!("no window {key}"))
    }
    /// Opens the window, or gives it the size that the app wants now.
    fn opened(&mut self, key: &'static str, scale: f32) -> WindowSpec {
        let s = self.want(key);
        self.host.open_window(key, (s.size.0 * scale) as u32, (s.size.1 * scale) as u32, scale, s.see_through);
        self.host.window_ctx(key).expect("it is open").set_accessibility(true);
        s
    }
    fn side(&mut self, key: &'static str, events: &[E]) {
        self.host.step_window(&mut self.app, key, 1. / 60., events)
    }
    fn sides(&mut self, key: &'static str, frames: usize) {
        for _ in 0..frames {
            self.side(key, &[])
        }
    }
    /// The same in the time that music takes.
    async fn live(&mut self, key: &'static str, frames: usize) {
        for _ in 0..frames {
            self.side(key, &[]);
            tokio::time::sleep(Duration::from_millis(16)).await
        }
    }
    fn side_find(&mut self, key: &'static str, label: &str) -> Option<Vec2> {
        let ctx = self.host.window_ctx(key)?;
        ctx.access_nodes().iter().rev().find(|n| n.label == label && n.role != Role::Heading).map(|n| n.rect.center())
    }
    fn side_click(&mut self, key: &'static str, label: &str) {
        let at = self.side_find(key, label).unwrap_or_else(|| panic!("no widget named {label:?} in the window {key}"));
        self.side(key, &[E::PointerMoved(at)]);
        self.side(key, &[E::PointerDown]);
        self.side(key, &[E::PointerUp])
    }
    fn side_key(&mut self, key: &'static str, k: Key, shift: bool) {
        self.side(key, &[E::Modifiers(Modifiers { shift, ..Default::default() }), E::Key(k)]);
        self.side(key, &[E::Modifiers(Modifiers::default())])
    }
    /// Whether it asked for the main window since the last time.
    fn main_was_called(&mut self, key: &'static str) -> bool {
        let all = std::mem::take(&mut self.host.window_ctx(key).expect("it is open").host_commands);
        all.iter().any(|c| matches!(c, HostCommand::Show))
    }
    /// Draws both windows by turns until what they load is there.
    async fn both(&mut self, key: &'static str) {
        for _ in 0..3 {
            self.wait().await;
            self.sides(key, 25)
        }
    }
    /// The window over a desktop that is bright on the left and dark on the right.
    fn side_image(&mut self, key: &'static str) -> image::RgbaImage {
        let ctx = self.host.window_ctx(key).expect("it is open");
        let k = ctx.pixels_per_point;
        let (w, h) = ((ctx.screen.width() * k).round() as u32, (ctx.screen.height() * k).round() as u32);
        let mut all = image::RgbaImage::from_raw(w, h, self.host.window_pixels(key)).expect("a full frame");
        for (x, y, p) in all.enumerate_pixels_mut() {
            let lines = y / 6 % 3 == 0 && x / 40 % 5 != 0;
            let behind = match (x * 2 < w, lines) {
                (true, true) => 40u8,
                (true, false) => 250,
                (false, true) => 200,
                (false, false) => 24,
            };
            let left = 255 - p[3] as u32;
            for c in 0..3 {
                p[c] = (p[c] as u32 + behind as u32 * left / 255).min(255) as u8
            }
            p[3] = 255
        }
        all
    }
    fn side_save(&mut self, key: &'static str, name: &str) {
        self.side_image(key).save(self.out.join(format!("{name}.png"))).expect("a writable folder")
    }
    /// Every `step`th of so many frames, one below the other. Returns how many of them differ.
    async fn side_strip(&mut self, key: &'static str, name: &str, frames: usize, step: usize) -> usize {
        let mut all = Vec::new();
        for n in 0..frames {
            self.live(key, 1).await;
            if n % step == 0 {
                all.push(self.side_image(key))
            }
        }
        let (w, h) = all[0].dimensions();
        let mut out = image::RgbaImage::new(w, (h + 4) * all.len() as u32);
        for (n, i) in all.iter().enumerate() {
            image::imageops::replace(&mut out, i, 0, (n as u32 * (h + 4)) as i64)
        }
        out.save(self.out.join(format!("{name}.png"))).expect("a writable folder");
        all.windows(2).filter(|p| p[0] != p[1]).count()
    }
    /// Goes on from here with sound, which nobody hears.
    async fn listen(&mut self, ms: u64) {
        self.desk().player.seek_ms(ms);
        self.desk().player.send(PlayerCommand::SetPaused(false));
        for _ in 0..40 {
            self.frames(1);
            tokio::time::sleep(Duration::from_millis(16)).await
        }
        assert!(self.desk().audio.is_playing(), "it plays")
    }
    /// Goes on from shortly before the end of the song until the card is wanted, and opens it.
    async fn card(&mut self) -> WindowSpec {
        let at = self.desk().audio.duration_ms - 8_000;
        self.listen(at).await;
        for _ in 0..100 {
            if self.wanted().iter().any(|s| s.key == NEXT) {
                break;
            }
            self.frames(1);
            tokio::time::sleep(Duration::from_millis(16)).await
        }
        self.opened(NEXT, 1.25)
    }
    async fn hold(&mut self) {
        self.desk().player.send(PlayerCommand::SetPaused(true));
        self.wait().await
    }
}

/// The lyrics over other programs: switched on, put in place, made larger, locked, and gone when nothing plays.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn lyrics_over_other_windows() {
    for (skin, tag) in skins() {
        let shot = |name: &str| format!("over-{tag}-{name}");
        let mut w = Walk::playing(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.wait().await;
        assert!(w.wanted().is_empty(), "{tag}: nobody asked for a window");

        // On in the settings, and there although the song is paused.
        w.go(Route::Settings).await;
        w.scroll_to("Lyrics over other windows", 300.).await;
        w.click("Lyrics over other windows");
        w.wait().await;
        assert!(w.desk().extra.desk_lyrics);
        w.save(&shot("settings"));
        let s = w.opened(LYRICS, 1.25);
        assert!(s.on_top && s.see_through && !s.click_through && !s.takes_focus && !s.in_taskbar, "{tag}: {s:?}");
        let (width, height) = (s.size.0 * 1.25, s.size.1 * 1.25);
        assert_eq!(s.at, Some(((1200. - width / 2.) as i32, 1290 - 60 - height.round() as i32)), "{tag}: at the bottom of the screen");
        assert!(w.side_strip(LYRICS, &shot("comes"), 30, 5).await > 3, "{tag}: it comes into sight");
        w.sides(LYRICS, 40);
        w.side_save(LYRICS, &shot("line"));

        // The next line takes the place of the last one.
        w.listen(78_200).await;
        assert!(w.side_strip(LYRICS, &shot("next"), 84, 7).await > 8, "{tag}: the lines move on");
        w.listen(84_800).await;
        w.live(LYRICS, 90).await;
        w.side_save(LYRICS, &shot("pause"));
        w.hold().await;

        // The pointer finds what there is to press.
        w.side(LYRICS, &[E::PointerMoved(vec2(300., 50.))]);
        w.sides(LYRICS, 30);
        assert_eq!(w.host.window_ctx(LYRICS).unwrap().cursor, rust_glass::context::Cursor::Grab, "{tag}: it can be dragged");
        w.side_save(LYRICS, &shot("tools"));
        let before = s;
        w.side_click(LYRICS, "Larger text");
        w.side_click(LYRICS, "Larger text");
        let s = w.opened(LYRICS, 1.25);
        assert!(s.size.1 > before.size.1 + 20. && s.size.0 == before.size.0, "{tag}: {:?}", s.size);
        assert!(s.at.unwrap().1 < before.at.unwrap().1, "{tag}: its lower edge stays");
        w.sides(LYRICS, 30);
        w.side_save(LYRICS, &shot("larger"));
        w.side_click(LYRICS, "Smaller text");
        w.side_click(LYRICS, "Smaller text");
        // At the upper edge of the screen it grows downwards, and its buttons stay within reach.
        let size = w.want(LYRICS).size;
        w.app.window_moved(LYRICS, WindowPlace { at: Some((300, 0)), size, filled: false });
        w.opened(LYRICS, 1.25);
        w.side_click(LYRICS, "Larger text");
        w.side_click(LYRICS, "Larger text");
        let s = w.opened(LYRICS, 1.25);
        assert!(s.at == Some((300, 0)) && s.size.1 > size.1 + 20., "{tag}: {:?} {:?}", s.at, s.size);
        w.side_click(LYRICS, "Smaller text");
        w.side_click(LYRICS, "Smaller text");
        w.side(LYRICS, &[E::PointerLeft]);

        // Dragged elsewhere and made small and large by its edges.
        for (name, size) in [("small", (340., 66.)), ("high", (560., 260.))] {
            w.app.window_moved(LYRICS, WindowPlace { at: Some((100, 60)), size, filled: false });
            let s = w.opened(LYRICS, 1.25);
            assert_eq!((s.at, s.size), (Some((100, 60)), size), "{tag}: where the hand left it");
            w.sides(LYRICS, 30);
            w.side_save(LYRICS, &shot(name));
        }

        // Locked, it lets the pointer through and says how that ends.
        w.side(LYRICS, &[E::PointerMoved(vec2(300., 50.))]);
        w.sides(LYRICS, 20);
        w.side_click(LYRICS, "Click through the lyrics");
        w.side(LYRICS, &[E::PointerLeft]);
        assert!(w.want(LYRICS).click_through && w.desk().extra.desk_lyrics_locked, "{tag}");
        w.sides(LYRICS, 30);
        w.side_save(LYRICS, &shot("locked"));
        w.sides(LYRICS, 60 * 4);
        assert!(w.side_find(LYRICS, "Close").is_none(), "{tag}: nothing to press");
        w.frames(30);
        w.click("Click through the lyrics");
        w.wait().await;
        assert!(!w.want(LYRICS).click_through, "{tag}: unlocked in the settings");

        // It goes some time after the music, and comes back with it.
        w.sides(LYRICS, 60 * 11);
        assert!(w.wanted().is_empty(), "{tag}: nothing plays");
        w.listen(74_000).await;
        w.opened(LYRICS, 1.25);
        w.live(LYRICS, 20).await;
        // A song without lyrics that are timed has only its name to show.
        w.play("water", 2, 5_000, false).await;
        w.opened(LYRICS, 1.25);
        w.live(LYRICS, 30).await;
        w.side_save(LYRICS, &shot("name"));
        w.sides(LYRICS, 60 * 5);
        w.frames(2);
        assert!(w.wanted().is_empty(), "{tag}: the name alone does not stay");
        w.play("water", 1, 74_000, false).await;
        w.opened(LYRICS, 1.25);
        w.live(LYRICS, 30).await;

        // The main window may be gone. This one goes on by itself.
        w.hold().await;
        w.desk().player.send(PlayerCommand::SetPaused(false));
        w.desk().player.seek_ms(95_600);
        w.sides(LYRICS, 60);
        w.live(LYRICS, 60).await;
        assert!(w.desk().audio.position_ms > 95_000, "{tag}: it follows the player");
        w.side_save(LYRICS, &shot("alone"));

        w.side(LYRICS, &[E::PointerMoved(vec2(300., 50.))]);
        w.sides(LYRICS, 20);
        w.side_click(LYRICS, "Close");
        w.side(LYRICS, &[E::PointerLeft]);
        assert!(!w.desk().extra.desk_lyrics, "{tag}");
        w.sides(LYRICS, 60);
        assert!(w.wanted().is_empty(), "{tag}: closed");
    }
    css::set_skin(Skin::Glass);
}

/// Without a desktop that shows through there is a background, and with less motion nothing slides.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn lyrics_over_other_windows_without_effects() {
    for (skin, tag) in skins() {
        let mut w = Walk::playing(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.desk().extra.reduce = true;
        w.desk().show_overlay(true);
        w.wait().await;
        let s = w.want(LYRICS);
        w.host.open_window(LYRICS, s.size.0 as u32, s.size.1 as u32, 1., false);
        w.sides(LYRICS, 4);
        w.side_save(LYRICS, &format!("over-{tag}-opaque"));
        assert!(w.host.window_pixels(LYRICS).chunks_exact(4).all(|p| p[3] == 255), "{tag}: nothing shows through");
    }
    css::set_skin(Skin::Glass);
}

/// The big player moves into a window of its own, and the main one is free for pages.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn big_player_in_its_own_window() {
    for (skin, tag) in skins() {
        let shot = |name: &str| format!("aside-{tag}-{name}");
        let mut w = Walk::playing(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.wait().await;
        w.desk().expand_player();
        w.wait().await;
        // Its button for more is about the song in the Apple version, which has one for this instead.
        let apple = skin == Skin::Apple;
        if !apple {
            w.click("More controls");
            w.frames(30);
            w.click("Window");
            w.frames(30)
        }
        w.save(&shot("menu"));
        w.click("Player in its own window");
        w.wait().await;
        assert!(!w.desk().v.expanded, "{tag}: it left the main window");
        let s = w.opened(PLAYER, 1.25);
        assert!(s.takes_focus && s.in_taskbar && s.resizable && !s.on_top && !s.see_through && !s.full_screen, "{tag}: {s:?}");
        assert!(s.title.starts_with("Long Way Down to Water"), "{tag}: {}", s.title);
        assert_eq!(s.at, Some((550, 220)), "{tag}: in the middle");
        assert!(w.side_strip(PLAYER, &shot("comes"), 24, 6).await > 1, "{tag}: it comes into sight");
        w.both(PLAYER).await;
        w.side_save(PLAYER, &shot("cover"));
        w.side_click(PLAYER, "Music from the next room");
        w.sides(PLAYER, 40);
        w.side_save(PLAYER, &shot("away"));
        assert!(w.side_find(PLAYER, "Next room").is_some() && w.find("Next room").is_none(), "{tag}");
        w.side_key(PLAYER, Key::Escape, false);
        w.sides(PLAYER, 40);

        // The main window goes elsewhere, and this one stays as it is.
        w.go(Route::item("spotify:album:arcade")).await;
        w.both(PLAYER).await;
        w.save(&shot("main"));
        assert!(!w.main_was_called(PLAYER) && w.side_find(PLAYER, "Close window").is_some());

        w.side_click(PLAYER, "Lyrics");
        w.live(PLAYER, 40).await;
        w.both(PLAYER).await;
        w.side_save(PLAYER, &shot("lyrics"));
        assert_eq!((w.desk().v.stage.mode, w.desk().v.beside.aside.own.stage.mode), (0, 1), "{tag}: each has its own");
        w.side_click(PLAYER, "Queue");
        w.both(PLAYER).await;
        w.side_save(PLAYER, &shot("queue"));
        assert_eq!(w.desk().v.pane, Pane::None, "{tag}: the main window has no panel");
        w.side_click(PLAYER, "Queue");
        w.sides(PLAYER, 40);

        // Its menus open there, and pages in the main window, which comes forward.
        if apple {
            w.side_click(PLAYER, "More options")
        } else {
            w.side_click(PLAYER, "More controls");
            w.sides(PLAYER, 30);
            w.side_save(PLAYER, &shot("more"));
            w.side_click(PLAYER, "Devices");
            w.both(PLAYER).await;
            w.side_save(PLAYER, &shot("devices"));
            w.side_key(PLAYER, Key::Escape, false);
            w.sides(PLAYER, 40);
            w.side_click(PLAYER, "More controls");
            w.sides(PLAYER, 30);
            assert!(w.side_find(PLAYER, "Full screen").is_some() && w.side_find(PLAYER, "Visualizer").is_none(), "{tag}: that is in the main window");
            w.side_click(PLAYER, "Sound");
            w.sides(PLAYER, 30);
            w.side_click(PLAYER, "Signal path");
            w.sides(PLAYER, 40);
            w.side_save(PLAYER, &shot("signal"));
            assert!(w.host.window_ctx(PLAYER).unwrap().popup_open(Desk::signal_id()), "{tag}");
            w.side_key(PLAYER, Key::Escape, false);
            w.sides(PLAYER, 40);
            w.side_click(PLAYER, "More controls");
            w.sides(PLAYER, 30);
            w.side_click(PLAYER, "Song options")
        }
        assert!(w.side_find(PLAYER, "Player in its own window").is_none() && w.side_find(PLAYER, "Mini player").is_none(), "{tag}");
        w.sides(PLAYER, 30);
        w.side_save(PLAYER, &shot("song"));
        w.main_was_called(PLAYER);
        w.side_click(PLAYER, "Go to album");
        w.sides(PLAYER, 30);
        assert_eq!(w.desk().route.uri(), "spotify:album:water", "{tag}");
        assert!(w.main_was_called(PLAYER) && !w.desk().v.expanded, "{tag}: the page is in the main window");
        assert!(w.desk().v.beside.aside.on, "{tag}: and the player stays");

        // The keys of the player work, and the whole screen is that of this window.
        let paused = w.desk().player.snapshot().paused;
        w.side_key(PLAYER, Key::Space, false);
        tokio::time::sleep(Duration::from_millis(60)).await;
        w.sides(PLAYER, 3);
        assert_ne!(w.desk().player.snapshot().paused, paused, "{tag}");
        w.side_key(PLAYER, Key::Space, false);
        w.side_key(PLAYER, Key::F(11), false);
        assert!(w.want(PLAYER).full_screen && !w.desk().v.fullscreen, "{tag}");
        w.host.open_window(PLAYER, 2400, 1350, 1.25, false);
        w.both(PLAYER).await;
        w.side_save(PLAYER, &shot("whole"));
        w.side_key(PLAYER, Key::Escape, false);
        assert!(!w.want(PLAYER).full_screen, "{tag}");

        // A visualizer in the main window has its own lyrics and its own full screen.
        w.app.0.open_visual(&mut w.host.ctx);
        w.wait().await;
        let (words, mode) = (w.desk().extra.visual.words, w.desk().v.beside.aside.own.stage.mode);
        w.side_key(PLAYER, Key::Char('l'), false);
        w.sides(PLAYER, 3);
        assert!(w.desk().extra.visual.words == words && w.desk().v.beside.aside.own.stage.mode != mode, "{tag}");
        w.side_key(PLAYER, Key::Char('l'), false);
        w.side_key(PLAYER, Key::F(11), false);
        assert!(w.want(PLAYER).full_screen && !w.desk().v.fullscreen, "{tag}: over the visualizer");
        w.side_key(PLAYER, Key::F(11), false);
        assert!(!w.want(PLAYER).full_screen, "{tag}");
        w.app.0.close_visual(&mut w.host.ctx);
        w.wait().await;

        // Where it was left it opens again.
        w.app.window_moved(PLAYER, WindowPlace { at: Some((40, 30)), size: (520., 560.), filled: false });
        w.opened(PLAYER, 1.25);
        w.both(PLAYER).await;
        w.side_save(PLAYER, &shot("small"));
        w.side_click(PLAYER, "Queue");
        w.both(PLAYER).await;
        w.side_save(PLAYER, &shot("small-queue"));
        w.side_key(PLAYER, Key::Escape, false);
        w.sides(PLAYER, 40);
        w.side_click(PLAYER, "Close window");
        assert!(w.wanted().is_empty(), "{tag}: closed");
        w.host.close_window(PLAYER);
        w.key(Key::F(11), false, true);
        let s = w.want(PLAYER);
        assert_eq!((s.at, s.size), (Some((40, 30)), (520., 560.)), "{tag}");
        w.key(Key::F(11), false, true);
        assert!(w.wanted().is_empty(), "{tag}: the same keys close it");
    }
    css::set_skin(Skin::Glass);
}

/// Shortly before a song ends a card says what comes next, and that it has begun.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_card_says_what_comes_next() {
    let label = "Show the next song before it starts";
    for (skin, tag) in skins() {
        let shot = |name: &str| format!("card-{tag}-{name}");
        let mut w = Walk::playing(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.wait().await;
        let end = w.desk().audio.duration_ms;
        let names = |w: &mut Walk| {
            let a = &w.desk().audio;
            (a.now_playing.as_ref().unwrap().title.clone(), a.upcoming[0].track.title.clone())
        };
        let (first, second) = names(&mut w);
        let says = |begun: bool, title: &str| format!("{}: {title}", if begun { "Now playing" } else { "Up next" });

        // It shows itself once it is switched on, over the settings too.
        w.go(Route::Settings).await;
        w.scroll_to(label, 300.).await;
        w.click(label);
        w.wait().await;
        assert!(w.desk().extra.next_card);
        w.save(&shot("settings"));
        let s = w.opened(NEXT, 1.25);
        assert!(s.on_top && s.see_through && !s.takes_focus && !s.in_taskbar && !s.resizable, "{tag}: {s:?}");
        assert_eq!(s.at, Some((2400 - 465, 1290 - 145)), "{tag}: in the corner of the screen");
        assert!(w.side_strip(NEXT, &shot("comes"), 30, 5).await > 3, "{tag}: it comes into sight");
        w.sides(NEXT, 40);
        assert!(w.side_find(NEXT, &says(false, &second)).is_some(), "{tag}");
        w.side_save(NEXT, &shot("next"));
        w.side(NEXT, &[E::PointerMoved(vec2(180., 60.))]);
        w.sides(NEXT, 60 * 8);
        w.side_save(NEXT, &shot("held"));
        assert!(w.wanted().iter().any(|s| s.key == NEXT), "{tag}: the pointer keeps it");
        w.app.window_moved(NEXT, WindowPlace { at: Some((300, 200)), size: s.size, filled: false });
        w.side(NEXT, &[E::PointerLeft]);
        w.sides(NEXT, 60 * 3);
        assert!(w.wanted().is_empty(), "{tag}: it has been seen");
        w.host.close_window(NEXT);

        // Nobody needs it while Rustify is in front.
        w.listen(end - 8_000).await;
        assert!(w.wanted().is_empty(), "{tag}: the window is there");
        w.desk().v.behind = true;
        w.desk().v.sleep = Some(SleepTimer::EndOfTrack { uri: String::new() });
        assert!(w.wanted().is_empty(), "{tag}: the music ends before it");
        w.desk().v.sleep = None;
        assert_eq!(w.opened(NEXT, 1.25).at, Some((300, 200)), "{tag}: where the hand left it");
        w.live(NEXT, 40).await;
        assert!(w.side_find(NEXT, &says(false, &second)).is_some(), "{tag}");

        // Its button takes the music there at once.
        w.side(NEXT, &[E::PointerMoved(vec2(180., 60.))]);
        w.sides(NEXT, 20);
        w.side_click(NEXT, "Next track");
        w.side(NEXT, &[E::PointerLeft]);
        assert!(w.side_strip(NEXT, &shot("begins"), 60, 6).await > 2, "{tag}: the words change");
        w.side_save(NEXT, &shot("begun"));
        assert_eq!(names(&mut w).0, second, "{tag}");
        assert!(w.side_find(NEXT, &says(true, &second)).is_some() && w.side_find(NEXT, "Next track").is_none(), "{tag}");
        w.sides(NEXT, 60 * 4);
        assert!(w.wanted().is_empty(), "{tag}: it goes by itself");
        w.host.close_window(NEXT);
        assert_ne!(first, second);

        // Sent away it does not come again for this song, and does for the next one.
        w.card().await;
        w.live(NEXT, 40).await;
        w.side(NEXT, &[E::PointerMoved(vec2(180., 60.))]);
        w.sides(NEXT, 20);
        w.side_click(NEXT, "Close");
        w.side(NEXT, &[E::PointerLeft]);
        w.live(NEXT, 60).await;
        w.frames(2);
        assert!(w.wanted().is_empty(), "{tag}: nobody wants to see it");
        w.host.close_window(NEXT);
        w.play("water", 3, 5_000, false).await;
        w.card().await;
        w.live(NEXT, 30).await;

        // Pressed, it opens Rustify. The main window comes to the front, and it goes.
        let (_, next) = names(&mut w);
        w.main_was_called(NEXT);
        w.side_click(NEXT, &says(false, &next));
        assert!(w.main_was_called(NEXT), "{tag}");
        w.live(NEXT, 60).await;
        assert!(w.wanted().is_empty(), "{tag}");
        w.host.close_window(NEXT);
        w.hold().await;

        // A song that repeats has no next one, and without effects nothing shows through or slides.
        w.play("water", 1, 5_000, false).await;
        w.desk().player.send(PlayerCommand::SetRepeat(RepeatMode::Track));
        w.listen(end - 8_000).await;
        assert!(w.wanted().is_empty(), "{tag}: it starts again");
        w.desk().player.send(PlayerCommand::SetRepeat(RepeatMode::Off));
        w.desk().extra.reduce = true;
        let s = w.card().await;
        w.host.open_window(NEXT, s.size.0 as u32, s.size.1 as u32, 1., false);
        w.live(NEXT, 30).await;
        w.side_save(NEXT, &shot("opaque"));
        assert!(w.host.window_pixels(NEXT).chunks_exact(4).all(|p| p[3] == 255), "{tag}: nothing shows through");
        w.hold().await;
        w.sides(NEXT, 60 * 3);
        assert!(w.wanted().is_empty(), "{tag}: paused, nothing comes");
    }
    css::set_skin(Skin::Glass);
}
