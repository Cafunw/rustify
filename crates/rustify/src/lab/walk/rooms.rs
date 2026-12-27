//! Walks: speakers in the network.
use super::*;
use cast::fake::{Fake, FakeAirPlay};

/// Goes on until this is so.
async fn becomes(w: &mut Walk, what: &str, mut so: impl FnMut(&mut Walk) -> bool) {
    let start = Instant::now();
    while !so(w) {
        w.frames(2);
        tokio::time::sleep(Duration::from_millis(12)).await;
        assert!(start.elapsed().as_secs() < 30, "{what}: {:?}, {:?}", w.desk().player.snapshot().position_ms, w.desk().audio.error)
    }
    w.frames(4)
}
/// Two files of this computer with a song of Spotify between them.
async fn mixed_list(w: &mut Walk) -> Vec<Track> {
    let folder = local_files::registry_path().with_file_name("rooms");
    std::fs::create_dir_all(&folder).expect("a profile to write to");
    let r = Route::item("spotify:album:water");
    w.desk().ensure(&r);
    w.wait().await;
    let mut tracks = w.desk().pages[&r].clone().playback().expect("a playable page").2[..3].to_vec();
    let mut files = Vec::new();
    for (n, secs) in [(0, 60u32), (2, 40)] {
        let (rate, path) = (44_100u32, folder.join(format!("{n}.wav")));
        let sound = secs * rate * 2;
        let mut wav = [b"RIFF".as_slice(), &(sound + 36).to_le_bytes(), b"WAVEfmt \x10\0\0\0\x01\0\x01\0", &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), b"\x02\0\x10\0data", &sound.to_le_bytes()].concat();
        wav.extend((0..secs * rate).flat_map(|s| (((s as f32 * 0.03).sin() * 6000.) as i16).to_le_bytes()));
        std::fs::write(&path, wav).expect("a profile to write to");
        let t = &mut tracks[n];
        (t.uri, t.duration_ms) = (format!("spotify:local:room{n}"), secs as u64 * 1000);
        files.push(local_files::LocalFile { uri: t.uri.clone(), path, title: t.title.clone(), artist: "Rooms".into(), album: String::new(), duration_ms: t.duration_ms, playable: true, disk: None })
    }
    local_files::save_registry(&files).expect("a profile to write to");
    tracks
}

