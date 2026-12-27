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
