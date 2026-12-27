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
fn all_uri(title: &str) -> String {
    lab::fixture::all_tracks().into_iter().find(|t| t.title == title).expect("a song").uri
}
fn titled(w: &mut Walk) -> Vec<Track> {
    w.desk().pages[&list("m_kitchen")].playback().expect("songs").2.to_vec()
}