/// Speakers are found, one of them plays the files and does what is done here, and the other way around.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn speakers_in_the_network() {
    let find = "Find speakers and TVs";
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let (bar, tv) = (Fake::new("Living Room", "Soundbar 500"), Fake::new("Bedroom TV", "Example 55 Inch"));
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.desk().player.set_volume(0.9);
            w.go(Route::home()).await;
            let tracks = mixed_list(&mut w).await;
            w.desk().start("Rooms", "spotify:local:room0", &tracks, 0);
            w.wait().await;
            w.desk().v.pane = Pane::AudioOutput;
            w.desk().jobs.outputs();
            w.wait().await;
            w.wait().await;
            assert!(!w.desk().v.cast.is_searching(), "nobody asked for it yet");
            let screen = w.host.ctx.screen;
            let list = vec2(screen.right() - 160., 285.);
            let down = |w: &mut Walk| {
                w.at(list);
                w.events(&[E::Scroll(vec2(0., -2000.))]);
                w.frames(60);
                w.at(vec2(300., 40.));
            };
            down(&mut w);
            w.save(&format!("rooms-{tag}-1-before"));
            let id = w.node(find).expect("a way to look for them").id;
            w.host.ctx.focus_with_keys(id);
            w.tap(Key::Enter);
            w.host.ctx.set_focus(None);
            becomes(&mut w, "found", |w| w.desk().v.cast.found() == 2).await;
            let side = rect(screen.right() - 330., 60., 330., screen.height() - 160.);
            let moved = w.strip(&format!("rooms-{tag}-2-come"), side, 36, 4);
            assert!(moved > 0, "{tag}: they come in");
            becomes(&mut w, "searched", |w| !w.desk().v.cast.is_searching()).await;
            down(&mut w);
            w.wait().await;
            w.save(&format!("rooms-{tag}-3-found"));

            w.click("Living Room");
            assert!(!w.desk().is_cast());
            w.strip(&format!("rooms-{tag}-4-connects"), side, 36, 4);
            becomes(&mut w, "plays there", |_| bar.room().is_playing()).await;
            becomes(&mut w, "knows it", |w| w.find("Living Room, Playing").is_some()).await;
            w.at(vec2(300., 40.));
            w.wait().await;
            w.save(&format!("rooms-{tag}-5-plays"));
            {
                let room = bar.room();
                assert_eq!((room.title.as_str(), room.kind.as_str()), (tracks[0].title.as_str(), "audio/x-wav"));
                assert!(room.got.starts_with(b"RIFF") && room.got.len() > 1_000_000);
                assert!(tv.room().orders.is_empty(), "the other one is left alone")
            }
            assert!((w.desk().audio.volume - 0.4).abs() < 0.01, "it stays as loud as it was: {}", w.desk().audio.volume);
            assert!((w.desk().own_volume(0.) - 0.9).abs() < 0.01);
            let kept = |w: &mut Walk| w.desk().player.snapshot().volumes.values().map(|v| (v * 100.).round() as u32).collect::<Vec<_>>();
            assert_eq!(kept(&mut w), [90], "the outputs of this computer keep their own");
            if size == SMALL {
                w.desk().cast_end();
                continue;
            }
            // After some seconds the bar here is where the speaker is.
            let (since, mut apart) = (Instant::now(), 0);
            becomes(&mut w, "keeps up", |w| {
                apart = (w.desk().player.snapshot().position_ms as i64 - bar.room().place() as i64).abs();
                since.elapsed().as_secs() >= 5 && apart < 400
            })
            .await;
            println!("{tag}: {apart} ms apart");

            // What is done here is done there.
            w.desk().toggle();
            becomes(&mut w, "paused there", |_| bar.room().state() == "PAUSED_PLAYBACK").await;
            becomes(&mut w, "says so", |w| w.find("Living Room, Paused").is_some()).await;
            w.desk().player.seek_ms(30_000);
            w.desk().toggle();
            becomes(&mut w, "goes on there", |_| bar.room().is_playing() && bar.room().place() >= 30_000).await;
            w.desk().player.set_volume(0.5);
            becomes(&mut w, "louder there", |_| bar.room().volume == 30).await;
            assert_eq!(kept(&mut w), [90]);
            assert!(w.desk().movable().is_none() && !w.desk().can_go_away(), "the file there sounds as it is");
            w.desk().player.seek_ms(10_000);
            becomes(&mut w, "back there", |_| (10_000..13_000).contains(&bar.room().place())).await;
            becomes(&mut w, "plays again", |w| w.desk().player.snapshot().position_ms > 10_300).await;

            // While another song is only listened to here, the speaker is silent.
            w.desk().player.send(PlayerCommand::Taste { uri: tracks[2].uri.clone(), data: None, at: 0.2 });
            becomes(&mut w, "waits there", |_| bar.room().state() == "PAUSED_PLAYBACK").await;
            assert!(w.desk().player.snapshot().taste.is_some() && w.desk().player.snapshot().is_playing());
            w.desk().player.send(PlayerCommand::EndTaste);
            becomes(&mut w, "goes on after it", |w| bar.room().is_playing() && w.desk().player.snapshot().position_ms > 11_000).await;

            // And what is done there is done here.
            bar.room().press_pause();
            becomes(&mut w, "paused here", |w| !w.desk().audio.is_playing()).await;
            bar.room().press_play();
            becomes(&mut w, "plays here", |w| w.desk().audio.is_playing()).await;

            // The song of Spotify is passed over for the next file.
            bar.room().jump_near_end(2500);
            let next = tracks[2].title.clone();
            becomes(&mut w, "the next file", |w| w.desk().audio.now_playing.as_ref().is_some_and(|t| t.title == next) && bar.room().is_playing()).await;
            assert_eq!(bar.room().title, next);
            assert!(w.desk().audio.error.is_none());

            // Asked for by hand it says why it stays silent, and can be heard here.
            w.desk().start("Rooms", "spotify:local:room0", &tracks, 1);
            let here = "Play here: Living Room only gets the files of this computer.";
            becomes(&mut w, "says why", |w| w.find(here).is_some()).await;
            w.frames(30);
            w.save(&format!("rooms-{tag}-6-stays"));
            becomes(&mut w, "silent there", |_| bar.room().state() == "STOPPED").await;
            w.click(here);
            becomes(&mut w, "plays on this computer", |w| !w.desk().is_cast() && w.desk().audio.is_playing()).await;
            assert_eq!(w.desk().audio.now_playing.as_ref().unwrap().uri, tracks[1].uri);
            assert!((w.desk().audio.volume - 0.9).abs() < 0.01);
            assert_eq!(kept(&mut w), [90]);

            // One that is gone ends it, and the music does not come out of this computer by itself.
            w.desk().start("Rooms", "spotify:local:room0", &tracks, 0);
            w.wait().await;
            w.click("Bedroom TV");
            becomes(&mut w, "plays on the TV", |_| tv.room().is_playing()).await;
            tv.vanish();
            becomes(&mut w, "gone", |w| w.desk().v.cast.is_free()).await;
            w.frames(30);
            w.save(&format!("rooms-{tag}-7-gone"));
            becomes(&mut w, "silent", |w| !w.desk().audio.is_playing()).await;
        }
    }
    css::set_skin(Skin::Glass);
}

