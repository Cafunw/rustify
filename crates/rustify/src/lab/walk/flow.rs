//! Walks: how playing starts, stops and goes on.
use super::*;
use rustify_player::pretend;

/// Steps in real time until something has happened.
async fn until(w: &mut Walk, what: &str, done: impl Fn(&Desk) -> bool) {
    let start = Instant::now();
    while !done(w.desk_ref()) {
        assert!(start.elapsed().as_secs() < 12, "never: {what}");
        w.frames(1);
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
}
/// The part of the window above the bar of the player, in which its cards are.
fn over_the_bar(w: &Walk) -> Rect {
    let (bar, s) = (w.desk_ref().v.player_bar, w.host.ctx.screen);
    Rect { min: vec2(s.right() - 430., bar.top() - 160.), max: s.max }
}

/// The headphones leave while a song plays: it stops, and goes on with them or somewhere else.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn headphones_leave_and_come_back() {
    for (skin, tag) in skins() {
        pretend::plug("Headphones", true);
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.go(list("m_road")).await;
        w.play("water", 1, 112_000, false).await;
        w.desk().player.set_volume(0.9);
        w.wait().await;
        assert!(w.desk().audio.is_playing(), "{tag}");
        let shot = |n: &str| format!("unplugged-{tag}-{n}");

        pretend::unplug("Headphones");
        until(&mut w, "the music stops", |d| d.audio.gone.is_some()).await;
        let at = over_the_bar(&w);
        assert!(w.strip(&shot("comes"), at, 48, 2) > 5, "{tag}: the card just stands there");
        w.wait().await;
        let gone = w.desk().audio.gone.clone().unwrap();
        assert_eq!(gone.name, "Headphones");
        assert!(w.desk().audio.paused && !w.desk().audio.is_on(), "{tag}");
        w.at(Vec2::ZERO);
        w.wait().await;
        w.save(&shot("card"));
        assert!(w.node("Play here").is_some() && w.node("Always go on").is_some(), "{tag}");

        // The same headphones again: the music goes on by itself, a moment before the place.
        pretend::plug("Headphones", true);
        until(&mut w, "the music goes on", |d| d.audio.is_playing()).await;
        let back = w.desk().audio.position_ms;
        assert!((gone.position_ms - 1600..gone.position_ms).contains(&back), "{tag}: {back} after {}", gone.position_ms);
        let at = over_the_bar(&w);
        w.strip(&shot("goes"), at, 48, 2);
        w.wait().await;
        assert!(w.node("Play here").is_none(), "{tag}");
        assert_eq!(w.desk().audio.volume, 0.9, "{tag}");

        // Gone again, and on the loudspeakers it is not as loud as on the head.
        pretend::unplug("Headphones");
        until(&mut w, "the music stops", |d| d.audio.gone.is_some()).await;
        w.wait().await;
        w.click("Play here");
        until(&mut w, "the music goes on", |d| d.audio.is_playing()).await;
        w.wait().await;
        assert!(w.desk().audio.volume <= 0.4, "{tag}: {}", w.desk().audio.volume);
        assert!(w.node("Play here").is_none(), "{tag}");

        // Lost with the wish to go on in any case.
        pretend::plug("Headphones", true);
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.play("water", 1, 112_000, false).await;
        w.desk().player.set_volume(0.9);
        w.wait().await;
        pretend::unplug("Headphones");
        until(&mut w, "the music stops", |d| d.audio.gone.is_some()).await;
        w.wait().await;
        w.click("Always go on");
        until(&mut w, "the music goes on", |d| d.audio.is_playing()).await;
        w.wait().await;
        w.save(&shot("always"));
        assert!(w.desk().extra.plays_on, "{tag}");
        assert!(w.desk().audio.volume <= 0.4, "{tag}");
        w.desk().player.set_volume(0.3);
        w.wait().await;
        pretend::plug("Headphones", true);
        until(&mut w, "the music goes on with them", |d| d.audio.is_playing() && d.audio.volume == 0.9).await;
        pretend::unplug("Headphones");
        until(&mut w, "the music goes on without them", |d| d.audio.is_playing() && d.audio.volume == 0.3).await;
        assert!(w.desk().audio.gone.is_none(), "{tag}");

        // The switch among the settings.
        w.go(Route::Settings).await;
        w.scroll_to("Pause when headphones leave", 300.).await;
        w.save(&shot("setting"));
        w.click("Pause when headphones leave");
        w.wait().await;
        assert!(!w.desk().extra.plays_on, "{tag}");
    }
    css::set_skin(Skin::Glass);
}

/// The same card in a small window, over the big player and in a long language, and sent away by hand.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn headphones_leave_a_small_window() {
    for (skin, tag) in skins() {
        for (size, name, device) in [(SMALL, "small", "Headphones"), (NORMAL, "stage", "Headphones"), (SMALL, "long", "Headphones of Mira (Hands-Free AG Audio)")] {
            pretend::plug(device, true);
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.play("water", 1, 112_000, false).await;
            if name == "stage" {
                w.desk().expand_player();
                w.wait().await;
            }
            pretend::unplug(device);
            until(&mut w, "the music stops", |d| d.audio.gone.is_some()).await;
            w.wait().await;
            w.save(&format!("unplugged-{tag}-{name}"));
            for label in ["Play here", "Always go on"] {
                let a = w.node(label).unwrap_or_else(|| panic!("{tag} {name}: no {label}")).rect;
                assert!(w.host.ctx.screen.contains(a.min) && w.host.ctx.screen.contains(a.max), "{tag} {name}: {label} at {a:?}");
            }
            // With the keyboard: the cross, then the two buttons.
            let id = w.node("Always go on").unwrap().id;
            w.host.ctx.set_focus(Some(id));
            w.key(Key::Tab, false, true);
            assert_eq!(w.on(), "Play here", "{tag} {name}");
            w.tap(Key::Enter);
            until(&mut w, "the music goes on", |d| d.audio.is_playing()).await;
        }
    }
    css::set_skin(Skin::Glass);
}
