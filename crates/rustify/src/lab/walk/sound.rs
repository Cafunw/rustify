//! Walks: what is done to the sound.
use super::*;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn same_loudness() {
    let mut w = Walk::new(NORMAL).await;
    play_sound(&mut w, "water").await;
    w.wait().await;
    // Nothing is known about the song at first, so it is as loud as most are. Without tags it is measured.
    let mut level = None;
    let typical = 20. * rustify_core::loudness::Loudness::TYPICAL.gain(VolumeLevel::Normal).log10();
    for _ in 0..80 {
        level = w.desk().audio.level;
        if level.is_some_and(|l| (l - typical).abs() > 0.01) {
            break;
        }
        w.wait().await;
    }
    let level = level.expect("a level");
    assert!((level - typical).abs() > 0.01 && (-24. ..=12.).contains(&level), "{level}");
    w.go(Route::Settings).await;
    w.scroll_to("Normalize volume", 200.).await;
    w.at(vec2(330., 40.));
    w.wait().await;
    w.save("sound-level");
    w.click("Normalize volume");
    w.wait().await;
    w.wait().await;
    assert_eq!((w.desk().extra.normalized(), w.desk().audio.level), (None, None));
    w.click("Normalize volume");
    w.wait().await;
    w.wait().await;
    assert_eq!(w.desk().audio.level, Some(level), "what was measured is kept");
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
            // Another volume for each song would be a change on the way.
            w.desk().extra.no_normalize = true;
            w.desk().player.normalize(None);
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
                w.click("Sound");
                w.wait().await;
                w.save(&format!("sound-path-{tag}-menu"));
                w.click("Signal path");
            }
            let s = w.host.ctx.screen;
            w.strip(&format!("sound-path-{tag}-opens"), rect(0., (s.height() - 520.).max(0.), 420., 520.), 48, 6);
            w.wait().await;
            w.save(&format!("sound-path-{tag}-lossless"));
            assert!(w.node("Limiter, Not active").is_some() && w.node("Equalizer").is_none());
            // Everything at once, while it is open.
            let d = w.desk();
            (d.extra.eq_enabled, d.extra.eq_gains, d.extra.eq_effect, d.extra.eq_crossfeed, d.extra.eq_balance) = (true, [6., 3., 0., 0., 2., 4.], 5, 2, -0.2);
            d.extra.tune(d.player.equalizer());
            d.player.set_volume(0.6);
            d.v.signal.device = Some(DeviceFormat { rate: 48_000, bits: 16 });
            d.v.signal.system = Some(0.5);
            w.wait().await;
            assert_eq!(w.desk().signal_light(), Some(Light::Enhanced));
            assert!(w.node("Volume of Windows, −6 dB").is_some());
            w.save(&format!("sound-path-{tag}-enhanced"));
            let step = w.host.ctx.access_nodes().iter().find(|n| n.label.starts_with("Equalizer, ")).map(|n| n.label.clone()).expect("a step");
            w.click(&step);
            w.wait().await;
            assert!(w.desk().route == Route::Settings && !w.host.ctx.popup_open(Desk::signal_id()));
            w.save(&format!("sound-path-{tag}-settings"));
            // It leads to this one setting, and the next visit has all of them again.
            assert_eq!(w.desk().v.settings_query, "Equalizer");
            w.go(Route::item("spotify:album:water")).await;
            w.go(Route::Settings).await;
            assert!(w.desk().v.settings_query.is_empty(), "{tag}");
            // The same button is in the settings, next to what plays.
            w.scroll_to("Signal path", 300.).await;
            w.click("Signal path");
            w.wait().await;
            assert!(w.host.ctx.popup_open(Desk::signal_id()));
            w.save(&format!("sound-path-{tag}-note"));
            w.tap(Key::Escape);
            w.wait().await;
            assert!(!w.host.ctx.popup_open(Desk::signal_id()));
            // The words before it are longer here, and the page is narrower beside a panel.
            i18n::set(i18n::Language::Spanish);
            w.desk().v.pane = Pane::Queue;
            w.wait().await;
            w.save(&format!("sound-path-{tag}-narrow"));
            i18n::set(i18n::Language::English);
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
                    w.click("Sound");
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

