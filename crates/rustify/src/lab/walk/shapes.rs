//! Walks: pictures and shapes of a song.
use super::columns::{live_strip, play_drums, play_made};
use super::*;
use crate::visual::{Pick, Scene};

/// The visualizer from its button to the way out: every picture moves with the sound, the controls go when the
/// pointer rests, and a pause paints nothing.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_picture_fills_the_window_and_moves_with_the_song() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("43-{tag}-{s}");
        play_drums(&mut w, "harbor").await;
        w.desk().v.expanded = true;
        w.wait().await;
        w.save(&shot("0-player"));
        w.desk().player.seek_ms(2000);
        w.wait().await;
        w.click("Visualizer");
        let all = rect(0., 0., NORMAL.0 as f32, NORMAL.1 as f32);
        w.strip(&shot("1-opens"), all, 24, 3);
        w.wait().await;
        assert!(w.desk().v.visual.covers(), "{tag}");
        w.at(vec2(500., 300.));
        w.at(vec2(520., 320.));
        for scene in Scene::ALL {
            w.desk().player.seek_ms(2000);
            w.desk().extra.visual.scene = Some(scene);
            for _ in 0..70 {
                tokio::time::sleep(Duration::from_millis(15)).await;
                w.frames(1)
            }
            w.save(&shot(&format!("2-{scene:?}")));
            let moved = live_strip(&mut w, &shot(&format!("3-{scene:?}")), rect(320., 120., 690., 520.), 8).await;
            assert!(moved >= 6, "{tag} {scene:?}: {moved}")
        }
        w.desk().player.seek_ms(2000);
        // The controls are gone by now, with the pointer and the buttons of the window.
        tokio::time::sleep(Duration::from_millis(200)).await;
        w.wait().await;
        for _ in 0..200 {
            w.frames(1)
        }
        assert!(w.desk().v.visual.alone(), "{tag}: the pointer rests");
        assert_eq!(w.host.ctx.cursor, rust_glass::context::Cursor::Hidden, "{tag}");
        w.save(&shot("4-alone"));
        w.at(vec2(640., 400.));
        w.frames(20);
        assert!(!w.desk().v.visual.alone(), "{tag}: it moved");
        w.desk().player.seek_ms(2000);
        // The menu with the pictures, by its button and by the key.
        w.click("Pictures");
        w.wait().await;
        w.frames(20);
        w.save(&shot("5-menu"));
        w.click("Silk");
        w.wait().await;
        assert_eq!(w.desk().extra.visual.scene, Some(Scene::Silk), "{tag}");
        w.tap(Key::Char('n'));
        w.wait().await;
        assert_eq!(w.desk().extra.visual.scene, Some(Scene::Bars), "{tag}");
        // A pause comes to rest, and then nothing is painted any more.
        w.tap(Key::Space);
        tokio::time::sleep(Duration::from_millis(400)).await;
        w.wait().await;
        assert!(!w.desk().audio.is_playing(), "{tag}: the space bar");
        for _ in 0..500 {
            w.frames(1)
        }
        let painted = w.desk().v.visual.painted;
        w.at(vec2(700., 420.));
        w.frames(60);
        assert_eq!(w.desk().v.visual.painted, painted, "{tag}: nothing is heard");
        w.save(&shot("6-pause"));
        w.tap(Key::Escape);
        w.strip(&shot("7-closes"), all, 24, 3);
        w.wait().await;
        w.frames(60);
        assert!(!w.desk().v.visual.open && w.desk().v.expanded, "{tag}: back in the big player");
        w.save(&shot("8-back"));
        // And from the page with its key, and without a big player behind it.
        w.desk().v.expanded = false;
        w.wait().await;
        w.tap(Key::Char('v'));
        w.wait().await;
        assert!(w.desk().v.visual.open, "{tag}");
        w.tap(Key::Char('v'));
        w.wait().await;
        assert!(!w.desk().v.visual.open, "{tag}");
    }
    css::set_skin(Skin::Glass);
}
/// Lyrics on the picture, a new song, the smallest window, less motion, and a song on a device that nobody hears.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn lyrics_and_new_songs_on_the_picture() {
    for (skin, tag) in skins() {
        let mut w = Walk::playing(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("43-{tag}-{s}");
        w.desk().player.send(PlayerCommand::SetPaused(false));
        w.wait().await;
        w.tap(Key::Char('v'));
        w.wait().await;
        w.frames(60);
        w.save(&shot("a-small"));
        w.tap(Key::Char('l'));
        w.wait().await;
        w.frames(90);
        w.save(&shot("b-words"));
        assert!(w.desk().extra.visual.words, "{tag}");
        w.tap(Key::Char('l'));
        for _ in 0..200 {
            w.frames(1)
        }
        // The next song tells its name.
        let before = w.desk().audio.now_playing.clone().expect("a song").uri;
        w.key(Key::Right, true, false);
        // It may wait for the next bar of this one.
        until(&mut w, "the next song", |d| d.audio.now_playing.as_ref().is_some_and(|t| t.uri != before)).await;
        w.frames(110);
        // Nothing but the picture is drawn, which has the colors of the new cover all the same.
        until(&mut w, "the cover of the next song", |d| d.audio.now_playing.as_ref().is_some_and(|t| d.art.palette(&t.art).is_some())).await;
        w.save(&shot("c-next"));
        // They change by themselves once that is chosen.
        w.app.0.pick_visual(&mut w.host.ctx, Pick::Roam);
        assert!(w.desk().extra.visual.roams);
        w.desk().extra.reduce = true;
        w.wait().await;
        w.frames(40);
        w.save(&shot("d-calm"));
        w.desk().extra.reduce = false;
        w.tap(Key::Escape);
        w.wait().await;
        w.frames(60);
        assert!(!w.desk().v.visual.open, "{tag}")
    }
    css::set_skin(Skin::Glass);
}
/// A path between two songs: from the menu of one song, the search for the other, the picture and the list, another
/// song for a step, and the way back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_path_leads_from_one_song_to_another() {
    for (skin, tag) in skins() {
        let mut w = Walk::playing(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("53-{tag}-{s}");
        let songs = crate::lab::fixture::all_tracks();
        w.desk().open_journey(None);
        w.wait().await;
        w.frames(40);
        w.save(&shot("0-empty"));
        assert_eq!(w.desk().v.journey.asks, Some(0), "{tag}: the first song is asked for");
        // What plays is offered before a word is typed.
        let now = w.desk().audio.now_playing.clone().expect("a song");
        w.tap(Key::Enter);
        w.wait().await;
        assert_eq!(w.desk().v.journey.ends[0].as_ref().map(|t| &t.uri), Some(&now.uri), "{tag}");
        assert_eq!(w.desk().v.journey.asks, Some(1), "{tag}: now the last one");
        w.frames(30);
        w.events(&[E::Text("harbo".into())]);
        w.frames(30);
        w.wait().await;
        w.frames(30);
        w.save(&shot("1-search"));
        let goal = songs.iter().filter(|t| t.title.to_lowercase().contains("harbo") || t.artist_names.to_lowercase().contains("harbo")).nth(1).expect("some").clone();
        w.tap(Key::Down);
        w.tap(Key::Enter);
        w.frames(6);
        w.save(&shot("2-looks"));
        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1);
            if !w.desk().v.journey.way.is_empty() {
                break;
            }
        }
        assert_eq!(w.desk().v.journey.songs.last().map(|t| t.uri.clone()), Some(goal.uri.clone()), "{tag}");
        assert_eq!(w.desk().v.journey.way.len(), 20, "{tag}");
        w.strip(&shot("3-grows"), rect(0., 0., NORMAL.0 as f32, NORMAL.1 as f32), 36, 6);
        w.frames(90);
        w.save(&shot("4-path"));
        let way = w.desk().v.journey.way.clone();
        // Another song for the third step, and back.
        let third = w.top("Another song here");
        w.press(third);
        w.frames(8);
        w.save(&shot("5-other"));
        let new = w.desk().v.journey.way.clone();
        assert_eq!(way.iter().zip(&new).filter(|(a, b)| a != b).count(), 1, "{tag}: one song is another one");
        w.frames(40);
        w.click("Undo");
        w.frames(40);
        assert_eq!(w.desk().v.journey.way, way, "{tag}");
        // It plays, and the picture shows where.
        w.desk().player.set_shuffle(true);
        w.wait().await;
        let play = w.top("Play");
        w.press(play);
        w.wait().await;
        assert_eq!(w.desk().audio.context_label, format!("{} to {}", now.title, goal.title), "{tag}");
        // Shuffle was on, and would lead anywhere but along the path.
        until(&mut w, "the order of the path", |d| !d.local.shuffle).await;
        let uris = |ts: &[Track]| ts.iter().map(|t| t.uri.clone()).collect::<Vec<_>>();
        let whole = |d: &Desk| d.local.upcoming.iter().map(|u| u.track.uri.clone()).collect::<Vec<_>>();
        let songs = w.desk().v.journey.songs.clone();
        assert_eq!(whole(w.desk()), uris(&songs[1..]), "{tag}");
        w.desk().player.send(PlayerCommand::Next);
        for _ in 0..12 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.wait().await
        }
        w.save(&shot("6-plays"));
        w.click("Another path");
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1)
        }
        let other = w.desk().v.journey.way.clone();
        // There are hardly more songs here than one path has.
        assert!(other != way && other.len() > 12, "{tag}: {way:?} {other:?}");
        // The old path still plays. This one begins with the button, and is not taken for it.
        let songs = w.desk().v.journey.songs.clone();
        assert_ne!(whole(w.desk())[1..], uris(&songs)[3..], "{tag}");
        let play = w.top("Play");
        w.press(play);
        until(&mut w, "the new path", |d| d.local.is_playing() && whole(d) == uris(&songs[1..])).await;
        w.frames(20);
        w.save(&shot("6b-other"));
        assert!((w.top("Pause").y - play.y).abs() < 2., "{tag}: now it is the one that plays");
        // Another list has shuffle again.
        w.desk().player.play_context("Songs".into(), "spotify:playlist:x".into(), songs.to_vec(), 0);
        until(&mut w, "shuffle", |d| d.local.context_label == "Songs" && d.local.shuffle).await;
        w.wait().await;
        assert!((w.top("Play").y - play.y).abs() < 2., "{tag}");
        w.click("Save as playlist");
        w.wait().await;
        w.frames(30);
        w.save(&shot("7-saves"));
        assert!(matches!(&w.desk().v.menu, Some(Menu::Edit { name, .. }) if *name == format!("{} to {}", now.title, goal.title)), "{tag}");
        w.tap(Key::Escape);
        w.wait().await;
    }
    css::set_skin(Skin::Glass);
}
/// The same in the smallest window, begun from the menu of a song, and with a short and a long path.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_path_fits_in_a_small_window() {
    for (skin, tag) in skins() {
        let mut w = Walk::playing(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("53-{tag}-{s}");
        let songs = crate::lab::fixture::all_tracks();
        w.desk().open_journey(Some(songs[3].clone()));
        assert!(w.desk().journey_ends_with(&songs[40]) && !w.desk().journey_ends_with(&songs[3]));
        w.desk().open_journey(Some(songs[40].clone()));
        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1);
            if !w.desk().v.journey.way.is_empty() {
                break;
            }
        }
        w.frames(100);
        w.save(&shot("a-small"));
        w.click("10 songs");
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1)
        }
        assert_eq!(w.desk().v.journey.way.len(), 10, "{tag}");
        w.save(&shot("b-short"));
        w.click("Turn the path around");
        w.frames(4);
        assert_eq!(w.desk().v.journey.ends[0].as_ref().map(|t| t.uri.clone()), Some(songs[40].uri.clone()), "{tag}");
        w.save(&shot("c-turned"));
    }
    css::set_skin(Skin::Glass);
}