/// A firewall between, a speaker that takes nothing, and somebody else who plays on it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn speakers_with_a_mind_of_their_own() {
    let bar = Fake::new("Living Room", "Soundbar 500");
    let mut w = Walk::new(NORMAL).await;
    let tracks = mixed_list(&mut w).await;
    w.desk().v.pane = Pane::AudioOutput;
    w.desk().jobs.outputs();
    w.desk().cast_search();
    becomes(&mut w, "found", |w| w.desk().v.cast.found() == 1).await;
    w.desk().start("Rooms", "spotify:local:room0", &tracks, 0);
    w.wait().await;
    // Whoever thinks better of it while the speaker is still asked how loud it is hears the music go on here.
    bar.room().thinks = Duration::from_millis(1200);
    w.click("Living Room");
    becomes(&mut w, "asked", |_| bar.room().asked > 0).await;
    assert!(!w.desk().cast_end(), "it had nothing yet");
    let since = Instant::now();
    becomes(&mut w, "the answer is there", |_| since.elapsed().as_millis() > 1800).await;
    let now = w.desk().player.snapshot();
    assert!(now.is_playing() && now.audio_backend == "silent lab output" && now.volume < 0.01, "{} at {}", now.audio_backend, now.volume);
    bar.room().thinks = Duration::ZERO;
    bar.room().cut_off = true;
    w.click("Living Room");
    let toast = |w: &mut Walk, part: &str| w.host.ctx.toast_texts().any(|t| t.contains(part));
    becomes(&mut w, "a word about the firewall", |w| toast(w, "firewall")).await;
    w.frames(30);
    w.save("rooms-own-1-firewall");
    assert!(!w.desk().audio.is_playing() && w.desk().is_cast());
    {
        let mut room = bar.room();
        room.cut_off = false;
        room.url.clear();
        room.picky = true
    }
    w.desk().toggle();
    becomes(&mut w, "a word about the file", |w| toast(w, "cannot play this file")).await;
    bar.room().picky = false;
    w.desk().toggle();
    becomes(&mut w, "plays", |_| bar.room().is_playing()).await;
    becomes(&mut w, "knows it", |w| w.find("Living Room, Playing").is_some()).await;
    // Somebody else plays there now, and is not disturbed.
    let orders = bar.room().orders.len();
    bar.room().taken = true;
    becomes(&mut w, "leaves it", |w| !w.desk().audio.is_playing()).await;
    w.desk().cast_end();
    let since = Instant::now();
    becomes(&mut w, "is over", |_| since.elapsed().as_millis() > 700).await;
    let now = bar.room().orders.clone();
    assert_eq!(now.len(), orders, "{now:?}");
    assert!((w.desk().audio.volume - 0.).abs() < 0.01)
}

