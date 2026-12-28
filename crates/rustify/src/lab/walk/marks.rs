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
                let now = w.desk().player.snapshot().speed();
                (now, w.desk().extra.paces.keep)
            };
            assert!(w.node("Playback speed: 1×").is_none(), "nothing on the bar says what is as usual");
            w.click("More controls");
            w.frames(40);
            w.click("Sound");
            w.wait().await;
            w.click("Playback speed");
            w.wait().await;
            w.save(&format!("speed-{tag}-usual"));
            let chip = w.node("Slowed").unwrap().rect;
            let menu = Rect { min: chip.min - vec2(8., 66.), max: chip.min + vec2(292., 210.) };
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
            // It holds for all songs, or for this one alone.
            for own in [1, 0] {
                w.click("For all songs");
                w.wait().await;
                let paces = w.desk().extra.paces.clone();
                assert_eq!((paces.songs.len(), paces.all == 1., speed(&mut w).0), (own, own == 1, fast), "{tag}");
                w.save(&format!("speed-{tag}-own-{own}"));
                if own == 1 {
                    // It stays the only one, also when it was as fast as the others for a moment.
                    for (name, to) in [("Normal", 1.), ("Slowed", 0.8), ("Normal", 1.), ("Sped up", 1.25)] {
                        w.click(name);
                        w.wait().await;
                        assert_eq!((speed(&mut w).0, w.desk().extra.paces.all), (to, 1.), "{tag}");
                    }
                    w.desk().set_song_speed(fast);
                    w.wait().await;
                }
            }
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

/// What a drag of the pointer from one place to another does, bit by bit like a hand.
fn drag(w: &mut Walk, from: Vec2, to: Vec2) {
    w.at(from);
    w.events(&[E::PointerDown]);
    for n in 1..=24 {
        w.at(from + (to - from) * (n as f32 / 24.))
    }
}

/// A song gets another start and end, repeats between them, shows them on its line, and plays as a whole again.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn song_part() {
    use rustify_player::Mark;
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            play_sound(&mut w, "water").await;
            w.desk().player.seek_ms(42_000);
            w.wait().await;
            let uri = w.desk().audio.now_playing.clone().unwrap().uri;
            let mark = |w: &mut Walk| w.desk().extra.marks.of(&uri);
            w.click("More controls");
            w.frames(40);
            w.click("Sound");
            w.wait().await;
            w.save(&format!("part-{tag}-menu"));
            w.click("Start and end");
            w.wait().await;
            w.save(&format!("part-{tag}-whole"));
            let tile = w.node("Start here").unwrap().rect;
            let menu = Rect { min: tile.min - vec2(12., 130.), max: tile.min + vec2(340., 150.) };
            w.press(tile.center());
            w.strip(&format!("part-{tag}-starts"), menu, 27, 3);
            w.wait().await;
            let set = mark(&mut w);
            assert!((42_000..52_000).contains(&set.from) && set.to == 0, "{set:?}");
            // The end is pulled to the left, and slower away from the song.
            let grip = w.node("End").unwrap().rect.center();
            drag(&mut w, grip, grip - vec2(90., 0.));
            w.frames(20);
            w.save(&format!("part-{tag}-pulls"));
            let near = w.desk().v.part.held();
            drag_on(&mut w, grip - vec2(90., 0.), grip - vec2(60., -90.));
            w.events(&[E::PointerUp]);
            w.wait().await;
            let set = mark(&mut w);
            assert!(near && (205_000..232_000).contains(&set.to), "{set:?}");
            w.save(&format!("part-{tag}-set"));
            // The keys move an end by a bit.
            let grip = w.node("End").unwrap().rect.center();
            w.press(grip);
            w.wait().await;
            let set = mark(&mut w);
            w.tap(Key::Left);
            w.tap(Key::Left);
            assert_eq!(mark(&mut w).to, set.to - 200);
            w.click("Repeat this part now");
            w.wait().await;
            let set = mark(&mut w);
            assert_eq!(w.desk().audio.ab_repeat.bounds(), Some((set.from as u64, set.to as u64)));
            w.save(&format!("part-{tag}-repeats"));
            w.tap(Key::Escape);
            w.wait().await;
            assert!(!w.host.ctx.popup_open(Desk::part_id()));
            w.save(&format!("part-{tag}-bar"));
            w.tap(Key::Escape);
            w.wait().await;
            assert!(w.desk().audio.ab_repeat.bounds().is_none() && mark(&mut w) == set, "Esc ends only what repeats");
            // The line of the time opens it as well.
            let line = w.node("Seek").unwrap().rect.center();
            w.at(line);
            w.frames(20);
            w.save(&format!("part-{tag}-line"));
            w.right_press(line);
            w.wait().await;
            assert!(w.host.ctx.popup_open(Desk::part_id()) && w.desk().v.menu.is_none());
            w.save(&format!("part-{tag}-from-line"));
            w.click("Whole song");
            w.wait().await;
            assert_eq!(mark(&mut w), Mark::default());
            w.save(&format!("part-{tag}-back"));
            let undo = w.host.ctx.toast_buttons().next().unwrap().center();
            w.press(undo);
            w.wait().await;
            assert_eq!(mark(&mut w), set);
            if w.host.ctx.popup_open(Desk::part_id()) {
                w.tap(Key::Escape)
            }
            w.desk().expand_player();
            w.wait().await;
            w.save(&format!("part-{tag}-stage"));
        }
    }
}
/// Goes on with a drag.
fn drag_on(w: &mut Walk, from: Vec2, to: Vec2) {
    for n in 1..=24 {
        w.at(from + (to - from) * (n as f32 / 24.))
    }
}