/// Four chords for every eight seconds, over a drum on every beat. Verse and chorus come back, unless every bar has
/// a chord of its own.
async fn play_verses(w: &mut Walk, repeats: bool) {
    const TONE: f32 = std::f32::consts::TAU;
    const A: [i32; 4] = [0, 5, 7, 3];
    const B: [i32; 4] = [9, 2, 10, 6];
    let parts = if repeats { vec![[1, 8, 4, 11], A, A, B, B, A, A, B, B, [6, 11, 1, 8]] } else { vec![[0, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11]] };
    let (name, seconds) = (if repeats { "verses" } else { "never" }, parts.len() as u32 * 8);
    play_made(w, "harbor", name, seconds, move |t, noise| {
        let at = (t / 2.) as usize;
        let root = parts[(at / 4).min(parts.len() - 1)][at % 4];
        let (beat, count) = (t % 0.5, (t / 0.5) as usize % 4);
        let hz = |half: i32| 220. * 2f32.powf(half as f32 / 12.);
        let chord: f32 = [0, 4, 7].iter().map(|k| (t * hz(root + k) * TONE).sin()).sum::<f32>() * 0.09 * (-beat * 2.).exp();
        let kick = if count == 0 { 0.5 } else { 0.12 } * (beat * 60. * TONE).sin() * (-beat * 18.).exp();
        chord + kick + noise * (-beat * 40.).exp() * 0.2
    })
    .await;
}
/// The end of the bar of the player that is seen.
fn end_of_bar(w: &Walk) -> Vec2 {
    let a = w.node("Seek").expect("a bar for the position").rect;
    vec2(a.right() + 2., a.center().y)
}
async fn until(w: &mut Walk, what: &str, mut done: impl FnMut(&mut Desk) -> bool) {
    let start = Instant::now();
    while !done(w.desk()) {
        assert!(start.elapsed().as_secs() < 25, "{what}");
        tokio::time::sleep(Duration::from_millis(15)).await;
        w.frames(1)
    }
}
/// Pulls the end of the bar by `dx`, bit by bit, and holds it there.
fn pull_end(w: &mut Walk, dx: f32) {
    let p = end_of_bar(w);
    w.at(p);
    w.frames(2);
    w.events(&[E::PointerDown]);
    for n in 1..=12 {
        w.at(p + vec2(dx * n as f32 / 12., 0.))
    }
}

