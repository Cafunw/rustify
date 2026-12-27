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

/// Hands over an answer about the friends. An event is large, and stays out of what a walk keeps while it waits.
fn friends_say(w: &mut Walk, found: Result<Vec<rustify_core::friends::Friend>, friends::Trouble>) {
    w.desk().jobs.send(Event::Friends(found))
}
/// What friends play has a panel of its own beside the queue. It is asked for while it is open and not after that.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn friends_and_their_songs_have_a_panel() {
    let label = "Friend activity";
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, true).await;
        let shot = |s: &str| format!("102-friends-{tag}-{s}");
        let open = |w: &mut Walk| match skin {
            Skin::Spotify => w.click(label),
            _ => w.desk().flip(Pane::Friends),
        };
        open(&mut w);
        w.wait().await;
        w.frames(60);
        assert!(w.desk().v.pane == Pane::Friends, "{tag}");
        w.save(&shot("open"));

        // Somebody begins with another song: the line changes and goes to the top.
        let tall = |w: &mut Walk, who: &str| w.find(who).expect("the friend").y;
        assert!(tall(&mut w, "Noor") > tall(&mut w, "Tomas Berg"), "{tag}");
        friends_say(&mut w, Ok(lab::fixture::friends_now(true)));
        let panel = Rect { min: vec2(w.host.ctx.screen.right() - 400., 0.), max: w.host.ctx.screen.max };
        w.strip(&shot("moves"), panel, 24, 6);
        w.frames(60);
        assert!(tall(&mut w, "Noor") < tall(&mut w, "Ida"), "{tag}");

        // A press on the line plays the song, one on the name opens the page of who played it.
        let song = lab::fixture::friends_now(true)[0].song.clone();
        let at = w.find("Noor").expect("the friend");
        w.press(at + vec2(60., 1.));
        w.wait().await;
        assert_eq!(w.desk().audio.now_playing.as_ref().map(|t| t.uri.clone()), Some(song.uri), "{tag}");
        w.frames(30);
        w.save(&shot("plays"));
        w.click("Loop Collective, the whole crew of it");
        w.wait().await;
        assert_eq!(w.desk().route, Route::User("spotify:user:loop".into()), "{tag}");
        assert!(w.desk().v.pane == Pane::Friends, "{tag}: it stays beside the page");
        w.save(&shot("page"));
    }
    css::set_skin(Skin::Glass);
}
/// The panel without friends, and without an answer.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn no_friends_are_explained() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, true).await;
        let shot = |s: &str| format!("102-friends-{tag}-{s}");
        // Nobody listens in while it is closed.
        w.desk().v.pane = Pane::None;
        w.wait().await;
        w.frames(40);
        assert!(w.find("Tomas Berg").is_none(), "{tag}");
        // Whoever follows nobody, or cannot be told, reads why nothing is there.
        w.desk().v.pane = Pane::Friends;
        for (name, found) in [("nobody", Ok(Vec::new())), ("refused", Err(friends::Trouble::Refused))] {
            friends_say(&mut w, found);
            w.frames(40);
            w.save(&shot(name));
        }
        w.click("Try again");
        w.wait().await;
        w.frames(30);
        assert!(w.find("Tomas Berg").is_some(), "{tag}");
    }
    css::set_skin(Skin::Glass);
}
/// The panel in a small window.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn friends_fit_a_small_window() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, SMALL, true).await;
        w.desk().flip(Pane::Friends);
        w.wait().await;
        w.frames(60);
        assert!(w.find("Tomas Berg").is_some(), "{tag}");
        w.save(&format!("102-friends-{tag}-small"));
    }
    css::set_skin(Skin::Glass);
}
/// The record that comes next on the page of an artist, and how long until then.
fn announce(w: &mut Walk, id: &str, left: u64) {
    let route = Route::item(&format!("spotify:artist:{id}"));
    let Some(Page::Artist(a)) = w.desk().pages.get_mut(&route).map(Arc::make_mut) else { panic!("no artist") };
    a.coming = Some(Box::new(fixture::announced(left)))
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn records_that_come_have_a_countdown() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("103-coming-{tag}-{s}");
        let there = Route::item("spotify:prerelease:tides");
        w.desk().v.edits_are_saved = true;
        // The page of the artist leads there, and saves it too.
        w.go(Route::item("spotify:artist:juno")).await;
        announce(&mut w, "juno", 86_400 * 19 + 7_200);
        w.frames(20);
        w.save(&shot("artist"));
        w.click("Pre-save");
        w.wait().await;
        w.frames(40);
        assert!(w.desk().saved(there.uri()), "{tag}");
        w.save(&shot("artist-saved"));
        w.click("Violet Tides");
        w.frames(1);
        assert!(w.desk().route == there, "{tag}");
        let left = w.host.ctx.screen.left() + 330.;
        let part = |top: f32, low: f32| Rect { min: vec2(left, top), max: vec2(left + 620., low) };
        for _ in 0..200 {
            if w.desk().pages.contains_key(&there) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            w.frames(1)
        }
        w.strip(&shot("strip-in"), part(230., 400.), 44, 4);
        w.frames(60);
        // The page says itself that it is not saved.
        assert!(!w.desk().saved(there.uri()) && w.desk().extra.pre_saved.is_empty(), "{tag}");
        w.save(&shot("page"));
        w.click("Pre-save");
        w.wait().await;
        w.frames(50);
        assert_eq!(w.desk().extra.pre_saved.iter().map(|w| w.title.as_str()).collect::<Vec<_>>(), ["Violet Tides"], "{tag}");
        w.save(&shot("saved"));
        w.click("Pre-saved");
        w.wait().await;
        w.frames(30);
        assert!(w.desk().extra.pre_saved.is_empty(), "{tag}");
        w.click("Pre-save");
        w.wait().await;
        w.frames(30);
        // A second goes by.
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        w.strip(&shot("strip-second"), part(250., 460.), 24, 2);

        // It comes out while somebody looks.
        if let Some(Page::Coming(a)) = w.desk().pages.get_mut(&there).map(Arc::make_mut) {
            a.at = Some(session::now_ms() / 1000 + 2)
        }
        w.frames(20);
        w.desk().extra.pre_saved[0].at = rustify_player::now_secs() + 2;
        w.save(&shot("last-seconds"));
        tokio::time::sleep(Duration::from_millis(2_100)).await;
        w.strip(&shot("strip-out"), part(60., 480.), 36, 4);
        w.wait().await;
        w.frames(40);
        assert!(w.desk().extra.pre_saved.is_empty(), "{tag}");
        assert!(w.host.ctx.toast_texts().any(|t| t == "Violet Tides by Juno Vale is out now"), "{tag}");
        w.save(&shot("out"));
        w.click("Go to album");
        w.wait().await;
        assert!(w.desk().route == Route::item("spotify:album:towers"), "{tag}");
        // Another window is in front.
        let late = coming::Waiting { uri: there.uri().into(), title: "Violet Tides".into(), by: "Juno Vale".into(), at: 5, ..Default::default() };
        w.desk().extra.pre_saved.push(late);
        w.desk().v.behind = true;
        w.desk().v.notes.clear();
        w.desk().tell_coming(None);
        w.desk().v.behind = false;
        assert_eq!(w.desk().v.notes, [("Violet Tides".to_owned(), "Out now · Juno Vale".to_owned())], "{tag}");
        w.wait().await
    }
    css::set_skin(Skin::Glass);
}
/// Search has a card for it that does not play, and a small window has room for the page.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn records_that_come_are_found() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, SMALL, true).await;
        let shot = |s: &str| format!("103-coming-{tag}-{s}");
        w.go(Route::Search("tides".into())).await;
        w.frames(30);
        w.save(&shot("search"));
        assert!(coming::card_words("spotify:prerelease:tides", "Juno Vale") == "Coming soon · Juno Vale");
        w.click("Violet Tides");
        w.wait().await;
        w.frames(60);
        assert!(w.desk().route == Route::item("spotify:prerelease:tides"), "{tag}");
        w.save(&shot("small"));
        w.go(Route::item("spotify:artist:juno")).await;
        announce(&mut w, "juno", 86_400);
        w.frames(20);
        w.save(&shot("artist-small"));
        // Playing it from anywhere only opens the page.
        let route = Route::item("spotify:prerelease:tides");
        let Walk { host, app, .. } = &mut w;
        app.0.play_route(&mut host.ctx, route.clone());
        w.wait().await;
        assert!(w.desk().route == route && w.desk().v.pending_play.is_none(), "{tag}")
    }
    css::set_skin(Skin::Glass);
}
