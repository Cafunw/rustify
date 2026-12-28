//! Walks: the queue and shuffle.
use super::*;
use rustify_player::{UpcomingItem, UpcomingSource};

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

/// Whose songs wait for the end of what plays.
fn waiting(w: &mut Walk) -> Vec<String> {
    w.frames(2);
    let after = |u: &&UpcomingItem| matches!(u.source, UpcomingSource::After(_));
    w.desk().audio.upcoming.iter().filter(after).map(|u| u.track.title.clone()).collect()
}
/// Scrolls the queue at the right edge until this is in view.
fn queue_to(w: &mut Walk, label: &str) -> Vec2 {
    let at = vec2(w.host.ctx.screen.right() - 120., w.host.ctx.screen.height() * 0.6);
    w.at(at);
    for _ in 0..90 {
        let low = w.host.ctx.screen.height() - 130.;
        if let Some(p) = w.host.ctx.access_nodes().iter().rev().find(|n| n.label == label && n.rect.center().y < low && n.rect.center().y > 160.) {
            return p.rect.center();
        }
        w.events(&[E::Scroll(vec2(0., -90.))]);
        w.frames(12)
    }
    panic!("no {label:?} in the queue")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn songs_play_after_the_album() {
    const ENTRY: &str = "Play after the current album";
    for (skin, tag) in skins() {
        let (mut w, songs) = kitchen(skin, NORMAL, true).await;
        let shot = |s: &str| format!("94-after-{tag}-{s}");
        w.desk().player.set_autoplay(false);
        w.desk().v.pane = Pane::Queue;
        w.wait().await;
        let album = coming(&mut w);
        assert!(album.len() > 2 && w.desk().audio.context_uri.starts_with("spotify:album:"), "{tag}: an album plays");
        // Out of the menu of a song, with the pointer.
        let row = w.song_at(&songs[0]);
        w.right_press(row);
        w.wait().await;
        w.save(&shot("menu"));
        w.click(ENTRY);
        w.wait().await;
        assert_eq!(waiting(&mut w), songs[..1], "{tag}");
        // With the keyboard, in the same menu.
        let row = w.song_at(&songs[1]);
        w.right_press(row);
        w.wait().await;
        for _ in 0..30 {
            if w.on() == ENTRY {
                break;
            }
            w.tap(Key::Down)
        }
        assert_eq!(w.on(), ENTRY, "{tag}: the keyboard gets there");
        w.tap(Key::Enter);
        w.wait().await;
        assert_eq!(waiting(&mut w), songs[..2], "{tag}");
        assert_eq!(coming(&mut w), [&album[..], &songs[..2]].concat(), "{tag}: behind the album");
        // A song that is added now comes before the rest of the album.
        let third = w.desk().audio.now_playing.clone().expect("a song");
        w.desk().player.add_to_queue(third.clone());
        w.wait().await;
        assert_eq!(coming(&mut w)[0], third.title);
        w.desk().player.send(PlayerCommand::ClearQueue { after: false });
        w.wait().await;

        // Its part of the queue can be cleared, and comes back.
        let clear = queue_to(&mut w, "Clear");
        w.wait().await;
        w.save(&shot("queue"));
        w.press(clear);
        let screen = w.host.ctx.screen;
        let low = rect(screen.right() - 330., screen.height() - 330., 330., 230.);
        assert!(w.strip(&shot("clears"), low, 24, 2) >= 4, "{tag}: they fade away");
        w.wait().await;
        assert!(waiting(&mut w).is_empty(), "{tag}");
        w.save(&shot("cleared"));
        let undo = undo_button(&w).expect("a way back");
        w.press(undo);
        assert!(w.strip(&shot("returns"), low, 24, 2) >= 4, "{tag}: and come back softly");
        w.wait().await;
        assert_eq!(waiting(&mut w), songs[..2], "{tag}");
        assert!(undo_button(&w).is_none(), "{tag}: it is done");
        // The same with the keyboard.
        w.desk().player.send(PlayerCommand::PlayAfter(vec![third.clone()]));
        let clear = queue_to(&mut w, "Clear");
        w.press(clear);
        w.wait().await;
        assert!(waiting(&mut w).is_empty());
        w.key(Key::Char('z'), true, false);
        w.wait().await;
        assert_eq!(waiting(&mut w).len(), 3, "{tag}");

        // A whole album goes there from its menu.
        w.desk().player.send(PlayerCommand::ClearQueue { after: true });
        let rain = LibraryItem { uri: "spotify:album:arcade".into(), name: "Arcade".into(), kind: LibraryKind::Album, ..Default::default() };
        w.app.0.popup(&mut w.host.ctx, menus::Menu::Record(Box::new(rain)));
        w.wait().await;
        w.save(&shot("album-menu"));
        w.click(ENTRY);
        w.wait().await;
        let Some(Page::Album(a)) = w.desk().pages.get(&Route::item("spotify:album:arcade")).map(|p| (**p).clone()) else { panic!("no album") };
        assert_eq!(waiting(&mut w), a.tracks.iter().map(|t| t.title.clone()).collect::<Vec<_>>(), "{tag}");
        w.desk().player.send(PlayerCommand::ClearQueue { after: true });
        let two = w.desk().pages.get(&list("m_kitchen")).and_then(|p| Some(p.playback()?.2[..2].to_vec())).expect("songs");
        w.desk().player.send(PlayerCommand::PlayAfter(two));
        w.wait().await;

        // The album goes on to its end, and then it is their turn.
        for title in album.iter().chain(&songs[..2]) {
            w.desk().player.next();
            w.wait().await;
            assert_eq!(w.desk().audio.now_playing.as_ref().map(|t| t.title.as_str()), Some(title.as_str()), "{tag}");
        }
        w.desk().player.previous();
        w.wait().await;
        assert_eq!(w.desk().audio.now_playing.as_ref().map(|t| t.title.as_str()), album.last().map(String::as_str), "{tag}: back to the album");
    }
    css::set_skin(Skin::Glass);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_long_list_still_shows_what_waits_for_its_end() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, SMALL, false).await;
        let shot = |s: &str| format!("95-long-{tag}-{s}");
        let Some(Page::List(l)) = w.desk().pages.get(&list("m_kitchen")).map(|p| (**p).clone()) else { panic!("no list") };
        w.desk().v.pane = Pane::Queue;
        let many: Vec<Track> = l.tracks.iter().cycle().take(100).cloned().collect();
        w.desk().start("Kitchen radio", list("m_kitchen").uri(), &many, 0);
        w.wait().await;
        assert!(w.desk().after_entry() == Some("Play after the current playlist"), "{tag}");
        w.desk().player.send(PlayerCommand::PlayAfter(l.tracks[..2].to_vec()));
        w.wait().await;
        assert_eq!((w.desk().audio.upcoming_more, waiting(&mut w).len()), (99 - 64, 2), "{tag}");
        queue_to(&mut w, "Clear");
        w.wait().await;
        w.save(&shot("end"));
        // The songs that were added go in the same way, and come back with the keyboard.
        for t in &l.tracks[4..7] {
            w.desk().player.add_to_queue(t.clone())
        }
        w.events(&[E::Scroll(vec2(0., 50_000.))]);
        w.wait().await;
        w.save(&shot("own"));
        let own = |w: &mut Walk| coming(w).iter().zip(&l.tracks[4..7]).take_while(|(a, t)| **a == t.title).count();
        assert_eq!(own(&mut w), 3, "{tag}");
        if css::apple() {
            // Music has no button for these.
            w.app.0.clear_queue(&mut w.host.ctx, crate::queue::Part::Own)
        } else {
            let clear = w.top("Clear");
            w.press(clear)
        }
        w.frames(6);
        w.save(&shot("own-goes"));
        w.wait().await;
        assert_eq!((own(&mut w), waiting(&mut w).len()), (0, 2), "{tag}");
        w.key(Key::Char('z'), true, false);
        w.wait().await;
        assert_eq!(own(&mut w), 3, "{tag}");
        // One that repeats starts over behind them.
        w.desk().start("Kitchen radio", list("m_kitchen").uri(), &many[..5], 2);
        w.desk().player.set_repeat(RepeatMode::Context);
        w.desk().player.send(PlayerCommand::PlayAfter(l.tracks[8..10].to_vec()));
        w.wait().await;
        w.save(&shot("repeats"));
        let titles = coming(&mut w);
        let place = |n: usize| l.tracks[n].title.clone();
        assert_eq!(titles, [3, 4, 8, 9, 0, 1, 2].map(place), "{tag}");
        // A single song has no end to wait for that would not come at once.
        w.desk().player.play_track(l.tracks[0].clone());
        w.wait().await;
        assert!(w.desk().after_entry().is_none(), "{tag}");
        assert!(waiting(&mut w).is_empty(), "{tag}: they belonged to the list");
    }
    css::set_skin(Skin::Glass);
}

/// The two settings for songs that were heard lately fit into a narrow window.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn what_was_heard_lately_is_set_in_a_small_window() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, SMALL, false).await;
        w.go(Route::Settings).await;
        w.scroll_to("Fewer repeats", 160.).await;
        let screen = w.host.ctx.screen;
        let names = ["Fewer repeats", "Standard", "1 day", "1 week", "1 month"];
        let nodes: Vec<Rect> = names.iter().map(|n| w.node(n).unwrap_or_else(|| panic!("{tag}: {n} is out of view")).rect).collect();
        assert!(nodes.iter().all(|r| r.left() >= 0. && r.right() <= screen.right()), "{tag}: {nodes:?}");
        w.save(&format!("96-small-{tag}"));
        w.click("1 week");
        w.wait().await;
        assert_eq!(w.desk().extra.spare_days, 7, "{tag}");
    }
    css::set_skin(Skin::Glass);
}