/// The end of the bar is pulled longer, shorter and back, by hand and in the menu, and each jump can be heard or left out.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_is_pulled_longer() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("y10-{tag}-{s}");
        play_verses(&mut w, true).await;
        w.desk().v.expanded = true;
        w.wait().await;
        let end = end_of_bar(&w);
        let bar = w.node("Seek").unwrap().rect;
        let strip = rect(end.x - 150., end.y - 46., 330., 76.);
        // A pointer that stays there makes it look for places already.
        w.at(end);
        w.frames(60);
        w.save(&shot("0-near"));
        until(&mut w, "places that sound alike", |d| d.knows_places()).await;
        // Escape lets go of it.
        pull_end(&mut w, 70.);
        w.frames(20);
        w.save(&shot("1-pulled"));
        w.tap(Key::Escape);
        w.frames(2);
        w.events(&[E::PointerUp]);
        w.wait().await;
        assert!(!w.desk().is_stretched(), "{tag}: nothing was pulled in the end");
        // Four minutes or so, with the room that is there for a pull.
        let far = ((NORMAL.0 as f32 - 14. - end.x) / 1.14).clamp(48., 150.) * 0.46;
        w.at(end);
        w.events(&[E::PointerDown]);
        for n in 1..=6 {
            w.at(end + vec2(far * n as f32 / 6., 0.))
        }
        w.strip(&shot("2-goes-out"), strip, 12, 1);
        w.events(&[E::PointerUp]);
        w.at(end + vec2(-60., -90.));
        let moved = w.strip(&shot("3-goes-back"), strip, 24, 1);
        assert!(moved > 4, "{tag}: the end springs back, {moved}");
        until(&mut w, "a longer song", |d| d.is_stretched()).await;
        w.at(vec2(end.x - 60., end.y - 8.));
        w.frames(50);
        let total = w.desk().audio.longer.as_ref().unwrap().total_ms(80_000).unwrap();
        assert!((150_000..420_000).contains(&total), "{tag}: {total}");
        let label = w.desk().length_label();
        assert_eq!(label, rustify_core::catalog::format_ms(total + 500), "{tag}");
        w.save(&shot("4-longer"));
        // The next jump is an arc that can be pressed.
        let next = w.desk().next_leaps()[0];
        let x = |ms: f64| bar.left() + bar.width() * (ms / 80_000.) as f32;
        let line = rect(bar.left(), bar.center().y - 2.5, bar.width(), 5.);
        let top = crate::stretch::on_arc(line, [x(next.from), x(next.to)], 0.5);
        w.at(top);
        w.frames(50);
        w.save(&shot("5-arc"));
        w.press(top);
        w.frames(30);
        w.save(&shot("6-menu"));
        w.click("Hear this jump");
        until(&mut w, "the jump", |d| d.audio.longer.as_ref().is_some_and(|l| l.taken > 0)).await;
        let moved = live_strip(&mut w, &shot("7-jumps"), rect(bar.left(), bar.top() - 24., bar.width().min(900.), 60.), 8).await;
        assert!(moved > 3, "{tag}: a light goes along the arc, {moved}");
        let at = w.desk().audio.position_ms as f64;
        assert!(at > next.to - 100. && at < next.to + 15_000., "{tag}: at {at}, not after {}", next.to);
        // One that is left out is not taken any more, until all of them are back.
        w.desk().player.send(PlayerCommand::SetPaused(true));
        w.wait().await;
        let next = w.desk().next_leaps()[0];
        w.desk().v.stretch.show(1e9);
        w.press(crate::stretch::on_arc(line, [x(next.from), x(next.to)], 0.5));
        w.frames(30);
        w.click("Leave out this jump");
        until(&mut w, "another way", |d| d.is_stretched() && !d.next_leaps().contains(&next)).await;
        assert!(w.desk().left_out_leaps(), "{tag}");
        w.right_press(end);
        w.frames(40);
        w.save(&shot("8-lengths"));
        w.click("Bring back all jumps");
        w.wait().await;
        assert!(!w.desk().left_out_leaps(), "{tag}");
        w.right_press(end);
        w.frames(40);
        w.click("Endless");
        until(&mut w, "no end", |d| d.length_label() == "∞").await;
        w.wait().await;
        w.save(&shot("9-endless"));
        assert_eq!(w.desk().queue_time(), None, "{tag}: the queue never goes on");
        w.key(Key::Char('z'), true, false);
        until(&mut w, "what was there before", |d| d.is_stretched() && d.length_label() != "∞").await;
        // The same menu by the keyboard.
        let on = w.node("Song length").expect("the end of the bar").id;
        w.host.ctx.focus_with_keys(on);
        w.frames(2);
        w.tap(Key::Enter);
        w.frames(40);
        assert!(matches!(w.desk().v.menu, Some(crate::menus::Menu::Length)), "{tag}: by the keyboard");
        w.tap(Key::Escape);
        w.wait().await;
        w.right_press(end);
        w.frames(40);
        w.click("As recorded");
        until(&mut w, "its own length", |d| !d.is_stretched()).await;
        w.wait().await;
        // The other way it gets shorter.
        pull_end(&mut w, -90.);
        w.frames(20);
        w.save(&shot("a-pulled-in"));
        w.events(&[E::PointerUp]);
        until(&mut w, "a shorter song", |d| d.is_stretched()).await;
        w.wait().await;
        w.save(&shot("b-shorter"));
        let total = w.desk().audio.longer.as_ref().unwrap().total_ms(80_000).unwrap();
        assert!(total < 72_000, "{tag}: {total}");
        // The wave of the song can be there instead of the line.
        w.desk().extra.wave_bar = true;
        until(&mut w, "the wave", |d| d.v.wave.shown() == 1.).await;
        w.right_press(end_of_bar(&w));
        w.frames(40);
        w.click("5 minutes");
        until(&mut w, "five minutes", |d| d.audio.longer.as_ref().is_some_and(|l| l.total_ms(80_000).is_some_and(|ms| ms.abs_diff(300_000) < 20_000))).await;
        w.at(vec2(end.x - 60., end.y - 8.));
        w.wait().await;
        w.save(&shot("h-wave"));
        pull_end(&mut w, far);
        w.frames(20);
        w.save(&shot("i-wave-pulled"));
        w.tap(Key::Escape);
        w.events(&[E::PointerUp]);
        w.desk().extra.wave_bar = false;
        // Nothing is painted for its own sake while nothing plays.
        w.at(vec2(300., 300.));
        w.wait().await;
        w.host.settle(&mut w.app, 3.);
        assert!(!w.host.ctx.wants_repaint(), "{tag}: it rests")
    }
}

