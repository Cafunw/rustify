//! Walks: speakers in the network.
use super::*;
use cast::fake::Fake;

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
            w.desk().player.seek_ms(10_000);
            becomes(&mut w, "back there", |_| (10_000..13_000).contains(&bar.room().place())).await;
            becomes(&mut w, "plays again", |w| w.desk().player.snapshot().position_ms > 10_300).await;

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
