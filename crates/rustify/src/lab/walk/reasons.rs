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
            assert_eq!(w.desk().extra.loud_for.values().collect::<Vec<_>>(), ["Discord"], "{tag} {round}");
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

/// The dot, or the sentence in the place of the artists, by how the sentence begins.
fn sentence(w: &Walk, start: &str) -> Option<Node> {
    w.host.ctx.access_nodes().iter().rev().find(|n| n.label.starts_with(start)).cloned()
}
/// Where the bubble with the reasons may be: around the left end of the player, or the middle of it.
fn bubble(w: &Walk, dot: Vec2) -> Rect {
    let s = w.host.ctx.screen;
    let bar = w.desk_ref().v.player_bar;
    let y = if bar.is_positive() && bar.center().y > s.center().y { bar.bottom() - 330. } else { (dot.y - 170.).max(0.) };
    rect((dot.x - 180.).max(0.), y, 440., 340.).intersect(s)
}
/// Opens the bubble from the dot. In Music the sentence stands in the player first.
async fn open_bubble(w: &mut Walk, start: &str) {
    if !w.host.ctx.popup_open(Desk::reasons_id()) {
        let at = sentence(w, start).expect("a dot").rect.center();
        w.press(at);
        w.wait().await;
    }
    if !w.host.ctx.popup_open(Desk::reasons_id()) {
        assert!(css::apple(), "nothing opened");
        let line = w.host.ctx.access_nodes().iter().filter(|n| n.label.starts_with(start)).max_by(|a, b| a.rect.width().total_cmp(&b.rect.width())).expect("the sentence").rect;
        w.press(vec2(line.left() + 20., line.center().y));
        w.wait().await;
    }
    assert!(w.host.ctx.popup_open(Desk::reasons_id()));
}

/// A blocked song is passed over. The dot comes, says so, and plays the song once. The next one is only in the list,
/// which opens from the menu.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_dot_says_why() {
    const ODA: &str = "spotify:artist:oda_quist";
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |n: &str| format!("why-{tag}-{n}");
        // Another volume for the first song would be news as well.
        w.desk().extra.no_normalize = true;
        w.desk().player.normalize(None);
        w.go(list("m_gym")).await;
        let Some(Page::List(l)) = w.desk().pages.get(&list("m_gym")).map(AsRef::as_ref) else { panic!("no list") };
        let mut songs = l.tracks.clone();
        for n in [1, 3, 4] {
            songs[n].artists = vec![rustify_core::catalog::ArtistRef { uri: ODA.into(), name: "Oda Quist".into() }];
            songs[n].artist_names = "Oda Quist".into()
        }
        let uri = list("m_gym").uri().to_owned();
        w.desk().extra.blocked_artists.push(ODA.into());
        let blocked = w.desk().extra.blocked_artists.clone();
        w.desk().player.set_blocked_artists(blocked);
        w.desk().start("Gym", &uri, &songs, 0);
        w.wait().await;
        assert!(sentence(&w, "Skipped").is_none() && !w.desk().has_reasons(), "{tag}: nothing has happened yet");
        let playing = |d: &Desk| d.local.now_playing.as_ref().map(|t| t.title.clone()).unwrap_or_default();

        w.click("Next");
        w.at(Vec2::ZERO);
        until(&mut w, "a dot", |d| d.has_reasons()).await;
        let at = bar_end(&w, true);
        let at = if css::apple() { w.desk().v.player_bar.expand(6.) } else { at };
        assert!(real_strip(&mut w, &shot("1-dot-comes"), at, 8).await > 1, "{tag}: it is just there");
        w.wait().await;
        assert_eq!(playing(w.desk_ref()), songs[2].title, "{tag}");
        let say = format!("Skipped {}, because you blocked Oda Quist", songs[1].title);
        let dot = sentence(&w, &say).unwrap_or_else(|| panic!("{tag}: no dot"));
        w.save(&shot("2-dot"));
        assert!(!w.host.ctx.popup_open(Desk::reasons_id()), "{tag}: it opened by itself");

        w.press(dot.rect.center());
        let at = bubble(&w, dot.rect.center());
        assert!(real_strip(&mut w, &shot("3-opens"), at, 10).await > 2, "{tag}: it does not move");
        w.at(Vec2::ZERO);
        w.wait().await;
        w.save(&shot("4-says"));
        open_bubble(&mut w, &say).await;
        w.at(Vec2::ZERO);
        w.wait().await;
        w.save(&shot("5-open"));
        w.click("Play it once");
        until(&mut w, "the blocked song", |d| playing(d) == songs[1].title).await;
        let at = bubble(&w, dot.rect.center());
        w.at(Vec2::ZERO);
        real_strip(&mut w, &shot("6-closes"), at, 10).await;
        w.wait().await;
        assert!(!w.host.ctx.popup_open(Desk::reasons_id()) && sentence(&w, "Skipped").is_none(), "{tag}: the dot stays though it was read");
        assert_eq!(w.desk().audio.upcoming[0].track.title, songs[5].title, "{tag}: the list has forgotten where it was");

        // Two more of the same artist are no news.
        w.click("Next");
        w.at(Vec2::ZERO);
        until(&mut w, "the next song", |d| playing(d) == songs[5].title).await;
        w.wait().await;
        let whys: Vec<_> = w.desk().local.whys.iter().map(|w| w.0).collect();
        assert_eq!(whys, [1, 2], "{tag}: it is not told");
        assert!(sentence(&w, "Skipped").is_none(), "{tag}: the dot came again");
        w.click("More controls");
        w.wait().await;
        w.click("What happened and why");
        w.at(Vec2::ZERO);
        w.wait().await;
        w.save(&shot("7-list"));
        w.click("Allow this artist");
        w.wait().await;
        assert!(w.desk().extra.blocked_artists.is_empty(), "{tag}");
        assert!(w.find("Allow this artist").is_none() && w.host.ctx.popup_open(Desk::reasons_id()), "{tag}");
        w.tap(Key::Escape);
        w.wait().await;
        assert!(!w.host.ctx.popup_open(Desk::reasons_id()), "{tag}");

        // One that was picked itself does not play either, and says why.
        let artist = songs[5].artists[0].clone();
        w.desk().extra.blocked_artists.push(artist.uri);
        w.desk().start("Gym", &uri, &songs, 5);
        until(&mut w, "the song after it", |d| playing(d) == songs[6].title).await;
        w.wait().await;
        let say = format!("Skipped {}, because you blocked {}", songs[5].title, artist.name);
        assert!(sentence(&w, &say).is_some(), "{tag}");
    }
    css::set_skin(Skin::Glass);
}

