//! Walks: pictures and shapes of a song.
use super::columns::{live_strip, play_drums};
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
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1)
        }
        assert_ne!(w.desk().audio.now_playing.clone().expect("a song").uri, before, "{tag}");
        w.frames(110);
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
        let play = w.top("Play");
        w.press(play);
        w.wait().await;
        assert_eq!(w.desk().audio.context_label, format!("{} to {}", now.title, goal.title), "{tag}");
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
