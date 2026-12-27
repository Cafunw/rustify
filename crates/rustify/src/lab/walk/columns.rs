//! Walks: columns of songs and what is remembered of a list.
use super::*;
use crate::columns::Column as C;

/// The names above the songs, from left to right.
fn heads(w: &Walk, labels: &[&str]) -> Vec<String> {
    let rows = w.host.ctx.access_nodes();
    let line = rows.iter().filter(|n| n.label == "Columns").map(|n| n.rect.center().y).next();
    let mut all: Vec<(i32, String)> = rows
        .iter()
        .filter(|n| labels.contains(&n.label.as_str()) && line.is_some_and(|y| (n.rect.center().y - y).abs() < 4.))
        .map(|n| (n.rect.left() as i32, n.label.clone()))
        .collect();
    all.sort();
    all.into_iter().map(|n| n.1).collect()
}
/// The songs of `all` as they are seen from the top down.
fn lines(w: &Walk, all: &[Track]) -> Vec<usize> {
    let nodes = w.host.ctx.access_nodes();
    let line = |t: &Track| nodes.iter().rev().find(|n| n.label == t.title && n.rect.width() > 380.);
    let mut seen: Vec<(i32, usize)> = all.iter().enumerate().filter_map(|(i, t)| line(t).map(|n| (n.rect.top() as i32, i))).collect();
    seen.sort();
    seen.into_iter().map(|s| s.1).collect()
}
fn songs(w: &mut Walk, r: &Route) -> Vec<Track> {
    w.desk().pages[r].playback().expect("songs").2.to_vec()
}
/// Presses the entry `name` of the menu that is open.
async fn pick(w: &mut Walk, name: &str) {
    let at = w.host.ctx.access_nodes().iter().rev().find(|n| n.label == name).unwrap_or_else(|| panic!("no {name}")).rect.center();
    w.press(at);
    w.wait().await
}
const ALL: [&str; 9] = ["Title", "BPM", "Key", "Album", "Release date", "Plays", "Your plays", "Date added", "Song"];

