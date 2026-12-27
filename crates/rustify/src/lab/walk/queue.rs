//! Walks: the queue and shuffle.
use super::*;

/// The songs of the kitchen, and a file that says how long ago some of them were heard.
fn heard(w: &mut Walk, tag: &str, ago: impl Fn(usize) -> Option<u64>) -> Vec<Track> {
    let tracks = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
        Some(Page::List(l)) => l.tracks.clone(),
        _ => panic!("no list"),
    };
    let now = session::now_ms() / 1000;
    let mut lines = String::from("half a line from a crash\n");
    for (n, t) in tracks.iter().enumerate() {
        if let Some(ago) = ago(n) {
            let by: Vec<_> = t.artists.iter().map(|a| (a.uri.clone(), a.name.clone())).collect();
            lines += &format!("{}\n", serde_json::json!({"at": now - ago, "ms": 90_000, "play": true, "uri": t.uri, "title": t.title, "by": by, "len": t.duration_ms}))
        }
    }
    let file = std::env::temp_dir().join(format!("heard-{tag}-{}.jsonl", std::process::id()));
    std::fs::write(&file, lines).expect("a file");
    w.desk().v.meter.file = Some(file);
    w.desk().read_heard();
    for _ in 0..20 {
        w.frames(1);
        std::thread::sleep(Duration::from_millis(10))
    }
    tracks
}
/// The songs that come, by their titles.
fn coming(w: &mut Walk) -> Vec<String> {
    w.frames(2);
    w.desk().audio.upcoming.iter().map(|u| u.track.title.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn shuffle_begins_with_what_was_not_heard_lately() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("90-fresh-{tag}-{s}");
        let songs = heard(&mut w, tag, |n| (n % 2 == 0).then_some(1_800));
        let old = |title: &str| songs.iter().position(|t| t.title == title).is_some_and(|n| n % 2 == 0);
        let button = w.top("Shuffle");
        w.press(button);
        w.wait().await;
        let state = w.desk().audio.clone();
        let begin = state.now_playing.as_ref().expect("a song").title.clone();
        assert!(state.shuffle && !old(&begin), "{tag}: it begins with {begin}");
        let next = coming(&mut w);
        assert_eq!(next.len(), songs.len() - 1);
        let new = songs.len() / 2 - 1;
        // A song may move a little to keep those of one artist apart.
        let late = next[..new].iter().filter(|t| old(t)).count();
        assert!(late <= new / 4, "{tag}: {late} of {next:?}");

        // Pressed again from its page, it does not begin with the same song each time.
        let mut begins = HashSet::new();
        for _ in 0..6 {
            w.desk().player.stop();
            let ts = songs.clone();
            w.desk().start_list("Kitchen", list("m_kitchen").uri(), &ts);
            w.wait().await;
            begins.insert(w.desk().audio.now_playing.as_ref().expect("a song").uri.clone());
        }
        assert!(begins.len() > 1, "{tag}");

        // The listener wants plain chance. What is still to come gets another order at once.
        w.desk().v.pane = Pane::None;
        w.go(Route::Settings).await;
        w.scroll_to("Fewer repeats", 300.).await;
        w.save(&shot("fewer"));
        let before = coming(&mut w);
        w.click("Standard");
        w.frames(40);
        w.save(&shot("standard"));
        assert!(w.desk().extra.plain_shuffle, "{tag}");
        let after = coming(&mut w);
        assert!(before != after && before.iter().collect::<HashSet<_>>() == after.iter().collect::<HashSet<_>>(), "{tag}");
        w.click("Fewer repeats");
        w.frames(4);
        assert!(!w.desk().extra.plain_shuffle, "{tag}");
        let next = coming(&mut w);
        assert!(next[..new].iter().filter(|t| old(t)).count() <= new / 4 + 1, "{tag}: {next:?}");
    }
    css::set_skin(Skin::Glass);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn songs_of_the_last_days_are_avoided() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("91-avoid-{tag}-{s}");
        const DAY: u64 = 86_400;
        let songs = heard(&mut w, tag, |n| [Some(DAY / 2), None, Some(3 * DAY), Some(20 * DAY)][n % 4]);
        let days = |title: &str| [0, 99, 3, 20][songs.iter().position(|t| t.title == title).expect("a song") % 4];
        w.go(Route::Settings).await;
        w.scroll_to("1 week", 300.).await;
        w.click("1 week");
        w.frames(40);
        w.save(&shot("setting"));
        assert_eq!(w.desk().extra.spare_days, 7, "{tag}");

        // Shuffled, they are behind all others. A list in its own order stays as it is.
        let uri = list("m_kitchen").uri().to_owned();
        w.desk().start_shuffled("Kitchen", &uri, &songs);
        w.wait().await;
        let begin = w.desk().audio.now_playing.as_ref().expect("a song").title.clone();
        let all: Vec<_> = std::iter::once(begin).chain(coming(&mut w)).map(|t| days(&t) > 7).collect();
        assert!(all.windows(2).all(|p| p[0] || !p[1]), "{tag}: {all:?}");
        w.desk().player.set_shuffle(false);
        w.wait().await;
        w.desk().start_list("Kitchen", &uri, &songs);
        w.wait().await;
        assert_eq!(coming(&mut w), songs[1..].iter().map(|t| t.title.clone()).collect::<Vec<_>>(), "{tag}");

        // A radio begins with the first new one, and all others are still there.
        w.desk().v.radios.insert("spotify:track:seed".into(), uri.clone());
        w.desk().start_list("Kitchen", &uri, &songs);
        w.wait().await;
        assert_eq!(w.desk().audio.now_playing.as_ref().expect("a song").uri, songs[1].uri, "{tag}");
        let all: Vec<_> = coming(&mut w).iter().map(|t| days(t) > 7).collect();
        assert!(all.windows(2).all(|p| p[0] || !p[1]) && all.len() == songs.len() - 2, "{tag}: {all:?}");
        // The one that was picked in its list plays, however lately it was heard.
        w.desk().start("Kitchen", &uri, &songs, 4);
        w.wait().await;
        assert_eq!(w.desk().audio.now_playing.as_ref().expect("a song").uri, songs[4].uri, "{tag}");
        assert!(days(&coming(&mut w)[0]) > 7, "{tag}");
    }
    css::set_skin(Skin::Glass);
}