/// One with AirPlay gets the sound itself: whole, at the right moment, and the next song right behind the last one.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_speaker_with_airplay() {
    let (den, shut) = (FakeAirPlay::new("Den no. 2"), FakeAirPlay::new("Shelf"));
    shut.den().shut = true;
    let mut w = Walk::new(NORMAL).await;
    w.desk().player.set_volume(0.9);
    let tracks = mixed_list(&mut w).await;
    w.desk().v.pane = Pane::AudioOutput;
    w.desk().jobs.outputs();
    w.desk().cast_search();
    becomes(&mut w, "found", |w| w.desk().v.cast.found() == 2).await;
    w.desk().start("Rooms", "spotify:local:room0", &tracks, 0);
    w.wait().await;
    // This one says no, and the music stays here.
    w.click("Shelf");
    becomes(&mut w, "says why", |w| w.host.ctx.toast_texts().any(|t| t.contains("newer AirPlay"))).await;
    assert!(w.desk().v.cast.is_free() && w.desk().audio.is_playing());
    w.click("Den no. 2");
    becomes(&mut w, "is heard", |_| den.den().heard().is_some()).await;
    becomes(&mut w, "knows it", |w| w.find("Den no. 2, Playing").is_some()).await;
    w.frames(20);
    w.save("rooms-airplay-1-plays");
    assert!((w.desk().audio.volume - 0.5).abs() < 0.01, "it stays as loud as it was");
    assert_eq!(den.den().title, tracks[0].title);
    assert!(den.den().times > 0, "it knows what time it is");
    den.den().again = true;
    becomes(&mut w, "what was lost", |_| den.den().got_again > 0).await;
    // The sound is that of the file, at the place where the player is.
    let mut apart = 0;
    becomes(&mut w, "is in step", |w| {
        let here = w.desk().player.snapshot().position_ms as i64;
        let d = den.den();
        let Some(n) = d.heard() else { return false };
        // The tone goes through the same signs every 209 frames, so the place in the file is told by the start of it.
        let first = *d.sound.keys().next().unwrap();
        apart = here - (n - first) as i64 * 10 / 441;
        here > 6000 && n - first > 88_200
    })
    .await;
    let loud = den.den().sound.values().flatten().map(|s| s.unsigned_abs()).max().unwrap();
    assert!((5000..7000).contains(&loud), "{loud}");
    println!("{apart} ms apart, with where it began");
    w.desk().player.set_volume(0.8);
    becomes(&mut w, "louder there", |_| den.den().level.is_some_and(|l| (l + 6.).abs() < 0.1)).await;
    w.desk().toggle();
    becomes(&mut w, "silent there", |_| den.den().orders.last().is_some_and(|o| o == "FLUSH")).await;
    w.desk().player.seek_ms(52_000);
    w.desk().toggle();
    becomes(&mut w, "goes on", |_| den.den().heard().is_some()).await;
    // No break between two files: the second is sent while the first is still heard.
    let orders = den.den().orders.len();
    let next = tracks[2].title.clone();
    becomes(&mut w, "the next file", |_| den.den().title == next).await;
    becomes(&mut w, "plays it", |w| w.desk().audio.now_playing.as_ref().is_some_and(|t| t.title == next) && w.find("Den no. 2, Playing").is_some()).await;
    let later = den.den().orders[orders..].to_vec();
    assert!(!later.contains(&"FLUSH".to_owned()), "{later:?}");
    let whole = |_: &mut Walk| {
        let d = den.den();
        let whole = d.sound.keys().zip(d.sound.keys().skip(1)).all(|(a, b)| *b - *a == 352);
        whole
    };
    becomes(&mut w, "nothing is missing between them", whole).await;
    // Somebody else plays on it.
    den.den().hang_up();
    becomes(&mut w, "leaves it", |w| !w.desk().audio.is_playing()).await;
    assert!(w.desk().is_cast());
    w.click("Den no. 2, Ready to play");
    becomes(&mut w, "here again", |w| w.desk().v.cast.is_free() && w.desk().audio.is_playing()).await;
    assert!((w.desk().audio.volume - 0.9).abs() < 0.01);

    // macOS has its own list of them.
    for (skin, tag) in skins() {
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.desk().v.cast.as_on_macos = true;
        w.wait().await;
        assert!(w.find("AirPlay speakers").is_some());
        w.save(&format!("rooms-airplay-2-{tag}-macos"))
    }
    css::set_skin(Skin::Glass);
}

