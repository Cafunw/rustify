//! Walks: songs slipped into what plays.
use super::*;
use rustify_player::UpcomingSource;

/// What comes, a guest with a star before its title.
fn coming(w: &mut Walk) -> Vec<String> {
    w.frames(2);
    let star = |s: &UpcomingSource| if matches!(s, UpcomingSource::Guest(_)) { "*" } else { "" };
    w.desk().local.upcoming.iter().map(|u| format!("{}{}", star(&u.source), u.track.title)).collect()
}
fn guests(w: &mut Walk) -> Vec<String> {
    coming(w).into_iter().filter_map(|t| Some(t.strip_prefix('*')?.to_owned())).collect()
}
/// Lets the player answer, and those who look for songs.
async fn settle(w: &mut Walk) {
    for _ in 0..3 {
        w.wait().await
    }
}

/// The third kind of shuffle brings songs into a playlist, each of which can be thrown out and brought back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn smart_shuffle_brings_songs_that_fit() {
    for (skin, tag) in skins() {
        let (mut w, songs) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("h4-smart-{tag}-{s}");
        let uri = list("m_kitchen").uri().to_owned();
        let all = titled(&mut w);
        w.desk().start_shuffled("Kitchen", &uri, &all);
        w.wait().await;

        // The button has two states until the listener wants more of it.
        w.desk().toggle_shuffle_active();
        settle(&mut w).await;
        assert!(!w.desk().local.shuffle, "{tag}");
        w.desk().toggle_shuffle_active();
        settle(&mut w).await;
        w.desk().v.pane = Pane::None;
        w.go(Route::Settings).await;
        w.scroll_to("Smart Shuffle in the shuffle button", 300.).await;
        w.save(&shot("setting"));
        w.click("Smart Shuffle in the shuffle button");
        w.frames(40);
        assert!(w.desk().extra.smart_shuffle && !w.desk().local.smart, "{tag}");
        w.save(&shot("setting-on"));

        w.go(list("m_kitchen")).await;
        w.desk().v.pane = Pane::Queue;
        w.frames(60);
        w.desk().toggle_shuffle_active();
        for f in 0..60 {
            w.frames(1);
            std::thread::sleep(Duration::from_millis(4));
            if f % 12 == 2 {
                w.save(&shot(&format!("comes-{f:02}")))
            }
        }
        settle(&mut w).await;
        w.save(&shot("on"));
        assert!(w.desk().local.smart && w.desk().local.shuffle, "{tag}");
        assert!(w.node("Smart Shuffle").is_some(), "{tag}: the button says so");
        let now = coming(&mut w);
        let there = guests(&mut w);
        assert!(there.len() >= 5, "{tag}: {now:?}");
        assert!(there.iter().all(|t| !songs.contains(t)), "{tag}: none of the playlist");
        let gaps: Vec<usize> = now.split(|t| t.starts_with('*')).map(<[String]>::len).collect();
        assert!(gaps[0] == 2 && gaps[1..gaps.len() - 1].iter().all(|n| *n == 3), "{tag}: {gaps:?}");
        assert_eq!(titles(&mut w, "m_kitchen"), songs, "{tag}: the playlist stays as it is");

        // One is thrown out with its button, and comes back.
        let first = &there[0];
        let out = format!("Throw out {first}");
        let at = w.top(&out);
        w.at(at);
        w.frames(20);
        w.save(&shot("over"));
        w.press(at);
        settle(&mut w).await;
        w.save(&shot("out"));
        let without = guests(&mut w);
        assert!(!without.contains(first) && without[..] == there[1..], "{tag}: {without:?}, and nobody takes its place");
        control(&mut w, 'z');
        settle(&mut w).await;
        assert_eq!(coming(&mut w), now, "{tag}: it is back");
        // The same with the key.
        w.at(at);
        w.frames(4);
        w.tap(Key::Delete);
        settle(&mut w).await;
        assert!(!guests(&mut w).contains(first), "{tag}");
        control(&mut w, 'z');
        settle(&mut w).await;

        // It plays in its turn, and says that it is one.
        for _ in 0..3 {
            w.desk().skip(1);
            settle(&mut w).await;
        }
        assert!(w.desk().local.guests.plays, "{tag}");
        assert_eq!(&w.desk().audio.now_playing.as_ref().expect("a song").title, first, "{tag}");
        w.at(vec2(4., 4.));
        w.frames(40);
        w.save(&shot("plays"));
        w.app.0.throw_out(&mut w.host.ctx, &all_uri(first));
        settle(&mut w).await;
        assert!(!w.desk().local.guests.plays, "{tag}: the next one plays");
        w.desk().v.pane = Pane::None;

        // Off again they all go.
        w.desk().toggle_shuffle_active();
        settle(&mut w).await;
        assert!(!w.desk().local.shuffle && !w.desk().local.smart, "{tag}");
        assert!(guests(&mut w).is_empty(), "{tag}");
        w.save(&shot("off"));

        // An album has no songs that fit it, so the button does not offer them.
        w.desk().player.set_shuffle(true);
        w.play("water", 0, 0, false).await;
        w.desk().toggle_shuffle_active();
        settle(&mut w).await;
        assert!(!w.desk().local.smart && !w.desk().local.shuffle, "{tag}");
    }
    css::set_skin(Skin::Glass);
}
/// Whoever is picked slips in songs that go with the one before them, also in an album.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_guest_dj_slips_in_songs() {
    use crate::wander::Host;
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("h4-guest-{tag}-{s}");
        let songs = titled(&mut w);
        let uri = list("m_kitchen").uri().to_owned();
        w.desk().start_list("Kitchen", &uri, &songs);
        w.desk().v.pane = Pane::Queue;
        settle(&mut w).await;
        assert!(guests(&mut w).is_empty(), "{tag}: nobody comes uninvited");
        let before = coming(&mut w);

        w.click("Guest DJ");
        for f in 0..40 {
            w.frames(1);
            if [3, 9, 16].contains(&f) {
                w.save(&shot(&format!("opens-{f:02}")))
            }
        }
        w.save(&shot("panel"));
        w.click("One more by the artist");
        w.frames(5);
        w.save(&shot("goes"));
        settle(&mut w).await;
        w.save(&shot("artist"));
        // Each guest is by the artist of the song before it.
        let items = w.desk().local.upcoming.clone();
        let mut pairs = 0;
        for p in items.windows(2) {
            if matches!(p[1].source, UpcomingSource::Guest(_)) {
                let by = &p[0].track.artists[0].uri;
                assert!(p[1].track.artists.iter().any(|a| a.uri == *by), "{tag}");
                assert!(!songs.iter().any(|s| s.uri == p[1].track.uri), "{tag}");
                pairs += 1
            }
        }
        assert!(pairs > 0, "{tag}: {:?}", coming(&mut w));

        // Sooner, and in another way.
        w.click("Similar songs");
        settle(&mut w).await;
        w.click("2");
        settle(&mut w).await;
        assert_eq!(coming(&mut w).iter().position(|t| t.starts_with('*')), Some(1), "{tag}: {:?}", coming(&mut w));
        w.click("From the same years");
        settle(&mut w).await;
        w.save(&shot("years"));
        w.click("Less similar songs");
        settle(&mut w).await;
        w.save(&shot("far"));
        let near = w.desk().audio.now_playing.as_ref().expect("a song").title.clone();
        w.click(&format!("Close to {near}"));
        settle(&mut w).await;
        w.save(&shot("close"));
        assert!(guests(&mut w).len() > 3, "{tag}: {:?}", coming(&mut w));
        // It stays that song when another one plays.
        w.desk().skip(1);
        settle(&mut w).await;
        assert!(w.node(&format!("Close to {near}")).is_some(), "{tag}");
        w.tap(Key::Escape);
        w.frames(30);
        w.save(&shot("queue"));

        // Nobody any more, and the list goes on as it was.
        w.desk().set_guests(Host::Nobody);
        settle(&mut w).await;
        assert_eq!(coming(&mut w), before[1..], "{tag}");

        // An album has guests as well.
        w.desk().set_guests(Host::Near);
        w.play("water", 0, 0, false).await;
        settle(&mut w).await;
        assert!(!guests(&mut w).is_empty(), "{tag}: {:?}", coming(&mut w));
        w.save(&shot("album"));
        w.desk().set_guests(Host::Nobody);
        settle(&mut w).await;
    }
    css::set_skin(Skin::Glass);
}
/// The panel in a small window, and where there is nothing to slip in.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_guest_dj_in_a_small_window() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, (760, 560), false).await;
        let songs = titled(&mut w);
        w.desk().start_list("Kitchen", list("m_kitchen").uri(), &songs);
        w.desk().v.pane = Pane::Queue;
        settle(&mut w).await;
        // With the keyboard.
        let button = w.desk().v.wander.button_id.expect("a button");
        w.host.ctx.focus_with_keys(button);
        w.frames(1);
        assert_eq!(w.on(), "Guest DJ", "{tag}");
        w.tap(Key::Enter);
        w.frames(60);
        w.save(&format!("h4-guest-{tag}-small"));
        for _ in 0..4 {
            if w.on() == "One more by the artist" { break }
            w.tap(Key::Tab)
        }
        assert_eq!(w.on(), "One more by the artist", "{tag}");
        w.tap(Key::Enter);
        settle(&mut w).await;
        assert!(!guests(&mut w).is_empty(), "{tag}");
        w.save(&format!("h4-guest-{tag}-small-on"));
        // A list that is mixed keeps its order, and has no guests.
        w.desk().v.pane = Pane::Queue;
        w.desk().toggle_mix(list("m_kitchen").uri());
        settle(&mut w).await;
        assert!(guests(&mut w).is_empty() && !w.desk().has_guest_button(), "{tag}");
    }
    css::set_skin(Skin::Glass);
}
/// Genres that the listener does not want are left out of a radio, and come back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_radio_is_tuned_by_genre() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("h4-tune-{tag}-{s}");
        let songs = titled(&mut w);
        let uri = list("m_kitchen").uri().to_owned();
        w.desk().v.radios.insert("spotify:track:seed".into(), uri.clone());
        w.desk().start_list("Kitchen", &uri, &songs);
        w.desk().v.pane = Pane::Queue;
        settle(&mut w).await;
        let before = coming(&mut w);
        w.click("Tune similar songs");
        for f in 0..50 {
            w.frames(1);
            std::thread::sleep(Duration::from_millis(4));
            if [4, 12, 24].contains(&f) {
                w.save(&shot(&format!("opens-{f:02}")))
            }
        }
        settle(&mut w).await;
        w.save(&shot("panel"));
        let all = lab::fixture::tags(&songs.iter().map(|s| s.uri.clone()).collect::<Vec<_>>());
        let has = |title: &str, genre: &str| songs.iter().find(|s| s.title == title).is_some_and(|s| all[&s.uri].iter().any(|t| t == genre));
        assert!(before.iter().any(|t| has(t, "rap")), "{tag}");
        w.click("Rap");
        w.frames(6);
        w.save(&shot("goes"));
        settle(&mut w).await;
        w.click("Sad");
        settle(&mut w).await;
        w.save(&shot("two"));
        let now = coming(&mut w);
        assert!(!now.is_empty() && now.iter().all(|t| !has(t, "rap") && !has(t, "sad")), "{tag}: {now:?}");
        assert!(now.len() < before.len(), "{tag}");
        assert_eq!(w.desk().extra.tuned_out, ["rap", "sad"], "{tag}: it is kept");

        // The line below the queue leads to it as well.
        w.tap(Key::Escape);
        w.frames(40);
        w.save(&shot("queue"));
        finds::pane_end(&mut w).await;
        w.save(&shot("end"));
        let left = w.desk().audio.upcoming_left_out as u64;
        assert_eq!(left as usize, before.len() - now.len(), "{tag}");
        w.click(&i18n::tn("{count} song is skipped", "{count} songs are skipped", left));
        w.frames(40);
        assert!(w.node("Reset").is_some() && w.desk().route != Route::Settings, "{tag}: it leads to the genres");
        w.save(&shot("line"));
        w.tap(Key::Escape);
        w.frames(40);
        finds::pane_scroll(&mut w, 9_000.).await;

        // Nobody asks for it in a playlist that was picked.
        w.desk().v.radios.clear();
        w.desk().start_list("Kitchen", &uri, &songs);
        settle(&mut w).await;
        assert_eq!(coming(&mut w).len(), songs.len() - 1, "{tag}");
        w.desk().v.radios.insert("spotify:track:seed".into(), uri.clone());
        w.desk().start_list("Kitchen", &uri, &songs);
        settle(&mut w).await;
        assert_eq!(coming(&mut w), now, "{tag}: the next radio is like that too");
        w.click("Tune similar songs");
        settle(&mut w).await;
        w.click("Reset");
        settle(&mut w).await;
        w.save(&shot("reset"));
        assert_eq!(coming(&mut w).len(), songs.len() - 1, "{tag}: all are back");
        let on = w.desk().audio.autoplay;
        w.click("AutoPlay");
        settle(&mut w).await;
        assert_ne!(w.desk().audio.autoplay, on, "{tag}");
        w.tap(Key::Escape);
        w.frames(20);
    }
    css::set_skin(Skin::Glass);
}
/// Genres are for the songs of a guest DJ too, and can be set with the keyboard in a small window.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn guests_are_tuned_in_a_small_window() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, (760, 560), false).await;
        let songs = titled(&mut w);
        let uri = list("m_kitchen").uri().to_owned();
        w.desk().set_guests(crate::wander::Host::Near);
        w.desk().start_list("Kitchen", &uri, &songs);
        w.desk().v.pane = Pane::Queue;
        settle(&mut w).await;
        let with = |w: &mut Walk, genre: &str| {
            let there: Vec<String> = w.desk().local.upcoming.iter().filter(|u| matches!(u.source, UpcomingSource::Guest(_))).map(|u| u.track.uri.clone()).collect();
            (there.len(), lab::fixture::tags(&there).values().filter(|t| t.iter().any(|t| t == genre)).count())
        };
        let button = w.desk().v.tune.button_id.expect("a button");
        w.host.ctx.focus_with_keys(button);
        w.frames(1);
        assert_eq!(w.on(), "Tune similar songs", "{tag}");
        w.tap(Key::Enter);
        settle(&mut w).await;
        w.save(&format!("h4-tune-{tag}-small"));
        let genre = w.desk().v.tune.first().expect("a genre");
        let chip = genre[..1].to_uppercase() + &genre[1..];
        assert!(with(&mut w, &genre).1 > 0, "{tag}: {genre}");
        for _ in 0..4 {
            if w.on() == chip { break }
            w.tap(Key::Tab)
        }
        assert_eq!(w.on(), chip, "{tag}");
        w.tap(Key::Enter);
        settle(&mut w).await;
        settle(&mut w).await;
        w.save(&format!("h4-tune-{tag}-small-on"));
        let (all, those) = with(&mut w, &genre);
        assert!(all > 0 && those == 0, "{tag}: {all} {those}");
        // The songs of the playlist itself were picked, and stay.
        assert_eq!(coming(&mut w).iter().filter(|t| !t.starts_with('*')).count(), songs.len() - 1, "{tag}");
        w.tap(Key::Escape);
        w.frames(30);
        assert_eq!(w.on(), "Tune similar songs", "{tag}: the way back");
    }
    css::set_skin(Skin::Glass);
}
fn all_uri(title: &str) -> String {
    lab::fixture::all_tracks().into_iter().find(|t| t.title == title).expect("a song").uri
}
fn titled(w: &mut Walk) -> Vec<Track> {
    w.desk().pages[&list("m_kitchen")].playback().expect("songs").2.to_vec()
}