/// Columns are chosen in a menu, sort when they are pressed, and find their place in a narrow window.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn columns_are_chosen_and_sort() {
    for (skin, tag) in skins() {
        let mut w = Walk::new((1496, 900)).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("e5-columns-{tag}-{s}");
        let road = list("m_road");
        w.go(road.clone()).await;
        // Played here before: the fifth song most of all, and then the second one.
        let all = songs(&mut w, &road);
        let file = std::env::temp_dir().join(format!("columns-{tag}-{}.jsonl", std::process::id()));
        let line = |t: &Track| format!("{}\n", serde_json::json!({"at": 1_790_000_000u64, "day": 20_717, "ms": 60_000, "play": true, "uri": t.uri, "title": t.title}));
        let heard: String = [(4, 7), (1, 3), (6, 1)].into_iter().flat_map(|(n, times)| (0..times).map(move |_| n)).map(|n| line(&all[n])).collect();
        std::fs::write(&file, heard).expect("a file");
        w.desk().v.meter.file = Some(file.clone());
        w.wait().await;
        w.save(&shot("usual"));
        let usual = heads(&w, &ALL);
        assert!(!usual.is_empty() && !usual.contains(&"Your plays".to_owned()), "{tag}: {usual:?}");
        assert_eq!(w.desk().v.facts.version, 0, "{tag}: nothing was asked for");

        // The menu stays open, and each column comes with a motion.
        w.click("Columns");
        w.wait().await;
        w.save(&shot("menu"));
        for (n, name) in ["Your plays", "Release date", "BPM"].into_iter().enumerate() {
            let at = w.host.ctx.access_nodes().iter().rev().find(|n| n.label == name).unwrap_or_else(|| panic!("no {name}")).rect.center();
            w.press(at);
            assert!(w.desk().v.menu.is_some(), "{tag}: the menu stays");
            if n == 0 {
                for f in [3, 6, 10] {
                    w.frames(3);
                    w.save(&shot(&format!("comes-{f:02}")))
                }
            }
            w.wait().await;
        }
        w.tap(Key::Escape);
        for _ in 0..12 {
            w.wait().await
        }
        w.at(vec2(700., 20.));
        w.wait().await;
        w.save(&shot("more"));
        let now = heads(&w, &ALL);
        for name in ["Your plays", "Release date", "BPM"] {
            assert!(now.iter().any(|n| n == name), "{tag}: {name} is not among {now:?}")
        }
        assert_eq!(w.desk().v.meter.own.of(&all[4].uri), 7);

        // One way, the other way, and back to its own order.
        let own = lines(&w, &all);
        w.click("Your plays");
        w.frames(5);
        w.save(&shot("sorts-05"));
        w.frames(6);
        w.save(&shot("sorts-11"));
        w.wait().await;
        assert_eq!(lines(&w, &all)[..3], [4, 1, 6], "{tag}: the most played ones first");
        w.save(&shot("by-mine"));
        w.click("Your plays");
        w.wait().await;
        assert_eq!(lines(&w, &all).iter().filter(|n| [4, 1, 6].contains(n)).count(), lines(&w, &all).len().saturating_sub(all.len() - 3), "{tag}: they are the last ones");
        w.click("Your plays");
        w.wait().await;
        assert_eq!(lines(&w, &all), own, "{tag}");
        assert!(w.desk().extra.playlist_sort.is_empty());
        // By what had to be asked for, which is there already.
        w.click("BPM");
        w.wait().await;
        let speed: Vec<f32> = lines(&w, &all).iter().filter_map(|n| w.desk_ref().tempo(&all[*n].uri).map(|t| t.bpm)).collect();
        assert!(speed.len() > 3 && speed.is_sorted(), "{tag}: {speed:?}");
        w.save(&shot("by-tempo"));
        // Play begins with what is on top.
        let top = lines(&w, &all)[0];
        let play = w.top("Play");
        w.press(play);
        w.wait().await;
        assert_eq!(w.desk().audio.now_playing.as_ref().map(|t| t.uri.clone()), Some(all[top].uri.clone()), "{tag}");
        w.app.0.player.send(PlayerCommand::SetPaused(true));

        // Another list has the same columns, and one that is sorted by what nobody knows yet waits for it.
        let other = list("m_kitchen");
        w.desk().extra.playlist_sort.insert(other.uri().into(), PlaylistSortSetting::new(PlaylistSort::Released));
        w.go(other.clone()).await;
        let these = songs(&mut w, &other);
        for _ in 0..12 {
            w.wait().await
        }
        w.save(&shot("by-day"));
        let wanted = w.desk().song_order(&these, PlaylistSortSetting::new(PlaylistSort::Released));
        let seen = lines(&w, &these);
        assert!(seen.len() > 3 && seen[..] == wanted[..seen.len()] && !wanted.is_sorted(), "{tag}: {seen:?} and {wanted:?}");
        w.desk().extra.playlist_sort.clear();

        // On a record, too. All of its songs came out together.
        let water = Route::item("spotify:album:water");
        w.go(water.clone()).await;
        w.click("Columns");
        w.wait().await;
        assert!(!w.host.ctx.access_nodes().iter().any(|n| n.label == "Release date"), "{tag}");
        pick(&mut w, "Your plays").await;
        w.tap(Key::Escape);
        w.wait().await;
        let songs_there = songs(&mut w, &water);
        assert!(heads(&w, &ALL).contains(&"Plays".to_owned()), "{tag}: {:?}", heads(&w, &ALL));
        w.click("Plays");
        w.wait().await;
        let plays: Vec<u64> = lines(&w, &songs_there).iter().filter_map(|n| songs_there[*n].playcount).collect();
        assert!(plays.len() > 3 && plays.is_sorted_by(|a, b| a >= b), "{tag}: {plays:?}");
        w.save(&shot("record"));
        // The details of a song say how often it was played.
        w.go(Route::item(&all[4].uri)).await;
        w.save(&shot("song"));
        assert_eq!(w.desk().own_plays_line(&all[4]).as_deref(), Some("You played it 7 times"));
        w.desk().extra.playlist_sort.clear();
        _ = std::fs::remove_file(&file);
    }
    css::set_skin(Skin::Glass);
}
/// In a small window the columns that were chosen last stay, and the title always has room.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn columns_in_a_small_window() {
    for (skin, tag) in skins() {
        for (n, size) in [SMALL, (1060, 700), NORMAL].into_iter().enumerate() {
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            for c in [C::Released, C::Key, C::Tempo, C::Mine] {
                w.desk().extra.columns[0].toggle(c, false)
            }
            w.go(list("m_road")).await;
            for _ in 0..6 {
                w.wait().await
            }
            w.save(&format!("e5-narrow-{tag}-{n}"));
            let there = heads(&w, &ALL);
            assert!(n == 0 || there.contains(&"Your plays".to_owned()), "{tag} at {size:?}: {there:?}");
            // The keyboard gets to the names, too.
            if n == 2 {
                let mut found = false;
                for _ in 0..120 {
                    w.tap(Key::Tab);
                    if w.on() == "Your plays" {
                        found = true;
                        break;
                    }
                }
                assert!(found, "{tag}: no way to the names with the keyboard");
                w.tap(Key::Enter);
                w.wait().await;
                assert_eq!(w.desk().playlist_sort_for("spotify:playlist:m_road", false).key, PlaylistSort::Mine);
                w.save(&format!("e5-narrow-{tag}-keys"));
            }
        }
    }
    css::set_skin(Skin::Glass);
}
/// A list that was left offers to go on there, and only as long as one wants it to.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn lists_remember_their_place() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("e5-place-{tag}-{s}");
        let offer = |w: &Walk| w.host.ctx.access_nodes().iter().find(|n| n.label.starts_with("Continue with ")).cloned();
        let water = Route::item("spotify:album:water");
        // The third song at 1:20, and then something else, while one looks at the page.
        w.play("water", 2, 80_400, false).await;
        w.go(water.clone()).await;
        let all = songs(&mut w, &water);
        w.desk().long_here();
        w.frames(3);
        assert_eq!(w.desk().extra.places.len(), 1, "{tag}");
        assert!(offer(&w).is_none(), "{tag}: it plays already");
        let ferry = Route::item("spotify:album:ferry");
        w.desk().ensure(&ferry);
        w.wait().await;
        let (label, uri, others) = w.desk().pages[&ferry].playback().map(|(l, u, t)| (l.to_owned(), u.to_owned(), t.to_vec())).expect("songs");
        w.desk().start(&label, &uri, &others, 0);
        for n in 1..=24 {
            w.frames(1);
            if [3, 6, 10, 16].contains(&n) {
                w.save(&shot(&format!("comes-{n:02}")))
            }
        }
        w.wait().await;
        w.at(vec2(900., 20.));
        w.wait().await;
        w.save(&shot("page"));
        let n = offer(&w).unwrap_or_else(|| panic!("{tag}: no offer"));
        let left = w.desk().extra.places.iter().find(|p| p.list == water.uri()).expect("a place").ms;
        assert!((80_000..90_000).contains(&left), "{tag}: {left}");
        assert!(n.label.contains(&all[2].title) && n.label.ends_with(&format_ms(left)), "{tag}: {}", n.label);
        // Forgotten, and brought back by the button of the message.
        w.click("Forget this place");
        w.wait().await;
        assert!(offer(&w).is_none() && w.desk().extra.places.is_empty(), "{tag}");
        assert_eq!(w.desk().audio.context_uri, uri, "{tag}: nothing began");
        w.save(&shot("forgotten"));
        let button = undo_button(&w).expect("a button");
        w.press(button);
        w.wait().await;
        assert!(offer(&w).is_some(), "{tag}: it is back");
        // Whoever does not want it is not asked.
        w.desk().extra.no_places = true;
        w.wait().await;
        assert!(offer(&w).is_none(), "{tag}");
        w.desk().extra.no_places = false;
        w.wait().await;
        // With the keyboard. It goes on in the middle of the song, and the line leaves.
        let mut found = false;
        for _ in 0..80 {
            w.tap(Key::Tab);
            if w.on().starts_with("Continue with ") {
                found = true;
                break;
            }
        }
        assert!(found, "{tag}: no way to it with the keyboard");
        w.save(&shot("keys"));
        w.tap(Key::Enter);
        w.frames(1);
        assert!(w.desk().audio.position_ms >= 80_000, "{tag}: it is shown where it begins");
        for _ in 0..40 {
            w.frames(3);
            tokio::time::sleep(Duration::from_millis(40)).await;
            if w.desk().audio.is_playing() {
                break;
            }
        }
        w.wait().await;
        let a = w.desk().audio.clone();
        assert_eq!((a.context_uri.as_str(), a.now_playing.as_ref().map(|t| t.uri.as_str())), (water.uri(), Some(all[2].uri.as_str())), "{tag}");
        assert!((80_000..110_000).contains(&a.position_ms), "{tag}: at {}", a.position_ms);
        assert!(offer(&w).is_none(), "{tag}");
        w.save(&shot("goes-on"));
        // A playlist in a small window, with a long name.
        let road = list("m_road");
        let long = songs_of(&mut w, &road).await;
        let n = (0..long.len()).max_by_key(|n| long[*n].title.len()).expect("songs");
        w.desk().extra.places.push(places::Place { list: road.uri().into(), song: long[n].uri.clone(), n, ms: 3_000, at: 0 });
        let mut small = Walk::new(SMALL).await;
        small.app.0.set_skin(&mut small.host.ctx, skin);
        small.desk().extra.places = w.desk().extra.places.clone();
        small.go(road.clone()).await;
        small.save(&shot("small"));
        assert!(offer(&small).is_some(), "{tag}");
    }
    css::set_skin(Skin::Glass);
}
async fn songs_of(w: &mut Walk, r: &Route) -> Vec<Track> {
    w.go(r.clone()).await;
    songs(w, r)
}
/// One press goes to the song that plays: to its list, to its row, and through whatever hides it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_playing_song_is_shown_in_its_list() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("e5-jump-{tag}-{s}");
        let jump = |w: &mut Walk| {
            let held = Modifiers { alt: true, shift: true, ..Default::default() };
            w.events(&[E::Modifiers(held), E::Key(Key::Char('j')), E::Modifiers(Modifiers::default())])
        };
        // Nothing plays yet.
        w.go(Route::home()).await;
        jump(&mut w);
        w.wait().await;
        assert_eq!(w.desk().route, Route::home(), "{tag}");

        let road = list("m_road");
        let all = songs_of(&mut w, &road).await;
        let last = all.len() - 6;
        w.desk().start("Road", road.uri(), &all, last);
        w.wait().await;
        w.app.0.player.send(PlayerCommand::SetPaused(true));
        w.go(Route::home()).await;
        jump(&mut w);
        assert_eq!(w.desk().route, road, "{tag}");
        let mut lit = 0;
        for n in 1..=100 {
            w.frames(1);
            if [8, 16, 24, 40].contains(&n) {
                w.save(&shot(&format!("goes-{n:02}")));
                lit += 1
            }
            if n % 20 == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await
            }
        }
        assert_eq!(lit, 4);
        w.wait().await;
        w.save(&shot("there"));
        // Rows are wide, and the name in the player is not.
        let row = |w: &Walk| w.host.ctx.access_nodes().iter().find(|n| n.label == all[last].title && n.rect.width() > 380.).map(|n| n.rect.center().y);
        let y = row(&w).unwrap_or_else(|| panic!("{tag}: its row is not there"));
        assert!((150. ..NORMAL.1 as f32 - 150.).contains(&y), "{tag}: at {y}");
        // It is in sight already, so the page stays where it is.
        jump(&mut w);
        w.wait().await;
        assert_eq!(row(&w), Some(y), "{tag}");
        // From the top of the page, where a word hides it.
        w.scroll_up().await;
        w.desk().v.apple.find = all[0].title.clone();
        w.wait().await;
        assert!(row(&w).is_none(), "{tag}");
        jump(&mut w);
        w.wait().await;
        assert!(w.desk().v.apple.find.is_empty() && row(&w).is_some(), "{tag}: the word is still in the way");
        // From the line in the big player that says what it plays from.
        w.go(Route::home()).await;
        w.desk().v.expanded = true;
        w.wait().await;
        if let Some(at) = w.host.ctx.access_nodes().iter().find(|n| n.label == w.desk_ref().source_line()).map(|n| n.rect.center()) {
            w.press(at);
            w.wait().await;
            assert!(w.desk().route == road && !w.desk().v.expanded && row(&w).is_some(), "{tag}: from the big player")
        } else {
            assert_eq!(skin, Skin::Apple, "{tag}: it has no such line")
        }
        w.desk().v.expanded = false;
        // From the menu of the player.
        w.go(Route::home()).await;
        w.click("More controls");
        w.wait().await;
        w.save(&shot("menu"));
        pick(&mut w, "Show playing song").await;
        w.wait().await;
        assert!(w.desk().route == road && row(&w).is_some(), "{tag}: from the menu");
        // A song of the queue is not in the list that plays. Its album has it, in two parts here.
        let ferry = Route::item("spotify:album:ferry");
        w.desk().ensure(&ferry);
        w.wait().await;
        let queued = songs(&mut w, &ferry).last().cloned().expect("songs");
        w.app.0.player.send(PlayerCommand::PlayNext(queued.clone()));
        w.app.0.player.send(PlayerCommand::Next);
        w.wait().await;
        assert_eq!(w.desk().audio.now_playing.as_ref().map(|t| t.uri.clone()), Some(queued.uri.clone()), "{tag}");
        jump(&mut w);
        w.wait().await;
        w.save(&shot("queued"));
        assert_eq!(w.desk().route, ferry, "{tag}");
        assert!(w.host.ctx.access_nodes().iter().any(|n| n.label == queued.title && n.rect.width() > 380. && n.rect.bottom() < NORMAL.1 as f32), "{tag}");
    }
    css::set_skin(Skin::Glass);
}