/// The switch and the points of the equalizer are held to hear the difference, and then all is as it was.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn hold_to_compare() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            play_sound(&mut w, "water").await;
            let d = w.desk();
            (d.extra.eq_enabled, d.extra.eq_gains) = (true, [6., 4., -2., 1., 3., 5.]);
            d.extra.tune(d.player.equalizer());
            w.go(Route::Settings).await;
            w.scroll_to("Equalizer", 112.).await;
            let node = |w: &Walk, label: &str| w.node(label).unwrap_or_else(|| panic!("{label}")).rect;
            let switch = node(&w, "Equalizer").center();
            w.at(switch);
            w.wait().await;
            w.save(&format!("sound-hold-{tag}-hint"));
            let chart = Rect { min: node(&w, "60 Hz equalizer").min - vec2(34., 20.), max: node(&w, "15000 Hz equalizer").max + vec2(4., 6.) };
            let set = w.desk().extra.eq_gains;
            // A long press on the switch lets go of the curve, and the end of it switches nothing.
            w.events(&[E::PointerDown]);
            w.strip(&format!("sound-hold-{tag}-flat"), chart, 48, 4);
            w.wait().await;
            w.save(&format!("sound-hold-{tag}-plain"));
            assert!(w.node("Equalizer").is_some() && w.desk().v.held_plain());
            w.events(&[E::PointerUp]);
            w.strip(&format!("sound-hold-{tag}-swings"), chart, 48, 4);
            w.wait().await;
            assert!(!w.desk().v.held_plain() && w.desk().extra.eq_enabled);
            // A short one still switches it.
            w.press(switch);
            w.wait().await;
            assert!(!w.desk().extra.eq_enabled);
            w.press(switch);
            w.wait().await;
            assert!(w.desk().extra.eq_enabled);
            // A point is held and moved to both sides, and its gain stays.
            let a = node(&w, "400 Hz equalizer");
            let mid = a.center().y + 2. * (a.height() - 24. - 12.) * 0.5 / 6.;
            let at = vec2(a.center().x + 3., mid);
            w.at(at);
            w.events(&[E::PointerDown]);
            w.strip(&format!("sound-hold-{tag}-comes"), chart, 40, 4);
            w.wait().await;
            w.save(&format!("sound-hold-{tag}-part"));
            assert_eq!(w.desk().v.held_part().map(f32::round), Some(400.));
            for n in 1..=16 {
                w.at(at + vec2(a.width() * 2.4 * n as f32 / 16., 14.));
                w.frames(1)
            }
            w.wait().await;
            let hz = w.desk().v.held_part().expect("still held");
            assert!((2800. ..9000.).contains(&hz), "{hz}");
            w.save(&format!("sound-hold-{tag}-moved"));
            w.events(&[E::PointerUp]);
            w.wait().await;
            assert_eq!((w.desk().v.held_part(), w.desk().extra.eq_gains), (None, set));
            // A press that moves up at once still sets the point.
            w.at(at);
            w.events(&[E::PointerDown]);
            w.at(at - vec2(0., 24.));
            w.wait().await;
            assert_eq!(w.desk().v.held_part(), None);
            w.events(&[E::PointerUp]);
            assert_ne!(w.desk().extra.eq_gains, set);
            w.click("Undo");
            w.wait().await;
            // The same from the keyboard.
            let id = w.node("150 Hz equalizer").expect("a band").id;
            w.host.ctx.focus_with_keys(id);
            w.frames(2);
            w.tap(Key::Enter);
            w.wait().await;
            assert_eq!(w.desk().v.held_part().map(f32::round), Some(150.));
            w.tap(Key::Left);
            w.tap(Key::Left);
            w.wait().await;
            assert!(w.desk().v.held_part().is_some_and(|hz| hz < 125.));
            w.save(&format!("sound-hold-{tag}-keys"));
            w.tap(Key::Enter);
            w.wait().await;
            assert_eq!((w.desk().v.held_part(), w.desk().extra.eq_gains), (None, set));
            let id = w.desk().v.held_switch().expect("the switch");
            w.host.ctx.focus_with_keys(id);
            w.frames(2);
            w.tap(Key::Enter);
            assert!(!w.desk().extra.eq_enabled, "a press switches it");
            w.frames(20);
            for _ in 0..12 {
                w.events(&[E::Repeat(Key::Enter)]);
                w.frames(2)
            }
            assert!(w.desk().v.held_plain() && w.desk().extra.eq_enabled, "and held it compares");
            w.wait().await;
            assert!(!w.desk().v.held_plain() && w.desk().extra.eq_enabled);
            if size == NORMAL {
                // In the other view as well.
                w.click("Response");
                w.wait().await;
                let switch = node(&w, "Equalizer").center();
                w.at(switch);
                w.events(&[E::PointerDown]);
                w.wait().await;
                assert!(w.desk().v.held_plain());
                w.save(&format!("sound-hold-{tag}-response"));
                w.events(&[E::PointerUp]);
                w.wait().await;
                w.click("Edit bands");
            }
        }
    }
}
