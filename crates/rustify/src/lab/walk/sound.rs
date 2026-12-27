//! Walks: what is done to the sound.
use super::*;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn same_loudness() {
    let mut w = Walk::new(NORMAL).await;
    play_sound(&mut w, "water").await;
    assert_eq!(w.desk().audio.level, None);
    w.go(Route::Settings).await;
    w.scroll_to("Same loudness for all songs", 200.).await;
    w.click("Same loudness for all songs");
    w.at(vec2(330., 40.));
    w.wait().await;
    w.save("sound-level");
    assert!(w.desk().extra.even_out);
    // The song has no tags, so it is measured while it plays.
    let mut level = None;
    for _ in 0..80 {
        w.wait().await;
        level = w.desk().audio.level;
        if level.is_some_and(|l| (l + 5.).abs() > 0.01) {
            break;
        }
    }
    let level = level.expect("a level");
    assert!((level + 5.).abs() > 0.01 && (-24. ..=12.).contains(&level), "{level}");
    w.click("Same loudness for all songs");
    w.wait().await;
    w.wait().await;
    assert_eq!((w.desk().extra.even_out, w.desk().audio.level), (false, None));
}

/// Crossfeed and balance: by hand, with the keys, back again, and each output with its own.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn both_ears() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        play_sound(&mut w, "water").await;
        w.go(Route::Settings).await;
        w.scroll_to("Balance", 500.).await;
        w.save(&format!("sound-ears-{tag}"));
        let p = w.top("Off");
        w.press(p);
        w.wait().await;
        w.save(&format!("sound-ears-{tag}-open"));
        w.click("Medium (Chu Moy)");
        w.wait().await;
        assert_eq!(w.desk().extra.eq_crossfeed, 2);
        let a = w.node("Balance").expect("a slider").rect;
        w.at(a.center());
        w.events(&[E::PointerDown]);
        w.at(a.center() - vec2(a.width() * 0.25, 0.));
        w.wait().await;
        w.save(&format!("sound-ears-{tag}-left"));
        w.events(&[E::PointerUp]);
        w.wait().await;
        let left = w.desk().extra.eq_balance;
        assert!(left < -0.3 && left > -0.8, "{left}");
        w.click("Undo");
        w.wait().await;
        assert_eq!((w.desk().extra.eq_balance, w.desk().extra.eq_crossfeed), (0., 2));
        let id = w.node("Balance").expect("a slider").id;
        w.host.ctx.set_focus(Some(id));
        w.tap(Key::Right);
        assert!(w.desk().extra.eq_balance > 0., "an arrow moves it");
        w.wait().await;
        w.press(a.center() + vec2(40., 0.));
        w.press(a.center() + vec2(40., 0.));
        w.wait().await;
        assert_eq!(w.desk().extra.eq_balance, 0., "a double click goes back");
        // Another output begins with the same, and what is changed there stays there.
        w.desk().extra.switch_eq_output(Some("Headphones".into()));
        w.desk().extra.eq_crossfeed = 1;
        w.desk().extra.switch_eq_output(None);
        assert_eq!(w.desk().extra.eq_crossfeed, 2);
    }
    for (width, tag) in [(856, "narrow"), (760, "narrowest")] {
        let mut w = Walk::new((width, 900)).await;
        play_sound(&mut w, "harbor").await;
        (w.desk().extra.eq_crossfeed, w.desk().extra.eq_balance) = (3, 0.3);
        w.desk().v.pane = Pane::Queue;
        w.go(Route::Settings).await;
        w.scroll_to("Balance", 400.).await;
        w.save(&format!("sound-ears-{tag}"));
    }
}