/// Silence is left out as far as the settings say, and the line of the time shows where that is.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn skipped_silence() {
    use rustify_player::SkipQuiet;
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.go(Route::Settings).await;
        w.scroll_to("Everywhere", 300.).await;
        w.save(&format!("silence-{tag}-off"));
        // Four silent seconds, a song, half a minute of nothing, and a hidden one.
        play_parts(&mut w, "water", 1, "hidden", 120, |t| (4. ..50.).contains(&t) || (80. ..116.).contains(&t)).await;
        assert!(w.desk().audio.skips.is_empty(), "nothing is left out unasked");
        w.click("Everywhere");
        w.wait().await;
        assert_eq!(w.desk().extra.skip_quiet, SkipQuiet::Everywhere);
        for _ in 0..40 {
            if !w.desk().audio.skips.is_empty() {
                break;
            }
            w.wait().await
        }
        let skips = w.desk().audio.skips.clone();
        assert_eq!(skips.len(), 3, "{skips:?}");
        assert!(w.desk().audio.ends_ms.is_some_and(|e| (116_000..118_000).contains(&e)));
        w.save(&format!("silence-{tag}-on"));
        w.desk().player.seek_ms(48_500);
        w.wait().await;
        let line = w.node("Seek").unwrap().rect;
        let at = Rect { min: line.min - vec2(60., 24.), max: line.max + vec2(60., 8.) };
        for _ in 0..200 {
            if w.desk().audio.position_ms > 52_000 {
                break;
            }
            w.frames(1);
            tokio::time::sleep(Duration::from_millis(15)).await
        }
        w.strip(&format!("silence-{tag}-jump"), at, 24, 8);
        let now = w.desk().audio.position_ms;
        assert!((79_000..84_000).contains(&now), "{now}");
        w.click("At the start");
        w.wait().await;
        let skips = w.desk().audio.skips.clone();
        assert!(skips.len() == 1 && skips[0].0 == 0, "{skips:?}");
    }
}