/// After a start the last song is there, but nothing of it was loaded. It is as long as it is pulled once it plays.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_is_pulled_longer_before_it_plays() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("y10-{tag}-{s}");
        play_verses(&mut w, true).await;
        let song = w.desk().local.now_playing.clone().unwrap();
        let there = |w: &mut Walk, song: Track| {
            let ms = song.duration_ms / 10;
            w.desk().player.send(PlayerCommand::Stop);
            w.desk().player.send(PlayerCommand::Restore { label: String::new(), uri: String::new(), tracks: vec![song], index: 0, position_ms: ms, volume: 0.5 })
        };
        let uri = song.uri.clone();
        there(&mut w, song);
        until(&mut w, "the song", |d| d.local.source.is_none() && d.local.position_ms == 8_000).await;
        w.desk().v.expanded = true;
        w.wait().await;
        let far = ((NORMAL.0 as f32 - 14. - end_of_bar(&w).x) / 1.14).clamp(48., 150.) * 0.46;
        pull_end(&mut w, far);
        w.events(&[E::PointerUp]);
        until(&mut w, "a longer song", |d| d.is_stretched()).await;
        w.wait().await;
        w.save(&shot("j-not-loaded"));
        let total = |d: &Desk| d.local.longer.as_ref().and_then(|l| l.total_ms(80_000)).unwrap_or(0);
        let ms = total(w.desk());
        assert!(!w.desk().local.is_on() && ms > 100_000, "{tag}: {ms}");
        w.desk().player.toggle_pause();
        until(&mut w, "the music", |d| d.local.is_playing()).await;
        w.wait().await;
        assert!(total(w.desk()).abs_diff(ms) < 8_000, "{tag}: {ms} and {}", total(w.desk()));

        // One that is not on this computer has to come first.
        there(&mut w, Track { uri: "spotify:track:0000000000000000000000".into(), title: "Far away".into(), playable: true, duration_ms: 200_000, ..Default::default() });
        until(&mut w, "the other song", |d| d.local.source.is_none() && d.local.position_ms == 20_000).await;
        w.wait().await;
        pull_end(&mut w, 70.);
        w.events(&[E::PointerUp]);
        let said = tr("Follows as soon as the song plays");
        let start = Instant::now();
        while !w.host.ctx.toast_texts().any(|t| t == said) {
            assert!(start.elapsed().as_secs() < 25, "{tag}: nobody says why");
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1)
        }
        w.frames(30);
        w.save(&shot("k-follows"));
        assert!(!w.desk().keeps_its_length() && !w.desk().is_stretched(), "{tag}: nobody knows that yet");
        assert!(w.desk().local.now_playing.as_ref().is_some_and(|t| t.uri != uri))
    }
}

