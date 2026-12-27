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