/// Jumps leave traces on the line of the time, the pointer reads them, and an intro that is always skipped is asked about.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn traces_of_jumps() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let file = local_files::registry_path().with_file_name("jumps");
        let _ = std::fs::remove_file(&file);
        w.desk().v.worn = Default::default();
        w.desk().v.worn.file = Some(file.clone());
        play_sound(&mut w, "water").await;
        w.wait().await;
        let line = w.node("Seek").unwrap().rect;
        let at = Rect { min: line.min - vec2(20., 26.), max: line.max + vec2(20., 10.) };
        async fn stays(w: &mut Walk) {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(2_700) {
                w.frames(1);
                tokio::time::sleep(Duration::from_millis(15)).await
            }
        }
        // Over the intro and back to one place, a few times.
        for n in 0..4 {
            w.desk().player.seek_ms(1_000);
            stays(&mut w).await;
            w.desk().seek_active(42_600 + n * 400);
            stays(&mut w).await;
            if n == 0 {
                w.save(&format!("traces-{tag}-none"))
            }
            w.desk().player.seek_ms(170_000);
            stays(&mut w).await;
            w.desk().seek_active(141_000 + n * 700);
            stays(&mut w).await;
            if n == 2 {
                w.save(&format!("traces-{tag}-asks"));
                assert!(w.host.ctx.toast_texts().any(|t| t.contains("0:42")), "it asks after the third time");
                let yes = w.host.ctx.toast_buttons().next().unwrap().center();
                w.press(yes);
                w.wait().await;
                let uri = w.desk().audio.now_playing.clone().unwrap().uri;
                assert_eq!(w.desk().extra.marks.of(&uri).from, 42_000)
            }
        }
        w.at(vec2(4., 4.));
        w.wait().await;
        w.save(&format!("traces-{tag}-rest"));
        let mark = vec2(line.left() + line.width() * 0.473, line.center().y);
        w.at(mark);
        w.strip(&format!("traces-{tag}-grows"), at, 18, 6);
        for _ in 0..60 {
            w.frames(2);
            tokio::time::sleep(Duration::from_millis(15)).await
        }
        w.save(&format!("traces-{tag}-read"));
        // It is there again the next time, and goes with the statistics.
        let lines = std::fs::read_to_string(&file).unwrap();
        assert_eq!(lines.lines().count(), 9, "{lines}");
        assert!(!lines.contains("spotify"));
        w.desk().v.worn.clear();
        w.at(vec2(4., 4.));
        w.wait().await;
        assert!(!file.exists());
        w.save(&format!("traces-{tag}-cleared"));
        // One that was played for years, with the plain line and with the wave.
        let song = crate::worn::number("spotify:local:sound");
        let jump = |from: u32, to: u32| format!("{song:x} {from:x} {to:x} {:x} 0\n", 3_000);
        std::fs::write(&file, jump(1_900, 1_410).repeat(12) + &jump(2_900, 2_300).repeat(4) + &jump(1_700, 2_100).repeat(5) + &jump(1_800, 2_000).repeat(4)).unwrap();
        w.desk().v.worn = Default::default();
        w.desk().v.worn.file = Some(file.clone());
        w.desk().set_mark("spotify:local:sound", Default::default());
        w.desk().player.seek_ms(100_000);
        for wave in [false, true] {
            w.desk().extra.wave_bar = wave;
            w.at(vec2(4., 4.));
            w.wait().await;
            w.wait().await;
            w.save(&format!("traces-{tag}-old{}", if wave { "-wave" } else { "" }));
            w.at(vec2(line.left() + line.width() * 0.60, line.center().y));
            w.wait().await;
            w.save(&format!("traces-{tag}-old{}-near", if wave { "-wave" } else { "" }));
        }
    }
}

const SUNG: [&str; 12] = [
    "The kettle clicks, the windows shine", "I leave the hallway light behind", "The road is thin, the hour is late",
    "The river doesn't mind the wait", "It's a long way down to water", "A long way down to you",
    "I count the steps, I lose the number", "And start again from two", "Your coat still hangs behind the door",
    "The salt has drawn a map on the floor", "I fold it small and take it along", "In case the tide has got it wrong",
];
/// Lines a little shorter than they are usually, so that they come around soon, and the beats of the song: a bar of two
/// seconds, the first one at 0.2.
fn sung_lines(w: &mut Walk) -> String {
    let uri = w.desk().audio.now_playing.clone().unwrap().uri;
    // They begin a little before the bar.
    let lines = SUNG.iter().enumerate().map(|(n, words)| lyrics::LyricLine { start_ms: 4_080 + n as u64 * 2_000, words: words.to_string(), ..Default::default() }).collect();
    let page = Page::Lyrics(lyrics::Lyrics { sync_type: "LINE_SYNCED".into(), lines, provider_display_name: Some("Rustify fixtures".into()), ..Default::default() });
    w.desk().pages.insert(Route::Lyrics(uri.clone()), Arc::new(page));
    let beats = (0..590).map(|n| (200 + n * 500, n % 4 == 0)).collect();
    w.desk().mixer.grids.insert(uri.clone(), Some(Arc::new(rustify_core::mix::Grid { beats, wave: Vec::new() })));
    uri
}
/// Plays on until the song is back at the first line, or for a while.
async fn comes_around(w: &mut Walk) -> bool {
    let start = Instant::now();
    let mut last = w.desk().audio.position_ms;
    while start.elapsed() < Duration::from_secs(16) {
        w.frames(1);
        tokio::time::sleep(Duration::from_millis(12)).await;
        let now = w.desk().audio.position_ms;
        if now + 400 < last {
            w.frames(2);
            return true;
        }
        last = now
    }
    false
}