/// The same in a small window and in the bar below, with the keyboard, and with a song that has no such places.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_keeps_its_length_without_places() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("y10-{tag}-{s}");
        play_verses(&mut w, true).await;
        w.click("More controls");
        w.wait().await;
        w.click("Sound");
        w.wait().await;
        w.click("Song length");
        w.wait().await;
        w.frames(40);
        w.save(&shot("c-small-menu"));
        w.click("Endless");
        until(&mut w, "no end", |d| d.length_label() == "∞").await;
        w.wait().await;
        w.save(&shot("d-small-endless"));
        w.desk().v.expanded = true;
        w.wait().await;
        w.save(&shot("e-small-player"));
        // Another song has its own length again.
        play_verses(&mut w, false).await;
        assert!(!w.desk().is_stretched(), "{tag}");
        w.desk().v.expanded = true;
        w.wait().await;
        pull_end(&mut w, 60.);
        w.events(&[E::PointerUp]);
        until(&mut w, "an answer", |d| d.keeps_its_length()).await;
        w.frames(30);
        w.save(&shot("f-none"));
        assert!(!w.desk().is_stretched(), "{tag}");
        let end = end_of_bar(&w);
        w.right_press(end);
        w.frames(40);
        assert!(w.find("Endless").is_none() && w.find("As recorded").is_some(), "{tag}");
        w.save(&shot("g-none-menu"))
    }
}