/// A playlist of Spotify with files of the listener: the one that is here plays from the disk, and the other says
/// why it stays silent, until its folder is there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn own_files_in_a_playlist() {
    use rustify_core::own_files as own;
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            mixed_list(&mut w).await;
            // As if two files had been scanned, and only the first of them at the start.
            let mut files = local_files::load_registry();
            (files[0].title, files[0].artist) = ("Harbour demo".into(), "Vera Lund".into());
            (files[1].title, files[1].artist) = ("Attic sketch".into(), "Somebody".into());
            local_files::save_registry(&files[..1]).expect("a profile to write to");
            let kitchen = list("m_kitchen");
            w.go(kitchen.clone()).await;
            let rows = [
                serde_json::json!({"data": {"__typename": "LocalTrack", "uri": "spotify:local:Vera+Lund::Harbour+demo:60"}}),
                serde_json::json!({"data": {"__typename": "UploadedAudio", "uri": "spotify:upload:1", "name": "Attic sketch", "artistName": "Mira", "durationMs": 40_300}}),
            ];
            let Some(Page::List(l)) = w.desk().pages.get_mut(&kitchen).map(Arc::make_mut) else { panic!("a playlist") };
            for (n, row) in rows.iter().enumerate() {
                l.tracks.insert(n + 1, own::read(row).expect("a file of the listener"));
                l.uids.insert(n + 1, format!("own-{n}"))
            }
            own::look_here(&mut l.tracks);
            let songs = l.tracks.clone();
            assert_eq!([1, 2].map(|n| songs[n].playable), [true, false]);
            w.go(Route::home()).await;
            w.go(kitchen.clone()).await;
            w.frames(40);
            w.scroll_to("Harbour demo", 220.).await;
            // In the Music version the first press only marks a song.
            let start = |w: &mut Walk, title: &str| {
                let p = song_row(w, title).min + if skin == Skin::Apple { vec2(160., 14.) } else { vec2(18., 20.) };
                w.press(p);
                if skin == Skin::Apple {
                    w.press(p)
                }
            };
            start(&mut w, "Harbour demo");
            becomes(&mut w, "plays from the disk", |w| w.desk().audio.position_ms > 300).await;
            assert_eq!(w.desk().audio.now_playing.as_ref().unwrap().title, "Harbour demo");
            assert_eq!(w.desk().audio.duration_ms, 60_000);
            // The other one is not here.
            start(&mut w, "Attic sketch");
            becomes(&mut w, "says why", |w| w.host.ctx.toast_texts().any(|t| t.starts_with("Attic sketch is not on this computer"))).await;
            w.frames(30);
            w.save(&format!("rooms-own-1-{tag}"));
            assert_eq!(w.desk().audio.now_playing.as_ref().unwrap().title, "Harbour demo", "{tag}: the music goes on");
            let p = song_row(&w, "Attic sketch").center();
            w.right_press(p);
            w.frames(40);
            assert!(w.find("Play next").is_none() && w.find("Add to queue").is_none(), "{tag}: nothing that could not be done");
            w.save(&format!("rooms-own-2-{tag}-menu"));
            w.tap(Key::Escape);
            w.frames(30);
            // A list that begins with it begins with the next one.
            w.desk().start("Kitchen radio", kitchen.uri(), &songs, 2);
            becomes(&mut w, "passes over it", |w| w.desk().audio.now_playing.as_ref().is_some_and(|t| t.uri == songs[3].uri)).await;
            // Now its folder is there as well.
            local_files::save_registry(&files).expect("a profile to write to");
            w.desk().look_for_own_files();
            let here = |w: &mut Walk| matches!(w.desk().pages[&kitchen].as_ref(), Page::List(l) if l.tracks[2].playable);
            becomes(&mut w, "is here", here).await;
            w.frames(30);
            start(&mut w, "Attic sketch");
            becomes(&mut w, "plays as well", |w| w.desk().audio.now_playing.as_ref().is_some_and(|t| t.title == "Attic sketch") && w.desk().audio.position_ms > 300).await;
            // The way to the local files.
            w.desk().tell_away(&songs[2]);
            becomes(&mut w, "asks again", |w| w.node("Local files: Attic sketch is not on this computer. It plays here once its folder is in your local files.").is_some()).await;
            w.frames(20);
            w.click("Local files: Attic sketch is not on this computer. It plays here once its folder is in your local files.");
            w.wait().await;
            assert_eq!(w.desk().route, Route::Files, "{tag}")
        }
    }
    css::set_skin(Skin::Glass);
}