/// A song that lies on this computer.
fn from_disk() -> Track {
    Track { uri: "spotify:local:Nobody::From+a+disc:180".into(), title: "From a disc".into(), artist_names: "Nobody".into(), duration_ms: 180_000, playable: true, ..Default::default() }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_queue_becomes_a_playlist() {
    const SAVE: &str = "Save queue as a playlist";
    for (skin, tag) in skins() {
        for (size, name) in [(NORMAL, "wide"), (SMALL, "small")] {
            let (mut w, _) = kitchen(skin, size, true).await;
            let shot = |s: &str| format!("92-save-{tag}-{name}-{s}");
            // Without a queue there is nothing to save.
            let one = w.desk().audio.now_playing.clone().expect("a song");
            w.desk().player.set_autoplay(false);
            w.desk().v.pane = Pane::Queue;
            w.wait().await;
            w.save(&shot("queue"));
            // More than the panel shows, and a file among them that Spotify does not have.
            let road = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
                Some(Page::List(l)) => l.tracks.clone(),
                _ => panic!("no list"),
            };
            for t in road.iter().cycle().take(80) {
                w.desk().player.add_to_queue(t.clone())
            }
            w.desk().player.play_next(from_disk());
            w.wait().await;
            w.click(SAVE);
            for _ in 0..30 {
                w.frames(1);
                if w.desk().v.menu.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5))
            }
            w.frames(3);
            w.save(&shot("opens"));
            w.wait().await;
            w.save(&shot("name"));
            let songs = w.desk().v.create_add_track.clone().expect("songs");
            assert_eq!(songs[0].uri, one.uri, "{tag}: the song that plays is the first");
            assert_eq!(songs[1].uri, road[0].uri, "{tag}");
            assert!(songs.len() > 80 && songs.iter().all(|t| t.uri != from_disk().uri), "{tag}: {}", songs.len());
            // The first letter takes the place of the name that was suggested.
            w.text("Evening");
            w.frames(2);
            assert!(matches!(&w.desk().v.menu, Some(menus::Menu::Edit { name, .. }) if name == "Evening"), "{tag}: {:?}", w.host.ctx.access_nodes().iter().map(|n| n.label.clone()).collect::<Vec<_>>());
            w.click("Create");
            w.frames(20);
            w.save(&shot("saved"));
            assert!(w.desk().v.create_add_track.is_none() && w.desk().v.menu.is_none(), "{tag}");
            assert!(undo_button(&w).is_some(), "{tag}: the songs are in it");
            // What plays goes on as it was.
            assert_eq!(w.desk().audio.now_playing.as_ref().map(|t| t.uri.clone()), Some(one.uri));
        }
    }
    css::set_skin(Skin::Glass);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_queue_says_how_long_it_goes_on() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, true).await;
        let shot = |s: &str| format!("93-left-{tag}-{s}");
        w.desk().player.set_autoplay(false);
        w.desk().v.pane = Pane::Queue;
        w.wait().await;
        let sum = |w: &mut Walk| {
            let a = w.desk().audio.clone();
            (a.upcoming.iter().map(|u| u.track.duration_ms).sum::<u64>() + a.duration_ms - a.position_ms).div_ceil(60_000)
        };
        let minutes = sum(&mut w);
        assert_eq!(w.desk().queue_time(), Some(format!("{minutes} min left")), "{tag}");
        w.save(&shot("some"));
        // Longer than an hour, and with more songs than the panel shows. The words go over into the new ones.
        let songs = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
            Some(Page::List(l)) => l.tracks.clone(),
            _ => panic!("no list"),
        };
        for t in songs.iter().cycle().take(100) {
            w.desk().player.add_to_queue(t.clone())
        }
        std::thread::sleep(Duration::from_millis(60));
        let end = w.host.ctx.screen.right();
        let changes = w.strip(&shot("changes"), rect(end - 400., 60., 400., 160.), 24, 2);
        assert!(changes >= 4, "{tag}: {changes}");
        w.wait().await;
        w.save(&shot("many"));
        let all = songs.iter().cycle().take(100).map(|t| t.duration_ms).sum::<u64>();
        let said = w.desk().queue_time().expect("a time");
        let hours: u64 = said.split(' ').next().and_then(|h| h.parse().ok()).expect("hours");
        assert!(hours >= all / 3_600_000 && hours <= all / 3_600_000 + 1 && said.contains(" hr "), "{tag}: {said}");
        // Without an end there is nothing to say.
        w.desk().player.set_repeat(RepeatMode::Context);
        w.wait().await;
        assert_eq!(w.desk().queue_time(), None, "{tag}");
        w.save(&shot("repeats"));
    }
    css::set_skin(Skin::Glass);
}