/// Twenty seconds with a drum twice a second, a hiss between two of them, a soft voice, and nothing at all in the
/// tenth to the fourteenth. The second song of `album` is made of it.
pub(super) async fn play_drums(w: &mut Walk, album: &str) -> Route {
    play_made(w, album, "drums", 20, |t, noise| {
        let wave = |hz: f32| (t * hz * std::f32::consts::TAU).sin();
        let (drum, hiss) = ((-(t % 0.5) * 14.).exp(), (-((t + 0.25) % 0.5) * 22.).exp());
        let voice = 0.5 + 0.5 * (t * 2.3).sin();
        let x = 0.6 * drum * wave(70.) + 0.25 * hiss * noise + 0.12 * voice * (wave(260.) + 0.5 * wave(900.) + 0.25 * wave(2700.));
        if (10. ..14.).contains(&t) { 0. } else { x }
    })
    .await
}
/// The second song of `album` becomes a file of so many seconds, made of what `sound` gives for a time and some noise.
pub(super) async fn play_made(w: &mut Walk, album: &str, name: &str, seconds: u32, sound: impl Fn(f32, f32) -> f32) -> Route {
    let uri = format!("spotify:local:{name}");
    let path = local_files::registry_path().with_file_name(format!("{name}.wav"));
    let (rate, len) = (44_100u32, 44_100 * seconds);
    let mut wav = b"RIFF".to_vec();
    wav.extend((len * 2 + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend([rate, rate * 2].map(u32::to_le_bytes).concat());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend((len * 2).to_le_bytes());
    let mut seed = 1u32;
    for n in 0..len {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = seed as f32 / u32::MAX as f32 - 0.5;
        let x = sound(n as f32 / rate as f32, noise);
        wav.extend(((x * 30_000.) as i16).to_le_bytes())
    }
    std::fs::write(&path, wav).expect("a profile to write to");
    let r = Route::item(&format!("spotify:album:{album}"));
    w.go(r.clone()).await;
    let page = w.desk().pages.get_mut(&r).expect("the page of an album");
    let Page::Album(page) = std::sync::Arc::make_mut(page) else { panic!("an album") };
    let song = &mut page.tracks[1];
    (song.uri, song.duration_ms) = (uri.clone(), len as u64 * 1000 / rate as u64);
    let song = song.clone();
    let file = local_files::LocalFile { uri: uri.clone(), path, title: song.title.clone(), artist: String::new(), album: String::new(), duration_ms: song.duration_ms, playable: true, disk: None };
    local_files::save_registry(&[file]).expect("a profile to write to");
    w.desk().start("Drums", &uri, &[song], 0);
    w.wait().await;
    assert!(w.desk().audio.is_playing(), "{:?}", w.desk().audio.error);
    r
}
/// Frames of `at` as long after each other as on a screen, for what follows the real sound. Says how many differ
/// from the one before.
pub(super) async fn live_strip(w: &mut Walk, name: &str, at: Rect, count: usize) -> usize {
    let (x, y, wide, tall) = (at.left() as u32, at.top() as u32, at.width() as u32, at.height() as u32);
    let mut all = Vec::new();
    for _ in 0..count {
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1)
        }
        let image = image::RgbaImage::from_raw(w.size.0, w.size.1, w.host.pixels()).expect("a full frame");
        all.push(image::imageops::crop_imm(&image, x, y, wide, tall).to_image())
    }
    let row = (1400 / (wide + 4)).max(1);
    let mut out = image::RgbaImage::new((wide + 4) * row, (tall + 4) * (count as u32).div_ceil(row));
    for (n, i) in all.iter().enumerate() {
        image::imageops::replace(&mut out, i, ((n as u32 % row) * (wide + 4)) as i64, ((n as u32 / row) * (tall + 4)) as i64)
    }
    out.save(w.out.join(format!("{name}.png"))).expect("a writable folder");
    all.windows(2).filter(|p| p[0] != p[1]).count()
}
/// The small bars show the sound that is heard: drums on the left, hiss on the right, nothing in a break, and in a
/// pause they stay as they were.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_bars_move_with_the_sound() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("e5-beat-{tag}-{s}");
        let road = play_drums(&mut w, "harbor").await;
        assert_eq!(w.desk().route, road);
        w.at(vec2(4., 4.));
        w.wait().await;
        let song = w.desk().audio.now_playing.clone().expect("a song").title;
        let row = w.host.ctx.access_nodes().iter().find(|n| n.label == song && n.rect.width() > 380.).expect("its row").rect;
        let spot = rect(row.left(), row.top(), 74., row.height());
        w.save(&shot("page"));
        w.desk().player.seek_ms(2000);
        w.wait().await;
        let moved = live_strip(&mut w, &shot("plays"), spot, 36).await;
        assert!(moved > 24 && w.desk().v.feel.known, "{tag}: {moved}");
        // The drum is on the left, and the highs have their own time.
        let (mut low, mut high, mut apart) = (0f32, 0f32, 0f32);
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1);
            let l = w.desk().v.feel.shown;
            (low, high, apart) = (low.max(l[0]), high.max(l[4]), apart.max((l[0] - l[4]).abs()))
        }
        // Those of Music sink so softly that they are never far from each other.
        let far = if skin == Skin::Apple { 0.15 } else { 0.35 };
        assert!(low > 0.75 && high > 0.6 && apart > far, "{tag}: {low} {high} {apart}");
        // A pause leaves them where they are. A slow computer has come to the break by now, where there is nothing to leave.
        w.desk().player.seek_ms(2000);
        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1);
            if w.desk().v.feel.shown[0] > 0.5 {
                break;
            }
        }
        w.desk().player.send(PlayerCommand::SetPaused(true));
        tokio::time::sleep(Duration::from_millis(400)).await;
        w.wait().await;
        let level = w.desk().v.feel.shown;
        assert_eq!(live_strip(&mut w, &shot("paused"), spot, 6).await, 0, "{tag}");
        assert!(level == w.desk().v.feel.shown && level.iter().any(|l| *l > 0.02), "{tag}: {level:?}");
        // Nothing is heard in the break.
        w.desk().player.send(PlayerCommand::SetPaused(false));
        w.desk().player.seek_ms(10_800);
        tokio::time::sleep(Duration::from_millis(300)).await;
        live_strip(&mut w, &shot("break"), spot, 12).await;
        let quiet = w.desk().v.feel.shown;
        assert!(quiet.iter().all(|l| *l < 0.12), "{tag}: {quiet:?}");
        // Neither for who wants less motion, nor for who turned it off.
        w.desk().player.seek_ms(2000);
        for off in [false, true] {
            w.desk().extra.reduce = !off;
            w.desk().extra.beat = if off { beat::Beat::Off } else { beat::Beat::Lively };
            w.wait().await;
            assert_eq!(live_strip(&mut w, &shot(if off { "off" } else { "reduced" }), spot, 6).await, 0, "{tag}");
        }
        w.desk().extra.reduce = false;
        // Another device plays a song that Spotify has drawn.
        w.desk().player.send(PlayerCommand::SetPaused(true));
        w.wait().await;
        w.desk().extra.beat = beat::Beat::Small;
        w.desk().extra.no_connect = false;
        let song = songs(&mut w, &road)[2].clone();
        let player = crate::connect::RemotePlayerView {
            track: crate::connect::RemoteTrackView { uri: song.uri.clone(), ..Default::default() },
            timestamp_ms: crate::session::now_ms() as i64,
            position_ms: 30_000,
            duration_ms: song.duration_ms as i64,
            playback_speed: 1.,
            is_playing: true,
            ..Default::default()
        };
        let device = crate::connect::DeviceView { id: "tv".into(), name: "Living room".into(), is_active: true, ..Default::default() };
        let cluster = crate::connect::ClusterView { active_device_id: "tv".into(), devices: vec![device], player, ..Default::default() };
        w.desk().v.connect = crate::connect::ConnectState { enabled: true, connected: true, cluster: Some(cluster), ..Default::default() };
        w.wait().await;
        assert!(w.desk().remote_target().is_some() && w.desk().audio.now_playing.as_ref().is_some_and(|t| t.uri == song.uri), "{tag}");
        assert!(w.desk().v.feel.known, "{tag}: its waveform was asked for");
        let spot = spot.translate(vec2(0., row.height()));
        let moved = live_strip(&mut w, &shot("remote"), spot, 24).await;
        assert!(moved > 14, "{tag}: {moved}");
    }
    css::set_skin(Skin::Glass);
}
/// In the lively setting a light comes with every bar of the song, around the play button and the cover.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_light_comes_with_every_bar() {
    for (skin, tag) in skins() {
        let mut w = Walk::playing(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let shot = |s: &str| format!("e5-light-{tag}-{s}");
        w.go(Route::item("spotify:album:water")).await;
        w.desk().player.send(PlayerCommand::SetPaused(false));
        w.desk().extra.beat = beat::Beat::Lively;
        w.wait().await;
        let bar = w.desk().v.player_bar;
        let (mut dark, mut bright) = (1f32, 0f32);
        for _ in 0..240 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1);
            let light = w.desk().v.feel.light;
            if light > bright && light > 0.6 {
                w.save(&shot("page"))
            }
            (dark, bright) = (dark.min(light), bright.max(light))
        }
        assert!(dark < 0.1 && bright > 0.8, "{tag}: {dark} {bright}");
        assert!(live_strip(&mut w, &shot("bar"), bar, 24).await > 4, "{tag}");
        w.desk().v.expanded = true;
        w.wait().await;
        for _ in 0..240 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            w.frames(1);
            if w.desk().v.feel.light > 0.9 {
                break;
            }
        }
        w.save(&shot("stage"));
        w.desk().v.expanded = false;
        // It is gone with the song.
        w.desk().player.send(PlayerCommand::SetPaused(true));
        w.wait().await;
        w.frames(120);
        assert_eq!(w.desk().v.feel.light, 0., "{tag}");
        // Where it is chosen.
        w.go(Route::Settings).await;
        w.scroll_to("Reduce motion", 300.).await;
        w.save(&shot("setting"));
        w.click("Off");
        w.wait().await;
    }
    css::set_skin(Skin::Glass);
}