/// The light beside the quality, and the way of the sound behind it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn signal_path() {
    use crate::signal::{DeviceFormat, Light};
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.desk().player.set_volume(1.);
            play_sound(&mut w, "water").await;
            w.wait().await;
            assert_eq!(w.desk().signal_light(), Some(Light::Lossless));
            w.save(&format!("sound-path-{tag}-bar"));
            let line = "Signal path: Local file, Lossless";
            if w.node(line).is_some() {
                let p = w.find(line).unwrap();
                w.at(p);
                w.click(line);
            } else {
                // Music has no room for it on its bar.
                w.click("More controls");
                w.wait().await;
                w.save(&format!("sound-path-{tag}-menu"));
                w.click("Signal path");
            }
            let s = w.host.ctx.screen;
            w.strip(&format!("sound-path-{tag}-opens"), rect(0., (s.height() - 520.).max(0.), 420., 520.), 48, 6);
            w.wait().await;
            w.save(&format!("sound-path-{tag}-lossless"));
            assert!(w.node("Limiter, At rest").is_some() && w.node("Equalizer").is_none());
            // Everything at once, while it is open.
            let d = w.desk();
            (d.extra.eq_enabled, d.extra.eq_gains, d.extra.eq_effect, d.extra.eq_crossfeed, d.extra.eq_balance) = (true, [6., 3., 0., 0., 2., 4.], 5, 2, -0.2);
            d.extra.tune(d.player.equalizer());
            d.player.set_volume(0.6);
            d.v.signal.device = Some(DeviceFormat { rate: 48_000, bits: 16 });
            w.wait().await;
            assert_eq!(w.desk().signal_light(), Some(Light::Enhanced));
            w.save(&format!("sound-path-{tag}-enhanced"));
            let step = w.host.ctx.access_nodes().iter().find(|n| n.label.starts_with("Equalizer, ")).map(|n| n.label.clone()).expect("a step");
            w.click(&step);
            w.wait().await;
            assert!(w.desk().route == Route::Settings && !w.host.ctx.popup_open(Desk::signal_id()));
            w.save(&format!("sound-path-{tag}-settings"));
            // The same button is in the settings, next to what plays.
            w.desk().v.settings_query.clear();
            w.scroll_to("Signal path", 300.).await;
            w.click("Signal path");
            w.wait().await;
            assert!(w.host.ctx.popup_open(Desk::signal_id()));
            w.save(&format!("sound-path-{tag}-note"));
            w.tap(Key::Escape);
            w.wait().await;
            assert!(!w.host.ctx.popup_open(Desk::signal_id()));
        }
    }
    // A song from Spotify that was made smaller, and nothing at all.
    let mut w = Walk::playing(NORMAL).await;
    w.wait().await;
    assert_eq!(w.desk().signal_light(), Some(Light::Lossy));
    let mut w = Walk::new(NORMAL).await;
    w.wait().await;
    assert_eq!(w.desk().signal_light(), None);
}

/// The music goes into the next room and down the hall, and comes back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_next_room() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let small = size == SMALL;
            let tag = if small { format!("{tag}-small") } else { tag.to_owned() };
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            play_sound(&mut w, "water").await;
            w.wait().await;
            w.save(&format!("sound-away-{tag}-bar"));
            let here = "Music from the next room";
            let open = |w: &mut Walk, label: &str| {
                if skin == Skin::Apple && w.node(label).is_none() {
                    w.click("Volume");
                    w.frames(30)
                }
                if w.node(label).is_some() {
                    let p = w.find(label).unwrap();
                    w.at(p);
                    w.click(label)
                } else {
                    w.click("More controls");
                    w.frames(40);
                    w.click("Distance")
                }
            };
            open(&mut w, here);
            w.wait().await;
            let view = w.node("Distance: Here").expect("the view of the rooms").rect;
            w.save(&format!("sound-away-{tag}-here"));
            // The cover is pulled away by hand, and rests in the next room.
            let cover = view.min + vec2(66., 88.);
            let away = |w: &mut Walk| w.desk().player.equalizer().live().distance;
            w.at(cover);
            w.events(&[E::PointerDown]);
            for n in 1..=9 {
                w.at(cover + vec2(n as f32 * 8.5, 0.));
                w.frames(1);
                if n == 5 {
                    w.save(&format!("sound-away-{tag}-drag"))
                }
            }
            w.events(&[E::PointerUp]);
            w.strip(&format!("sound-away-{tag}-rests"), view, 24, 2);
            w.wait().await;
            assert!(w.node("Distance: Next room").is_some());
            assert_eq!(away(&mut w), 0.5);
            w.save(&format!("sound-away-{tag}-next"));
            // With the keyboard, and by its name.
            w.tap(Key::Right);
            w.wait().await;
            assert_eq!(away(&mut w), 1.);
            w.save(&format!("sound-away-{tag}-hall"));
            w.click("Here");
            w.strip(&format!("sound-away-{tag}-back"), view, 36, 3);
            w.wait().await;
            assert_eq!(away(&mut w), 0.);
            w.click("Next room");
            w.wait().await;
            w.tap(Key::Escape);
            w.at(vec2(4., 4.));
            w.wait().await;
            assert!(!w.host.ctx.popup_open(Desk::away_popup()));
            w.save(&format!("sound-away-{tag}-closed"));
            assert_eq!(w.desk().signal_light(), Some(crate::signal::Light::Enhanced));
            // The big player has it as well.
            w.desk().expand_player();
            w.wait().await;
            w.save(&format!("sound-away-{tag}-stage"));
        }
    }
}
