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
