//! Walks: more than one window.
use super::*;
use crate::beside::LYRICS;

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
        w.side_click(LYRICS, "Let the pointer through");
        w.side(LYRICS, &[E::PointerLeft]);
        assert!(w.want(LYRICS).click_through && w.desk().extra.desk_lyrics_locked, "{tag}");
        w.sides(LYRICS, 30);
        w.side_save(LYRICS, &shot("locked"));
        w.sides(LYRICS, 60 * 4);
        assert!(w.side_find(LYRICS, "Close").is_none(), "{tag}: nothing to press");
        w.frames(30);
        w.click("Let the pointer through");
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
