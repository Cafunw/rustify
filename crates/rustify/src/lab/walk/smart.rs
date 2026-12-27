//! Walks: playlists that fill themselves, tags and filters.
use super::*;

/// Whether a note with these words is on the screen.
fn says(w: &Walk, words: &str) -> bool {
    w.host.ctx.toast_texts().any(|t| t.contains(words))
}
/// The middle of the star `n` in the window that is open.
fn star(w: &Walk, n: usize) -> Vec2 {
    let a = w.host.ctx.access_nodes().iter().rev().find(|x| x.label == "Your stars" && x.role == Role::Slider).expect("five stars").rect;
    vec2(a.left() + a.width() * (n as f32 - 0.5) / 5., a.center().y)
}
/// The stars and the tags of a song of the kitchen.
fn noted(w: &mut Walk, n: usize) -> (u8, Vec<String>) {
    let uri = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
        Some(Page::List(l)) => l.tracks[n].uri.clone(),
        _ => panic!("no list"),
    };
    let note = w.desk().v.stars.of(&uri);
    (note.stars, note.tags.iter().map(|t| t.to_string()).collect())
}
async fn select(w: &mut Walk, songs: &[String], n: &[usize]) {
    for n in n {
        if w.size.1 < 700 {
            w.scroll_to(&songs[*n], 300.).await
        }
        choose(w, songs, &[*n])
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn songs_get_stars_and_tags() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let small = size == SMALL;
            let (mut w, songs) = kitchen(skin, size, false).await;
            let shot = |s: &str| format!("111-stars-{tag}{}-{s}", if small { "-small" } else { "" });
            if small {
                w.scroll_to(&songs[0], 300.).await
            }
            w.right_press(song_row(&w, &songs[0]).center());
            w.frames(40);
            w.save(&shot("menu"));
            w.click("Stars and tags");
            for n in 1..=30 {
                w.frames(1);
                if [5, 10, 30].contains(&n) {
                    w.save(&shot(&format!("comes-{n:02}")))
                }
            }
            let at = star(&w, 4);
            w.press(at);
            for n in 1..=16 {
                w.frames(1);
                if [2, 5, 9, 16].contains(&n) {
                    w.save(&shot(&format!("four-{n:02}")))
                }
            }
            assert_eq!(noted(&mut w, 0).0, 4, "{tag}");
            // The same one again takes all of them away, and a number gives them too.
            w.press(at);
            w.frames(10);
            assert_eq!(noted(&mut w, 0).0, 0, "{tag}");
            w.tap(Key::Char('3'));
            w.frames(10);
            assert_eq!(noted(&mut w, 0).0, 3, "{tag}");
            let field = w.find("New tag, such as late night").expect("a field");
            w.press(field);
            w.frames(6);
            for name in ["late night", "car 2", "Kitchen"] {
                w.text(name);
                w.frames(3);
                w.save(&shot("typed"));
                w.tap(Key::Enter);
                w.frames(12);
            }
            assert_eq!(noted(&mut w, 0), (3, vec!["late night".into(), "car 2".into(), "Kitchen".into()]), "{tag}: the 2 is no star");
            w.click("car 2");
            w.frames(30);
            w.save(&shot("tags"));
            assert_eq!(noted(&mut w, 0).1.len(), 2, "{tag}");
            assert!(w.node("car 2").is_some(), "{tag}: it can be given again");
            w.tap(Key::Escape);
            w.frames(40);
            assert!(w.desk().v.sheet.is_none() && says(&w, "Stars and tags saved"), "{tag}");
            w.save(&shot("saved"));

            // Several songs at once: what only some of them have is told apart.
            select(&mut w, &songs, &[1, 0, 2]).await;
            w.frames(30);
            w.save(&shot("bar"));
            w.click("Stars and tags");
            w.frames(40);
            w.save(&shot("many"));
            w.click("late night");
            let at = star(&w, 5);
            w.press(at);
            w.frames(30);
            w.save(&shot("many-after"));
            for n in 0..3 {
                assert_eq!(noted(&mut w, n).0, 5, "{tag}");
                assert!(noted(&mut w, n).1.contains(&"late night".to_owned()), "{tag}")
            }
            w.click("Close");
            w.frames(40);
            assert!(says(&w, "Saved for 3 songs"), "{tag}");
            w.press(undo_button(&w).expect("a way back"));
            w.frames(20);
            assert_eq!((noted(&mut w, 0).0, noted(&mut w, 1)), (3, (0, vec![])), "{tag}: taken back");
            w.tap(Key::Escape);
            w.frames(20);

            // In the lists they have columns of their own, where a press gives them too.
            w.desk().extra.columns[0].toggle(crate::columns::Column::Tags, false);
            w.desk().extra.columns[0].toggle(crate::columns::Column::Stars, false);
            w.frames(60);
            w.save(&shot("columns"));
            let row = song_row(&w, &songs[1]);
            w.at(row.center());
            w.frames(20);
            let here = w.host.ctx.access_nodes().iter().find(|x| x.label == "Your stars" && x.rect.intersects(&row)).expect("stars in the row").rect;
            w.press(vec2(here.left() + here.width() * 0.3, here.center().y));
            w.frames(20);
            assert_eq!(noted(&mut w, 1).0, 2, "{tag}");
            assert!(w.desk().audio.now_playing.is_none(), "{tag}: the song itself was not pressed");
            w.save(&shot("row"));
            control(&mut w, 'z');
            w.frames(20);
            assert_eq!(noted(&mut w, 1).0, 0, "{tag}: the keys take it back");
        }
    }
    css::set_skin(Skin::Glass);
}
/// Opens the window with the filters as somebody with a mouse does.
fn open_filters(w: &mut Walk) {
    if css::apple() {
        w.click("Sort");
        w.frames(30);
    }
    w.click("Filter songs");
    w.frames(40);
}
/// Opens a part of the window that is open, wherever that is.
async fn part(w: &mut Walk, name: &str) {
    let mid = vec2(w.size.0 as f32 * 0.5, w.size.1 as f32 * 0.5);
    for _ in 0..12 {
        match w.find(name).map(|p| p.y) {
            Some(y) if y < 100. => w.at(mid),
            Some(y) if y < w.size.1 as f32 * 0.68 => break,
            _ => w.at(mid),
        }
        let up = w.find(name).is_some_and(|p| p.y < 100.);
        w.events(&[E::Scroll(vec2(0., if up { 80. } else { -80. }))]);
        w.frames(20);
    }
    w.click(name);
    w.wait().await;
}
/// The songs the page shows, by their number in the list.
fn left(w: &mut Walk) -> Vec<usize> {
    let page = w.desk().pages[&Route::item(LIKED)].clone();
    let Page::List(l) = &*page else { panic!("a list") };
    let rules = w.desk().focus_here();
    let fits = w.desk().sift(&rules, &l.tracks);
    assert_eq!(fits.open, 0, "all of them are known");
    (0..l.tracks.len()).filter(|i| fits.has(*i)).collect()
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn liked_songs_are_filtered_by_several_things() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let small = size == SMALL;
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.desk().v.edits_are_saved = true;
            w.go(Route::item(LIKED)).await;
            w.wait().await;
            let shot = |s: &str| format!("112-focus-{tag}{}-{s}", if small { "-small" } else { "" });
            let all = left(&mut w).len();
            assert!(all > 40, "{tag}: {all}");
            w.save(&shot("before"));
            open_filters(&mut w);
            w.save(&shot("window"));
            w.click("Release year");
            for n in 1..=24 {
                w.frames(1);
                if [3, 7, 24].contains(&n) {
                    w.save(&shot(&format!("opens-{n:02}")))
                }
            }
            w.wait().await;
            w.save(&shot("years"));
            let decade = "1990–1999";
            assert!(w.find(decade).is_some(), "{tag}: a decade");
            w.click(decade);
            w.frames(36);
            w.save(&shot("nineties"));
            let nineties = left(&mut w);
            assert!(!nineties.is_empty() && nineties.len() < all, "{tag}: {nineties:?}");
            // The second press is everything but that, and the third lets go of it.
            w.click(decade);
            w.frames(36);
            w.save(&shot("not-nineties"));
            let others = left(&mut w);
            assert!(others.len() + nineties.len() == all && others.iter().all(|i| !nineties.contains(i)), "{tag}: {others:?}");
            w.click(&format!("Not {decade}"));
            w.frames(36);
            assert_eq!(left(&mut w).len(), all, "{tag}");
            w.click(decade);
            w.frames(36);

            // Another kind makes it less.
            w.click("Moods and genres");
            w.wait().await;
            w.click("Sad");
            w.frames(36);
            w.click("Sad");
            w.frames(36);
            w.save(&shot("not-sad"));
            let both = left(&mut w);
            assert!(!both.is_empty() && both.len() < nineties.len() && both.iter().all(|i| nineties.contains(i)), "{tag}: {both:?}");
            for name in ["Your stars", "Last played", "Your plays", "Date added", "BPM", "Key", "In playlists"] {
                part(&mut w, name).await;
                w.save(&shot(&name.to_lowercase().replace(' ', "-")));
            }

            // It gets a name.
            w.click("Save filter");
            w.frames(36);
            w.save(&shot("name"));
            let field = w.host.ctx.access_nodes().iter().rev().find(|n| n.role == Role::TextInput).expect("a field").rect.center();
            w.press(field);
            control(&mut w, 'a');
            w.text("Bright nineties");
            w.frames(4);
            w.tap(Key::Enter);
            w.frames(36);
            assert_eq!(w.desk().extra.filters.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), ["Bright nineties"], "{tag}");
            w.save(&shot("kept"));
            w.tap(Key::Escape);
            for n in 1..=30 {
                w.frames(1);
                if [4, 10, 30].contains(&n) {
                    w.save(&shot(&format!("closed-{n:02}")))
                }
            }
            w.frames(36);
            assert!(w.desk().v.sheet.is_none());
            w.save(&shot("line"));

            // Above the songs each of them can be turned round, and taken away.
            if small {
                w.scroll_to("Not Sad", 260.).await
            }
            w.click("Not Sad");
            w.frames(36);
            w.save(&shot("line-sad"));
            assert_eq!(left(&mut w).len(), nineties.len() - both.len(), "{tag}: only the sad ones now");
            w.click("Remove Sad");
            for n in 1..=24 {
                w.frames(1);
                if [2, 5, 9, 14, 24].contains(&n) {
                    w.save(&shot(&format!("goes-{n:02}")))
                }
            }
            w.frames(36);
            assert_eq!(left(&mut w), nineties, "{tag}");
            // Play takes those that are left.
            let play = w.host.ctx.access_nodes().iter().filter(|n| n.label == "Play" && n.rect.height() > 30.).map(|n| n.rect).min_by(|a, b| a.top().total_cmp(&b.top()));
            if let Some(play) = play.filter(|p| p.top() > 0. && !small) {
                w.press(play.center());
                w.wait().await;
                let page = w.desk().pages[&Route::item(LIKED)].clone();
                let Page::List(l) = &*page else { panic!() };
                let ours: Vec<&str> = nineties.iter().map(|i| l.tracks[*i].uri.as_str()).collect();
                let now = w.desk().audio.clone();
                assert!(now.now_playing.as_ref().is_some_and(|t| ours.contains(&t.uri.as_str())) && now.upcoming.iter().take(ours.len() - 1).all(|u| ours.contains(&u.track.uri.as_str())), "{tag}: another song plays");
            }
            w.click("Clear");
            w.frames(36);
            assert_eq!(left(&mut w).len(), all, "{tag}");
            w.save(&shot("bookmark"));
            if small {
                w.scroll_to("Bright nineties", 260.).await
            }
            // What was kept is above the Liked Songs.
            w.click("Bright nineties");
            w.frames(36);
            assert_eq!(left(&mut w), both, "{tag}: the kept one again");

            // It is forgotten, and comes back.
            w.events(&[E::Modifiers(Modifiers { alt: true, shift: true, ..Default::default() }), E::Key(Key::Char('f')), E::Modifiers(Modifiers::default())]);
            w.frames(40);
            w.click("Delete filter");
            w.frames(20);
            assert!(w.desk().extra.filters.is_empty(), "{tag}");
            w.press(undo_button(&w).expect("a way back"));
            w.frames(20);
            assert_eq!(w.desk().extra.filters.len(), 1, "{tag}");
            // Nothing is left of what nobody has played.
            part(&mut w, "Your plays").await;
            w.click("50 times or more");
            w.frames(36);
            w.click("Close");
            w.frames(36);
            w.save(&shot("none"));
            assert!(left(&mut w).is_empty());
            if small {
                w.scroll_to("Clear filters", 300.).await
            }
            w.click("Clear filters");
            w.frames(36);
            assert_eq!(left(&mut w).len(), all, "{tag}");

            // A playlist of somebody else is asked for before anybody knows what is in it.
            w.go(list("m_road")).await;
            open_filters(&mut w);
            part(&mut w, "In playlists").await;
            w.click("No skips, no drops");
            w.wait().await;
            w.click("Liked Songs");
            w.frames(36);
            w.save(&shot("lists"));
            let of = |w: &mut Walk, name: &str| match w.desk().pages.get(&list(name)).map(AsRef::as_ref) {
                Some(Page::List(l)) => l.tracks.iter().map(|t| t.uri.clone()).collect::<Vec<_>>(),
                _ => panic!("no list {name}"),
            };
            let (road, gym) = (of(&mut w, "m_road"), of(&mut w, "m_gym"));
            let count = |w: &mut Walk, fits: &dyn Fn(&Desk, &String) -> bool| {
                let d = w.desk();
                road.iter().filter(|u| fits(d, u)).count()
            };
            let any = count(&mut w, &|d, u| gym.contains(u) || d.saved(u));
            assert_eq!(w.desk().v.focus.shown(), any, "{tag}: one of them is enough");
            w.click("All of them");
            w.frames(36);
            assert!(w.find("All of them").is_some_and(|p| p.y < size.1 as f32 - 105.), "{tag}: it is in sight");
            let both = count(&mut w, &|d, u| gym.contains(u) && d.saved(u));
            assert!(both < any, "{tag}: {both} {any}");
            assert_eq!(w.desk().v.focus.shown(), both, "{tag}: in both of them");
            w.save(&shot("lists-all"));
            w.tap(Key::Escape);
            w.frames(36);
            w.save(&shot("playlist"));
        }
    }
    css::set_skin(Skin::Glass);
}
/// A new playlist has this address in the walks.
const SAVED: &str = "spotify:playlist:saved";
fn uris(w: &mut Walk, uri: &str) -> Vec<String> {
    match w.desk().pages.get(&Route::item(uri)).map(AsRef::as_ref) {
        Some(Page::List(l)) => l.tracks.iter().map(|t| t.uri.clone()).collect(),
        _ => panic!("no list {uri}"),
    }
}
/// Waits until the playlist was looked after.
async fn looked(w: &mut Walk) {
    for _ in 0..200 {
        w.wait().await;
        if w.desk().v.smart.rests() && w.desk().pending.is_none() {
            break;
        }
    }
    w.frames(30);
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn playlists_fill_themselves() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let small = size == SMALL;
            let (mut w, _) = kitchen(skin, size, false).await;
            let shot = |s: &str| format!("113-smart-{tag}{}-{s}", if small { "-small" } else { "" });
            let (road, kitchen) = (uris(&mut w, "spotify:playlist:m_road"), uris(&mut w, "spotify:playlist:m_kitchen"));
            let both: HashSet<&String> = road.iter().chain(&kitchen).collect();
            // It is made of two playlists together.
            let Demo(desk, ..) = &mut w.app;
            desk.popup(&mut w.host.ctx, Menu::Create);
            w.frames(40);
            w.save(&shot("create"));
            w.click("Smart playlist");
            for n in 1..=30 {
                w.frames(1);
                if [4, 9, 30].contains(&n) {
                    w.save(&shot(&format!("opens-{n:02}")))
                }
            }
            let field = w.host.ctx.access_nodes().iter().rev().find(|n| n.role == Role::TextInput).expect("a field").rect.center();
            w.press(field);
            w.text("Road and kitchen");
            w.frames(4);
            w.click("Дорога домой");
            w.click("Kitchen radio");
            found(&mut w).await;
            w.save(&shot("from"));
            assert!(says_there(&w, &format!("{} songs", both.len())), "{tag}: {} together", both.len());
            // Only what one of them has is one more press.
            part(&mut w, "In playlists").await;
            w.click("Liked Songs");
            w.frames(20);
            w.click("Liked Songs");
            w.wait().await;
            w.save(&shot("not-liked"));
            w.click("Not Liked Songs");
            w.frames(20);
            part(&mut w, "Order: New songs at the end").await;
            w.click("Newest releases first");
            w.wait().await;
            w.save(&shot("order"));
            w.click("New songs at the end");
            part(&mut w, "How many songs: All songs").await;
            w.save(&shot("count"));
            w.click("25 songs");
            found(&mut w).await;
            assert!(says_there(&w, "25 songs"), "{tag}");
            w.click("All songs");
            w.wait().await;
            for _ in 0..6 {
                w.at(vec2(size.0 as f32 * 0.5, size.1 as f32 * 0.5));
                w.events(&[E::Scroll(vec2(0., -120.))]);
                w.frames(12)
            }
            w.save(&shot("switches"));
            w.click("Show the songs");
            for n in 1..=40 {
                w.frames(1);
                if [3, 8, 14, 40].contains(&n) {
                    w.save(&shot(&format!("songs-{n:02}")))
                }
            }
            w.click("Back");
            w.frames(30);
            let empty = PlaylistPage { uri: SAVED.into(), title: "Road and kitchen".into(), owner: "You".into(), ..Default::default() };
            w.desk().pages.insert(Route::item(SAVED), Arc::new(Page::List(empty)));
            w.click("Create playlist");
            looked(&mut w).await;
            assert_eq!(w.desk().route.uri(), SAVED, "{tag}: it is open");
            assert_eq!(uris(&mut w, SAVED).iter().collect::<HashSet<_>>(), both, "{tag}");
            assert_eq!(w.desk().extra.smart.iter().map(|s| (s.uri.as_str(), s.name.as_str())).collect::<Vec<_>>(), [(SAVED, "Road and kitchen")]);
            w.save(&shot("made"));
            assert!(says(&w, "Smart playlist created") && undo_button(&w).is_none(), "{tag}: said once, with nothing half to take back");
            if let Some(Page::Library(l)) = w.desk().pages.get_mut(&Route::library()).map(Arc::make_mut) {
                l.items.retain(|i| !i.uri.is_empty());
                l.items.insert(0, LibraryItem { uri: SAVED.into(), name: "Road and kitchen".into(), kind: LibraryKind::Playlist, subtitle: "You".into(), ..Default::default() })
            }

            // Nothing is new, and nothing is said.
            w.desk().v.smart.hurry(SAVED);
            looked(&mut w).await;
            w.save(&shot("rests"));
            assert!(!says(&w, "up to date"), "{tag}");
            // One song leaves the kitchen, and one is taken out by hand.
            let only = |w: &mut Walk, from: &str, not: &str| {
                let there = uris(w, not);
                uris(w, from).into_iter().filter(|u| !there.contains(u)).collect::<Vec<_>>()
            };
            let mine = only(&mut w, "spotify:playlist:m_kitchen", "spotify:playlist:m_road");
            let hand = road[1].clone();
            for (uri, song) in [("spotify:playlist:m_kitchen", &mine[0]), (SAVED, &hand)] {
                match w.desk().pages.get_mut(&Route::item(uri)).map(Arc::make_mut) {
                    Some(Page::List(l)) => {
                        let at = l.tracks.iter().position(|t| t.uri == *song).expect("the song");
                        l.tracks.remove(at);
                        l.uids.remove(at);
                    }
                    _ => panic!(),
                }
            }
            w.desk().v.smart.hurry(SAVED);
            looked(&mut w).await;
            w.save(&shot("updated"));
            assert!(says(&w, "“Road and kitchen”: 1 song removed"), "{tag}: {:?}", w.host.ctx.toast_texts().collect::<Vec<_>>());
            let now = uris(&mut w, SAVED);
            assert!(!now.contains(&mine[0]) && !now.contains(&hand) && now.len() == both.len() - 2, "{tag}");
            // It can be taken back, and then the song belongs to the listener.
            w.press(undo_of(&w, "1 song removed"));
            w.frames(60);
            assert!(uris(&mut w, SAVED).contains(&mine[0]), "{tag}");
            w.desk().v.smart.hurry(SAVED);
            looked(&mut w).await;
            assert!(uris(&mut w, SAVED).contains(&mine[0]), "{tag}: it stays");

            // One that asks waits for a yes.
            if small {
                w.scroll_to("Update now", 300.).await
            }
            w.press(smart_line(&w));
            w.frames(40);
            w.save(&shot("edit"));
            for _ in 0..12 {
                w.at(vec2(size.0 as f32 * 0.5, size.1 as f32 * 0.5));
                w.events(&[E::Scroll(vec2(0., -120.))]);
                w.frames(8)
            }
            w.click("Ask before it changes");
            w.frames(20);
            w.save(&shot("asks"));
            w.click("Save");
            looked(&mut w).await;
            assert!(w.desk().extra.smart[0].asks, "{tag}");
            match w.desk().pages.get_mut(&list("m_kitchen")).map(Arc::make_mut) {
                Some(Page::List(l)) => {
                    let at: Vec<usize> = (0..l.tracks.len()).filter(|i| mine[1..4].contains(&l.tracks[*i].uri)).collect();
                    at.into_iter().rev().for_each(|i| (l.tracks.remove(i), l.uids.remove(i)).1.clear())
                }
                _ => panic!(),
            }
            w.desk().v.smart.hurry(SAVED);
            looked(&mut w).await;
            w.save(&shot("held"));
            assert_eq!(w.desk().v.smart.held(SAVED), Some("3 songs to remove"), "{tag}");
            assert_eq!(uris(&mut w, SAVED).len(), both.len() - 1, "{tag}: nothing was done");
            let show = w.host.ctx.access_nodes().iter().find(|n| n.label.starts_with("Show: ")).expect("a way to it").rect.center();
            w.press(show);
            found(&mut w).await;
            w.frames(40);
            w.save(&shot("changes"));
            assert!(says_there(&w, "3 songs to remove"), "{tag}: {:?}", w.app.0.v.sheet.as_ref().map(|s| s.about()));
            // The page behind the window has one too.
            let button = w.host.ctx.access_nodes().iter().rev().find(|n| n.label == "Update now").expect("a button").rect.center();
            w.press(button);
            looked(&mut w).await;
            assert_eq!(uris(&mut w, SAVED).len(), both.len() - 4, "{tag}");
            assert_eq!(w.desk().v.smart.held(SAVED), None, "{tag}");

            // It becomes one like all others, and that can be taken back too.
            if small {
                w.scroll_to("Update now", 300.).await
            }
            w.press(smart_line(&w));
            w.frames(40);
            for _ in 0..12 {
                w.at(vec2(size.0 as f32 * 0.5, size.1 as f32 * 0.5));
                w.events(&[E::Scroll(vec2(0., -120.))]);
                w.frames(8)
            }
            w.click("Keep it up to date");
            w.frames(20);
            w.save(&shot("ends"));
            w.click("Save");
            for n in 1..=40 {
                w.frames(1);
                if [14, 20, 40].contains(&n) {
                    w.save(&shot(&format!("ended-{n:02}")))
                }
            }
            assert!(w.desk().extra.smart.is_empty(), "{tag}");
            w.press(undo_of(&w, "no longer updates"));
            w.frames(30);
            assert_eq!(w.desk().extra.smart.len(), 1, "{tag}");
            if small {
                continue;
            }

            // There are other ways to one: the menu of a list, and the filters of it.
            w.frames(60);
            w.right_press(w.top("Kitchen radio"));
            w.frames(40);
            w.click("Playlist tools");
            w.frames(40);
            w.save(&shot("tools"));
            w.click("Smart playlist from this");
            found(&mut w).await;
            assert!(says_there(&w, "30 songs"), "{tag}: {:?}", w.app.0.v.sheet.as_ref().map(|s| s.about()));
            // The other places that songs can come from.
            w.click("Songs from: Kitchen radio");
            w.frames(30);
            w.click("Kitchen radio");
            w.click("New releases of artists you follow");
            found(&mut w).await;
            w.save(&shot("new"));
            let new = w.app.0.v.sheet.as_ref().map(|s| s.about()).unwrap_or_default();
            assert!(new.split(' ').next().and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| n > 5), "{tag}: {new}");
            w.tap(Key::Escape);
            w.frames(40);
            w.go(Route::item(LIKED)).await;
            open_filters(&mut w);
            part(&mut w, "Release year").await;
            w.click("1990–1999");
            w.wait().await;
            let some = left(&mut w).len();
            w.click("Make a playlist");
            found(&mut w).await;
            w.save(&shot("of-filters"));
            assert!(says_there(&w, &format!("{some} songs")), "{tag}: {some}");
            assert!(w.node("Release year: 1990–1999").is_some(), "{tag}");
        }
    }
    css::set_skin(Skin::Glass);
}
fn says_there(w: &Walk, words: &str) -> bool {
    w.app.0.v.sheet.as_ref().is_some_and(|s| s.about().ends_with(words))
}
/// The line that says that the playlist fills itself.
fn smart_line(w: &Walk) -> Vec2 {
    let a = w.host.ctx.access_nodes().iter().find(|n| n.label.starts_with("Smart playlist, ")).expect("the line").rect;
    vec2(a.left() + 40., a.center().y)
}
/// The way back out of what a message with these words tells of.
fn undo_of(w: &Walk, words: &str) -> Vec2 {
    w.host.ctx.access_nodes().iter().find(|n| n.label.starts_with("Undo: ") && n.label.contains(words)).unwrap_or_else(|| panic!("no way back: {words}")).rect.center()
}
/// Waits until the window knows its songs.
async fn found(w: &mut Walk) {
    for _ in 0..200 {
        w.wait().await;
        if !w.app.0.v.sheet.as_ref().is_some_and(|s| s.about().ends_with("Looking for the songs…")) {
            break;
        }
    }
}
/// Begins an edit that goes on being saved, as if Spotify took its time for it, until the walk says that it is.
async fn slow(w: &mut Walk, edit: impl FnOnce(&mut Walk)) {
    w.desk().v.edits_go_on = true;
    edit(w);
    for _ in 0..200 {
        if w.desk().pending.is_some() {
            break;
        }
        w.frames(1);
        tokio::time::sleep(Duration::from_millis(15)).await
    }
    assert!(w.desk().pending.is_some(), "no edit");
    w.desk().v.edits_go_on = false
}
/// What the listener does while playlists are kept up to date is neither lost nor taken back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_playlist_that_fills_itself_gives_way_to_the_listener() {
    use crate::{changes::Change, rules::Rules, smart::Source};
    for (skin, tag) in skins() {
        let dir = std::env::temp_dir().join(format!("rustify-walk-gives-way-{tag}-{}", std::process::id()));
        let shot = |s: &str| format!("113-way-{tag}-{s}");
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        w.go(Route::item(LIKED)).await;
        w.go(list("m_kitchen")).await;
        w.desk().v.keep.dir = Some(dir.clone());
        w.desk().v.keep.on = true;
        let start = Instant::now();
        while w.desk().v.keep.owns(SAVED).is_none() {
            w.app.0.hurry_lists(&w.host.ctx);
            w.frames(2);
            tokio::time::sleep(Duration::from_millis(15)).await;
            assert!(start.elapsed().as_secs() < 20, "still looking through the playlists")
        }
        let road = uris(&mut w, "spotify:playlist:m_road");
        let empty = PlaylistPage { uri: SAVED.into(), title: "Road".into(), owner: "You".into(), ..Default::default() };
        w.desk().pages.insert(Route::item(SAVED), Arc::new(Page::List(empty)));
        let Demo(desk, ..) = &mut w.app;
        desk.new_smart(&mut w.host.ctx, vec![Source::of("spotify:playlist:m_road", "On the road")], Rules::default(), "Road".into());
        w.frames(40);
        found(&mut w).await;

        // While another edit is saved it stays in its window, and is made after that.
        slow(&mut w, |w| w.app.0.change(&mut w.host.ctx, Change::Pin("spotify:playlist:m_road".into(), true))).await;
        w.click("Create playlist");
        w.frames(30);
        w.save(&shot("waits"));
        assert!(w.desk().v.sheet.is_some() && w.desk().v.create_add_track.is_none() && says(&w, "Wait for the current edit"), "{tag}");
        w.desk().jobs.send(Event::Changed(Ok(None)));
        w.frames(6);
        assert_eq!(w.desk().route.uri(), "spotify:playlist:m_kitchen", "{tag}: only an edit was saved");
        w.click("Create playlist");
        looked(&mut w).await;
        assert_eq!((w.desk().route.uri().to_owned(), uris(&mut w, SAVED)), (SAVED.to_owned(), road.clone()), "{tag}");

        // It lies in a folder, where the library does not show it. While it is looked after, a song is taken out by hand.
        let leaves = |w: &mut Walk, uri: &str, n: usize| match w.desk().pages.get_mut(&Route::item(uri)).map(Arc::make_mut) {
            Some(Page::List(l)) => drop((l.tracks.remove(n), l.uids.remove(n))),
            _ => panic!("no list"),
        };
        leaves(&mut w, "spotify:playlist:m_road", 0);
        w.desk().v.smart.hurry(SAVED);
        w.frames(1);
        assert!(!w.desk().v.smart.rests(), "{tag}: it is looked after");
        let uid = match w.desk().pages.get(&Route::item(SAVED)).map(AsRef::as_ref) {
            Some(Page::List(l)) => l.uids[3].clone(),
            _ => panic!("no list"),
        };
        w.app.0.change(&mut w.host.ctx, Change::Remove(SAVED.into(), vec![uid]));
        looked(&mut w).await;
        let now = uris(&mut w, SAVED);
        assert_eq!(now, road.iter().enumerate().filter(|(i, _)| ![0, 3].contains(i)).map(|u| u.1.clone()).collect::<Vec<_>>(), "{tag}: both are gone");

        // What is done while the songs are sent comes after that, unless it is taken back before.
        leaves(&mut w, "spotify:playlist:m_road", 0);
        slow(&mut w, |w| w.desk().v.smart.hurry(SAVED)).await;
        assert!(w.desk().edits_behind(), "{tag}");
        let song = match w.desk_ref().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
            Some(Page::List(l)) => l.tracks.iter().find(|t| !w.desk_ref().saved(&t.uri)).expect("a song that is not liked").clone(),
            _ => panic!("no list"),
        };
        for left in [1, 0, 1] {
            w.app.0.like(&mut w.host.ctx, &song);
            assert_eq!(w.desk().v.edits_wait.len(), left, "{tag}")
        }
        w.frames(20);
        w.save(&shot("follows"));
        assert!(says(&w, "Follows as soon as") && !w.desk().saved(&song.uri), "{tag}");
        w.desk().jobs.send(Event::Changed(Ok(None)));
        looked(&mut w).await;
        assert!(w.desk().saved(&song.uri) && w.desk().v.edits_wait.is_empty(), "{tag}");
        assert_eq!(uris(&mut w, SAVED).len(), road.len() - 3, "{tag}");

        // A file of this computer stays out of what is sent, and that is said.
        let local = Track { uri: "spotify:local:Mira:Home:Rain:200".into(), title: "Rain".into(), ..song.clone() };
        if let Some(Page::List(l)) = w.desk().pages.get_mut(&list("m_kitchen")).map(Arc::make_mut) {
            l.tracks.push(local);
            l.uids.push("local".into())
        }
        w.app.0.change(&mut w.host.ctx, Change::Remove("spotify:playlist:m_kitchen".into(), vec!["local".into()]));
        w.frames(6);
        w.key(Key::Char('z'), true, false);
        w.frames(20);
        w.save(&shot("local"));
        assert!(says(&w, "Local files can’t be added to a playlist."), "{tag}");
        let _ = std::fs::remove_dir_all(dir);
    }
    css::set_skin(Skin::Glass);
}
