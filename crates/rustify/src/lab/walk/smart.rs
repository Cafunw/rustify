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
            w.click("Forget filter");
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
