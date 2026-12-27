//! Walks: why the app did something.
use super::*;
use rustify_player::pretend_others as others;

/// Steps in real time until something has happened.
async fn until(w: &mut Walk, what: &str, done: impl Fn(&Desk) -> bool) {
    let start = Instant::now();
    while !done(w.desk_ref()) {
        assert!(start.elapsed().as_secs() < 25, "never: {what}");
        w.frames(1);
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
}
/// Pictures of `at` in real time, one after every fifth frame.
async fn real_strip(w: &mut Walk, name: &str, at: Rect, count: usize) -> usize {
    let mut all = Vec::new();
    for _ in 0..count {
        for _ in 0..5 {
            w.frames(1);
            tokio::time::sleep(Duration::from_millis(16)).await;
        }
        all.push(w.part(at))
    }
    w.save_strip(name, &all)
}
/// The end of the player with the song, or the one with the volume.
fn bar_end(w: &Walk, song: bool) -> Rect {
    let a = w.desk_ref().v.player_bar.expand(10.).intersect(w.host.ctx.screen);
    let wide = a.width().min(400.);
    rect(if song { a.left() } else { a.right() - wide }, a.top(), wide, a.height())
}
/// The end of a label, whose beginning names a program.
fn named(w: &Walk, start: &str) -> Option<Vec2> {
    w.host.ctx.access_nodes().iter().find(|n| n.label.starts_with(start)).map(|n| n.rect.center())
}

/// Another program is heard: the music steps back, says for whom, and comes back. A long sound pauses it, and a click
/// on the line keeps it loud from then on.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_music_makes_room() {
    let setting = "Make room for other programs";
    let line = "Making room for Discord";
    for (skin, tag) in skins() {
        others::quiet("Discord");
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.go(list("m_road")).await;
        w.play("water", 1, 60_000, false).await;
        w.desk().player.set_volume(0.8);
        w.wait().await;
        let shot = |n: &str| format!("room-{tag}-{n}");

        // Off at first: nothing happens.
        others::sounds("Discord", true);
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        w.wait().await;
        assert!(w.desk().audio.room.is_none() && named(&w, line).is_none(), "{tag}");
        others::quiet("Discord");

        w.go(Route::Settings).await;
        w.scroll_to(setting, 300.).await;
        w.click(setting);
        w.wait().await;
        assert!(w.desk().extra.make_room, "{tag}");
        w.go(list("m_road")).await;
        w.wait().await;
        w.save(&shot("0-before"));

        others::sounds("Discord", true);
        until(&mut w, "the music gets quieter", |d| d.audio.room.is_some()).await;
        let at = bar_end(&w, !css::spotify());
        assert!(real_strip(&mut w, &shot("1-comes"), at, 12).await > 2, "{tag}: it is just there");
        w.wait().await;
        w.save(&shot("2-quieter"));
        let room = w.desk().audio.room.clone().unwrap();
        assert!(!room.paused && room.gain < 0.3 && room.program.name == "Discord", "{tag}: {room:?}");
        assert_eq!(w.desk().audio.volume, 0.8, "{tag}: the volume is the one that was chosen");
        assert!(named(&w, line).is_some(), "{tag}: nothing says why");

        others::quiet("Discord");
        until(&mut w, "the music is loud again", |d| d.audio.room.is_none()).await;
        let at = bar_end(&w, css::spotify());
        real_strip(&mut w, &shot("3-goes"), at, 12).await;
        w.wait().await;
        assert!(named(&w, line).is_none() && w.desk().audio.is_playing(), "{tag}");

        // It goes on for long.
        others::sounds("Discord", true);
        until(&mut w, "the music waits", |d| d.audio.room.as_ref().is_some_and(|r| r.paused)).await;
        w.wait().await;
        w.save(&shot("4-waits"));
        assert!(w.desk().audio.paused && !w.desk().audio.is_on(), "{tag}");
        others::quiet("Discord");
        until(&mut w, "the music comes back", |d| d.audio.is_playing()).await;
        assert!(w.desk().audio.room.is_none(), "{tag}");

        // A pause by hand is one, whatever the others do.
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        others::sounds("Discord", true);
        until(&mut w, "the music waits", |d| d.audio.room.as_ref().is_some_and(|r| r.paused)).await;
        w.desk().stay_paused();
        until(&mut w, "nothing is waited for", |d| d.audio.room.is_none()).await;
        others::quiet("Discord");
        tokio::time::sleep(Duration::from_millis(3_500)).await;
        w.wait().await;
        assert!(!w.desk().audio.is_on(), "{tag}: it came back all the same");
        w.desk().toggle();
        until(&mut w, "the music plays", |d| d.audio.is_playing()).await;
        tokio::time::sleep(Duration::from_millis(1_200)).await;

        // Loud for this one from now on, taken back, and once more.
        for round in 0..2 {
            others::sounds("Discord", true);
            until(&mut w, "the music gets quieter", |d| d.audio.room.is_some()).await;
            w.wait().await;
            // Where the name of the artist is otherwise.
            let at = w.host.ctx.access_nodes().iter().find(|n| n.label.starts_with(line)).unwrap().rect;
            w.press(vec2(at.left() + if round == 0 { 24. } else { at.width() - 10. }, at.center().y));
            until(&mut w, "the music is loud again", |d| d.audio.room.is_none()).await;
            w.wait().await;
            assert_eq!(w.desk().extra.loud_for.values().collect::<Vec<_>>(), ["Discord"], "{tag}");
            if round == 0 {
                w.save(&shot("5-loud"));
                others::quiet("Discord");
                let undo = undo_button(&w).expect("a way back");
                w.press(undo);
                w.wait().await;
                assert!(w.desk().extra.loud_for.is_empty(), "{tag}");
                tokio::time::sleep(Duration::from_millis(3_000)).await;
            }
        }
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        w.wait().await;
        assert!(w.desk().audio.room.is_none(), "{tag}: it is still there, and the music is loud");
        w.go(Route::Settings).await;
        w.scroll_to(setting, 300.).await;
        w.save(&shot("6-setting"));
        w.click("Make room for Discord again");
        until(&mut w, "the music gets quieter", |d| d.audio.room.is_some()).await;
        assert!(w.desk().extra.loud_for.is_empty(), "{tag}");
        w.click(setting);
        until(&mut w, "the music is loud again", |d| d.audio.room.is_none()).await;
        others::quiet("Discord");
    }
    css::set_skin(Skin::Glass);
}

