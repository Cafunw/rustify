//! Walks: what is found and what is passed over.
use super::*;
use rustify_player::Kinds;

/// The songs of a list that is open, some of them with another title.
fn retitled(w: &mut Walk, id: &str, title: impl Fn(usize, &Track) -> Option<String>) -> Vec<Track> {
    let route = list(id);
    let page = w.desk().pages.get_mut(&route).map(Arc::make_mut);
    let Some(Page::List(l)) = page else { panic!("no list") };
    for (n, t) in l.tracks.iter_mut().enumerate() {
        t.explicit = false;
        if let Some(new) = title(n, t) {
            t.title = new
        }
    }
    l.tracks.clone()
}
/// Scrolls what is open on the right to its end.
async fn pane_end(w: &mut Walk) {
    let right = w.host.ctx.screen.width() - 120.;
    w.at(vec2(right, 420.));
    w.events(&[E::Scroll(vec2(0., -9_000.))]);
    w.wait().await;
    w.at(Vec2::ZERO);
    w.wait().await
}
fn titles(w: &mut Walk) -> Vec<String> {
    w.frames(2);
    w.desk().audio.upcoming.iter().map(|u| u.track.title.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn kinds_of_songs_are_passed_over() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("100-skips-{tag}-{s}");
        w.go(Route::Settings).await;
        w.scroll_to("Live", 260.).await;
        w.save(&shot("off"));
        w.click("Live");
        w.click("Remixes");
        w.frames(40);
        w.save(&shot("setting"));
        assert_eq!(w.desk().extra.skip_kinds, 3, "{tag}");

        // The playlist of somebody else begins with the first song that is not passed over.
        w.go(list("m_gym")).await;
        let songs = retitled(&mut w, "m_gym", |n, t| (n % 3 == 0).then(|| format!("{} - {}", t.title, if n % 2 == 0 { "Live" } else { "Teo Marsh Remix" })));
        let rest: Vec<_> = songs.iter().enumerate().filter(|(n, _)| n % 3 != 0).map(|(_, t)| t.title.clone()).collect();
        w.frames(4);
        let uri = list("m_gym").uri().to_owned();
        w.desk().start_list("Gym", &uri, &songs);
        w.wait().await;
        assert_eq!(w.desk().audio.now_playing.as_ref().expect("a song").title, rest[0], "{tag}");
        assert_eq!(titles(&mut w), rest[1..], "{tag}");
        let left = songs.len() - rest.len() - 1;
        assert_eq!(w.desk().audio.upcoming_left_out, left, "{tag}");
        // One that is picked plays, and what comes after it goes on without the others.
        w.desk().start("Gym", &uri, &songs, 3);
        w.wait().await;
        assert_eq!(w.desk().audio.now_playing.as_ref().expect("a song").title, songs[3].title, "{tag}");
        assert_eq!(titles(&mut w)[0], songs[4].title, "{tag}");

        // The queue says so and leads to the setting.
        w.desk().v.pane = Pane::Queue;
        w.frames(60);
        let s = i18n::tn("{count} song is skipped", "{count} songs are skipped", w.desk().audio.upcoming_left_out as u64);
        w.save(&shot("queue-top"));
        pane_end(&mut w).await;
        w.save(&shot("queue"));
        w.click(&s);
        w.wait().await;
        w.frames(40);
        assert!(w.desk().route == Route::Settings, "{tag}");
        w.save(&shot("found"));
        // All of them come back at once.
        w.click("Live");
        w.click("Remixes");
        w.frames(30);
        assert_eq!(titles(&mut w).len(), songs.len() - 4, "{tag}");

        // Liked songs are left out of the lists of others, but not of the listener's own.
        w.desk().v.settings_query.clear();
        w.desk().v.pane = Pane::None;
        w.wait().await;
        w.scroll_to("Already liked", 300.).await;
        w.click("Already liked");
        w.wait().await;
        assert_eq!(w.desk().extra.skip_kinds, 1 << 8, "{tag}");
        assert!(!w.desk().likes.is_empty(), "{tag}: they are loaded for this");
        w.desk().likes = [0, 1, 5].map(|n| songs[n].uri.clone()).into();
        w.desk().start_list("Gym", &uri, &songs);
        w.wait().await;
        assert_eq!(w.desk().audio.now_playing.as_ref().expect("a song").uri, songs[2].uri, "{tag}");
        assert_eq!(titles(&mut w)[..3], [3, 4, 6].map(|n| songs[n].title.clone()), "{tag}");
        // One more is liked while they play.
        w.desk().likes.insert(songs[4].uri.clone());
        w.frames(4);
        assert_eq!(titles(&mut w)[..2], [3, 6].map(|n| songs[n].title.clone()), "{tag}");
        w.go(list("m_kitchen")).await;
        let own = retitled(&mut w, "m_kitchen", |n, t| (n == 2).then(|| format!("{} (Live)", t.title)));
        w.desk().extra.skip_kinds |= 1;
        let uri = list("m_kitchen").uri().to_owned();
        w.desk().start_list("Kitchen", &uri, &own);
        w.wait().await;
        let whole = titles(&mut w).len();
        assert_eq!(whole, own.len() - 1, "{tag}");
        w.desk().extra.skip_own = true;
        w.frames(4);
        let live = own[1..].iter().filter(|t| Kinds::of(t).has(Kinds::LIVE)).count();
        assert!(live > 0 && titles(&mut w).len() == own.len() - 1 - live, "{tag}");
    }
    css::set_skin(Skin::Glass);
}