/// The pointer goes over lines and they repeat in whole bars, slower and in another key, then a little faster each time.
/// Their ends are pulled by hand and by the keys, and Esc or a press beside them lets the song go on as it was.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn lines_go_around() {
    for (skin, tag) in skins() {
        for (size, big) in [(NORMAL, false), (NORMAL, true), (SMALL, true)] {
            let tag = format!("{tag}-{}", if size == SMALL { "small" } else if big { "big" } else { "panel" });
            let shot = |name: &str| format!("lines-{tag}-{name}");
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            play_sound(&mut w, "water").await;
            let uri = sung_lines(&mut w);
            if big {
                w.desk().v.stage.mode = 1;
                w.desk().v.expanded = true;
            } else {
                w.desk().v.pane = Pane::Lyrics;
            }
            w.desk().player.seek_ms(5_000);
            w.wait().await;
            w.frames(60);
            w.save(&shot("0-before"));
            // Just after a line began the lyrics stand still for a while.
            while !(600..1_000).contains(&((w.desk().audio.position_ms + 10_000 - 4_080) % 2_000)) {
                w.frames(1);
                tokio::time::sleep(Duration::from_millis(12)).await
            }
            // Two lines below each other, as far down as there is one more below them. In the smallest window there
            // is none, and the lines come along with the pointer.
            let words = SUNG.map(|s| w.node(s).map(|n| n.rect.center()));
            let low = w.node("Repeat this line").expect("the button below them").rect.top() - 50.;
            let seen = |n: usize, more: usize| words[n..=n + more].iter().all(|p| p.is_some_and(|p| p.y < low));
            let n = (0..5).rev().find(|n| seen(*n, 2)).or((0..5).find(|n| words[*n].is_some_and(|p| p.y > 100.) && words[n + 1].is_some_and(|p| p.y < low + 50.))).unwrap_or_else(|| panic!("{tag}: two lines"));
            let tight = !seen(n, 2);
            let (from, second) = (words[n].unwrap(), words[n + 1].unwrap());
            let from_ms = 4_200 + n as u64 * 2_000;
            let all = Rect { min: vec2(from.x - 230., 50.), max: vec2(from.x + 230., 740.) }.intersect(w.host.ctx.screen);
            drag(&mut w, from, second);
            w.frames(12);
            w.save(&shot("1-chooses"));
            assert!(w.desk().audio.ab_repeat.bounds().is_none(), "{tag}: not before the pointer is up");
            w.events(&[E::PointerUp]);
            assert!(w.strip(&shot("2-holds"), all, 30, 3) >= 3, "{tag}: it comes with a motion");
            w.wait().await;
            let bounds = |w: &mut Walk| w.desk().audio.ab_repeat.bounds();
            let to_ms = bounds(&mut w).expect("lines that repeat").1;
            assert!(to_ms == from_ms + 4_000 || tight && (to_ms - from_ms) % 2_000 == 0, "{tag}: {from_ms} {to_ms}");
            assert_eq!(bounds(&mut w).unwrap().0, from_ms, "{tag}");
            w.at(vec2(2., 2.));
            w.frames(40);
            w.save(&shot("3-repeats"));
            assert!(w.desk().audio.position_ms >= from_ms, "{tag}: the song went to the first line");
            assert!(comes_around(&mut w).await, "{tag}");
            w.strip(&shot("4-pass"), all, 24, 4);
            let now = w.desk().audio.position_ms;
            assert!((from_ms..to_ms).contains(&now), "{tag}: {now}");

            // Slower and lower beside the lines.
            w.click("Slower");
            w.click("A semitone lower");
            w.wait().await;
            assert_eq!((w.desk().song_speed(), w.desk().extra.transpose.of(&uri)), (0.95, -1), "{tag}");
            assert!(comes_around(&mut w).await, "{tag}");
            w.click("Faster each time");
            w.frames(3);
            assert_eq!(w.desk().song_speed(), 0.7, "{tag}");
            w.at(vec2(2., 2.));
            w.frames(30);
            w.save(&shot("5-slower"));
            assert!(comes_around(&mut w).await, "{tag}: slower as well");
            assert_eq!(w.desk().song_speed(), 0.75, "{tag}: a little faster");
            assert_eq!(bounds(&mut w), Some((from_ms, to_ms)), "{tag}");

            let mut b = to_ms;
            if !tight {
                // The end goes down by hand and further by the keys: a beat, and another line.
                let end = w.node("End").unwrap().rect.center();
                drag(&mut w, end, end + vec2(0., (second.y - from.y) * 0.6));
                w.frames(10);
                w.save(&shot("6-pulls"));
                w.events(&[E::PointerUp]);
                w.wait().await;
                let (a, far) = bounds(&mut w).unwrap();
                b = far;
                assert!(a == from_ms && b > to_ms && (b - a) % 2_000 == 0, "{tag}: {a} {b}");
                let id = w.node("End").unwrap().id;
                w.host.ctx.set_focus(Some(id));
                w.frames(1);
                w.tap(Key::Right);
                w.wait().await;
                assert_eq!(bounds(&mut w), Some((a, b + 500)), "{tag}: by a beat");
                w.tap(Key::Up);
                w.wait().await;
                b -= 2_000;
                assert_eq!(bounds(&mut w), Some((a, b)), "{tag}: by a line");
                w.save(&shot("7-keys"));
            }

            // Its times open the window with both ends of the song.
            let times = format!("Repeats from {} to {}", format_ms(from_ms), format_ms(b));
            w.click(&times);
            w.wait().await;
            assert!(w.host.ctx.popup_open(Desk::part_id()), "{tag}");
            w.save(&shot("8-ends"));
            w.tap(Key::Escape);
            w.wait().await;

            w.host.ctx.set_focus(None);
            w.tap(Key::Escape);
            w.strip(&shot("9-goes"), all, 24, 3);
            w.wait().await;
            assert!(bounds(&mut w).is_none(), "{tag}: Esc lets the song go on");
            assert_eq!((w.desk().song_speed(), w.desk().extra.transpose.of(&uri)), (1., 0), "{tag}: as it was");
            assert!(big == w.desk().v.expanded, "{tag}: and nothing else");
            w.wait().await;
            w.save(&shot("10-after"));

            // The button below takes the line that is sung, and a press on another one goes there.
            w.desk().player.seek_ms(8_500);
            w.frames(20);
            w.wait().await;
            w.click("Repeat this line");
            w.wait().await;
            let (a, b) = bounds(&mut w).expect("a line that repeats");
            assert_eq!(b - a, 2_000, "{tag}");
            w.at(vec2(2., 2.));
            w.frames(40);
            w.save(&shot("11-one"));
            let on = w.desk().v.lines.on();
            assert!(on && w.node("Let the song go on").is_some(), "{tag}");
            w.click("Let the song go on");
            w.wait().await;
            assert!(bounds(&mut w).is_none() && !w.desk().v.lines.on(), "{tag}");
            // And so does a press beside the lines.
            w.click("Repeat this line");
            w.wait().await;
            assert!(w.desk().v.lines.on(), "{tag}");
            let start = w.node("Start").unwrap().rect;
            w.press(vec2(start.center().x, start.top() - 3.));
            w.wait().await;
            assert!(!w.desk().v.lines.on(), "{tag}: beside it");
        }
    }
}
