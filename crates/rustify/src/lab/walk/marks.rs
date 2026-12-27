//! Walks: marks and speed of a song.
use super::*;

/// Songs are slowed and sped up from the menu of the player and by the keys, and the bar says so.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn song_speed() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let small = size == SMALL;
            let tag = if small { format!("{tag}-small") } else { tag.to_owned() };
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            play_sound(&mut w, "water").await;
            w.wait().await;
            let speed = |w: &mut Walk| {
                let s = w.desk().player.snapshot().song_speed;
                (s.speed, s.keep)
            };
            assert!(w.node("Playback speed: 1×").is_none(), "nothing on the bar says what is as usual");
            w.click("More controls");
            w.frames(40);
            w.click("Playback speed");
            w.wait().await;
            w.save(&format!("speed-{tag}-usual"));
            let chip = w.node("Slowed").unwrap().rect;
            let menu = Rect { min: chip.min - vec2(8., 66.), max: chip.min + vec2(292., 170.) };
            w.click("Slowed");
            w.strip(&format!("speed-{tag}-slows"), menu, 24, 3);
            w.wait().await;
            assert_eq!(speed(&mut w), (0.8, true));
            assert!(w.node("Playback speed: 0.8×").is_some());
            w.save(&format!("speed-{tag}-slowed"));
            // It goes on that fast, and the place in the song follows it.
            let (from, start) = (w.desk().audio.position_ms, Instant::now());
            while start.elapsed() < Duration::from_millis(1_500) {
                w.frames(1);
                tokio::time::sleep(Duration::from_millis(15)).await
            }
            let went = (w.desk().audio.position_ms - from) as f32 / start.elapsed().as_millis() as f32;
            assert!((went - 0.8).abs() < 0.08, "{went}");
            w.click("Keep pitch");
            w.wait().await;
            assert_eq!(speed(&mut w), (0.8, false));
            // The slider is pulled over the speed of the song, where it stops for a moment.
            let line = w.host.ctx.access_nodes().iter().find(|n| n.label == "Playback speed" && n.numeric.is_some()).unwrap().rect;
            let mid = line.center();
            let from = vec2(line.left() + line.width() * 0.32, mid.y);
            w.at(from);
            w.events(&[E::PointerDown]);
            for n in 0..=30 {
                w.at(from + (vec2(line.left() + line.width() * 0.9, mid.y) - from) * (n as f32 / 30.));
                w.frames(1);
            }
            w.events(&[E::PointerUp]);
            w.wait().await;
            let fast = speed(&mut w).0;
            assert!((1.3..1.5).contains(&fast), "{fast}");
            w.save(&format!("speed-{tag}-fast"));
            w.click("Keep pitch");
            w.tap(Key::Escape);
            w.at(vec2(4., 4.));
            w.wait().await;
            assert!(!w.host.ctx.popup_open(Desk::speed_id()));
            w.save(&format!("speed-{tag}-bar"));
            if skin != Skin::Apple {
                let bar = w.node("Seek").unwrap().rect;
                w.strip(&format!("speed-{tag}-line"), Rect { min: bar.min - vec2(60., 30.), max: bar.max + vec2(100., 10.) }, 1, 1);
            }
            // The mark opens the menu as well, and the keys change it without one.
            let mark = format!("Playback speed: {}", crate::speed::label(fast));
            w.click(&mark);
            w.wait().await;
            w.save(&format!("speed-{tag}-from-bar"));
            w.click("Normal");
            w.wait().await;
            w.tap(Key::Escape);
            w.at(vec2(4., 4.));
            w.wait().await;
            assert_eq!(speed(&mut w), (1., true));
            assert!(w.node("Playback speed: 1×").is_none());
            for _ in 0..2 {
                w.events(&[E::Modifiers(Modifiers { alt: true, shift: true, ..Default::default() }), E::Key(Key::Down)]);
                w.events(&[E::Modifiers(Modifiers::default())]);
            }
            w.wait().await;
            assert_eq!(speed(&mut w), (0.9, true));
            // The next song goes as slow, and the big player has the mark too.
            w.desk().expand_player();
            w.wait().await;
            w.save(&format!("speed-{tag}-stage"));
        }
    }
}
