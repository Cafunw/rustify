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

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn artists_that_use_ai_are_hidden() {
    const MIKRO: &str = "spotify:artist:mikro";
    let found = |w: &mut Walk, q: &str| match w.desk().pages.get(&Route::Search(q.into())).map(AsRef::as_ref) {
        Some(Page::Search(s)) => (s.tracks.len(), s.albums.len(), s.artists.len()),
        _ => panic!("no results"),
    };
    let on_home = |w: &mut Walk| match w.desk().pages.get(&Route::home()).map(AsRef::as_ref) {
        Some(Page::Home(h)) => h.sections.iter().filter(|s| !s.recent).flat_map(|s| &s.cards).filter(|c| c.uri == "spotify:album:mikro" || c.uri == MIKRO).count(),
        _ => 0,
    };
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("101-ai-{tag}-{s}");
        let label = tr("Hide AI-generated music");
        let by = |t: &Track| t.artists.first().is_some_and(|a| a.uri == MIKRO);
        // The listener of this catalog follows them and likes some of their songs, which would speak for them.
        if let Some(Page::Library(l)) = w.desk().pages.get_mut(&Route::library()).map(Arc::make_mut) {
            l.items.retain(|i| !i.uri.ends_with(":mikro"))
        }
        let liked = Route::item(LIKED);
        w.go(liked.clone()).await;
        if let Some(Page::List(l)) = w.desk().pages.get_mut(&liked).map(Arc::make_mut) {
            l.tracks.retain(|t| !by(t));
            let likes = l.tracks.iter().map(|t| t.uri.clone()).collect();
            w.desk().likes = likes
        }
        w.go(Route::home()).await;
        let before = on_home(&mut w);
        w.go(Route::Search("mikro".into())).await;
        let all = found(&mut w, "mikro");
        assert!(all.0 > 0 && all.1 > 0 && all.2 > 0, "{tag}");
        // Without the setting there is no list, and nothing is said about anybody.
        w.go(Route::item(MIKRO)).await;
        assert!(w.find("Allow this artist").is_none(), "{tag}");

        w.go(Route::Settings).await;
        w.scroll_to(label, 260.).await;
        w.click(label);
        w.wait().await;
        w.save(&shot("setting"));
        assert!(w.desk().extra.hide_ai && w.desk().hides_ai(MIKRO), "{tag}");
        // What was found before is searched again, and the artist is gone from it.
        w.go(Route::Search("mikro".into())).await;
        // They are still a guest on songs of others.
        let left = found(&mut w, "mikro");
        assert!(left.0 < all.0 && (left.1, left.2) == (0, 0), "{tag}: {left:?} of {all:?}");
        w.frames(40);
        w.save(&shot("search"));
        w.go(Route::home()).await;
        assert!(before == 0 || on_home(&mut w) == 0, "{tag}");
        // Asked for, all of it is there after all.
        w.go(Route::Search("mikro".into())).await;
        w.frames(30);
        w.click("Show");
        w.wait().await;
        assert_eq!(found(&mut w, "mikro"), all, "{tag}");

        // The page of the artist says why, and allows them.
        w.go(Route::item(MIKRO)).await;
        w.frames(60);
        w.save(&shot("artist"));
        w.click("Allow this artist");
        w.frames(60);
        w.save(&shot("allowed"));
        assert!(!w.desk().hides_ai(MIKRO), "{tag}");
        w.go(Route::Search("étude".into())).await;
        assert!(found(&mut w, "étude").1 > 0, "{tag}");
        w.go(Route::item(MIKRO)).await;
        w.frames(30);
        w.click("Hide again");
        w.frames(4);
        assert!(w.desk().hides_ai(MIKRO), "{tag}");

        // A playlist by somebody else goes on without them, one of the listener's own does not.
        w.go(list("m_rain")).await;
        let songs = match w.desk().pages.get(&list("m_rain")).map(AsRef::as_ref) {
            Some(Page::List(l)) => l.tracks.clone(),
            _ => panic!("no list"),
        };
        let theirs = songs.iter().filter(|t| by(t)).count();
        assert!(theirs > 0, "{tag}");
        let uri = list("m_rain").uri().to_owned();
        w.desk().start_list("Rain", &uri, &songs);
        w.wait().await;
        titles(&mut w);
        let coming = w.desk().audio.upcoming.clone();
        assert!(coming.iter().all(|u| !by(&u.track)) && coming.len() == songs.len() - theirs - 1, "{tag}");

        // Whoever likes a song of theirs has decided already.
        w.go(liked.clone()).await;
        let song = songs.iter().find(|t| by(t)).expect("a song").clone();
        if let Some(Page::List(l)) = w.desk().pages.get_mut(&liked).map(Arc::make_mut) {
            l.tracks.push(song.clone())
        }
        w.desk().likes.insert(song.uri.clone());
        w.frames(3);
        assert!(!w.desk().hides_ai(MIKRO), "{tag}");
        w.go(Route::item(MIKRO)).await;
        w.frames(40);
        w.save(&shot("liked"));
        // Turned off, nothing of it is left.
        w.desk().extra.hide_ai = false;
        w.wait().await;
        assert!(w.find("Hide again").is_none() && !w.desk().hides_ai(MIKRO), "{tag}");
    }
    css::set_skin(Skin::Glass);
}