/// The same line in a small window, in the big player, with the keyboard, for a program with a long name, and without
/// motion.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_music_makes_room_everywhere() {
    for (skin, tag) in skins() {
        for (size, name, program) in [(SMALL, "small", "Discord"), (NORMAL, "stage", "Discord"), (SMALL, "long", "Zoom Workplace for the Whole Office and its Guests")] {
            others::quiet(program);
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.desk().extra.make_room = true;
            w.desk().extra.reduce = name == "long";
            let command = make_room::command(&w.desk().extra);
            w.desk().player.send(command);
            w.desk().player.set_volume(0.7);
            w.play("water", 1, 60_000, false).await;
            if name == "stage" {
                w.desk().expand_player();
                w.wait().await;
            }
            w.wait().await;
            others::sounds(program, true);
            until(&mut w, "the music gets quieter", |d| d.audio.room.is_some()).await;
            w.wait().await;
            w.save(&format!("room-{tag}-{name}"));
            let label = format!("Making room for {program}. Keep the music loud for {program}");
            let node = w.node(&label).unwrap_or_else(|| panic!("{tag} {name}: no line"));
            let (id, a) = (node.id, node.rect);
            assert!(w.host.ctx.screen.contains(a.min) && w.host.ctx.screen.contains(a.max), "{tag} {name}: {a:?}");
            w.host.ctx.focus_with_keys(id);
            w.tap(Key::Enter);
            until(&mut w, "the music is loud again", |d| d.audio.room.is_none()).await;
            assert_eq!(w.desk().extra.loud_for.len(), 1, "{tag} {name}");
            others::quiet(program);
        }
    }
    css::set_skin(Skin::Glass);
}