/// Many reasons, in a small window and in the big player, with the keyboard and without motion.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn reasons_everywhere() {
    use crate::reasons::What;
    use rustify_player::Why;
    for (skin, tag) in skins() {
        for (size, name) in [(SMALL, "small"), (NORMAL, "stage"), (NORMAL, "still")] {
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.desk().extra.reduce = name == "still";
            w.play("water", 1, 60_000, false).await;
            if name == "stage" {
                w.desk().expand_player();
                w.wait().await;
            }
            for n in 0..4 {
                w.desk().because(What::Told(Why::Volume { output: format!("Headphones number {n}"), before: 0.8, now: 0.2 }));
                w.desk().because(What::Slept)
            }
            for what in [What::Level(-7.), What::Equalizer(-4.), What::Told(Why::Quality(1)), What::Told(Why::WentBack), What::Told(Why::Later), What::Told(Why::Similar)] {
                w.desk().because(what)
            }
            w.wait().await;
            w.save(&format!("why-{tag}-{name}-0-dot"));
            let say = "That was the last song, so similar ones go on";
            let dot = sentence(&w, say).unwrap_or_else(|| panic!("{tag} {name}: no dot"));
            assert!(w.host.ctx.screen.contains(dot.rect.center()));
            w.host.ctx.focus_with_keys(dot.id);
            w.tap(Key::Enter);
            w.wait().await;
            w.save(&format!("why-{tag}-{name}-1-says"));
            open_bubble(&mut w, say).await;
            w.at(Vec2::ZERO);
            w.wait().await;
            w.save(&format!("why-{tag}-{name}-2-open"));
            let s = w.host.ctx.screen;
            let labels = ["Do not do this again", "Open the setting"];
            assert!(labels.iter().all(|l| w.host.ctx.access_nodes().iter().any(|n| n.label == *l && s.contains(n.rect.min) && s.contains(n.rect.max))), "{tag} {name}");

            // The big button is the uppermost one with these words.
            assert!(w.desk().local.autoplay, "{tag}");
            let at = w.top("Do not do this again");
            w.press(at);
            until(&mut w, "similar songs are off", |d| !d.local.autoplay).await;
            w.wait().await;
            let at = w.top("Do this again");
            w.press(at);
            until(&mut w, "similar songs are on", |d| d.local.autoplay).await;
            w.click("Open the setting");
            w.wait().await;
            w.at(Vec2::ZERO);
            w.wait().await;
            assert!(w.desk().route == Route::Settings && !w.desk().v.expanded && !w.host.ctx.popup_open(Desk::reasons_id()), "{tag} {name}");
            if name == "small" {
                w.save(&format!("why-{tag}-{name}-3-setting"));
            }
        }
    }
    css::set_skin(Skin::Glass);
}
